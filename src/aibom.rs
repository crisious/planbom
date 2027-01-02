//! BOM draft ("BOM 초안"): a bill of materials written from what has been
//! modelled so far. By default it is made by built-in rules, without AI, and
//! follows the model as it changes. Writing it with Claude ("AI BOM 초안") is
//! optional: the person turns it on and finishes its setup in 환경 설정.
//!
//! The drawing gives exact quantities of what is drawn (ducts, pipes, fittings,
//! terminals, equipment...). An order also needs what drawings leave out:
//! hangers and supports, insulation, flexible ducts, dampers, valves, sleeves,
//! wiring, testing. The draft lists both, marks which lines are measured and
//! which are estimated (with the basis of each estimate), suggests unit prices,
//! and can be edited, saved with the project, exported as CSV and its prices
//! applied to the schedules. Measured quantities always come from the drawing:
//! whatever the AI answers, they are put back to the measured values.

use crate::app::App;
use crate::i18n::t;
use crate::model::*;
use crate::schedule::{self, Sched};
use crate::theme;
use eframe::egui::{self, vec2, Color32, RichText};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeMap;

pub const API_BASE: &str = "https://api.anthropic.com";
pub const API_VERSION: &str = "2023-06-01";
pub const DEFAULT_MODEL: &str = "claude-opus-5-5";
const TOOL: &str = "submit_bom_draft";
const MAX_TOKENS: u32 = 16000;

/// Claude models to choose from: (id, name, note).
pub fn models() -> [(&'static str, &'static str, &'static str); 4] {
    [
        ("claude-opus-5-5", "Claude Opus 5.5", t("꼼꼼함 (권장)", "thorough (recommended)")),
        ("claude-fable-5-2", "Claude Fable 5.2", t("최상위 모델", "top model")),
        ("claude-sonnet-5-5", "Claude Sonnet 5.5", t("빠르고 저렴함", "faster, cheaper")),
        ("claude-haiku-5-5", "Claude Haiku 5.5", t("가장 빠름", "fastest")),
    ]
}

pub fn model_name(id: &str) -> String {
    models().iter().find(|m| m.0 == id).map(|m| m.1.to_string()).unwrap_or_else(|| format!("Claude ({id})"))
}

/// A button with an icon in front of its text.
pub fn icon_button(ui: &mut egui::Ui, icon: crate::icons::Icon, enabled: bool, label: &str, primary: bool, min: egui::Vec2) -> egui::Response {
    let text = RichText::new(format!("        {label}"));
    let b = if primary { egui::Button::new(text.color(Color32::WHITE).strong()).fill(theme::FILE_TAB) } else { egui::Button::new(text) };
    let r = ui.add_enabled(enabled, b.min_size(min));
    let ir = egui::Rect::from_center_size(egui::pos2(r.rect.left() + 16.0, r.rect.center().y), vec2(17.0, 17.0));
    crate::icons::draw(ui.painter(), ir, icon, enabled);
    r
}

/// A short fingerprint of the API key and model that passed the setup check
/// (kept in the settings instead of a flag, so a changed key or model needs
/// the check again; the key itself cannot be read back from it).
pub fn fingerprint(key: &str, model: &str) -> String {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in model.bytes().chain([b'\n']).chain(key.trim().bytes()) {
        h ^= b as u64;
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("{model}:{h:016x}")
}

// ---------------------------------------------------------------------------
// The draft
// ---------------------------------------------------------------------------

fn yes() -> bool {
    true
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct DraftLine {
    /// included in totals and exports
    #[serde(default = "yes")]
    pub on: bool,
    pub category: String,
    pub item: String,
    pub spec: String,
    pub unit: String,
    pub qty: f64,
    /// KRW per unit (0 = none)
    pub unit_price: f64,
    /// false: measured from the drawing; true: estimated
    pub estimated: bool,
    /// how the quantity was found
    pub basis: String,
    /// price key of the schedule row it comes from (measured lines)
    pub key: String,
}

impl DraftLine {
    pub fn amount(&self) -> f64 {
        (self.qty * self.unit_price).round()
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct BomDraft {
    pub title: String,
    pub summary: String,
    /// who wrote it (Claude model or the built-in rules)
    pub by: String,
    /// which levels it covers
    pub scope: String,
    pub lines: Vec<DraftLine>,
    pub notes: Vec<String>,
    /// what it was made from: level (None = all), architecture included,
    /// empty prices filled with example prices
    pub level: Option<usize>,
    pub arch: bool,
    pub prices: bool,
    /// written by Claude (never replaced without asking)
    pub ai: bool,
    /// changed by hand (never replaced without asking)
    pub edited: bool,
}

impl BomDraft {
    /// Made by the built-in rules and not changed by hand: it can follow the model.
    pub fn follows_model(&self) -> bool {
        !self.ai && !self.edited && !self.by.contains("Claude")
    }

    pub fn total(&self) -> f64 {
        self.lines.iter().filter(|l| l.on).map(|l| l.amount()).sum::<f64>() + 0.0
    }

    pub fn to_csv(&self) -> String {
        let esc = |s: &str| {
            if s.contains(',') || s.contains('"') || s.contains('\n') {
                format!("\"{}\"", s.replace('"', "\"\""))
            } else {
                s.to_string()
            }
        };
        let mut out = String::from("\u{FEFF}");
        let head = [
            t("번호", "No."),
            t("구분", "Source"),
            t("범주", "Category"),
            t("품목", "Item"),
            t("규격", "Specification"),
            t("단위", "Unit"),
            t("수량", "Quantity"),
            t("단가 (원)", "Unit price (KRW)"),
            t("금액 (원)", "Amount (KRW)"),
            t("산출 근거", "Basis"),
        ];
        out += &head.join(",");
        out.push('\n');
        for (i, l) in self.lines.iter().filter(|l| l.on).enumerate() {
            let cells = [
                (i + 1).to_string(),
                if l.estimated { t("추정", "Estimated") } else { t("모델 산출", "From model") }.to_string(),
                l.category.clone(),
                l.item.clone(),
                l.spec.clone(),
                l.unit.clone(),
                qty_text(l.qty, &l.unit),
                if l.unit_price > 0.0 { format!("{:.0}", l.unit_price) } else { String::new() },
                if l.unit_price > 0.0 { format!("{:.0}", l.amount()) } else { String::new() },
                l.basis.clone(),
            ];
            out += &cells.iter().map(|c| esc(c)).collect::<Vec<_>>().join(",");
            out.push('\n');
        }
        out += &format!(",,,{},,,,,{:.0},\n", esc(t("합계", "Total")), self.total());
        out
    }
}

fn whole_unit(unit: &str) -> bool {
    matches!(unit.trim(), "EA" | "ea" | "개" | "조" | "식" | "set" | "sets" | "대" | "LS" | "lot")
}

fn qty_text(q: f64, unit: &str) -> String {
    if whole_unit(unit) {
        format!("{:.0}", q)
    } else {
        format!("{:.2}", q)
    }
}

// ---------------------------------------------------------------------------
// What the drawing gives
// ---------------------------------------------------------------------------

#[derive(Clone, Debug)]
pub struct DuctRun {
    pub sys: DuctSys,
    pub w: f32,
    pub h: f32,
    pub len_m: f64,
    pub area_m2: f64,
    pub segments: usize,
    pub hangers: usize,
    /// confirmed compartment and floor crossings
    pub penetrations: usize,
}

#[derive(Clone, Debug)]
pub struct PipeRun {
    pub insulated_m:f64,
    pub sys: PipeSys,
    pub dia: f32,
    pub len_m: f64,
    pub segments: usize,
    pub supports: usize,
    pub penetrations: usize,
}

/// Measured BOM rows plus facts the estimates are made from.
#[derive(Clone, Debug, Default)]
pub struct Takeoff {
    pub project: String,
    pub scope: String,
    /// the options it was made with (see `BomDraft`)
    pub level: Option<usize>,
    pub arch: bool,
    pub prices: bool,
    /// (name, elevation m, height m)
    pub levels: Vec<(String, f32, f32)>,
    pub measured: Vec<DraftLine>,
    pub ducts: Vec<DuctRun>,
    pub pipes: Vec<PipeRun>,
    /// (w, h, length m, hangers, system): power first (4C W2b)
    pub trays: Vec<(f32, f32, f64, usize, TraySys)>,
    /// (system, face size, count)
    pub terminals: Vec<(DuctSys, f32, usize)>,
    /// (type, name, count)
    pub equipment: Vec<(EquipType, String, usize)>,
    pub sprinklers: usize,
    pub lights: usize,
    pub panels: usize,
    pub doors: usize,
    pub windows: usize,
    pub open_ends: usize,
}

fn is_arch_key(k: &str) -> bool {
    ["wall:", "door:", "window:", "column:"].iter().any(|p| k.starts_with(p))
}

/// Does segment a-b pass through segment c-d (not just touch it at its ends)?
pub fn crosses(a: P2, b: P2, c: P2, d: P2) -> bool {
    let r = b - a;
    let s = d - c;
    let den = r.cross(s);
    if den.abs() < 1e-6 {
        return false;
    }
    let tt = (c - a).cross(s) / den;
    let u = (c - a).cross(r) / den;
    let len = r.len();
    tt * len > 60.0 && (1.0 - tt) * len > 60.0 && u > 0.0 && u < 1.0
}

/// Pipe support spacing (m) by nominal diameter (steel pipe, usual practice).
fn support_spacing(dia: f32) -> f32 {
    match dia {
        d if d <= 20.0 => 1.8,
        d if d <= 40.0 => 2.0,
        d if d <= 80.0 => 3.0,
        d if d <= 150.0 => 4.0,
        _ => 5.0,
    }
}

/// Flexible duct / damper neck size for an air terminal face size.
fn neck(size: f32) -> f32 {
    match size {
        s if s <= 300.0 => 150.0,
        s if s <= 450.0 => 200.0,
        s if s <= 600.0 => 250.0,
        _ => 300.0,
    }
}

pub fn takeoff(proj: &Project, joins: &Joins, level: Option<usize>, arch: bool, example_prices: bool) -> Takeoff {
    // a level that no longer exists means the whole building
    let level = level.filter(|l| *l < proj.levels.len());
    let mut tk = Takeoff {
        project: proj.name.clone(),
        scope: level.map(|l| proj.level_name(l)).unwrap_or_else(|| t("모든 레벨", "All levels").into()),
        level,
        arch,
        prices: example_prices,
        levels: proj.levels.iter().map(|l| (l.name.clone(), l.elev / 1000.0, l.height / 1000.0)).collect(),
        ..Default::default()
    };
    // measured rows: the bill of materials schedule
    let tb = schedule::build(Sched::Bom, proj, joins, level);
    for r in &tb.rows {
        let key = r.price.as_ref().map(|p| p.0.clone()).unwrap_or_default();
        if !arch && is_arch_key(&key) {
            continue;
        }
        let cell = |i: usize| r.cells.get(i).cloned().unwrap_or_default();
        let qty = r.price.as_ref().map(|p| p.1).unwrap_or_else(|| cell(5).replace(',', "").parse().unwrap_or(0.0));
        let mut price = proj.prices.get(&key).copied().unwrap_or(0.0);
        if price <= 0.0 && example_prices && !key.is_empty() {
            price = crate::parts::example_price(proj, &key).or_else(|| schedule::example_price(&key)).unwrap_or(0.0);
        }
        tk.measured.push(DraftLine {
            on: true,
            category: cell(1),
            item: cell(2),
            spec: cell(3),
            unit: cell(4),
            qty: (qty * 100.0).round() / 100.0,
            unit_price: price,
            estimated: false,
            basis: if key.starts_with("cad:") {
                t("링크한 CAD 도면에서 센 수량", "Counted in the linked CAD drawing").into()
            } else if key.starts_with(crate::nwqty::PRICE) {
                t("가져온 NWD 모델에서 산출한 물량", "Taken from the imported NWD model").into()
            } else {
                t("모델에서 산출", "Taken from the model").into()
            },
            key,
        });
    }
    // facts for the estimates
    let walls: Vec<(usize, P2, P2)> = proj
        .elements
        .iter()
        .filter_map(|e| match &e.kind {
            Kind::Wall { a, b, wt: WallType::Ext300 | WallType::Int200, .. } => Some((e.level, *a, *b)),
            _ => None,
        })
        .collect();
    let pens = |lvl: usize, a: P2, b: P2| walls.iter().filter(|w| w.0 == lvl && crosses(a, b, w.1, w.2)).count();
    let mut ducts: BTreeMap<(DuctSys, i64, i64), DuctRun> = BTreeMap::new();
    let mut pipes: BTreeMap<(PipeSys, i64), PipeRun> = BTreeMap::new();
    let mut trays: BTreeMap<(TraySys, i64, i64), (f64, usize)> = BTreeMap::new();
    let mut terms: BTreeMap<(DuctSys, i64), usize> = BTreeMap::new();
    let mut equip: BTreeMap<EquipType, usize> = BTreeMap::new();
    for e in proj.elements.iter().filter(|e| level.map_or(true, |l| e.level == l)) {
        match &e.kind {
            Kind::Duct { a, b, w, h, sys, .. } => {
                let len = a.dist(*b) as f64 / 1000.0;
                let r = ducts.entry((*sys, *w as i64, *h as i64)).or_insert(DuctRun { sys: *sys, w: *w, h: *h, len_m: 0.0, area_m2: 0.0, segments: 0, hangers: 0, penetrations: 0 });
                r.len_m += len;
                r.area_m2 += 2.0 * (*w as f64 + *h as f64) / 1000.0 * len;
                r.segments += 1;
                r.hangers += ((len / 2.4).ceil() as usize).max(1);
                // Compartment crossings are counted once below.
            }
            Kind::Pipe { a, b, dia, sys, .. } => {
                let len = a.dist(*b) as f64 / 1000.0;
                let r = pipes.entry((*sys, *dia as i64)).or_insert(PipeRun { insulated_m:0.,sys: *sys, dia: *dia, len_m: 0.0, segments: 0, supports: 0, penetrations: 0 });
                r.len_m += len;
                r.segments += 1;
                if crate::mepdim::sys_props(crate::mepnet::RunClass::Pipe(*sys),crate::engineering::enabled(proj,e.level,"fire_insulation")).insulated{r.insulated_m+=len}
                r.supports += ((len / support_spacing(*dia) as f64).ceil() as usize).max(1);
                r.penetrations += pens(e.level, *a, *b);
            }
            Kind::Tray { a, b, w, h, sys, .. } => {
                let len = a.dist(*b) as f64 / 1000.0;
                let r = trays.entry((*sys, *w as i64, *h as i64)).or_default();
                r.0 += len;
                r.1 += ((len / 1.5).ceil() as usize).max(1);
            }
            Kind::Terminal { size, sys, .. } => *terms.entry((*sys, *size as i64)).or_default() += 1,
            Kind::Equip { et, .. } => *equip.entry(*et).or_default() += 1,
            Kind::Sprinkler { .. } => tk.sprinklers += 1,
            Kind::Light { .. } => tk.lights += 1,
            Kind::Panel { .. } => tk.panels += 1,
            Kind::Door { .. } => tk.doors += 1,
            Kind::Window { .. } => tk.windows += 1,
            _ => {}
        }
    }
    // Same lower-storey allocation as the BOM. No inference of riser
    // fittings, supports or penetrations from horizontal spacing rules.
    for l in crate::mepnet::riser_links(proj).into_iter().filter(|l| level.is_none_or(|i| i == l.lower_level)) {
        let len = f64::from(l.len_mm) / 1000.;
        match l.class {
            crate::mepnet::RunClass::Pipe(sys) => {
                let r = pipes.entry((sys, l.w as i64)).or_insert(PipeRun { insulated_m:0.,sys, dia: l.w, len_m: 0., segments: 0, supports: 0, penetrations: 0 });
                r.len_m += len;
                if crate::mepdim::sys_props(l.class,crate::engineering::enabled(proj,l.lower_level,"fire_insulation")).insulated{r.insulated_m+=len}
                r.segments += 1;
            }
            crate::mepnet::RunClass::Duct(sys) => {
                let r = ducts.entry((sys, l.w as i64, l.h as i64)).or_insert(DuctRun { sys, w:l.w, h:l.h, len_m:0., area_m2:0., segments:0, hangers:0, penetrations:0 });
                r.len_m += len;
                r.area_m2 += 2. * f64::from(l.w + l.h) * len / 1000.;
                r.segments += 1;
            }
            crate::mepnet::RunClass::Tray(sys) => trays.entry((sys, l.w as i64, l.h as i64)).or_default().0 += len,
        }
    }
    for (l,_,sys,w,h) in crate::fabspool::damper_locations(proj).0{
        if level.is_none_or(|i|i==l){if let Some(d)=ducts.get_mut(&(sys,w as i64,h as i64)){d.penetrations+=1;}}
    }
    for r in &mut ducts.values_mut() {
        r.len_m = (r.len_m * 100.0).round() / 100.0;
        r.area_m2 = (r.area_m2 * 100.0).round() / 100.0;
    }
    tk.ducts = ducts.into_values().collect();
    tk.pipes = pipes.into_values().collect();
    tk.trays = trays.into_iter().map(|((s, w, h), (l, n))| (w as f32, h as f32, (l * 100.0).round() / 100.0, n, s)).collect();
    tk.terminals = terms.into_iter().map(|((s, z), n)| (s, z as f32, n)).collect();
    tk.equipment = equip.into_iter().map(|(et, n)| (et, et.label(), n)).collect();
    if !arch {
        tk.doors = 0;
        tk.windows = 0;
    }
    tk.open_ends = joins.open_ends.iter().filter(|(id, _)| proj.get(*id).is_some_and(|e| level.map_or(true, |l| e.level == l))).count();
    tk
}

// ---------------------------------------------------------------------------
// Built-in rules (offline draft, and the starting point given to Claude)
// ---------------------------------------------------------------------------

fn r100(v: f64) -> f64 {
    (v / 100.0).round() * 100.0
}

fn r1000(v: f64) -> f64 {
    (v / 1000.0).round() * 1000.0
}

struct Est {
    lines: BTreeMap<(String, String, String, String), DraftLine>,
}

impl Est {
    /// Add to a line (same category, item, spec and unit add up).
    fn add(&mut self, cat: &str, item: &str, spec: String, unit: &str, qty: f64, price: f64, basis: String) {
        if qty <= 0.0 {
            return;
        }
        let k = (cat.to_string(), item.to_string(), spec.clone(), unit.to_string());
        let l = self.lines.entry(k).or_insert(DraftLine {
            on: true,
            category: cat.into(),
            item: item.into(),
            spec,
            unit: unit.into(),
            qty: 0.0,
            unit_price: price,
            estimated: true,
            basis,
            key: String::new(),
        });
        l.qty += qty;
    }
}

/// Valves and accessories usually fitted at a piece of equipment:
/// (item ko, item en, spec, count per unit, unit price).
fn equipment_set(et: EquipType) -> Vec<(&'static str, &'static str, &'static str, f64, f64)> {
    match et {
        EquipType::Fcu => vec![
            ("볼밸브", "Ball valve", "20A", 2.0, 18_000.0),
            ("2방향 전동밸브", "2-way motorized valve", "20A", 1.0, 145_000.0),
            ("플렉시블 호스", "Flexible hose", "20A", 2.0, 12_000.0),
        ],
        EquipType::Ahu => vec![
            ("게이트밸브", "Gate valve", "65A", 2.0, 135_000.0),
            ("Y형 스트레이너", "Y-strainer", "65A", 1.0, 120_000.0),
            ("2방향 전동밸브", "2-way motorized valve", "65A", 1.0, 680_000.0),
            ("플렉시블 조인트", "Flexible joint", "65A", 2.0, 85_000.0),
            ("압력계", "Pressure gauge", "Ø100", 2.0, 32_000.0),
            ("온도계", "Thermometer", "Ø100", 2.0, 28_000.0),
            ("캔버스 이음", "Canvas connector", "AHU", 2.0, 95_000.0),
        ],
        EquipType::Fan => vec![("캔버스 이음", "Canvas connector", "Fan", 2.0, 95_000.0), ("방진 가대", "Vibration isolation base", "Fan", 1.0, 280_000.0)],
        EquipType::Pump => vec![
            ("게이트밸브", "Gate valve", "80A", 2.0, 165_000.0),
            ("체크밸브", "Check valve", "80A", 1.0, 190_000.0),
            ("Y형 스트레이너", "Y-strainer", "80A", 1.0, 150_000.0),
            ("플렉시블 조인트", "Flexible joint", "80A", 2.0, 98_000.0),
            ("압력계", "Pressure gauge", "Ø100", 2.0, 32_000.0),
            ("방진 가대", "Vibration isolation base", "Pump", 1.0, 350_000.0),
        ],
        EquipType::Chiller => vec![
            ("게이트밸브", "Gate valve", "150A", 4.0, 520_000.0),
            ("Y형 스트레이너", "Y-strainer", "150A", 2.0, 480_000.0),
            ("플렉시블 조인트", "Flexible joint", "150A", 4.0, 210_000.0),
            ("압력계", "Pressure gauge", "Ø100", 4.0, 32_000.0),
            ("온도계", "Thermometer", "Ø100", 4.0, 28_000.0),
        ],
        EquipType::Custom(_) => vec![],
    }
}

/// A draft from the drawing and usual installation rules (no AI, no internet).
pub fn rule_draft(tk: &Takeoff) -> BomDraft {
    let prices = tk.prices;
    let p = |v: f64| if prices { v } else { 0.0 };
    let mut est = Est { lines: BTreeMap::new() };
    let c_duct = t("덕트 부속", "Duct accessories");
    let c_pipe = t("배관 부속", "Pipe accessories");
    let c_valve = t("밸브·계기", "Valves & gauges");
    let c_fire = t("소화 부속", "Fire protection accessories");
    let c_elec = t("전기 부속", "Electrical accessories");
    let c_arch = t("건축 부속", "Architectural accessories");
    let c_gen = t("기타", "General");

    // ducts: hangers, insulation, sheet metal by gauge, flanges, fire dampers
    let mut sheet_by_gauge: BTreeMap<String, (f64, f64)> = BTreeMap::new();
    let mut total_flanges: usize = 0;
    for d in &tk.ducts {
        let sm = crate::autoroute::duct_sheet_metal_spec(d.w, d.h, (d.len_m * 1000.0) as f32);
        let gauge_key = format!("{:.1}T", sm.thickness_mm);
        let entry = sheet_by_gauge.entry(gauge_key).or_insert((0.0, 0.0));
        entry.0 += sm.area_m2 as f64;
        entry.1 += sm.weight_kg as f64;
        total_flanges += sm.flanges;

        let big = d.w.max(d.h) > 750.0;
        let spec = if big { t("전산볼트 M12 + 앵글 L-50x50x4", "Threaded rod M12 + angle L50x50x4") } else { t("전산볼트 M10 + 앵글 L-40x40x3", "Threaded rod M10 + angle L40x40x3") };
        est.add(c_duct, t("덕트 행거", "Duct hanger"), spec.into(), t("조", "set"), d.hangers as f64, p(if big { 22_000.0 } else { 16_000.0 }), t("덕트 2.4 m마다 1조 (구간마다 최소 1조)", "1 set every 2.4 m of duct (at least 1 per run)").into());
        if d.sys != DuctSys::Exhaust {
            est.add(c_duct, t("덕트 보온재", "Duct insulation"), t("글라스울 보온판 25T (알루미늄 호일)", "Glass wool board 25 mm (foil faced)").into(), "m²", d.area_m2, p(26_000.0), t("공급·환기 덕트 표면적 (배기 덕트 제외)", "Surface of supply and return ducts (not exhaust)").into());
        }
        if d.penetrations > 0 {
            est.add(
                c_duct,
                t("방화댐퍼", "Fire damper"),
                format!("{:.0}x{:.0}", d.w, d.h),
                "EA",
                d.penetrations as f64,
                p(r1000(110_000.0 + 140.0 * (d.w + d.h) as f64)),
                t("방화구획 벽과 바닥 관통, 피난·방화구조 규칙 제14조", "Fire compartment wall and floor crossings, Article 14").into(),
            );
            est.add(c_duct, t("덕트 점검구", "Duct access door"), "450x450".into(), "EA", d.penetrations as f64, p(65_000.0), t("방화댐퍼 1개당 1개 (점검·복구용)", "1 per fire damper (inspection and reset)").into());
        }
    }
    for (gauge, (area_m2, weight_kg)) in sheet_by_gauge {
        let basis = format!(
            "{} {:.2} m² × {} × {} ({:.0}% {})",
            t("전개 면적", "developed area"),
            area_m2,
            gauge,
            crate::autoroute::GI_STEEL_DENSITY,
            (crate::autoroute::SEAM_LOSS_FACTOR - 1.0) * 100.0,
            t("이음 여유율", "seam allowance")
        );
        est.add(
            c_duct,
            t("아연도금강판 (덕트 판금)", "Galvanized sheet steel (duct)"),
            gauge,
            "kg",
            (weight_kg * 100.0).round() / 100.0,
            p(2_400.0),
            basis,
        );
    }
    if total_flanges > 0 {
        est.add(
            c_duct,
            t("덕트 연결 플랜지", "Duct connecting flange"),
            t("아연도금 앵글/TDF", "GI angle / TDF").into(),
            "EA",
            total_flanges as f64,
            p(8_500.0),
            t("덕트 길이 1.2 m마다 1개소 (구간당 최소 1개)", "1 every 1.2 m of duct (min 1 per run)").into(),
        );
    }
    // air terminals: flexible duct and volume damper
    for (sys, size, n) in &tk.terminals {
        let nk = neck(*size);
        let _ = sys;
        est.add(c_duct, t("보온 플렉시블 덕트", "Insulated flexible duct"), format!("Ø{:.0}", nk), "m", 1.5 * *n as f64, p(match nk as i64 {
            150 => 9_000.0,
            200 => 11_500.0,
            250 => 14_000.0,
            _ => 17_000.0,
        }), t("터미널 1개당 1.5 m", "1.5 m per air terminal").into());
        est.add(c_duct, t("풍량조절 댐퍼 (VD)", "Volume damper (VD)"), format!("Ø{:.0}", nk), "EA", *n as f64, p(match nk as i64 {
            150 => 38_000.0,
            200 => 45_000.0,
            250 => 52_000.0,
            _ => 60_000.0,
        }), t("터미널 1개당 1개 (풍량 조절)", "1 per air terminal (balancing)").into());
    }
    // pipes: supports, insulation, sleeves
    for r in &tk.pipes {
        let dia = r.dia as f64;
        est.add(
            c_pipe,
            t("배관 지지 (행거)", "Pipe support (hanger)"),
            format!("{:.0}A", r.dia),
            "EA",
            r.supports as f64,
            p(r100(5_000.0 + 70.0 * dia)),
            format!("{} {:.1} m {}", t("관경별 간격", "spacing by size"), support_spacing(r.dia), t("마다 1개", "each")),
        );
        let ins = match r.sys {
            PipeSys::HwSupply | PipeSys::HwReturn | PipeSys::HotWater => {
                let th = if r.dia <= 40.0 {
                    25
                } else if r.dia <= 125.0 {
                    40
                } else {
                    50
                };
                let price = match th {
                    25 => 4_500.0 + 60.0 * dia,
                    40 => 7_000.0 + 90.0 * dia,
                    _ => 9_500.0 + 120.0 * dia,
                };
                Some((th, price, t("냉온수·급탕 배관 길이", "Length of hydronic and hot water pipe")))
            }
            PipeSys::Fire if r.insulated_m>0.=>Some((25,4500.+60.*dia,t("선택한 소화관 보온","Optional fire pipe insulation"))),
            PipeSys::ColdWater => Some((20, 3_500.0 + 45.0 * dia, t("급수 배관 결로 방지", "Cold water pipe, against condensation"))),
            _ => None,
        };
        if let Some((th, price, basis)) = ins {
            est.add(c_pipe, t("배관 보온재", "Pipe insulation"), format!("{}A · {}T", r.dia, th), "m", (r.insulated_m * 100.0).round() / 100.0, p(r100(price)), basis.into());
        }
        if r.penetrations > 0 {
            est.add(c_pipe, t("관통 슬리브", "Wall sleeve"), format!("{:.0}A {}", r.dia, t("용", "pipe")), "EA", r.penetrations as f64, p(r100(9_000.0 + 90.0 * dia)), t("배관이 콘크리트·블록 벽을 지나는 곳마다 1개", "1 where the pipe passes a concrete or block wall").into());
        }
        est.add(
            c_pipe,
            t("배관 식별 표시", "Pipe identification label"),
            t("유체명·흐름 방향", "fluid and flow direction").into(),
            "EA",
            (r.len_m / 10.0).ceil().max(1.0),
            p(3_500.0),
            t("계통·관경별 배관 10 m마다 1개", "1 every 10 m of pipe, per system and size").into(),
        );
    }
    // equipment: valves, gauges, connectors, foundations
    for (et, _, n) in &tk.equipment {
        for (ko, en, spec, per, price) in equipment_set(*et) {
            let basis = format!("{} {} {:.0}{}", et.prefix(), t("1대당", "x1:"), per, t("개", ""));
            est.add(c_valve, t(ko, en), spec.into(), "EA", per * *n as f64, p(price), basis);
        }
        let pad = match et {
            EquipType::Ahu => Some(("AHU", 450_000.0)),
            EquipType::Chiller => Some(("CH", 900_000.0)),
            EquipType::Pump => Some(("P", 250_000.0)),
            _ => None,
        };
        if let Some((tag, price)) = pad {
            est.add(t("장비 기초", "Equipment bases"), t("콘크리트 기초 패드", "Concrete housekeeping pad"), format!("{}{tag}{}", t("", "for "), t("용", "")), "EA", *n as f64, p(price), t("바닥에 놓는 장비 1대당 1개", "1 per floor-mounted unit").into());
        }
    }
    if tk.sprinklers > 0 {
        est.add(c_fire, t("스프링클러 플렉시블 조인트", "Sprinkler flexible drop"), t("천장용 25A", "Ceiling 25A").into(), "EA", tk.sprinklers as f64, p(23_000.0), t("헤드 1개당 1개", "1 per head").into());
    }
    for (w, h, _, n, sys) in &tk.trays {
        // 4C W2b: a communication tray's hangers are a row of their own; power as before
        let comm = if sys.is_power() { String::new() } else { format!(" {}", sys.name()) };
        est.add(c_elec, t("트레이 행거", "Tray hanger"), format!("{:.0}x{:.0}{comm} · {}", w, h, t("전산볼트 + 찬넬", "threaded rod + channel")), t("조", "set"), *n as f64, p(14_000.0), t("트레이 1.5 m마다 1조", "1 set every 1.5 m of tray").into());
    }
    if tk.lights > 0 {
        let n = tk.lights as f64;
        est.add(c_elec, t("전선", "Wire"), "HFIX 2.5 mm²".into(), "m", 18.0 * n, p(650.0), t("등기구 1개당 6 m × 3가닥 (평균값, 도면에 배선 없음)", "6 m x 3 conductors per fixture (typical; wiring is not drawn)").into());
        est.add(c_elec, t("전선관", "Conduit"), "CD 16C".into(), "m", 6.0 * n, p(700.0), t("등기구 1개당 6 m (평균값)", "6 m per fixture (typical)").into());
    }
    if tk.doors > 0 {
        est.add(c_arch, t("도어 하드웨어", "Door hardware"), t("레버·경첩·도어클로저", "lever, hinges, closer").into(), t("조", "set"), tk.doors as f64, p(145_000.0), t("문 1개당 1조", "1 set per door").into());
    }
    let n_terms: usize = tk.terminals.iter().map(|x| x.2).sum();
    if !tk.ducts.is_empty() {
        est.add(c_gen, t("시험·조정·평가 (TAB)", "Testing, adjusting and balancing"), t("공기 계통", "air systems").into(), t("식", "lot"), 1.0, p(r1000(400_000.0 + 25_000.0 * n_terms as f64)), t("터미널 수에 비례한 일식", "lump sum scaled by the number of terminals").into());
    }
    let mut lines = tk.measured.clone();
    let measured_total: f64 = lines.iter().map(|l| l.amount()).sum();
    lines.extend(est.lines.into_values());
    if prices && measured_total > 0.0 {
        lines.push(DraftLine {
            on: true,
            category: c_gen.into(),
            item: t("잡자재 (볼트·실링·테이프 등)", "Sundries (bolts, sealant, tape...)").into(),
            spec: "-".into(),
            unit: t("식", "lot").into(),
            qty: 1.0,
            unit_price: r1000(measured_total * 0.03),
            estimated: true,
            basis: t("모델 산출 자재 금액의 3%", "3% of the model-derived material amount").into(),
            key: String::new(),
        });
    }
    let n_est = lines.iter().filter(|l| l.estimated).count();
    let mut notes = vec![
        t("추정 품목은 일반적인 시공 기준으로 계산한 값입니다. 시방서와 현장 조건에 맞게 확인하세요.", "Estimated lines follow usual installation practice. Check them against the specification and the site.").to_string(),
        t("방화댐퍼는 방화구획 벽과 바닥 관통만 포함합니다. 일반 벽 관통은 구획 도면 확인이 필요합니다.", "Dampers cover identified compartment walls and floors. Check other crossings against the compartment plan.").to_string(),
        t("밸브·부속의 관경은 장비별 일반값입니다. 장비 접속 관경을 확인하세요.", "Valve sizes are typical per equipment type. Check the connection sizes.").to_string(),
    ];
    if tk.open_ends > 0 {
        notes.push(format!("{} {}{}", t("연결되지 않은 덕트·배관 끝이", "Open duct/pipe ends:"), tk.open_ends, t("곳 있습니다. 캡이나 연결 부속이 더 필요할 수 있습니다.", " — end caps or connections may be missing.")));
    }
    if prices {
        notes.push(t("단가는 참고용 예시입니다. 실제 견적 단가로 바꾸세요.", "Unit prices are illustrative. Replace them with real quotes.").into());
    }
    BomDraft {
        title: format!("{} - {}", tk.project, t("BOM 초안", "BOM draft")),
        summary: format!(
            "{} {}{} {}{} ({})",
            t("모델 산출", "Model-derived"),
            tk.measured.len(),
            t("개 품목에 시공 부자재·부속", " items plus"),
            n_est,
            t("개 품목을 더했습니다", " estimated installation items"),
            tk.scope
        ),
        by: t("자동 규칙 (AI 사용 안 함)", "Built-in rules (no AI)").into(),
        scope: tk.scope.clone(),
        lines,
        notes,
        level: tk.level,
        arch: tk.arch,
        prices: tk.prices,
        ai: false,
        edited: false,
    }
}

/// Do the draft's measured lines (item key and quantity) still match the model?
pub fn measured_match(d: &BomDraft, tk: &Takeoff) -> bool {
    let mine: Vec<(&str, f64)> = d.lines.iter().filter(|l| !l.estimated).map(|l| (l.key.as_str(), l.qty)).collect();
    mine.len() == tk.measured.len() && mine.iter().zip(&tk.measured).all(|(a, m)| a.0 == m.key && (a.1 - m.qty).abs() < 1e-6)
}

// ---------------------------------------------------------------------------
// Claude
// ---------------------------------------------------------------------------

fn system_prompt() -> &'static str {
    t(
        "당신은 한국의 건축 기계설비·전기 공사 적산 전문가입니다. 사용자가 BIM 평면 도구에서 그린 모델의 물량을 받아 발주·견적용 자재 물량표(BOM) 초안을 작성합니다.\n\
규칙:\n\
1. measured_items의 모든 품목을 ref와 수량을 바꾸지 말고 estimated=false로 포함하세요. 품목명·규격 표기는 알아보기 쉽게 다듬어도 됩니다.\n\
2. 도면에는 없지만 시공에 꼭 필요한 부자재·부속을 추가하세요: 덕트 행거·보온·플렉시블·댐퍼·캔버스, 배관 지지·보온·슬리브·밸브류, 트레이 지지, 배선, 시험조정 등. estimated=true로 표시하고 basis에 산출 근거(간격, 개수 기준, 비율)를 짧게 적으세요.\n\
3. starting_draft_estimates는 규칙으로 만든 출발점입니다. 맞으면 쓰고, 고치거나 빼도 됩니다. drawing_facts의 길이·개수·벽 관통 수를 근거로 쓰세요.\n\
4. 단위는 한국 적산 관례(m, m², EA, 조, 식, kg)를 쓰세요. 같은 품목·규격은 한 줄로 합치고 최대 120줄로 하세요.\n\
5. suggest_unit_prices_krw가 true면 unit_price에 2026년 한국 시장 기준 재료비+시공비 참고 단가(원, 부가세 별도)를 넣으세요. 모르면 0으로 두세요.\n\
6. notes에는 가정, 도면에서 확인해야 할 점, 빠졌을 수 있는 공종을 5~10개 적으세요.\n\
7. 모든 글은 한국어로 쓰고, 결과는 submit_bom_draft 도구로 한 번만 제출하세요.",
        "You are an experienced quantity surveyor for building mechanical, plumbing and electrical work in Korea. You receive quantities from a model drawn in a BIM floor-plan tool and write a bill of materials (BOM) draft for ordering and pricing.\n\
Rules:\n\
1. Include every measured_items line with estimated=false, keeping its ref and quantity unchanged. You may tidy the item and specification wording.\n\
2. Add the materials needed to install it that drawings leave out: duct hangers, insulation, flexible ducts, dampers, canvas connectors, pipe supports, insulation, sleeves, valves, tray supports, wiring, testing and balancing. Mark them estimated=true and give a short basis (spacing, count rule, ratio).\n\
3. starting_draft_estimates is a rule-based starting point: keep, correct or drop its lines. Base quantities on drawing_facts (lengths, counts, wall penetrations).\n\
4. Use usual units (m, m², EA, set, lot, kg). One line per item and specification, at most 120 lines.\n\
5. If suggest_unit_prices_krw is true, put a 2026 Korean market reference unit price (KRW, supply and install, before VAT) in unit_price; use 0 when unsure.\n\
6. In notes, list 5-10 assumptions, points to check in the drawings, and work that may be missing.\n\
7. Write in English and submit the result once with the submit_bom_draft tool.",
    )
}

fn tool_schema() -> Value {
    json!({
        "name": TOOL,
        "description": "Submit the bill of materials draft.",
        "input_schema": {
            "type": "object",
            "properties": {
                "title": { "type": "string" },
                "summary": { "type": "string", "description": "2-3 sentences: what the draft covers and the main additions." },
                "lines": {
                    "type": "array",
                    "items": {
                        "type": "object",
                        "properties": {
                            "category": { "type": "string" },
                            "item": { "type": "string" },
                            "spec": { "type": "string" },
                            "unit": { "type": "string" },
                            "qty": { "type": "number" },
                            "unit_price": { "type": "number", "description": "KRW per unit, 0 if unknown" },
                            "estimated": { "type": "boolean", "description": "false only for measured_items lines" },
                            "basis": { "type": "string" },
                            "ref": { "type": "string", "description": "the measured_items ref (M1, M2...), empty for estimated lines" }
                        },
                        "required": ["category", "item", "spec", "unit", "qty", "estimated"]
                    }
                },
                "notes": { "type": "array", "items": { "type": "string" } }
            },
            "required": ["title", "summary", "lines", "notes"]
        }
    })
}

/// The Messages API request: model summary in, structured draft out (tool use).
/// The remote payload contains only the item, specification and measured quantity.
pub fn request_body(tk:&Takeoff,_start:&BomDraft,model:&str,_extra:&str)->String{
    let user=bom_payload(tk);
    let ask = t(
        "아래 도면 물량으로 자재 물량표(BOM) 초안을 작성해 submit_bom_draft 도구로 제출하세요.",
        "Write a BOM draft from the drawing quantities below and submit it with the submit_bom_draft tool.",
    );
    json!({
        "model": model,
        "max_tokens": MAX_TOKENS,
        "system": system_prompt(),
        "tools": [tool_schema()],
        "tool_choice": { "type": "tool", "name": TOOL },
        "messages": [{ "role": "user", "content": format!("{ask}\n\n{}", user) }],
    })
    .to_string()
}

/// Turn an API error into words the person can act on.
pub fn api_error(status: u16, body: &str) -> String {
    let detail = serde_json::from_str::<Value>(body)
        .ok()
        .and_then(|v| v["error"]["message"].as_str().map(String::from))
        .unwrap_or_else(|| body.chars().take(160).collect());
    let head = match status {
        401 => t("API 키가 올바르지 않습니다. 키를 다시 확인해 주세요.", "The API key was not accepted. Check the key."),
        403 => t("이 API 키로는 이 모델을 쓸 수 없습니다.", "This API key may not use this model."),
        404 => t("모델을 찾지 못했습니다. 다른 모델을 골라 보세요.", "Model not found. Try another model."),
        413 => t("보낼 물량이 너무 많습니다. 범위를 레벨 하나로 줄여 보세요.", "Too much to send. Pick a single level."),
        429 => t("사용 한도에 걸렸습니다. 잠시 후 다시 시도하세요.", "Rate or usage limit reached. Try again shortly."),
        500..=599 => t("Claude 서버가 바쁩니다. 잠시 후 다시 시도하세요.", "Claude is busy. Try again shortly."),
        _ => t("요청이 거절되었습니다.", "The request was refused."),
    };
    format!("{head} ({status}: {detail})")
}

/// Headers for the Anthropic API.
pub fn api_headers(key: &str) -> Vec<(String, String)> {
    let mut h = vec![("x-api-key".to_string(), key.trim().to_string()), ("anthropic-version".to_string(), API_VERSION.to_string()), ("content-type".to_string(), "application/json".to_string())];
    if crate::platform::WEB {
        // the web page calls the API straight from the browser with the person's own key
        h.push(("anthropic-dangerous-direct-browser-access".to_string(), "true".to_string()));
    }
    h
}

/// The setup check reads the chosen model's details: it proves the key and
/// the model work without writing anything (free).
pub fn verify_url(base: &str, model: &str) -> String {
    format!("{}/v1/models/{}", base.trim_end_matches('/'), model)
}

/// The model's name when the setup check passed.
pub fn parse_verify(status: u16, body: &str) -> Result<String, String> {
    if status != 200 {
        return Err(api_error(status, body));
    }
    let v: Value = serde_json::from_str(body).map_err(|e| format!("{} ({e})", t("응답을 읽지 못했습니다", "Could not read the reply")))?;
    let name = v["display_name"].as_str().or(v["id"].as_str()).ok_or_else(|| t("모델 정보를 받지 못했습니다.", "No model details came back.").to_string())?;
    Ok(name.to_string())
}

/// The tool input from a Messages API reply, and a note about token use.
pub fn parse_reply(status: u16, body: &str) -> Result<(Value, String), String> {
    if status != 200 {
        return Err(api_error(status, body));
    }
    let v: Value = serde_json::from_str(body).map_err(|e| format!("{} ({e})", t("응답을 읽지 못했습니다", "Could not read the reply")))?;
    if v["stop_reason"].as_str() == Some("max_tokens") {
        return Err(t("답이 너무 길어 잘렸습니다. 범위를 레벨 하나로 줄여 다시 시도하세요.", "The answer was cut off (too long). Pick a single level and try again.").into());
    }
    let usage = format!(
        "{} {} / {} {}",
        t("입력", "input"),
        schedule::won(v["usage"]["input_tokens"].as_f64().unwrap_or(0.0)),
        t("출력", "output"),
        schedule::won(v["usage"]["output_tokens"].as_f64().unwrap_or(0.0))
    );
    let blocks = v["content"].as_array().cloned().unwrap_or_default();
    if let Some(b) = blocks.iter().find(|b| b["type"] == "tool_use" && b["name"] == TOOL) {
        return Ok((b["input"].clone(), usage));
    }
    // fall back to JSON written as text
    for b in &blocks {
        if let Some(text) = b["text"].as_str() {
            if let (Some(i), Some(j)) = (text.find('{'), text.rfind('}')) {
                if let Ok(x) = serde_json::from_str::<Value>(&text[i..=j]) {
                    if x.get("lines").is_some() {
                        return Ok((x, usage));
                    }
                }
            }
        }
    }
    Err(t("Claude가 물량표를 보내지 않았습니다. 다시 시도해 주세요.", "Claude did not return a BOM. Try again.").into())
}

fn text_of(v: &Value) -> String {
    match v {
        Value::String(s) => s.trim().to_string(),
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

fn num_of(v: &Value) -> f64 {
    let x = match v {
        Value::Number(n) => n.as_f64().unwrap_or(0.0),
        Value::String(s) => s.chars().filter(|c| c.is_ascii_digit() || *c == '.' || *c == '-').collect::<String>().parse().unwrap_or(0.0),
        _ => 0.0,
    };
    if x.is_finite() {
        x.max(0.0)
    } else {
        0.0
    }
}

/// Reference of measured line `i` in the request ("M1", "M2"...).
pub fn measured_ref(i: usize) -> String {
    format!("M{}", i + 1)
}

fn measured_index(r: &str) -> Option<usize> {
    let n: usize = r.trim().strip_prefix(['M', 'm'])?.parse().ok()?;
    n.checked_sub(1)
}

/// Build the draft from Claude's answer. Measured lines keep the drawing's
/// quantities; measured items it left out are put back.
pub fn draft_from_ai(input: &Value, tk: &Takeoff, model: &str) -> BomDraft {
    // measured lines come back by their reference ("M1", "M2"...): several
    // schedule rows can share one price key, so the key alone is not enough
    let mut got: Vec<Option<DraftLine>> = vec![None; tk.measured.len()];
    let mut estimates: Vec<DraftLine> = vec![];
    let mut restored = 0;
    for x in input["lines"].as_array().cloned().unwrap_or_default().iter().take(300) {
        let mut l = DraftLine {
            on: true,
            category: text_of(&x["category"]),
            item: text_of(&x["item"]),
            spec: text_of(&x["spec"]),
            unit: text_of(&x["unit"]),
            qty: num_of(&x["qty"]),
            unit_price: num_of(&x["unit_price"]).round(),
            estimated: x["estimated"].as_bool().unwrap_or(true),
            basis: text_of(&x["basis"]),
            key: String::new(),
        };
        if l.item.is_empty() {
            continue;
        }
        let slot = measured_index(&text_of(&x["ref"])).filter(|i| *i < got.len() && got[*i].is_none());
        match slot {
            Some(i) if !l.estimated => {
                let m = &tk.measured[i];
                if (l.qty - m.qty).abs() > 1e-6 || l.unit != m.unit {
                    restored += 1;
                }
                l.qty = m.qty;
                l.unit = m.unit.clone();
                l.key = m.key.clone();
                if l.basis.is_empty() {
                    l.basis = m.basis.clone();
                }
                got[i] = Some(l);
            }
            // anything else is an estimate
            _ => {
                l.estimated = true;
                estimates.push(l);
            }
        }
    }
    let n_missing = got.iter().filter(|g| g.is_none()).count();
    // measured lines first, in the schedule's order; ones the AI left out are put back
    let mut out: Vec<DraftLine> = got.into_iter().zip(&tk.measured).map(|(g, m)| g.unwrap_or_else(|| m.clone())).collect();
    out.extend(estimates);
    let mut notes: Vec<String> = input["notes"].as_array().map(|a| a.iter().map(text_of).filter(|s| !s.is_empty()).collect()).unwrap_or_default();
    if restored > 0 {
        notes.push(format!("{} {}{}", t("모델 산출 품목", "Model-derived quantities put back to the model's values:"), restored, t("줄의 수량을 도면 값으로 되돌렸습니다.", "")));
    }
    if n_missing > 0 {
        notes.push(format!("{} {}{}", t("AI가 빠뜨린 모델 산출 품목", "Model-derived items the AI left out and that were added back:"), n_missing, t("개를 다시 넣었습니다.", "")));
    }
    BomDraft {
        // the project name is not sent, so the title is made here
        title: format!("{} - {}", tk.project, t("AI BOM 초안", "AI BOM draft")),
        summary: text_of(&input["summary"]),
        by: model_name(model),
        scope: tk.scope.clone(),
        lines: out,
        notes,
        level: tk.level,
        arch: tk.arch,
        prices: tk.prices,
        ai: true,
        edited: false,
    }
}

/// A reply shaped like Claude's, for tests and walkthroughs without internet:
/// the rule draft with the measured lines in another order, one measured
/// quantity changed, one measured line dropped, an extra item and prices.
pub fn fake_reply(tk: &Takeoff) -> String {
    let d = rule_draft(&Takeoff { prices: true, ..tk.clone() });
    let nm = tk.measured.len();
    let mut lines: Vec<Value> = vec![];
    for (i, l) in d.lines.iter().enumerate().take(nm).rev().chain(d.lines.iter().enumerate().skip(nm)) {
        if i == 1 && !l.estimated {
            continue; // "forgotten" measured line
        }
        let qty = if i == 0 { l.qty + 7.0 } else { l.qty };
        let r = if i < nm { measured_ref(i) } else { String::new() };
        lines.push(json!({ "category": l.category, "item": l.item, "spec": l.spec, "unit": l.unit, "qty": qty, "unit_price": if l.estimated { l.unit_price } else { (l.unit_price * 1.05).round() }, "estimated": l.estimated, "basis": l.basis, "ref": r }));
    }
    lines.push(json!({ "category": t("덕트 부속", "Duct accessories"), "item": t("소음기", "Sound attenuator"), "spec": "1000x500 L=900", "unit": "EA", "qty": 2, "unit_price": 680000, "estimated": true, "basis": t("공조기 토출·흡입측 각 1개", "one on the AHU supply and return side") }));
    json!({
        "id": "msg_local_test",
        "type": "message",
        "role": "assistant",
        "model": DEFAULT_MODEL,
        "content": [{ "type": "tool_use", "id": "toolu_local", "name": TOOL, "input": {
            "title": format!("{} - {}", tk.project, t("자재 물량표 초안", "BOM draft")),
            "summary": t("모델 산출 물량에 행거·보온·댐퍼·밸브 등 시공 부자재를 더한 초안입니다.", "Model-derived quantities plus hangers, insulation, dampers and valves needed to install them."),
            "lines": lines,
            "notes": [t("방화구획 위치를 확인하세요.", "Check the fire compartments."), t("보온 두께는 시방서 기준으로 확인하세요.", "Check insulation thickness against the specification.")]
        }}],
        "stop_reason": "tool_use",
        "usage": { "input_tokens": 5200, "output_tokens": 3100 }
    })
    .to_string()
}

/// One-shot local HTTP server answering like the Anthropic API (tests and
/// walkthroughs on the desktop; it does nothing useful in a browser).
pub mod mock {
    use std::io::{Read, Write};
    use std::sync::Mutex;

    /// The last request the server received (headers and body).
    pub static LAST: Mutex<String> = Mutex::new(String::new());

    /// Answer the next request with `status` and `body`; returns the base
    /// address to use instead of https://api.anthropic.com.
    pub fn serve(status: u16, body: String) -> String {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("local port");
        let url = format!("http://{}", listener.local_addr().expect("address"));
        std::thread::spawn(move || {
            let Ok((mut s, _)) = listener.accept() else { return };
            let _ = s.set_read_timeout(Some(std::time::Duration::from_secs(10)));
            let mut buf = vec![];
            let mut chunk = [0u8; 8192];
            let mut need: Option<usize> = None;
            loop {
                let n = s.read(&mut chunk).unwrap_or(0);
                if n == 0 {
                    break;
                }
                buf.extend_from_slice(&chunk[..n]);
                if need.is_none() {
                    if let Some(p) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                        let head = String::from_utf8_lossy(&buf[..p]).to_lowercase();
                        let len = head.lines().find_map(|l| l.strip_prefix("content-length:").map(|v| v.trim().parse::<usize>().unwrap_or(0))).unwrap_or(0);
                        need = Some(p + 4 + len);
                    }
                }
                if need.is_some_and(|n| buf.len() >= n) {
                    break;
                }
            }
            *LAST.lock().unwrap() = String::from_utf8_lossy(&buf).to_string();
            let reason = if status == 200 { "OK" } else { "Error" };
            let resp = format!("HTTP/1.1 {status} {reason}\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}", body.len());
            let _ = s.write_all(resp.as_bytes());
            let _ = s.flush();
        });
        url
    }
}

// ---------------------------------------------------------------------------
// Window
// ---------------------------------------------------------------------------

/// Claude writing a draft in the background.
pub struct Job {
    http: crate::platform::HttpJob,
    started: f64,
    revision:u64,
    model: String,
    tk: Takeoff,
}

/// The AI setup check running in the background.
pub struct VerifyJob {
    http: crate::platform::HttpJob,
    /// key and model being checked
    fp: String,
}

pub struct AiBomUi {
    /// BOM draft window open
    pub open: bool,
    /// options for the next draft: level (None = all), example prices for
    /// empty ones, architectural items
    pub level: Option<usize>,
    pub prices: bool,
    pub arch: bool,
    /// Claude (optional): API key, kept on disk only when `remember` is on
    pub key: String,
    pub show_key: bool,
    pub remember: bool,
    pub model: String,
    /// extra instructions for Claude
    pub extra: String,
    pub job: Option<Job>,
    local:Option<(crate::platform::Job<Result<BomDraft,String>>,crate::aicli::CliCancelHandle,u64)>,
    confirm_api:Option<(String,Takeoff,u64,String)> ,
    pub verify: Option<VerifyJob>,
    /// last setup check: (passed, message)
    pub verify_msg: Option<(bool, String)>,
    pub error: Option<String>,
    pub info: String,
    /// the open draft's measured quantities no longer match the model
    pub stale: bool,
    /// (model revision, price list, levels) the draft was last compared with
    synced: Option<(u64, u64, usize)>,
    /// send to this address instead of https://api.anthropic.com (tests)
    pub api_base: Option<String>,
    /// frame time, for the waiting clock
    now: f64,
}

impl Default for AiBomUi {
    fn default() -> Self {
        AiBomUi {
            open: false,
            level: None,
            prices: true,
            arch: true,
            key: String::new(),
            show_key: false,
            remember: false,
            model: DEFAULT_MODEL.into(),
            extra: String::new(),
            job: None,
            local:None,confirm_api:None,
            verify: None,
            verify_msg: None,
            error: None,
            info: String::new(),
            stale: false,
            synced: None,
            api_base: None,
            now: 0.0,
        }
    }
}

impl AiBomUi {
    pub fn running(&self) -> bool {
        self.job.is_some()||self.local.is_some()||self.confirm_api.is_some()
    }

    pub fn base(&self) -> String {
        self.api_base.clone().unwrap_or_else(|| API_BASE.to_string()).trim_end_matches('/').to_string()
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Act {
    Make,
    Ai,
    Setup,
    Csv,
    Apply,
    OpenBom,
    Clear,
}

const BADGE_MEASURED: Color32 = Color32::from_rgb(0x2E, 0x7D, 0x4F);
const BADGE_EST: Color32 = Color32::from_rgb(0xC0, 0x6A, 0x10);
const HEAD: Color32 = Color32::from_rgb(0x1E, 0x3E, 0x70);

/// A fixed-width, left-aligned, one-line cell (long text is cut, full text on hover).
fn cell(ui: &mut egui::Ui, w: f32, text: &str, color: Option<Color32>) {
    ui.allocate_ui_with_layout(vec2(w, 18.0), egui::Layout::left_to_right(egui::Align::Center), |ui| {
        ui.set_min_width(w);
        ui.set_max_width(w);
        let mut rt = RichText::new(text);
        if let Some(c) = color {
            rt = rt.color(c);
        }
        let r = ui.add(egui::Label::new(rt).truncate());
        if r.hovered() && text.chars().count() > 8 {
            r.on_hover_text(text);
        }
    });
}

const NOTHING_YET: (&str, &str) = ("아직 셀 물량이 없습니다. 먼저 덕트·배관·장비 등을 그려 주세요.", "Nothing to count yet. Draw ducts, pipes or equipment first.");

impl App {
    /// Why there is no draft, and what to do about it.
    fn nothing_yet(&self) -> String {
        if self.proj.nwlinks.is_empty() {
            return t(NOTHING_YET.0, NOTHING_YET.1).into();
        }
        // a model is linked, but none of its quantities is in the BOM yet
        t(
            "아직 BOM에 넣은 물량이 없습니다. 가져온 NWD 모델은 '삽입 > NWD 물량'에서 BOM 칸을 켜면 초안에 들어갑니다.",
            "Nothing is in the BOM yet. Tick BOM under 'Insert > Quantities' (Navisworks) to bring the imported NWD model into the draft.",
        )
        .into()
    }

    /// Take the BOM draft and AI choices kept between runs.
    pub fn aibom_init(&mut self) {
        let s = &self.settings;
        self.aibom.prices = s.bom_prices;
        self.aibom.arch = s.bom_arch;
        if !s.ai_model.is_empty() {
            self.aibom.model = s.ai_model.clone();
        }
        self.aibom.remember = s.ai_remember;
        self.aibom.key = s.ai_key.clone();
        #[cfg(not(target_arch = "wasm32"))]
        if self.aibom.key.is_empty() && self.persist {
            if let Ok(k) = std::env::var("ANTHROPIC_API_KEY") {
                self.aibom.key = k.trim().to_string();
            }
        }
    }

    /// Whether local multi-CLI mode is enabled and at least one CLI is ready.
    pub fn local_cli_ready(&self) -> bool {
        self.settings.ai_enabled
            && self.settings.ai_mode == crate::aicli::AiMode::LocalCli
            && self.aicli.ready(&self.settings.cli).iter().any(crate::aicli::ReadyCli::can_edit)
    }

    /// The AI draft is switched on in Options and its setup is finished
    /// (either local multi-CLI is ready, or the API key and model passed the check).
    pub fn ai_ready(&self) -> bool {
        if self.local_cli_ready() {
            return true;
        }
        self.settings.ai_enabled && self.settings.ai_mode==crate::aicli::AiMode::ApiKey && !self.aibom.key.trim().is_empty() && self.settings.ai_verified == fingerprint(&self.aibom.key, &self.aibom.model)
    }

    /// Open the BOM draft window. With no draft yet one is written at once
    /// from the current model by the built-in rules (the default; no AI).
    pub fn open_bom_draft(&mut self) {
        self.aibom.open = true;
        self.aibom.error = None;
        match &self.proj.bom_draft {
            None => self.bom_draft_make(),
            Some(d) => {
                // show the options the draft was made with
                self.aibom.level = d.level.filter(|l| *l < self.proj.levels.len());
                self.aibom.arch = d.arch;
                self.aibom.prices = d.prices;
                self.aibom.synced = None;
            }
        }
    }

    fn aibom_takeoff(&mut self) -> Takeoff {
        self.ensure_joins();
        takeoff(&self.proj, &self.joins, self.aibom.level, self.aibom.arch, self.aibom.prices)
    }

    /// Write the draft from the current model with the built-in rules (no AI).
    pub fn bom_draft_make(&mut self) {
        let tk = self.aibom_takeoff();
        if tk.measured.is_empty() {
            self.aibom.error = Some(self.nothing_yet());
            return;
        }
        // This button is always local, even when a CLI is already configured.
        let d = rule_draft(&tk);
        self.aibom.info = format!("{} · {} {}", d.by, d.lines.len(), t("줄", "lines"));
        self.status = format!("{} ({} {})", t("현재 모델로 BOM 초안을 작성했습니다", "BOM draft written from the current model"), d.lines.len(), t("줄", "lines"));
        self.proj.bom_draft = Some(d);
        self.aibom.error = None;
        self.aibom.stale = false;
        self.aibom.synced = None;
        self.dirty = true;
    }

    /// Keep the open draft in step with the model: a rule draft nobody has
    /// changed by hand follows every change; any other draft is kept and a
    /// notice says when its measured quantities are out of date.
    fn bom_draft_sync(&mut self) {
        let Some(d) = &self.proj.bom_draft else {
            self.aibom.stale = false;
            return;
        };
        let prices = self.proj.prices.iter().fold(self.proj.prices.len() as u64, |h, (k, v)| {
            k.bytes().fold(h, |h, b| h.wrapping_mul(31).wrapping_add(b as u64)).wrapping_mul(31).wrapping_add(v.to_bits())
        });
        let sig = (self.rev, prices, self.proj.levels.len());
        if self.aibom.synced == Some(sig) {
            return;
        }
        self.aibom.synced = Some(sig);
        let (level, arch, with_prices, follows) = (d.level, d.arch, d.prices, d.follows_model());
        self.ensure_joins();
        let tk = takeoff(&self.proj, &self.joins, level, arch, with_prices);
        let Some(d) = &self.proj.bom_draft else { return };
        if follows && !tk.measured.is_empty() {
            let fresh = rule_draft(&tk);
            if fresh.lines != d.lines || fresh.title != d.title || fresh.scope != d.scope {
                self.proj.bom_draft = Some(fresh);
                self.aibom.info = t("모델 변경을 초안에 반영했습니다", "The draft follows the model changes").into();
                self.dirty = true;
            }
            self.aibom.stale = false;
        } else {
            self.aibom.stale = !measured_match(d, &tk);
        }
    }

    /// Ask Claude for a draft (runs in the background). Only once the AI
    /// draft is switched on and set up in Options.
    pub fn aibom_ai(&mut self,ctx:&egui::Context) {
        if self.aibom.running() {
            return;
        }
        if !self.ai_ready() {
            self.aibom.error = Some(t("AI 초안은 환경 설정에서 켜고 설정을 마친 뒤에 쓸 수 있습니다.", "Switch the AI draft on and finish its setup in Options first.").into());
            return;
        }
        let tk = self.aibom_takeoff();
        if tk.measured.is_empty() {
            self.aibom.error = Some(self.nothing_yet());
            return;
        }
        if self.local_cli_ready() {
            self.aibom_ai_local_cli(tk,ctx);
            return;
        }
        let start = rule_draft(&tk);
        let model = self.aibom.model.clone();
        let body = request_body(&tk, &start, &model, &self.aibom.extra);
        self.aibom.confirm_api=Some((body,tk,self.rev,model));
    }
    fn send_api_bom(&mut self){
        let Some((body,tk,rev,model))=self.aibom.confirm_api.take()else{return};
        if !self.ai_ready()||self.local_cli_ready()||rev!=self.rev||model!=self.aibom.model{return;}
        let url = format!("{}/v1/messages", self.aibom.base());
        let http = crate::platform::http_request("POST", &url, api_headers(&self.aibom.key), Some(body));
        self.aibom.job = Some(Job { http, revision:rev, started: self.aibom.now, model: model.clone(), tk });
        self.aibom.error = None;
        self.aibom.info.clear();
        self.status = format!("{} ({})", t("Claude가 BOM 초안을 쓰는 중입니다...", "Claude is writing the BOM draft..."), model_name(&model));
    }

    /// Generate a BOM draft using the active local CLIs with role-based cross-check.
    /// Measured drawing quantities are always preserved verbatim via `draft_from_ai`.
    fn aibom_ai_local_cli(&mut self,tk:Takeoff,ctx:&egui::Context){
        use crate::aicli::*;
        let Some(cli)=self.aicli.ready(&self.settings.cli).into_iter().find(ReadyCli::can_edit)else{return};
        let permit=self.aicli.consent(self.file.clone(),ctx);
        let req=CliRequest{cli,system:"Suggest accessory lines only. Preserve measured quantities.".into(),prompt:bom_payload(&tk).to_string(),schema:BOM_SCHEMA,timeout:CLI_TIMEOUT};
        let c=CliCancelHandle::new();let cancel=c.clone();
        let job=crate::platform::Job::new(move||{
            let reply=permit.send(&req,&cancel).reply();
            if !reply.ok{return Err(reply.error);}
            build_cli_bom_draft(&[reply],&tk)
        });
        self.aibom.local=Some((job,c,self.rev));
    }

    /// Finish the AI setup: Anthropic checks the key and the model (free;
    /// nothing from the project is sent).
    pub fn ai_verify(&mut self) {
        if self.aibom.verify.is_some() {
            return;
        }
        let key = self.aibom.key.trim().to_string();
        if key.is_empty() {
            self.aibom.verify_msg = Some((false, t("API 키를 넣어 주세요.", "Enter the API key.").into()));
            return;
        }
        let url = verify_url(&self.aibom.base(), &self.aibom.model);
        let http = crate::platform::http_request("GET", &url, api_headers(&key), None);
        self.aibom.verify = Some(VerifyJob { http, fp: fingerprint(&key, &self.aibom.model) });
        self.aibom.verify_msg = None;
    }

    /// Pick up answers from Claude and from the setup check.
    pub fn aibom_poll(&mut self, ctx: &egui::Context) {
        if let Some((body,_,_,model))=&self.aibom.confirm_api{
            let mut act=None;
            egui::Window::new("Anthropic API 전송 확인").show(ctx,|ui|{
                ui.label(format!("{}/v1/messages",self.aibom.base()));
                ui.label(format!("Anthropic · {model} · {} bytes · 제공자의 약관 및 비용 적용",body.len()));
                egui::ScrollArea::vertical().max_height(300.).show(ui,|ui|{ui.monospace(body);});
                if ui.button("이번만 보내기").clicked(){act=Some(true);}
                if ui.button("취소").clicked(){act=Some(false);}
            });
            if let Some(send)=act{if send{self.send_api_bom();}else{self.aibom.confirm_api=None;}}
        }
        if let Some((job,c,rev))=&mut self.aibom.local{
            ctx.request_repaint_after(std::time::Duration::from_millis(100));
            if let Some(reply)=job.poll(){
                match reply{
                    Some(Ok(d)) if *rev==self.rev&&!c.is_cancelled()=>{
                        self.aibom.info=d.by.clone();self.proj.bom_draft=Some(d);
                        self.aibom.error=None;self.aibom.synced=None;self.dirty=true;
                    }
                    Some(Err(e))=>self.aibom.error=Some(e),
                    _=>self.aibom.error=Some("취소 또는 모델 변경으로 적용하지 않았습니다.".into())
                }
                self.aibom.local=None;
            }
        }
        self.aibom.now = ctx.input(|i| i.time);
        if let Some(v) = &mut self.aibom.verify {
            match v.http.poll() {
                None => ctx.request_repaint_after(std::time::Duration::from_millis(250)),
                Some(r) => {
                    let fp = self.aibom.verify.take().map(|v| v.fp).unwrap_or_default();
                    let r = r.map_err(|e| format!("{} ({e})", t("Anthropic에 연결하지 못했습니다. 인터넷 연결을 확인하세요.", "Could not reach Anthropic. Check the internet connection.")));
                    match r.and_then(|(status, body)| parse_verify(status, &body)) {
                        // only if the key and model are still the ones that were checked
                        Ok(name) if fp == fingerprint(&self.aibom.key, &self.aibom.model) => {
                            self.settings.ai_enabled = true;
                            self.settings.ai_verified = fp;
                            self.settings.ai_model = self.aibom.model.clone();
                            self.settings.ai_remember = self.aibom.remember;
                            self.settings.ai_key = if self.aibom.remember { self.aibom.key.trim().to_string() } else { String::new() };
                            self.save_settings();
                            self.aibom.verify_msg = Some((true, format!("{} ({name})", t("설정 완료: BOM 초안 창에서 'AI로 초안 작성'을 쓸 수 있습니다.", "Setup finished: 'Write draft with AI' is now in the BOM draft window."))));
                            self.status = t("AI BOM 초안 설정을 마쳤습니다.", "AI BOM draft is set up.").into();
                        }
                        Ok(_) => self.aibom.verify_msg = Some((false, t("확인하는 동안 키나 모델이 바뀌었습니다. 다시 눌러 주세요.", "The key or model changed during the check. Press it again.").into())),
                        Err(e) => self.aibom.verify_msg = Some((false, e)),
                    }
                }
            }
        }
        let Some(job) = &mut self.aibom.job else { return };
        let Some(r) = job.http.poll() else {
            ctx.request_repaint_after(std::time::Duration::from_millis(250));
            return;
        };
        let job = self.aibom.job.take().expect("job");
        if job.revision!=self.rev||!self.ai_ready()||self.local_cli_ready(){
            self.aibom.error=Some("모델 또는 설정 변경으로 적용하지 않았습니다.".into());
            return;
        }
        let r = r.map_err(|e| format!("{} ({e})", t("Claude에 연결하지 못했습니다. 인터넷 연결을 확인하세요.", "Could not reach Claude. Check the internet connection.")));
        match r.and_then(|(status, body)| parse_reply(status, &body)) {
            Ok((input, usage)) => {
                let d = draft_from_ai(&input, &job.tk, &job.model);
                let secs = (self.aibom.now - job.started).max(0.0);
                self.aibom.info = format!("{} · {} {} · {:.0}{} · {} {}", d.by, d.lines.len(), t("줄", "lines"), secs, t("초", " s"), t("토큰", "tokens"), usage);
                self.status = format!("{} ({} {})", t("Claude가 BOM 초안을 작성했습니다", "Claude wrote the BOM draft"), d.lines.len(), t("줄", "lines"));
                self.proj.bom_draft = Some(d);
                self.aibom.error = None;
                self.aibom.stale = false;
                self.aibom.synced = None;
                self.dirty = true;
            }
            Err(e) => {
                self.status = e.clone();
                self.aibom.error = Some(e);
            }
        }
    }

    /// Put the draft's unit prices of measured items into the schedules' price list.
    pub fn aibom_apply_prices(&mut self) -> usize {
        let Some(d) = &self.proj.bom_draft else { return 0 };
        let pairs: Vec<(String, f64)> = d.lines.iter().filter(|l| l.on && !l.key.is_empty() && l.unit_price > 0.0).map(|l| (l.key.clone(), l.unit_price.round())).collect();
        let mut n = 0;
        for (k, v) in pairs {
            if self.proj.prices.get(&k) != Some(&v) {
                self.proj.example_prices.remove(&k);
                self.proj.prices.insert(k, v);
                n += 1;
            }
        }
        if n > 0 {
            self.dirty = true;
        }
        n
    }

    pub fn aibom_window(&mut self, ctx: &egui::Context) {
        self.aibom_poll(ctx);
        if !self.aibom.open {
            return;
        }
        self.bom_draft_sync();
        if self.settings.ai_enabled&&self.settings.ai_mode==crate::aicli::AiMode::LocalCli{self.aicli.ensure_detected(&self.settings.cli);}
        let cli=self.aicli.ready(&self.settings.cli).into_iter().find(crate::aicli::ReadyCli::can_edit);
        let local=self.settings.ai_mode==crate::aicli::AiMode::LocalCli;
        let ready = self.ai_ready()&&(!local||cli.is_some());
        let program=if local{cli.as_ref().map(|x|x.kind.name()).unwrap_or("-")}else{"Anthropic API"};
        let label_ai=format!("{} ({program})",t("AI로 초안 만들기","Write AI draft"));
        let scr = ctx.screen_rect();
        let size = [(scr.width() - 120.0).clamp(640.0, 1120.0), (scr.height() - 230.0).clamp(380.0, 640.0)];
        let mut open = true;
        let mut act: Option<Act> = None;
        let mut marks: Vec<(&'static str, egui::Rect)> = vec![];
        let level_names: Vec<String> = self.proj.levels.iter().map(|l| l.name.clone()).collect();
        let options0 = (self.aibom.level, self.aibom.prices, self.aibom.arch);
        let stale = self.aibom.stale;
        let mut draft = self.proj.bom_draft.take();
        let has_draft = draft.is_some();
        let mut edited = false;
        let ai = &mut self.aibom;
        let running = ai.job.as_ref().map(|j| (ai.now - j.started).max(0.0)).or_else(||ai.running().then_some(0.));
        egui::Window::new(t("BOM 초안 - 자재 물량표 자동 작성", "BOM draft - bill of materials from the model"))
            .id(egui::Id::new("aibom_win"))
            .open(&mut open)
            .default_size(size)
            .default_pos([scr.left() + 230.0, scr.top() + 186.0])
            .resizable(true)
            .show(ctx, |ui| {
                // ---- the default: rules, from what has been modelled so far ----
                egui::Frame::new().fill(Color32::from_rgb(0xF2, 0xF5, 0xF9)).stroke(egui::Stroke::new(1.0, Color32::from_rgb(0xD5, 0xDB, 0xE3))).inner_margin(egui::Margin::symmetric(10, 8)).corner_radius(3.0).show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(t("범위", "Scope"));
                        let lname = ai.level.and_then(|l| level_names.get(l).cloned()).unwrap_or_else(|| t("모든 레벨", "All levels").into());
                        egui::ComboBox::from_id_salt("aibom_level").selected_text(lname).width(110.0).show_ui(ui, |ui| {
                            ui.selectable_value(&mut ai.level, None, t("모든 레벨", "All levels"));
                            for (i, n) in level_names.iter().enumerate() {
                                ui.selectable_value(&mut ai.level, Some(i), n.clone());
                            }
                        });
                        ui.add_space(6.0);
                        ui.checkbox(&mut ai.prices, t("빈 단가는 예시 단가로", "Example prices where empty"));
                        ui.checkbox(&mut ai.arch, t("건축 품목 포함", "Include architectural items"));
                        ui.add_space(6.0);
                        let label = if has_draft { t("현재 모델로 다시 작성", "Rewrite from the current model") } else { t("초안 작성", "Write draft") };
                        let b = icon_button(ui, crate::icons::Icon::BomDraft, running.is_none(), label, true, vec2(196.0, 28.0));
                        marks.push(("bomdraft_make", b.rect));
                        if b.on_hover_text(t("지금까지 그린 모델의 물량에 시공 부자재를 규칙으로 더해 초안을 만듭니다. AI와 인터넷을 쓰지 않습니다.", "Builds the draft from the quantities modelled so far plus installation items, by rules. No AI, no internet.")).clicked() {
                            act = Some(Act::Make);
                        }
                        ui.add_space(4.0);
                        if let Some(e) = &ai.error {
                            ui.label(RichText::new(e).color(Color32::from_rgb(0xB0, 0x20, 0x20)));
                        } else if running.is_none() && !ai.info.is_empty() {
                            ui.label(RichText::new(&ai.info).color(theme::TEXT_DIM));
                        }
                    });
                    ui.label(
                        RichText::new(t(
                            "기본 방식: 지금까지 그린 모델에서 산출한 물량(덕트·배관·피팅·장비 등)에 행거·보온·댐퍼·밸브 같은 시공 부자재를 규칙으로 더합니다. AI를 쓰지 않고, 손대지 않은 초안은 모델을 고칠 때마다 따라 바뀝니다.",
                            "Default: the measured quantities modelled so far (ducts, pipes, fittings, equipment...) plus hangers, insulation, dampers, valves and other installation items, by rules. No AI; an untouched draft follows every model change.",
                        ))
                        .small()
                        .color(theme::TEXT_DIM),
                    );
                    ui.separator();
                    // ---- optional: Claude, once switched on and set up in Options ----
                    if ready {
                        ui.horizontal(|ui| {
                            let b = icon_button(ui, crate::icons::Icon::AiBom, running.is_none(), &label_ai, false, vec2(160.0, 26.0));
                            marks.push(("aibom_ai", b.rect));
                            if b.on_hover_text("품목·규격·수량만 전송합니다.").clicked(){act=Some(Act::Ai);}
                            if let Some((_,c,_))=&ai.local{if ui.button("취소").clicked(){c.cancel();}}
                            if let Some(secs) = running {
                                ui.add(egui::Spinner::new().size(16.0));
                                ui.label(RichText::new(format!("{} {:.0}{}", program, secs, t("초", " s"))).color(HEAD));
                            }
                            let b = ui.small_button(t("AI 설정", "AI setup"));
                            marks.push(("aibom_setup", b.rect));
                            if b.clicked() {
                                act = Some(Act::Setup);
                            }
                        });
                        ui.label(
                            RichText::new(t(
                                "표시된 프로그램으로 품목·규격·수량을 보냅니다. 결과를 검토하세요.",
                                "The displayed provider receives items, specifications and quantities. Review its suggestions.",
                            ))
                            .small()
                            .color(theme::TEXT_DIM),
                        );
                    } else {
                        ui.horizontal(|ui| {
                            crate::icons::draw(ui.painter(), egui::Rect::from_min_size(ui.cursor().min + vec2(0.0, 1.0), vec2(16.0, 16.0)), crate::icons::Icon::AiBom, false);
                            ui.add_space(20.0);
                            ui.label(RichText::new(t("AI 초안 (선택 사항): 환경 설정에서 켜고 API 키 설정을 마치면 Claude로도 초안을 쓸 수 있습니다.", "AI draft (optional): switch it on and finish the API key setup in Options to also write drafts with Claude.")).color(theme::TEXT_DIM));
                            let b = ui.button(t("AI 설정...", "AI setup..."));
                            marks.push(("aibom_setup", b.rect));
                            if b.clicked() {
                                act = Some(Act::Setup);
                            }
                        });
                    }
                });
                if stale {
                    ui.add_space(4.0);
                    egui::Frame::new().fill(Color32::from_rgb(0xFF, 0xF4, 0xE0)).stroke(egui::Stroke::new(1.0, Color32::from_rgb(0xE8, 0xB0, 0x60))).inner_margin(egui::Margin::symmetric(10, 5)).corner_radius(3.0).show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.label(RichText::new(t(
                                "⚠ 모델이 바뀌어 이 초안의 모델 산출 수량이 지금 도면과 다릅니다. 손으로 고친 초안과 AI 초안은 저절로 바꾸지 않습니다.",
                                "⚠ The model changed: this draft's measured quantities differ from the drawing. Drafts changed by hand and AI drafts are not replaced on their own.",
                            )).color(Color32::from_rgb(0x8A, 0x4B, 0x00)));
                            let b = ui.button(t("현재 모델로 다시 작성", "Rewrite from the current model"));
                            marks.push(("bomdraft_stale", b.rect));
                            if b.clicked() {
                                act = Some(Act::Make);
                            }
                        });
                    });
                }
                ui.add_space(6.0);
                let Some(d) = draft.as_mut() else {
                    ui.add_space(30.0);
                    ui.vertical_centered(|ui| {
                        ui.label(RichText::new(t("아직 초안이 없습니다.", "No draft yet.")).size(15.0).strong());
                        ui.label(RichText::new(t("'초안 작성'을 누르면 지금까지 그린 모델로 물량표 초안이 만들어집니다.", "Press 'Write draft' for a BOM draft from what has been modelled so far.")).color(theme::TEXT_DIM));
                    });
                    return;
                };
                // ---- draft header ----
                ui.horizontal(|ui| {
                    ui.label(RichText::new(&d.title).size(15.0).strong().color(HEAD));
                    ui.label(RichText::new(format!("· {} · {}", d.by, d.scope)).color(theme::TEXT_DIM));
                });
                if !d.summary.is_empty() {
                    ui.label(&d.summary);
                }
                let n_on = d.lines.iter().filter(|l| l.on).count();
                let n_est = d.lines.iter().filter(|l| l.estimated).count();
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(format!(
                            "{} {}/{} · {} {} · {} {} · {} {}{}",
                            t("품목", "Lines"),
                            n_on,
                            d.lines.len(),
                            t("모델 산출", "model-derived"),
                            d.lines.len() - n_est,
                            t("추정", "estimated"),
                            n_est,
                            t("합계", "total"),
                            schedule::won(d.total()),
                            t("원", " KRW")
                        ))
                        .strong(),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.button(t("초안 지우기", "Delete draft")).clicked() {
                            act = Some(Act::Clear);
                        }
                        if ui.button(t("BOM 집계표 보기", "Open BOM schedule")).clicked() {
                            act = Some(Act::OpenBom);
                        }
                        let b = ui.button(t("모델 산출 품목 단가를 집계표에 적용", "Apply prices to schedules"));
                        marks.push(("aibom_apply", b.rect));
                        if b.on_hover_text(t("체크된 모델 산출 품목의 단가를 집계표 단가로 넣습니다.", "Puts the unit prices of checked model-derived lines into the schedules.")).clicked() {
                            act = Some(Act::Apply);
                        }
                        let b = ui.button(format!("⬇ {}", t("CSV 내보내기", "Export CSV")));
                        marks.push(("aibom_csv", b.rect));
                        if b.clicked() {
                            act = Some(Act::Csv);
                        }
                    });
                });
                ui.add_space(2.0);
                // ---- table ----
                let notes_h = if d.notes.is_empty() { 0.0 } else { 96.0 };
                let table_h = (ui.available_height() - notes_h).max(120.0);
                let widths = [22.0, 38.0, 96.0, 200.0, 150.0, 34.0, 76.0, 90.0, 96.0, 250.0];
                egui::ScrollArea::both().id_salt("aibom_table").max_height(table_h).auto_shrink([false, false]).show(ui, |ui| {
                    egui::Grid::new("aibom_grid").striped(true).spacing([8.0, 3.0]).min_col_width(10.0).show(ui, |ui| {
                        let heads = ["", t("구분", "Src"), t("범주", "Category"), t("품목", "Item"), t("규격", "Spec"), t("단위", "Unit"), t("수량", "Qty"), t("단가 (원)", "Unit price"), t("금액 (원)", "Amount"), t("산출 근거", "Basis")];
                        for (h, w) in heads.iter().zip(widths) {
                            cell(ui, w, h, Some(HEAD));
                        }
                        ui.end_row();
                        for (i, l) in d.lines.iter_mut().enumerate() {
                            let r = ui.checkbox(&mut l.on, "");
                            if i == 0 {
                                marks.push(("aibom_row0_on", r.rect));
                            }
                            if r.changed() {
                                edited = true;
                            }
                            let (txt, c) = if l.estimated { (t("추정", "Est."), BADGE_EST) } else { (t("모델 산출", "Model"), BADGE_MEASURED) };
                            ui.allocate_ui_with_layout(vec2(widths[1], 18.0), egui::Layout::left_to_right(egui::Align::Center), |ui| {
                                ui.label(RichText::new(format!(" {txt} ")).small().color(Color32::WHITE).background_color(c));
                            });
                            let dim = if l.on { None } else { Some(theme::TEXT_DIM) };
                            cell(ui, widths[2], &l.category, dim);
                            cell(ui, widths[3], &l.item, dim);
                            cell(ui, widths[4], &l.spec, dim);
                            cell(ui, widths[5], &l.unit, dim);
                            let whole = whole_unit(&l.unit);
                            let q = ui.add_sized([widths[6], 18.0], egui::DragValue::new(&mut l.qty).speed(if whole { 0.2 } else { 0.05 }).range(0.0..=1.0e9).max_decimals(if whole { 0 } else { 2 }));
                            if q.changed() {
                                edited = true;
                            }
                            let pr = ui.add_sized(
                                [widths[7], 18.0],
                                egui::DragValue::new(&mut l.unit_price)
                                    .speed(100.0)
                                    .range(0.0..=1.0e12)
                                    .custom_formatter(|n, _| if n <= 0.0 { "-".to_string() } else { schedule::won(n) })
                                    .custom_parser(|s| {
                                        let s: String = s.chars().filter(|c| c.is_ascii_digit() || *c == '.').collect();
                                        if s.is_empty() {
                                            Some(0.0)
                                        } else {
                                            s.parse::<f64>().ok()
                                        }
                                    }),
                            );
                            if pr.changed() {
                                edited = true;
                            }
                            ui.allocate_ui_with_layout(vec2(widths[8], 18.0), egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                ui.set_min_width(widths[8]);
                                ui.label(if l.unit_price > 0.0 { schedule::won(l.amount()) } else { "-".into() });
                            });
                            cell(ui, widths[9], &l.basis, Some(theme::TEXT_DIM));
                            ui.end_row();
                        }
                    });
                });
                if !d.notes.is_empty() {
                    egui::CollapsingHeader::new(RichText::new(format!("{} ({})", t("확인할 점", "Points to check"), d.notes.len())).strong()).default_open(true).show(ui, |ui| {
                        egui::ScrollArea::vertical().id_salt("aibom_notes").max_height(64.0).show(ui, |ui| {
                            for n in &d.notes {
                                ui.label(format!("• {n}"));
                            }
                        });
                    });
                }
            });
        if edited {
            // changed by hand: it no longer follows the model on its own
            if let Some(d) = draft.as_mut() {
                d.edited = true;
            }
            self.dirty = true;
        }
        self.proj.bom_draft = draft;
        for (k, r) in marks {
            self.marks.insert(k, r);
        }
        if !open {
            self.aibom.open = false;
        }
        // remember changed options for next time
        if (self.aibom.prices, self.aibom.arch) != (options0.1, options0.2) {
            self.settings.bom_prices = self.aibom.prices;
            self.settings.bom_arch = self.aibom.arch;
            self.save_settings();
        }
        // a draft that follows the model is rewritten with the chosen options
        let wanted = (self.aibom.level, self.aibom.prices, self.aibom.arch);
        if let Some(had) = self.proj.bom_draft.as_ref().filter(|d| d.follows_model()).map(|d| (d.level, d.prices, d.arch)) {
            if had != wanted {
                self.bom_draft_make();
                if self.proj.bom_draft.as_ref().map(|d| (d.level, d.prices, d.arch)) != Some(wanted) {
                    // nothing to count with these options: keep the draft and its options
                    (self.aibom.level, self.aibom.prices, self.aibom.arch) = had;
                }
            }
        }
        match act {
            Some(Act::Make) => {
                let keep = self.proj.bom_draft.as_ref().is_some_and(|d| !d.follows_model());
                if !keep || self.confirm(t("손으로 고쳤거나 AI가 쓴 초안입니다. 현재 모델로 새로 작성할까요?", "This draft was changed by hand or written by AI. Replace it with a new one from the current model?")) {
                    self.bom_draft_make();
                }
            }
            Some(Act::Ai) => self.aibom_ai(ctx),
            Some(Act::Setup) => self.open_options(true),
            Some(Act::Csv) => {
                if let Some(d) = &self.proj.bom_draft {
                    let csv = d.to_csv();
                    let name = format!("{} {}.csv", self.proj.name, t("BOM 초안", "BOM draft"));
                    self.save_file(t("BOM 초안 내보내기", "Export BOM draft"), &name, ("CSV", &["csv"]), csv.as_bytes());
                }
            }
            Some(Act::Apply) => {
                let n = self.aibom_apply_prices();
                self.status = format!("{} {}", n, t("개 품목의 단가를 집계표에 넣었습니다.", "unit prices applied to the schedules."));
            }
            Some(Act::OpenBom) => {
                self.schedule = Some(Sched::Bom);
                self.sched_level = self.aibom.level;
            }
            Some(Act::Clear) => {
                if self.confirm(t("BOM 초안을 지울까요?", "Delete the BOM draft?")) {
                    self.proj.bom_draft = None;
                    self.aibom.info.clear();
                    self.dirty = true;
                }
            }
            None => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> (Project, Joins) {
        let p = crate::sample::sample_project();
        let j = compute_joins(&p);
        (p, j)
    }

    #[test]
    fn wall_crossing() {
        assert!(crosses(p2(0.0, 0.0), p2(1000.0, 0.0), p2(500.0, -300.0), p2(500.0, 300.0)));
        // touching at the duct's end is not a crossing
        assert!(!crosses(p2(0.0, 0.0), p2(500.0, 0.0), p2(500.0, -300.0), p2(500.0, 300.0)));
        // parallel
        assert!(!crosses(p2(0.0, 0.0), p2(1000.0, 0.0), p2(0.0, 100.0), p2(1000.0, 100.0)));
    }

    #[test]
    fn takeoff_matches_schedule_and_rules_add_items() {
        let (p, j) = sample();
        let tk = takeoff(&p, &j, None, true, true);
        let tb = schedule::build(Sched::Bom, &p, &j, None);
        assert_eq!(tk.measured.len(), tb.rows.len());
        for (l, r) in tk.measured.iter().zip(&tb.rows) {
            let (k, q) = r.price.clone().unwrap();
            assert_eq!(l.key, k);
            assert!((l.qty - (q * 100.0).round() / 100.0).abs() < 1e-9);
        }
        let d = rule_draft(&tk);
        assert!(!d.ai && d.follows_model() && d.prices && d.arch && d.level.is_none());
        let find = |item: &str| d.lines.iter().filter(|l| l.estimated && l.item == item).map(|l| l.qty).sum::<f64>();
        let hangers: usize = tk.ducts.iter().map(|x| x.hangers).sum();
        assert!(hangers > 0 && (find("덕트 행거") - hangers as f64).abs() < 1e-9);
        let area: f64 = tk.ducts.iter().filter(|x| x.sys != DuctSys::Exhaust).map(|x| x.area_m2).sum();
        assert!((find("덕트 보온재") - area).abs() < 0.05);
        let terms: usize = tk.terminals.iter().map(|x| x.2).sum();
        assert_eq!(find("풍량조절 댐퍼 (VD)") as usize, terms);
        let pens: usize = tk.ducts.iter().map(|x| x.penetrations).sum();
        assert_eq!(pens,0,"unmarked block walls are not confirmed compartments");
        assert_eq!(find("방화댐퍼") as usize, pens);
        assert_eq!(find("덕트 점검구") as usize, pens);
        let pads: usize = tk.equipment.iter().filter(|e| matches!(e.0, EquipType::Ahu | EquipType::Chiller | EquipType::Pump)).map(|e| e.2).sum();
        assert_eq!(find("콘크리트 기초 패드") as usize, pads);
        assert!(find("배관 식별 표시") >= tk.pipes.len() as f64);
        assert!(d.total() > 0.0);
        assert!(d.lines.iter().filter(|l| l.estimated).all(|l| !l.basis.is_empty() && l.qty > 0.0));
        // architecture can be left out
        let tk2 = takeoff(&p, &j, None, false, true);
        assert!(tk2.measured.iter().all(|l| !is_arch_key(&l.key)));
        assert!(tk2.measured.len() < tk.measured.len());
    }

    #[test]
    fn request_shape() {
        let (p, j) = sample();
        let tk = takeoff(&p, &j, Some(0), true, true);
        let start = rule_draft(&tk);
        let body = request_body(&tk, &start, "claude-opus-5-5", "보온 25T");
        // the project name stays here
        assert!(!body.contains(&p.name));
        let v: Value = serde_json::from_str(&body).unwrap();
        assert_eq!(v["model"], "claude-opus-5-5");
        assert_eq!(v["tool_choice"]["name"], TOOL);
        assert_eq!(v["tools"][0]["name"], TOOL);
        assert!(v["max_tokens"].as_u64().unwrap() >= 4000);
        let content = v["messages"][0]["content"].as_str().unwrap();
        assert!(content.contains(&tk.measured[0].item));
        assert!(!content.contains("보온 25T"));
        let mut custom=tk.clone();
        let row=&mut custom.measured[0];
        row.key="part:10".into();row.item="PrivatePart".into();row.spec="PrivateSpec".into();
        assert!(!bom_payload(&custom).to_string().contains("Private"));
        // a summary of quantities only: no element ids or coordinates
        assert!(!content.contains("\"ids\"") && !content.contains("\"x\":"));
        assert!(!content.contains("wall_penetrations")&&!content.contains("unit_price"));
    }

    #[test]
    fn reply_is_checked_against_the_drawing() {
        let (p, j) = sample();
        let tk = takeoff(&p, &j, None, true, true);
        let (input, usage) = parse_reply(200, &fake_reply(&tk)).unwrap();
        assert!(usage.contains("5,200"));
        let d = draft_from_ai(&input, &tk, "claude-opus-5-5");
        // every measured line is there, in the schedule's order, with the drawing's quantity
        assert!(tk.measured.len() > 2);
        for (l, m) in d.lines.iter().zip(&tk.measured) {
            assert!(!l.estimated);
            assert_eq!(l.key, m.key);
            assert!((l.qty - m.qty).abs() < 1e-9, "{} {} vs {}", m.item, l.qty, m.qty);
        }
        assert!(d.lines[tk.measured.len()..].iter().all(|l| l.estimated && l.key.is_empty()));
        // the AI's prices are kept
        assert!((d.lines[2].unit_price - (tk.measured[2].unit_price * 1.05).round()).abs() < 1e-9);
        assert!(d.lines.iter().any(|l| l.estimated && l.spec == "1000x500 L=900"));
        assert!(d.notes.iter().any(|n| n.contains("되돌렸") || n.contains("put back")));
        assert!(d.notes.iter().any(|n| n.contains("다시 넣") || n.contains("added back")));
        assert!(d.by.contains("Claude") && d.ai && !d.follows_model() && d.title.contains(&tk.project));
        // errors read well
        let e = parse_reply(401, r#"{"type":"error","error":{"type":"authentication_error","message":"invalid x-api-key"}}"#).unwrap_err();
        assert!(e.contains("API") && e.contains("invalid x-api-key"));
        let cut = parse_reply(200, r#"{"content":[],"stop_reason":"max_tokens"}"#).unwrap_err();
        assert!(!cut.is_empty());
    }

    #[test]
    fn csv_and_saved_draft() {
        let (p, j) = sample();
        let tk = takeoff(&p, &j, None, true, true);
        let mut d = rule_draft(&tk);
        d.lines[0].on = false;
        d.edited = true;
        let csv = d.to_csv();
        assert!(csv.starts_with('\u{feff}'));
        assert!(!csv.contains("실측") && !d.summary.contains("실측"), "model quantities are not site measurements: {csv}");
        assert!(csv.contains(",모델 산출,") && csv.contains("모델에서 산출"), "{csv}");
        assert_eq!(csv.lines().count(), 1 + d.lines.len() - 1 + 1);
        let back: BomDraft = serde_json::from_str(&serde_json::to_string(&d).unwrap()).unwrap();
        assert_eq!(back, d);
        // older project files without a draft still load
        let mut v: Value = serde_json::to_value(&p).unwrap();
        v.as_object_mut().unwrap().remove("bom_draft");
        let q: Project = serde_json::from_value(v).unwrap();
        assert!(q.bom_draft.is_none());
    }

    #[test]
    fn untouched_rule_draft_follows_the_model() {
        let (mut p, j) = sample();
        let tk = takeoff(&p, &j, None, true, true);
        let d = rule_draft(&tk);
        assert!(measured_match(&d, &tk));
        // draw one more duct
        p.add(0, Kind::Duct { a: p2(2000.0, -3000.0), b: p2(14000.0, -3000.0), w: 400.0, h: 300.0, z: 3000.0, sys: DuctSys::Supply });
        let j2 = compute_joins(&p);
        let tk2 = takeoff(&p, &j2, None, true, true);
        assert!(!measured_match(&d, &tk2), "the old draft no longer matches");
        let d2 = rule_draft(&tk2);
        assert!(d2.lines != d.lines && measured_match(&d2, &tk2));
        // drafts changed by hand or written by AI are not replaced on their own
        let mut e = d.clone();
        e.edited = true;
        assert!(!e.follows_model());
        let mut a = d.clone();
        a.ai = true;
        assert!(!a.follows_model());
        // a level that no longer exists means the whole building
        let tk3 = takeoff(&p, &j2, Some(99), true, true);
        assert!(tk3.level.is_none() && tk3.measured.len() == tk2.measured.len());
        // without example prices, estimated lines have none
        let tk4 = takeoff(&p, &j2, None, true, false);
        assert!(rule_draft(&tk4).lines.iter().filter(|l| l.estimated).all(|l| l.unit_price == 0.0));
    }

    #[test]
    fn ai_setup_check() {
        // the fingerprint changes with the key or the model, and does not show the key
        let f = fingerprint("sk-ant-abc", "claude-opus-5-5");
        assert_eq!(f, fingerprint(" sk-ant-abc ", "claude-opus-5-5"));
        assert_ne!(f, fingerprint("sk-ant-abd", "claude-opus-5-5"));
        assert_ne!(f, fingerprint("sk-ant-abc", "claude-sonnet-5-5"));
        assert!(!f.contains("sk-ant-abc"));
        assert_eq!(verify_url("https://api.anthropic.com/", "claude-opus-5-5"), "https://api.anthropic.com/v1/models/claude-opus-5-5");
        assert_eq!(parse_verify(200, r#"{"type":"model","id":"claude-opus-5-5","display_name":"Claude Opus 5.5"}"#).unwrap(), "Claude Opus 5.5");
        let e = parse_verify(404, r#"{"type":"error","error":{"type":"not_found_error","message":"model: claude-x"}}"#).unwrap_err();
        assert!(e.contains("404") && e.contains("claude-x"));
        assert!(parse_verify(401, r#"{"type":"error","error":{"type":"authentication_error","message":"invalid x-api-key"}}"#).unwrap_err().contains("API"));
        // AI is off until switched on; older settings files keep working
        let s = crate::start::parse_settings(r#"{"english":false,"recent":[]}"#);
        assert!(!s.ai_enabled && s.ai_key.is_empty() && !s.ai_remember && s.ai_verified.is_empty() && s.bom_prices && s.bom_arch);
        let h = api_headers(" k ");
        assert!(h.iter().any(|(k, v)| k == "x-api-key" && v == "k") && h.iter().any(|(k, v)| k == "anthropic-version" && v == API_VERSION));
    }

    fn wait(mut job: crate::platform::HttpJob, tries: usize) -> crate::platform::HttpResult {
        for _ in 0..tries {
            if let Some(r) = job.poll() {
                return r;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        Err("no answer in time".into())
    }

    /// Reaches the real API over HTTPS with a key that is not valid (nothing
    /// from any project is sent). Needs the internet, so it only runs when
    /// asked: cargo test --release -- --ignored real_api
    #[test]
    #[ignore]
    fn real_api_refuses_a_bad_key() {
        let body = r#"{"model":"claude-haiku-5-5","max_tokens":1,"messages":[{"role":"user","content":"hi"}]}"#;
        let (status, text) = wait(crate::platform::http_request("POST", &format!("{API_BASE}/v1/messages"), api_headers("not-a-real-key"), Some(body.into())), 1200).expect("HTTPS connection");
        assert_eq!(status, 401, "{text}");
        let e = parse_reply(status, &text).unwrap_err();
        assert!(e.contains("API") && e.contains("401"), "{e}");
        // the setup check's address answers too
        let (status, text) = wait(crate::platform::http_request("GET", &verify_url(API_BASE, DEFAULT_MODEL), api_headers("not-a-real-key"), None), 1200).expect("HTTPS connection");
        assert_eq!(status, 401, "{text}");
        assert!(parse_verify(status, &text).unwrap_err().contains("401"));
    }

    #[test]
    fn http_round_trip() {
        let (p, j) = sample();
        let tk = takeoff(&p, &j, None, true, true);
        let base = mock::serve(200, fake_reply(&tk));
        let job = crate::platform::http_request("POST", &format!("{base}/v1/messages"), vec![("x-api-key".into(), "test-key".into()), ("anthropic-version".into(), API_VERSION.into())], Some("{\"hello\":1}".into()));
        let (status, body) = wait(job, 400).expect("connected");
        assert_eq!(status, 200);
        assert!(parse_reply(status, &body).is_ok());
        let req = mock::LAST.lock().unwrap().to_lowercase();
        assert!(req.starts_with("post /v1/messages") && req.contains("x-api-key: test-key") && req.contains("anthropic-version: 2023-06-01") && req.contains("{\"hello\":1}"));
    }

    #[test]
    fn cli_bom_draft_preserves_measured_qty() {
        let (p, j) = sample();
        let tk = takeoff(&p, &j, None, true, true);
        assert!(!tk.measured.is_empty());
        let first = &tk.measured[0];
        let json_payload = format!(
            "{{\"title\":\"CLI BOM\",\"summary\":\"ok\",\"lines\":[{{\"key\":\"{}\",\"category\":\"{}\",\"item\":\"{}\",\"spec\":\"{}\",\"unit\":\"{}\",\"qty\":99999,\"unit_price\":1234,\"estimated\":false,\"basis\":\"tampered\"}}],\"notes\":[]}}",
            first.key, first.category, first.item, first.spec, first.unit
        );
        let replies = vec![
            crate::aicli::CliReply {
                kind: crate::aicli::CliKind::Claude,
                ok: true,
                text: json_payload,
                error: String::new(),
                elapsed_ms: 500,
            },
            crate::aicli::CliReply {
                kind: crate::aicli::CliKind::Codex,
                ok: true,
                text: "Verified specs.".into(),
                error: String::new(),
                elapsed_ms: 400,
            },
        ];
        let draft = build_cli_bom_draft(&replies, &tk).expect("draft built");
        let restored = draft.lines.iter().find(|l| l.key == first.key).expect("measured line kept");
        assert!((restored.qty - first.qty).abs() < 1e-6, "measured qty must be preserved verbatim");
        assert!(draft.notes.iter().any(|n| n.contains("Claude CLI") && n.contains("Codex CLI")));
    }
}

/// Build a compact prompt asking a local CLI for a JSON BOM draft.
fn bom_payload(tk:&Takeoff)->Value{
    // Custom equipment and imported schedules may use file, part or layer names
    // in item/spec fields. Keep the original measured rows on this machine.
    let items=tk.measured.iter().map(|l|{
        if l.key.starts_with("part:")||l.key.starts_with("cad:")||l.key.starts_with(crate::nwqty::PRICE){
            json!({"item":"custom","spec":"-","qty":l.qty})
        }else{json!({"item":l.item,"spec":l.spec,"qty":l.qty})}
    }).collect::<Vec<_>>();
    json!({"items":items})
}

/// Parse the best JSON BOM draft returned by local CLIs, run `draft_from_ai`
/// (preserving measured drawing quantities verbatim), and attach participant notes.
pub fn build_cli_bom_draft(replies: &[crate::aicli::CliReply], tk: &Takeoff) -> Result<BomDraft, String> {
    let participants: Vec<&'static str> = replies
        .iter()
        .filter(|r| r.ok)
        .map(|r| r.kind.name())
        .collect();
    if participants.is_empty() {
        return Err(t(
            "활성화된 CLI에서 유효한 BOM 초안 응답을 받지 못했습니다.",
            "No valid BOM draft response from active CLIs.",
        )
        .into());
    }
    let parsed = replies
        .iter()
        .filter(|r| r.ok)
        .find_map(|r| {
            serde_json::from_str::<Value>(&r.text).ok()
                .map(|v| (r.kind, v))
        });
    let (author, input) = parsed.ok_or_else(|| {
        t(
            "CLI 응답에서 JSON BOM 초안을 찾지 못했습니다.",
            "Could not find a JSON BOM draft in the CLI responses.",
        )
        .to_string()
    })?;
    let mut draft = draft_from_ai(&input, tk, &format!("{} (multi-CLI)", author.name()));
    draft.notes.push(format!(
        "{}: {}",
        t("참여/교차 검증 CLI", "Participating / cross-check CLIs"),
        participants.join(" · ")
    ));
    Ok(draft)
}

#[cfg(test)]
mod sheet_metal_tests {
    use super::*;

    #[test]
    fn rule_draft_includes_sheet_metal_and_flanges_for_ducts() {
        let tk = Takeoff {
            project: "Test".into(),
            scope: "L1".into(),
            prices: true,
            ducts: vec![DuctRun {
                sys: DuctSys::Supply,
                w: 600.0,
                h: 400.0,
                len_m: 5.0,
                area_m2: 10.0,
                segments: 1,
                hangers: 3,
                penetrations: 0,
            }],
            ..Default::default()
        };
        let draft = rule_draft(&tk);
        let sheet = draft.lines.iter().find(|l| l.spec == "0.6T" && l.unit == "kg");
        assert!(sheet.is_some(), "expected 0.6T sheet metal line in draft");
        let s = sheet.unwrap();
        assert!(s.qty > 0.0);
        assert!(s.basis.contains("11.20 m²") || s.basis.contains("12%"), "basis: {}", s.basis);
        let flange = draft.lines.iter().find(|l| l.item.contains("플랜지") || l.item.to_lowercase().contains("flange"));
        assert!(flange.is_some(), "expected duct flange line in draft");
        assert!(flange.unwrap().qty >= 4.0);
    }
}
