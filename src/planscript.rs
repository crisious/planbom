//! PlanScript deterministic CAD command DSL, dry-run preview engine,
//! atomic single-Undo transaction runner, and bottom command-line console UI.
//! Pure Rust: works identically on desktop and `wasm32`.

use crate::app::App;
use crate::i18n::t;
use crate::model::*;
use eframe::egui::{self, Color32, RichText, Stroke};
use std::collections::{BTreeMap, BTreeSet};

// ---------------------------------------------------------------------------
// Echo log & Command Bar UI state
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EchoSource {
    User,
    Gui,
    Ai,
    System,
}

impl EchoSource {
    pub fn prefix(self) -> &'static str {
        match self {
            EchoSource::User => ">",
            EchoSource::Gui => "[GUI]",
            EchoSource::Ai => "[AI]",
            EchoSource::System => "[SYS]",
        }
    }
    pub fn color(self) -> Color32 {
        match self {
            EchoSource::User => Color32::from_rgb(0xE8, 0xEC, 0xF2),
            EchoSource::Gui => Color32::from_rgb(0x7A, 0xC7, 0xFF),
            EchoSource::Ai => Color32::from_rgb(0x7D, 0xE6, 0xA8),
            EchoSource::System => Color32::from_rgb(0xC8, 0xCE, 0xD8),
        }
    }
}

#[derive(Clone, Debug)]
pub struct EchoEntry {
    pub source: EchoSource,
    pub text: String,
    pub is_err: bool,
}

pub struct CmdBarUi {
    pub open: bool,
    pub input: String,
    pub history: Vec<String>,
    pub hist_idx: Option<usize>,
    pub log: Vec<EchoEntry>,
    pub focus_next: bool,
}

impl Default for CmdBarUi {
    fn default() -> Self {
        Self {
            open: true,
            input: String::new(),
            history: Vec::new(),
            hist_idx: None,
            log: vec![EchoEntry {
                source: EchoSource::System,
                text: "PlanScript ready. Type HELP for commands.".into(),
                is_err: false,
            }],
            focus_next: false,
        }
    }
}

impl CmdBarUi {
    pub fn push_echo(&mut self, source: EchoSource, text: impl Into<String>, is_err: bool) {
        self.log.push(EchoEntry {
            source,
            text: text.into(),
            is_err,
        });
        if self.log.len() > 200 {
            let drain = self.log.len() - 200;
            self.log.drain(0..drain);
        }
    }
}

// ---------------------------------------------------------------------------
// Diff & Execution results
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StepDelta {
    pub added: Vec<u64>,
    pub modified: Vec<u64>,
    pub deleted: Vec<u64>,
}

impl StepDelta {
    pub fn summary(&self) -> String {
        format!("+{} / ~{} / -{}", self.added.len(), self.modified.len(), self.deleted.len())
    }
    pub fn is_empty(&self) -> bool {
        self.added.is_empty() && self.modified.is_empty() && self.deleted.is_empty()
    }
}

#[derive(Clone, Debug)]
pub struct LineOutcome {
    pub line_no: usize,
    pub raw: String,
    pub ok: bool,
    pub message: String,
}

#[derive(Clone, Debug)]
pub struct ScriptPreview {
    pub proj: Project,
    pub delta: StepDelta,
    pub outcomes: Vec<LineOutcome>,
    pub ok_count: usize,
    pub err_count: usize,
    pub active_level: usize,
    pub req_undo: usize,
    pub req_redo: usize,
    pub req_help: bool,
}

#[derive(Clone, Debug)]
pub struct ScriptResult {
    pub delta: StepDelta,
    pub outcomes: Vec<LineOutcome>,
    pub ok_count: usize,
    pub err_count: usize,
}

pub fn help_text() -> &'static str {
    "LEVEL \"2F\" elev=3600 [h=4000] | WALL p1=(0,0) p2=(12000,0) [h=3600] [t=200] [wt=ext|int|part|parapet] | \
DOOR host=1 d=1500 [w=900] [h=2100] | WINDOW host=1 d=3000 [w=1800] [h=1500] [sill=900] | \
COLUMN p=(0,0) [w=500] [d=500] [h=4000] | ROOM a=(0,0) b=(6000,4000) [name=\"Office\"] | \
DUCT from=(0,0,2800) to=(6000,0,2800) [w=600] [h=400] [sys=sa|ra|ea] | \
PIPE from=(0,0,2600) to=(6000,0,2600) [dn=50] [sys=hws|hwr|cw|hw|san|fire] | \
TRAY from=(0,0,3400) to=(6000,0,3400) [w=300] [h=100] | \
EQUIP type=ahu|fcu|fan|pump|chiller pos=(2000,1500) [tag=\"AHU-01\"] | \
TERMINAL pos=(6000,3000,2700) [size=600] [flow=600] [sys=sa|ra|ea] | \
SPRINKLER pos=(3000,3000,2700) | LIGHT pos=(3000,2000,2700) | PANEL pos=(500,500) [name=\"EP-1\"] | \
DIM a=(0,0) b=(6000,0) [off=800] | TEXT p=(0,0) s=\"Note\" | \
MOVE id=1 dx=500 dy=0 | RESIZE id=1 w=700 h=400 | SET id=1 mark=\"D-01\" note=\"...\" | \
ARRAY id=1 count=4 dx=2500 dy=0 | DELETE id=1 | AUTOROUTE [DUCT|PIPE|TRAY] | AUTOSIZE | \
SHAFT pos=(1000,1000) [levels=3] | TIE_IN [duct|pipe|tray] pos=(4000,2000,2800) [size=200] [clear=100] | \
SPOOL | PDFPLOT [title=\"Drawing\"] | EXPORT | CLEAR [level|all] | UNDO | REDO | HELP"
}

// ---------------------------------------------------------------------------
// Tokenizer & key=value parser
// ---------------------------------------------------------------------------

fn split_tokens(line: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut in_quote = false;
    let mut paren = 0i32;
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '"' => {
                in_quote = !in_quote;
                cur.push(c);
            }
            '(' if !in_quote => {
                paren += 1;
                cur.push(c);
            }
            ')' if !in_quote => {
                paren = (paren - 1).max(0);
                cur.push(c);
            }
            ' ' | '\t' | '\r' if !in_quote && paren == 0 => {
                if !cur.is_empty() {
                    out.push(std::mem::take(&mut cur));
                }
            }
            _ => cur.push(c),
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

fn unquote(s: &str) -> &str {
    s.trim().trim_matches('"')
}

fn parse_args(tokens: &[String]) -> (Vec<String>, BTreeMap<String, String>) {
    let mut pos = Vec::new();
    let mut kv = BTreeMap::new();
    for tok in tokens {
        if let Some(eq) = tok.find('=') {
            // Only treat as key=val if key is plain ASCII ident
            let k = tok[..eq].trim().to_ascii_lowercase();
            let v = unquote(&tok[eq + 1..]).to_string();
            if !k.is_empty() && k.chars().all(|ch| ch.is_ascii_alphanumeric() || ch == '_') {
                kv.insert(k, v);
                continue;
            }
        }
        pos.push(unquote(tok).to_string());
    }
    (pos, kv)
}

fn parse_f32(s: &str) -> Option<f32> {
    let v = s.trim().parse::<f32>().ok()?;
    if v.is_finite() { Some(v) } else { None }
}

fn parse_u64(s: &str) -> Option<u64> {
    s.trim().parse::<u64>().ok()
}

fn parse_bool_opt(s: &str) -> Option<bool> {
    match s.trim().to_ascii_lowercase().as_str() {
        "true" | "1" | "yes" | "on" => Some(true),
        "false" | "0" | "no" | "off" => Some(false),
        _ => None,
    }
}

fn parse_pt(s: &str) -> Option<(P2, Option<f32>)> {
    let inner = s.trim().trim_start_matches('(').trim_end_matches(')');
    let parts: Vec<&str> = inner.split(',').collect();
    if parts.len() < 2 || parts.len() > 3 {
        return None;
    }
    let x = parse_f32(parts[0])?;
    let y = parse_f32(parts[1])?;
    let z = if parts.len() == 3 { Some(parse_f32(parts[2])?) } else { None };
    Some((p2(x, y), z))
}

fn parse_duct_sys(s: &str) -> DuctSys {
    match s.to_ascii_lowercase().as_str() {
        "return" | "ra" | "ret" => DuctSys::Return,
        "exhaust" | "ea" | "exh" => DuctSys::Exhaust,
        _ => DuctSys::Supply,
    }
}

fn parse_pipe_sys(s: &str) -> PipeSys {
    match s.to_ascii_lowercase().as_str() {
        "hwr" | "hwreturn" | "return" => PipeSys::HwReturn,
        "cw" | "cold" | "coldwater" => PipeSys::ColdWater,
        "hw" | "hot" | "hotwater" => PipeSys::HotWater,
        "san" | "sanitary" | "drain" => PipeSys::Sanitary,
        "fire" | "fp" => PipeSys::Fire,
        _ => PipeSys::HwSupply,
    }
}

fn parse_wall_type(s: &str) -> WallType {
    match s.to_ascii_lowercase().as_str() {
        "ext" | "ext300" | "exterior" => WallType::Ext300,
        "part" | "part100" | "partition" => WallType::Part100,
        "parapet" => WallType::Parapet,
        _ => WallType::Int200,
    }
}

fn parse_equip_type(s: &str) -> EquipType {
    match s.to_ascii_lowercase().as_str() {
        "ahu" => EquipType::Ahu,
        "fan" | "ef" => EquipType::Fan,
        "pump" | "p" => EquipType::Pump,
        "chiller" | "ch" => EquipType::Chiller,
        _ => EquipType::Fcu,
    }
}

fn elem_fingerprint(e: &Element) -> String {
    serde_json::to_string(e).unwrap_or_default()
}

// ---------------------------------------------------------------------------
// Dry-run simulation (pure, never mutates caller's Project)
// ---------------------------------------------------------------------------

pub fn preview_script(orig: &Project, cur_level: usize, script: &str) -> ScriptPreview {
    let mut proj = orig.clone();
    if proj.levels.is_empty() {
        proj.levels.push(Level {
            name: "Level 1".into(),
            elev: 0.0,
            height: 4000.0,
        });
    }
    let mut active_level = cur_level.min(proj.levels.len() - 1);
    let mut outcomes = Vec::new();
    let mut ok_count = 0usize;
    let mut err_count = 0usize;
    let mut req_undo = 0usize;
    let mut req_redo = 0usize;
    let mut req_help = false;

    for (idx, raw_line) in script.lines().enumerate() {
        let line_no = idx + 1;
        let trimmed = raw_line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') || trimmed.starts_with("//") {
            continue;
        }
        let tokens = split_tokens(trimmed);
        if tokens.is_empty() {
            continue;
        }
        let cmd = tokens[0].to_ascii_uppercase();
        let (pos, kv) = parse_args(&tokens[1..]);

        match cmd.as_str() {
            "UNDO" => {
                req_undo += 1;
                ok_count += 1;
                outcomes.push(LineOutcome {
                    line_no,
                    raw: trimmed.into(),
                    ok: true,
                    message: "UNDO".into(),
                });
                continue;
            }
            "REDO" => {
                req_redo += 1;
                ok_count += 1;
                outcomes.push(LineOutcome {
                    line_no,
                    raw: trimmed.into(),
                    ok: true,
                    message: "REDO".into(),
                });
                continue;
            }
            "HELP" => {
                req_help = true;
                ok_count += 1;
                outcomes.push(LineOutcome {
                    line_no,
                    raw: trimmed.into(),
                    ok: true,
                    message: help_text().into(),
                });
                continue;
            }
            _ => {}
        }

        match exec_one(&mut proj, &mut active_level, &cmd, &pos, &kv) {
            Ok(msg) => {
                ok_count += 1;
                outcomes.push(LineOutcome {
                    line_no,
                    raw: trimmed.into(),
                    ok: true,
                    message: msg,
                });
            }
            Err(err) => {
                err_count += 1;
                outcomes.push(LineOutcome {
                    line_no,
                    raw: trimmed.into(),
                    ok: false,
                    message: err,
                });
            }
        }
    }

    let delta = compute_delta(orig, &proj);
    ScriptPreview {
        proj,
        delta,
        outcomes,
        ok_count,
        err_count,
        active_level,
        req_undo,
        req_redo,
        req_help,
    }
}

fn compute_delta(before: &Project, after: &Project) -> StepDelta {
    let mut b_map: BTreeMap<u64, String> = BTreeMap::new();
    for e in &before.elements {
        b_map.insert(e.id, elem_fingerprint(e));
    }
    let mut a_ids = BTreeSet::new();
    let mut delta = StepDelta::default();
    for e in &after.elements {
        a_ids.insert(e.id);
        match b_map.get(&e.id) {
            None => delta.added.push(e.id),
            Some(old_fp) => {
                if old_fp != &elem_fingerprint(e) {
                    delta.modified.push(e.id);
                }
            }
        }
    }
    for id in b_map.keys() {
        if !a_ids.contains(id) {
            delta.deleted.push(*id);
        }
    }
    delta
}

fn add_elem(proj: &mut Project, level: usize, kind: Kind, kv: &BTreeMap<String, String>) -> u64 {
    let id = proj.new_id();
    let mark = kv.get("mark").or_else(|| kv.get("tag")).cloned().unwrap_or_default();
    let note = kv.get("note").cloned().unwrap_or_default();
    proj.elements.push(Element { id, level, kind, mark, note });
    id
}

fn exec_one(
    proj: &mut Project,
    level: &mut usize,
    cmd: &str,
    pos: &[String],
    kv: &BTreeMap<String, String>,
) -> Result<String, String> {
    match cmd {
        "LEVEL" => {
            let name = kv.get("name").or_else(|| pos.first()).ok_or("LEVEL requires a name")?;
            if let Some(i) = proj.levels.iter().position(|l| l.name.eq_ignore_ascii_case(name)) {
                *level = i;
                if let Some(e) = kv.get("elev").and_then(|s| parse_f32(s)) {
                    proj.levels[i].elev = e;
                }
                if let Some(h) = kv.get("h").or_else(|| kv.get("height")).and_then(|s| parse_f32(s)) {
                    proj.levels[i].height = h.max(1000.0);
                }
                Ok(format!("level -> {name} (#{i})"))
            } else {
                let elev = kv.get("elev").and_then(|s| parse_f32(s)).unwrap_or_else(|| {
                    proj.levels.last().map(|l| l.elev + l.height).unwrap_or(0.0)
                });
                let height = kv.get("h").or_else(|| kv.get("height")).and_then(|s| parse_f32(s)).unwrap_or(4000.0).max(1000.0);
                proj.levels.push(Level { name: name.clone(), elev, height });
                *level = proj.levels.len() - 1;
                Ok(format!("created level {name} (#{level}) elev={elev}"))
            }
        }
        "WALL" => {
            let (a, _) = kv.get("p1").or_else(|| kv.get("from")).or_else(|| kv.get("a")).and_then(|s| parse_pt(s)).ok_or("WALL requires p1=(x,y)")?;
            let (b, _) = kv.get("p2").or_else(|| kv.get("to")).or_else(|| kv.get("b")).and_then(|s| parse_pt(s)).ok_or("WALL requires p2=(x,y)")?;
            let wt = kv.get("wt").map(|s| parse_wall_type(s)).unwrap_or(WallType::Int200);
            let t = kv.get("t").and_then(|s| parse_f32(s)).unwrap_or_else(|| wt.thickness()).max(50.0);
            let h = kv.get("h").and_then(|s| parse_f32(s)).unwrap_or(4000.0).max(100.0);
            let id = add_elem(proj, *level, Kind::Wall { a, b, t, h, wt }, kv);
            Ok(format!("WALL #{id}"))
        }
        "DOOR" => {
            let host = kv.get("host").and_then(|s| parse_u64(s)).ok_or("DOOR requires host=<id>")?;
            let d = kv.get("d").and_then(|s| parse_f32(s)).unwrap_or(1000.0);
            let w = kv.get("w").and_then(|s| parse_f32(s)).unwrap_or(900.0).max(300.0);
            let h = kv.get("h").and_then(|s| parse_f32(s)).unwrap_or(2100.0).max(500.0);
            let flip = kv.get("flip").is_some_and(|s| s.eq_ignore_ascii_case("true") || s == "1");
            let id = add_elem(proj, *level, Kind::Door { host, d, w, h, flip }, kv);
            Ok(format!("DOOR #{id}"))
        }
        "WINDOW" | "WIN" => {
            let host = kv.get("host").and_then(|s| parse_u64(s)).ok_or("WINDOW requires host=<id>")?;
            let d = kv.get("d").and_then(|s| parse_f32(s)).unwrap_or(1000.0);
            let w = kv.get("w").and_then(|s| parse_f32(s)).unwrap_or(1800.0).max(300.0);
            let h = kv.get("h").and_then(|s| parse_f32(s)).unwrap_or(1500.0).max(300.0);
            let sill = kv.get("sill").and_then(|s| parse_f32(s)).unwrap_or(900.0).max(0.0);
            let id = add_elem(proj, *level, Kind::Window { host, d, w, h, sill }, kv);
            Ok(format!("WINDOW #{id}"))
        }
        "COLUMN" | "COL" => {
            let (p, _) = kv.get("p").or_else(|| kv.get("pos")).and_then(|s| parse_pt(s)).ok_or("COLUMN requires p=(x,y)")?;
            let w = kv.get("w").and_then(|s| parse_f32(s)).unwrap_or(500.0).max(100.0);
            let d = kv.get("d").and_then(|s| parse_f32(s)).unwrap_or(w).max(100.0);
            let h = kv.get("h").and_then(|s| parse_f32(s)).unwrap_or(4000.0).max(500.0);
            let id = add_elem(proj, *level, Kind::Column { p, w, d, h }, kv);
            Ok(format!("COLUMN #{id}"))
        }
        "ROOM" => {
            let (a, _) = kv.get("a").or_else(|| kv.get("p1")).and_then(|s| parse_pt(s)).ok_or("ROOM requires a=(x,y)")?;
            let (b, _) = kv.get("b").or_else(|| kv.get("p2")).and_then(|s| parse_pt(s)).ok_or("ROOM requires b=(x,y)")?;
            let name = kv.get("name").cloned().unwrap_or_else(|| "Room".into());
            let num = kv.get("num").cloned().unwrap_or_default();
            let id = add_elem(proj, *level, Kind::Room { a, b, name, num }, kv);
            Ok(format!("ROOM #{id}"))
        }
        "GRID" => {
            let (a, _) = kv.get("a").or_else(|| kv.get("p1")).and_then(|s| parse_pt(s)).ok_or("GRID requires a=(x,y)")?;
            let (b, _) = kv.get("b").or_else(|| kv.get("p2")).and_then(|s| parse_pt(s)).ok_or("GRID requires b=(x,y)")?;
            let label = kv.get("label").cloned().unwrap_or_else(|| "1".into());
            let id = add_elem(proj, *level, Kind::Grid { a, b, label }, kv);
            Ok(format!("GRID #{id}"))
        }
        "DUCT" => {
            let (a, za) = kv.get("from").or_else(|| kv.get("a")).or_else(|| kv.get("p1")).and_then(|s| parse_pt(s)).ok_or("DUCT requires from=(x,y[,z])")?;
            let (b, zb) = kv.get("to").or_else(|| kv.get("b")).or_else(|| kv.get("p2")).and_then(|s| parse_pt(s)).ok_or("DUCT requires to=(x,y[,z])")?;
            let w = kv.get("w").and_then(|s| parse_f32(s)).unwrap_or(400.0).max(50.0);
            let h = kv.get("h").and_then(|s| parse_f32(s)).unwrap_or(300.0).max(50.0);
            let z = kv.get("z").and_then(|s| parse_f32(s)).or(za).or(zb).unwrap_or(2950.0);
            let sys = kv.get("sys").map(|s| parse_duct_sys(s)).unwrap_or(DuctSys::Supply);
            let id = add_elem(proj, *level, Kind::Duct { a, b, w, h, z, sys }, kv);
            Ok(format!("DUCT #{id}"))
        }
        "PIPE" => {
            let (a, za) = kv.get("from").or_else(|| kv.get("a")).or_else(|| kv.get("p1")).and_then(|s| parse_pt(s)).ok_or("PIPE requires from=(x,y[,z])")?;
            let (b, zb) = kv.get("to").or_else(|| kv.get("b")).or_else(|| kv.get("p2")).and_then(|s| parse_pt(s)).ok_or("PIPE requires to=(x,y[,z])")?;
            let dia = kv.get("dn").or_else(|| kv.get("dia")).and_then(|s| parse_f32(s)).unwrap_or(50.0).max(10.0);
            let z = kv.get("z").and_then(|s| parse_f32(s)).or(za).or(zb).unwrap_or(3200.0);
            let sys = kv.get("sys").map(|s| parse_pipe_sys(s)).unwrap_or(PipeSys::HwSupply);
            let id = add_elem(proj, *level, Kind::Pipe { a, b, dia, z, sys }, kv);
            Ok(format!("PIPE #{id}"))
        }
        "TRAY" => {
            let (a, za) = kv.get("from").or_else(|| kv.get("a")).or_else(|| kv.get("p1")).and_then(|s| parse_pt(s)).ok_or("TRAY requires from=(x,y[,z])")?;
            let (b, zb) = kv.get("to").or_else(|| kv.get("b")).or_else(|| kv.get("p2")).and_then(|s| parse_pt(s)).ok_or("TRAY requires to=(x,y[,z])")?;
            let w = kv.get("w").and_then(|s| parse_f32(s)).unwrap_or(300.0).max(50.0);
            let h = kv.get("h").and_then(|s| parse_f32(s)).unwrap_or(100.0).max(20.0);
            let z = kv.get("z").and_then(|s| parse_f32(s)).or(za).or(zb).unwrap_or(3600.0);
            let id = add_elem(proj, *level, Kind::Tray { a, b, w, h, z }, kv);
            Ok(format!("TRAY #{id}"))
        }
        "EQUIP" => {
            let (p, _) = kv.get("pos").or_else(|| kv.get("p")).and_then(|s| parse_pt(s)).ok_or("EQUIP requires pos=(x,y)")?;
            let et = kv.get("type").map(|s| parse_equip_type(s)).unwrap_or(EquipType::Fcu);
            let (dw, dd, dh) = et.size();
            let w = kv.get("w").and_then(|s| parse_f32(s)).unwrap_or(dw).max(100.0);
            let d = kv.get("d").and_then(|s| parse_f32(s)).unwrap_or(dd).max(100.0);
            let h = kv.get("h").and_then(|s| parse_f32(s)).unwrap_or(dh).max(100.0);
            let rot = kv.get("rot").and_then(|s| parse_f32(s)).unwrap_or(0.0).to_radians();
            let name = kv.get("tag").or_else(|| kv.get("name")).cloned().unwrap_or_else(|| et.prefix().into());
            let id = add_elem(proj, *level, Kind::Equip { p, w, d, h, rot, et, name }, kv);
            Ok(format!("EQUIP #{id}"))
        }
        "TERMINAL" | "AT" => {
            let (p, zp) = kv.get("pos").or_else(|| kv.get("p")).and_then(|s| parse_pt(s)).ok_or("TERMINAL requires pos=(x,y[,z])")?;
            let size = kv.get("size").and_then(|s| parse_f32(s)).unwrap_or(600.0).max(100.0);
            let flow = kv.get("flow").or_else(|| kv.get("flow_cmh")).and_then(|s| parse_f32(s)).unwrap_or(450.0).max(0.0);
            let z = kv.get("z").and_then(|s| parse_f32(s)).or(zp).unwrap_or(2700.0);
            let sys = kv.get("sys").map(|s| parse_duct_sys(s)).unwrap_or(DuctSys::Supply);
            let id = add_elem(proj, *level, Kind::Terminal { p, size, flow, z, sys }, kv);
            Ok(format!("TERMINAL #{id}"))
        }
        "SPRINKLER" | "SP" => {
            let (p, zp) = kv.get("pos").or_else(|| kv.get("p")).and_then(|s| parse_pt(s)).ok_or("SPRINKLER requires pos=(x,y[,z])")?;
            let z = kv.get("z").and_then(|s| parse_f32(s)).or(zp).unwrap_or(2700.0);
            let id = add_elem(proj, *level, Kind::Sprinkler { p, z }, kv);
            Ok(format!("SPRINKLER #{id}"))
        }
        "LIGHT" => {
            let (p, zp) = kv.get("pos").or_else(|| kv.get("p")).and_then(|s| parse_pt(s)).ok_or("LIGHT requires pos=(x,y[,z])")?;
            let w = kv.get("w").and_then(|s| parse_f32(s)).unwrap_or(1200.0).max(100.0);
            let d = kv.get("d").and_then(|s| parse_f32(s)).unwrap_or(300.0).max(50.0);
            let z = kv.get("z").and_then(|s| parse_f32(s)).or(zp).unwrap_or(2700.0);
            let rot = kv.get("rot").and_then(|s| parse_f32(s)).unwrap_or(0.0).to_radians();
            let id = add_elem(proj, *level, Kind::Light { p, w, d, z, rot }, kv);
            Ok(format!("LIGHT #{id}"))
        }
        "PANEL" => {
            let (p, _) = kv.get("pos").or_else(|| kv.get("p")).and_then(|s| parse_pt(s)).ok_or("PANEL requires pos=(x,y)")?;
            let w = kv.get("w").and_then(|s| parse_f32(s)).unwrap_or(800.0).max(100.0);
            let d = kv.get("d").and_then(|s| parse_f32(s)).unwrap_or(300.0).max(100.0);
            let h = kv.get("h").and_then(|s| parse_f32(s)).unwrap_or(1800.0).max(200.0);
            let rot = kv.get("rot").and_then(|s| parse_f32(s)).unwrap_or(0.0).to_radians();
            let name = kv.get("name").or_else(|| kv.get("tag")).cloned().unwrap_or_else(|| "EP-1".into());
            let id = add_elem(proj, *level, Kind::Panel { p, w, d, h, rot, name }, kv);
            Ok(format!("PANEL #{id}"))
        }
        "DIM" => {
            let (a, _) = kv.get("a").or_else(|| kv.get("p1")).and_then(|s| parse_pt(s)).ok_or("DIM requires a=(x,y)")?;
            let (b, _) = kv.get("b").or_else(|| kv.get("p2")).and_then(|s| parse_pt(s)).ok_or("DIM requires b=(x,y)")?;
            let off = kv.get("off").and_then(|s| parse_f32(s)).unwrap_or(800.0);
            let id = add_elem(proj, *level, Kind::Dim { a, b, off }, kv);
            Ok(format!("DIM #{id}"))
        }
        "TEXT" => {
            let (p, _) = kv.get("p").or_else(|| kv.get("pos")).and_then(|s| parse_pt(s)).ok_or("TEXT requires p=(x,y)")?;
            let s = kv.get("s").or_else(|| kv.get("text")).cloned().unwrap_or_default();
            let size = kv.get("size").and_then(|v| parse_f32(v)).unwrap_or(3.0).max(1.0);
            let id = add_elem(proj, *level, Kind::Text { p, s, size }, kv);
            Ok(format!("TEXT #{id}"))
        }
        "MOVE" => {
            let id = kv.get("id").and_then(|s| parse_u64(s)).ok_or("MOVE requires id=<id>")?;
            let dx = kv.get("dx").and_then(|s| parse_f32(s)).unwrap_or(0.0);
            let dy = kv.get("dy").and_then(|s| parse_f32(s)).unwrap_or(0.0);
            let el = proj.elements.iter_mut().find(|e| e.id == id).ok_or_else(|| format!("element #{id} not found"))?;
            el.translate(p2(dx, dy));
            Ok(format!("MOVE #{id} ({dx}, {dy})"))
        }
        "RESIZE" | "SET" => {
            let id = kv.get("id").and_then(|s| parse_u64(s)).ok_or("RESIZE/SET requires id=<id>")?;
            let el = proj.elements.iter_mut().find(|e| e.id == id).ok_or_else(|| format!("element #{id} not found"))?;
            if let Some(m) = kv.get("mark").or_else(|| kv.get("tag")) {
                el.mark = m.clone();
            }
            if let Some(n) = kv.get("note") {
                el.note = n.clone();
            }
            let w = kv.get("w").and_then(|s| parse_f32(s));
            let h = kv.get("h").and_then(|s| parse_f32(s));
            let d = kv.get("d").and_then(|s| parse_f32(s));
            let t = kv.get("t").and_then(|s| parse_f32(s));
            let z = kv.get("z").and_then(|s| parse_f32(s));
            let dn = kv.get("dn").or_else(|| kv.get("dia")).and_then(|s| parse_f32(s));
            let size = kv.get("size").and_then(|s| parse_f32(s));
            let flow = kv.get("flow").or_else(|| kv.get("flow_cmh")).and_then(|s| parse_f32(s));
            match &mut el.kind {
                Kind::Wall { t: wt, h: wh, .. } => {
                    if let Some(v) = t { *wt = v.max(50.0); }
                    if let Some(v) = h { *wh = v.max(100.0); }
                }
                Kind::Duct { w: dw, h: dh, z: dz, .. } => {
                    if let Some(v) = w { *dw = v.max(50.0); }
                    if let Some(v) = h { *dh = v.max(50.0); }
                    if let Some(v) = z { *dz = v; }
                }
                Kind::Pipe { dia, z: pz, .. } => {
                    if let Some(v) = dn { *dia = v.max(10.0); }
                    if let Some(v) = z { *pz = v; }
                }
                Kind::Tray { w: tw, h: th, z: tz, .. } => {
                    if let Some(v) = w { *tw = v.max(50.0); }
                    if let Some(v) = h { *th = v.max(20.0); }
                    if let Some(v) = z { *tz = v; }
                }
                Kind::Column { w: cw, d: cd, h: ch, .. } => {
                    if let Some(v) = w { *cw = v.max(100.0); }
                    if let Some(v) = d { *cd = v.max(100.0); }
                    if let Some(v) = h { *ch = v.max(500.0); }
                }
                Kind::Equip { w: ew, d: ed, h: eh, .. } => {
                    if let Some(v) = w { *ew = v.max(100.0); }
                    if let Some(v) = d { *ed = v.max(100.0); }
                    if let Some(v) = h { *eh = v.max(100.0); }
                }
                Kind::Terminal { size: ts, flow: tf, z: tz, .. } => {
                    if let Some(v) = size { *ts = v.max(100.0); }
                    if let Some(v) = flow { *tf = v.max(0.0); }
                    if let Some(v) = z { *tz = v; }
                }
                _ => {}
            }
            Ok(format!("{cmd} #{id}"))
        }
        "ARRAY" => {
            let id = kv.get("id").and_then(|s| parse_u64(s)).ok_or("ARRAY requires id=<id>")?;
            let count = kv.get("count").and_then(|s| parse_u64(s)).unwrap_or(2).clamp(1, 100) as usize;
            let dx = kv.get("dx").and_then(|s| parse_f32(s)).unwrap_or(1000.0);
            let dy = kv.get("dy").and_then(|s| parse_f32(s)).unwrap_or(0.0);
            let src = proj.elements.iter().find(|e| e.id == id).cloned().ok_or_else(|| format!("element #{id} not found"))?;
            for i in 1..count {
                let mut copy = src.clone();
                copy.id = proj.new_id();
                copy.translate(p2(dx * i as f32, dy * i as f32));
                proj.elements.push(copy);
            }
            Ok(format!("ARRAY #{id} x{count}"))
        }
        "DELETE" | "DEL" => {
            let id = kv.get("id").and_then(|s| parse_u64(s)).ok_or("DELETE requires id=<id>")?;
            let before = proj.elements.len();
            proj.elements.retain(|e| e.id != id);
            if proj.elements.len() == before {
                Err(format!("element #{id} not found"))
            } else {
                Ok(format!("DELETE #{id}"))
            }
        }
        "AUTOROUTE" => {
            let kind_str = pos.first().map(|s| s.to_ascii_uppercase()).unwrap_or_else(|| "DUCT".into());
            match kind_str.as_str() {
                "PIPE" => {
                    let z = kv.get("z").and_then(|s| parse_f32(s)).unwrap_or(3200.0);
                    let n = crate::autoroute::autoroute_level_pipes(proj, *level, z);
                    Ok(format!("AUTOROUTE PIPE created {n} pipes"))
                }
                "TRAY" => {
                    let z = kv.get("z").and_then(|s| parse_f32(s)).unwrap_or(3600.0);
                    let n = crate::autoroute::autoroute_level_trays(proj, *level, z);
                    Ok(format!("AUTOROUTE TRAY created {n} trays"))
                }
                _ => {
                    let z = kv.get("z").and_then(|s| parse_f32(s)).unwrap_or(2950.0);
                    let n = crate::autoroute::autoroute_level_ducts(proj, *level, z);
                    Ok(format!("AUTOROUTE DUCT created {n} ducts"))
                }
            }
        }
        "AUTOSIZE" => {
            let af = crate::airflow::compute(proj, &crate::airflow::Limits::default());
            let mut resized = 0usize;
            for d in &af.ducts {
                if let Some((sw, sh)) = d.suggest {
                    if let Some(el) = proj.elements.iter_mut().find(|e| e.id == d.id) {
                        if let Kind::Duct { w, h, .. } = &mut el.kind {
                            if (*w - sw).abs() > 1.0 || (*h - sh).abs() > 1.0 {
                                *w = sw;
                                *h = sh;
                                resized += 1;
                            }
                        }
                    }
                }
            }
            Ok(format!("AUTOSIZE resized {resized} ducts"))
        }
        "SHAFT" | "MULTI_STORY_SHAFT" => {
            let (p, _) = kv
                .get("pos")
                .or_else(|| kv.get("p"))
                .and_then(|s| parse_pt(s))
                .unwrap_or((p2(1000.0, 1000.0), None));
            let levels = kv
                .get("levels")
                .and_then(|s| s.parse::<usize>().ok())
                .unwrap_or_else(|| proj.levels.len().max(1));
            let msg = crate::autobim::macro_multi_story_shaft(proj, levels, p.x, p.y)?;
            Ok(msg)
        }
        "TIE_IN" => {
            let kind_str = pos
                .first()
                .map(|s| s.to_ascii_lowercase())
                .or_else(|| kv.get("kind").map(|s| s.to_ascii_lowercase()))
                .unwrap_or_else(|| "pipe".into());
            let kind = match kind_str.as_str() {
                "duct" | "hvac" => crate::autoroute::TieInKind::Duct,
                "tray" | "elec" => crate::autoroute::TieInKind::Tray,
                _ => crate::autoroute::TieInKind::Pipe,
            };
            let (p, pz) = kv
                .get("pos")
                .or_else(|| kv.get("p"))
                .and_then(|s| parse_pt(s))
                .ok_or("TIE_IN requires pos=(x,y[,z])")?;
            let elev_mm = kv.get("z").or_else(|| kv.get("elev")).and_then(|s| parse_f32(s)).or(pz).unwrap_or(2800.0);
            let size_mm = kv.get("size").or_else(|| kv.get("dn")).and_then(|s| parse_f32(s)).unwrap_or(150.0);
            let clearance_mm = kv.get("clear").or_else(|| kv.get("clearance")).and_then(|s| parse_f32(s)).unwrap_or(100.0);
            let name = kv.get("name").cloned().unwrap_or_else(|| "TIE-IN-1".into());
            let target = crate::autoroute::TieInPoint {
                name,
                kind,
                level: *level,
                x_mm: p.x,
                y_mm: p.y,
                elev_mm,
                size_mm,
            };
            let n = crate::autoroute::route_tie_in(proj, &target, &[], clearance_mm)?;
            Ok(format!("TIE_IN routed {n} segments to ({:.0},{:.0},{:.0})", p.x, p.y, elev_mm))
        }
        "SPOOL" => {
            let report = crate::fabspool::analyze_fab_spools(proj);
            Ok(format!(
                "SPOOL duct={} pipe={} fittings={} fd={} seismic={}t/{}l",
                report.duct_spools,
                report.pipe_spools,
                report.fittings_count,
                report.fire_dampers_fd,
                report.seismic_braces_transverse,
                report.seismic_braces_longitudinal
            ))
        }
        "PDFPLOT" => {
            let has_ext = kv.contains_key("sections")
                || kv.contains_key("mech_detail")
                || kv.contains_key("spool_iso")
                || kv.contains_key("text_mode");
            if has_ext {
                let mut opts = crate::pdfplot::PdfPlotExtOptions::default();
                if let Some(title) = kv.get("title") {
                    opts.project_name = title.clone();
                }
                if let Some(v) = kv.get("sections").and_then(|s| parse_bool_opt(s)) {
                    opts.include_sections = v;
                }
                if let Some(v) = kv.get("mech_detail").and_then(|s| parse_bool_opt(s)) {
                    opts.include_mech_detail = v;
                }
                if let Some(v) = kv.get("spool_iso").and_then(|s| parse_bool_opt(s)) {
                    opts.include_spool_iso = v;
                }
                if let Some(mode) = kv.get("text_mode") {
                    opts.text_mode = match mode.to_ascii_lowercase().as_str() {
                        "ascii" | "base14" => crate::pdfplot::PdfTextMode::Base14Ascii,
                        _ => crate::pdfplot::PdfTextMode::VectorHangulOutline,
                    };
                }
                let bytes = crate::pdfplot::export_project_pdf_ext(proj, &opts);
                let pages = crate::pdfplot::count_pdf_pages(&bytes);
                Ok(format!("PDFPLOT generated {pages} pages ({} bytes)", bytes.len()))
            } else {
                let mut cfg = crate::pdfplot::PdfPlotConfig::default();
                if let Some(title) = kv.get("title") {
                    cfg.project_title = title.clone();
                }
                let bytes = crate::pdfplot::export_project_pdf(proj, &cfg);
                let pages = crate::pdfplot::count_pdf_pages(&bytes);
                Ok(format!("PDFPLOT generated {pages} pages ({} bytes)", bytes.len()))
            }
        }
        "HVACLOAD" => {
            let s = crate::hvacload::summarize_hvac_loads(proj);
            Ok(format!(
                "HVACLOAD {} rooms: cooling {:.1} kW, heating {:.1} kW, supply {:.0} CMH, CHW {:.1} LPM",
                s.rooms.len(),
                s.total_cooling_kw,
                s.total_heating_kw,
                s.total_supply_cmh,
                s.total_chw_lpm
            ))
        }
        "CARBON" => {
            let c = crate::hvacload::compute_embodied_carbon(proj);
            Ok(format!(
                "CARBON {:.1} kgCO2e ({:.2} tCO2e)",
                c.total_co2e_kg,
                c.total_tco2e
            ))
        }
        "TABCSV" => {
            let checks = crate::hvacload::evaluate_mech_law_checks(proj);
            let passed = checks.iter().filter(|r| r.passed).count();
            let csv = crate::hvacload::export_tab_balancing_csv(proj);
            Ok(format!(
                "TABCSV {}/{} law checks ok ({} bytes)",
                passed,
                checks.len(),
                csv.len()
            ))
        }
        "KECPANEL" => {
            let rep = crate::kecpanel::evaluate_kec_panels(proj, crate::kecpanel::KecSupplyMode::LowVoltage);
            Ok(format!(
                "KECPANEL {} panels, demand {:.1} kW, violations {}, ok={}",
                rep.panels.len(),
                rep.total_demand_kw,
                rep.violation_count,
                rep.all_kec_ok
            ))
        }
        "NFPC" => {
            let src = kv.get("source_mpa").and_then(|s| parse_f32(s)).unwrap_or(0.45);
            let rep = crate::nfpc::evaluate_project_nfpc103(proj, src);
            Ok(format!(
                "NFPC {} heads, end {:.3} MPa / {:.1} LPM, violations {}, pass={}",
                rep.total_sprinklers,
                rep.critical_check.end_pressure_mpa,
                rep.critical_check.end_flow_lpm,
                rep.schedule_violations.len(),
                rep.all_pass
            ))
        }
        "HUNTER" => {
            let san = crate::nfpc::evaluate_project_sanitary_units(proj);
            Ok(format!(
                "HUNTER FU {:.1}, DFU {:.1}, supply {:.1} LPM, DN{:.0}",
                san.total_supply_fu,
                san.total_drain_dfu,
                san.simultaneous_flow_lpm,
                san.recommended_main_supply_dn_mm
            ))
        }
        "COBIE" => {
            let name = kv.get("title").map(|s| s.as_str()).unwrap_or(&proj.name);
            let (sum, json) = crate::openbim::export_cobie24_json(proj, name);
            Ok(format!(
                "COBIE 8 sheets, {} spaces, {} types, {} components ({} bytes)",
                sum.space_count,
                sum.type_count,
                sum.component_count,
                json.len()
            ))
        }
        "EXPORT" => {
            let scope_lv = if pos.first().is_some_and(|s| s.eq_ignore_ascii_case("all")) {
                None
            } else {
                Some(*level)
            };
            let s = export_planscript(proj, scope_lv);
            let lines = s.lines().filter(|l| !l.trim().is_empty() && !l.trim().starts_with('#')).count();
            Ok(format!("EXPORT {lines} commands"))
        }
        "ROUTE" => {
            let (a, za) = kv.get("from").or_else(|| kv.get("a")).and_then(|s| parse_pt(s)).ok_or("ROUTE requires from=(x,y[,z])")?;
            let (b, zb) = kv.get("to").or_else(|| kv.get("b")).and_then(|s| parse_pt(s)).ok_or("ROUTE requires to=(x,y[,z])")?;
            let z = kv.get("z").and_then(|s| parse_f32(s)).or(za).or(zb).unwrap_or(2950.0);
            let segs = crate::autoroute::route_orthogonal(proj, *level, a, b);
            let kind_str = pos.first().map(|s| s.to_ascii_uppercase()).unwrap_or_else(|| "DUCT".into());
            for (p0, p1) in &segs {
                if kind_str == "PIPE" {
                    let dia = kv.get("dn").or_else(|| kv.get("dia")).and_then(|s| parse_f32(s)).unwrap_or(50.0).max(10.0);
                    let sys = kv.get("sys").map(|s| parse_pipe_sys(s)).unwrap_or(PipeSys::HwSupply);
                    add_elem(proj, *level, Kind::Pipe { a: *p0, b: *p1, dia, z, sys }, kv);
                } else {
                    let w = kv.get("w").and_then(|s| parse_f32(s)).unwrap_or(400.0).max(50.0);
                    let h = kv.get("h").and_then(|s| parse_f32(s)).unwrap_or(300.0).max(50.0);
                    let sys = kv.get("sys").map(|s| parse_duct_sys(s)).unwrap_or(DuctSys::Supply);
                    add_elem(proj, *level, Kind::Duct { a: *p0, b: *p1, w, h, z, sys }, kv);
                }
            }
            Ok(format!("ROUTE {kind_str} created {} segments", segs.len()))
        }
        "CLEAR" => {
            let scope = pos.first().map(|s| s.to_ascii_lowercase()).unwrap_or_else(|| "level".into());
            if scope == "all" {
                proj.elements.clear();
                Ok("CLEAR all".into())
            } else {
                let lv = *level;
                proj.elements.retain(|e| e.level != lv);
                Ok(format!("CLEAR level {lv}"))
            }
        }
        "CROSSING" => {
            let scope_lv = if pos.first().is_some_and(|s| s.eq_ignore_ascii_case("all")) {
                None
            } else {
                Some(*level)
            };
            let clearance = kv.get("clearance").and_then(|s| parse_f32(s)).unwrap_or(150.0);
            let res = crate::mepeng::auto_resolve_crossings(proj, scope_lv, clearance);
            Ok(format!("CROSSING resolved={} created={}", res.resolved_count, res.created_ids.len()))
        }
        "RISER" => {
            let (pt, _) = kv.get("at").or_else(|| pos.first().map(|s| s)).and_then(|s| parse_pt(s)).ok_or("RISER requires at=(x,y)")?;
            let to_lv = kv.get("to").and_then(|s| s.parse::<usize>().ok()).unwrap_or(*level + 1);
            let kind_str = kv.get("kind").map(|s| s.to_ascii_uppercase()).unwrap_or_else(|| "PIPE".into());
            let rkind = match kind_str.as_str() {
                "DUCT" => crate::mepeng::RiserKind::DuctSupply,
                "TRAY" => crate::mepeng::RiserKind::Tray,
                _ => crate::mepeng::RiserKind::Pipe(PipeSys::HwSupply),
            };
            let created = crate::mepeng::create_vertical_riser(proj, rkind, pt.x, pt.y, *level, to_lv);
            Ok(format!("RISER created={}", created.len()))
        }
        "BWO" => {
            let margin = kv.get("margin").and_then(|s| parse_f32(s)).unwrap_or(50.0);
            let ops = crate::mepeng::detect_bwo_openings(proj, margin);
            Ok(format!("BWO openings={}", ops.len()))
        }
        "HYDRONICS" => {
            let cfg = crate::mepeng::HydronicConfig::default();
            let rep = crate::mepeng::analyze_hydronics(proj, &cfg);
            let apply = pos.first().is_some_and(|s| s.eq_ignore_ascii_case("apply"))
                || pos.iter().any(|s| s.eq_ignore_ascii_case("pipe"));
            let changed = if apply {
                crate::mepeng::apply_recommended_pipe_sizes(proj, &rep)
            } else {
                0
            };
            if kv.get("index_run").and_then(|s| parse_bool_opt(s)).unwrap_or(false) {
                let crit = crate::mepeng::analyze_critical_index_runs(proj, &cfg);
                Ok(format!(
                    "HYDRONICS pipes={} resized={} max_tdh_m={:.2} bv_picv={}",
                    rep.rows.len(),
                    changed,
                    crit.max_tdh_m,
                    crit.balancing_valves.len()
                ))
            } else {
                Ok(format!("HYDRONICS pipes={} resized={}", rep.rows.len(), changed))
            }
        }
        "AIRFLOW" => {
            let esp = kv.get("esp").and_then(|s| parse_bool_opt(s)).unwrap_or(false);
            if esp {
                let rep = crate::airflow::analyze_duct_esp_and_nc(proj);
                Ok(format!(
                    "AIRFLOW esp_pa={:.1} peak_nc={:.1} nc_warn={}",
                    rep.required_esp_pa,
                    rep.peak_nc,
                    rep.nc_warning_count
                ))
            } else {
                let af = crate::airflow::compute(proj, &crate::airflow::Limits::default());
                let warn = af.ducts.iter().filter(|d| matches!(d.state, crate::airflow::State::Slow | crate::airflow::State::NoAir)).count();
                let fail = af.ducts.iter().filter(|d| matches!(d.state, crate::airflow::State::Fast | crate::airflow::State::Lossy)).count();
                Ok(format!("AIRFLOW ducts={} warn={warn} fail={fail}", af.ducts.len()))
            }
        }
        "TRAYCHECK" => {
            let cfg = crate::mepeng::TrayConfig::default();
            let rep = crate::mepeng::analyze_cable_trays(proj, &cfg);
            let fails = rep.rows.iter().filter(|r| matches!(r.fill_status, crate::mepeng::CheckStatus::Over)).count();
            Ok(format!("TRAYCHECK trays={} fail={}", rep.rows.len(), fails))
        }
        "ZONE_FLOOR" => {
            let lvl = kv.get("level").and_then(|s| s.parse::<usize>().ok()).unwrap_or(0);
            let w = kv.get("w").or_else(|| kv.get("width")).and_then(|s| parse_f32(s)).unwrap_or(24_000.0);
            let d = kv.get("d").or_else(|| kv.get("depth")).and_then(|s| parse_f32(s)).unwrap_or(16_000.0);
            let rx = kv.get("rooms_x").or_else(|| kv.get("rx")).and_then(|s| s.parse::<usize>().ok()).unwrap_or(3);
            let ry = kv.get("rooms_y").or_else(|| kv.get("ry")).and_then(|s| s.parse::<usize>().ok()).unwrap_or(2);
            let corr = kv.get("corridor").and_then(|s| parse_f32(s)).unwrap_or(2_400.0);
            crate::autobim::macro_zone_floor(proj, lvl, w, d, rx, ry, corr)
        }
        "AUTO_TERMINALS" => {
            let lvl = kv.get("level").and_then(|s| s.parse::<usize>().ok()).unwrap_or(0);
            let spacing = kv.get("spacing").and_then(|s| parse_f32(s)).unwrap_or(3_600.0);
            let cfm = kv.get("cfm").and_then(|s| parse_f32(s)).unwrap_or(250.0);
            crate::autobim::macro_auto_terminals(proj, lvl, spacing, cfm)
        }
        "AUTO_MEP_SYSTEM" => {
            let lvl = kv.get("level").and_then(|s| s.parse::<usize>().ok()).unwrap_or(0);
            let duct = kv.get("duct").map(|s| s != "false" && s != "0").unwrap_or(true);
            let pipe = kv.get("pipe").map(|s| s != "false" && s != "0").unwrap_or(true);
            let tray = kv.get("tray").map(|s| s != "false" && s != "0").unwrap_or(true);
            crate::autobim::macro_auto_mep_system(proj, lvl, duct, pipe, tray)
        }
        "AUTO_SLEEVES" => {
            let lvl = kv.get("level").and_then(|s| s.parse::<usize>().ok());
            crate::autobim::macro_auto_sleeves(proj, lvl)
        }
        "BIMCHECK" => {
            let cfg = crate::bimcheck::BimCheckConfig::default();
            let card = crate::bimcheck::evaluate_bim_gates(proj, &cfg);
            Ok(format!(
                "BIMCHECK score={:.1} grade={} passed={} defects={}",
                card.total_score,
                card.grade,
                card.all_passed,
                card.defects.len()
            ))
        }
        _ => Err(format!("unknown command: {cmd}")),
    }
}

// ---------------------------------------------------------------------------
// Bidirectional Model -> PlanScript serializer
// ---------------------------------------------------------------------------

/// Format a single element `Kind` as a `PlanScript` command line.
pub fn format_element_kind(kind: &Kind, mark: &str) -> String {
    let mark_arg = if mark.is_empty() {
        String::new()
    } else {
        format!(" mark=\"{mark}\"")
    };
    match kind {
        Kind::Wall { a, b, t, h, wt } => {
            let wt_s = match wt {
                WallType::Ext300 => "ext",
                WallType::Part100 => "part",
                WallType::Parapet => "parapet",
                WallType::Int200 => "int",
            };
            format!("WALL p1=({:.0},{:.0}) p2=({:.0},{:.0}) t={:.0} h={:.0} wt={wt_s}{mark_arg}", a.x, a.y, b.x, b.y, t, h)
        }
        Kind::Door { host, d, w, h, flip } => {
            format!("DOOR host={host} d={d:.0} w={w:.0} h={h:.0} flip={flip}{mark_arg}")
        }
        Kind::Window { host, d, w, h, sill } => {
            format!("WINDOW host={host} d={d:.0} w={w:.0} h={h:.0} sill={sill:.0}{mark_arg}")
        }
        Kind::Column { p, w, d, h } => {
            format!("COLUMN p=({:.0},{:.0}) w={w:.0} d={d:.0} h={h:.0}{mark_arg}", p.x, p.y)
        }
        Kind::Room { a, b, name, .. } => {
            format!("ROOM a=({:.0},{:.0}) b=({:.0},{:.0}) name=\"{name}\"{mark_arg}", a.x, a.y, b.x, b.y)
        }
        Kind::Grid { a, b, label } => {
            format!("GRID a=({:.0},{:.0}) b=({:.0},{:.0}) label=\"{label}\"{mark_arg}", a.x, a.y, b.x, b.y)
        }
        Kind::Duct { a, b, w, h, z, sys } => {
            let sys_s = match sys {
                DuctSys::Supply => "sa",
                DuctSys::Return => "ra",
                DuctSys::Exhaust => "ea",
            };
            format!("DUCT from=({:.0},{:.0},{z:.0}) to=({:.0},{:.0},{z:.0}) w={w:.0} h={h:.0} sys={sys_s}{mark_arg}", a.x, a.y, b.x, b.y)
        }
        Kind::Pipe { a, b, dia, z, sys } => {
            let sys_s = match sys {
                PipeSys::HwSupply => "hws",
                PipeSys::HwReturn => "hwr",
                PipeSys::ColdWater => "cw",
                PipeSys::HotWater => "hw",
                PipeSys::Sanitary => "san",
                PipeSys::Fire => "fire",
            };
            format!("PIPE from=({:.0},{:.0},{z:.0}) to=({:.0},{:.0},{z:.0}) dn={dia:.0} sys={sys_s}{mark_arg}", a.x, a.y, b.x, b.y)
        }
        Kind::Tray { a, b, w, h, z } => {
            format!("TRAY from=({:.0},{:.0},{z:.0}) to=({:.0},{:.0},{z:.0}) w={w:.0} h={h:.0}{mark_arg}", a.x, a.y, b.x, b.y)
        }
        Kind::Equip { p, w, d, h, rot, et, name } => {
            let et_s = match et {
                EquipType::Ahu => "ahu",
                EquipType::Fcu => "fcu",
                EquipType::Fan => "fan",
                EquipType::Pump => "pump",
                EquipType::Chiller => "chiller",
                EquipType::Custom(_) => "fcu",
            };
            format!("EQUIP type={et_s} pos=({:.0},{:.0}) w={w:.0} d={d:.0} h={h:.0} rot={:.1} tag=\"{name}\"", p.x, p.y, rot.to_degrees())
        }
        Kind::Terminal { p, size, flow, z, sys } => {
            let sys_s = match sys {
                DuctSys::Supply => "sa",
                DuctSys::Return => "ra",
                DuctSys::Exhaust => "ea",
            };
            format!("TERMINAL pos=({:.0},{:.0},{z:.0}) size={size:.0} flow={flow:.0} sys={sys_s}{mark_arg}", p.x, p.y)
        }
        Kind::Sprinkler { p, z } => {
            format!("SPRINKLER pos=({:.0},{:.0},{z:.0}){mark_arg}", p.x, p.y)
        }
        Kind::Light { p, w, d, z, rot } => {
            format!("LIGHT pos=({:.0},{:.0},{z:.0}) w={w:.0} d={d:.0} rot={:.1}{mark_arg}", p.x, p.y, rot.to_degrees())
        }
        Kind::Panel { p, w, d, h, rot, name } => {
            format!("PANEL pos=({:.0},{:.0}) w={w:.0} d={d:.0} h={h:.0} rot={:.1} name=\"{name}\"", p.x, p.y, rot.to_degrees())
        }
        Kind::Dim { a, b, off } => {
            format!("DIM a=({:.0},{:.0}) b=({:.0},{:.0}) off={off:.0}", a.x, a.y, b.x, b.y)
        }
        Kind::Text { p, s, size } => {
            format!("TEXT p=({:.0},{:.0}) s=\"{s}\" size={size:.1}", p.x, p.y)
        }
    }
}

/// Serialize a `Project` (all levels when `level` is `None`, or a single level)
/// into executable `PlanScript` text.
pub fn export_planscript(proj: &Project, level: Option<usize>) -> String {
    let mut out = String::new();
    out.push_str("# Exported by PlanBOM PlanScript\n");
    let mut last_lv: Option<usize> = None;
    for e in &proj.elements {
        if let Some(only) = level {
            if e.level != only {
                continue;
            }
        }
        if last_lv != Some(e.level) {
            if let Some(lv) = proj.levels.get(e.level) {
                out.push_str(&format!(
                    "LEVEL \"{}\" elev={:.0} h={:.0}\n",
                    lv.name, lv.elev, lv.height
                ));
            }
            last_lv = Some(e.level);
        }
        out.push_str(&format_element_kind(&e.kind, &e.mark));
        out.push('\n');
    }
    out
}

// ---------------------------------------------------------------------------
// Atomic transaction execution on App
// ---------------------------------------------------------------------------

pub fn apply_script(app: &mut App, script: &str, source: EchoSource, label: &str) -> ScriptResult {
    let cur_level = app.level();
    let prev = preview_script(&app.proj, cur_level, script);

    if prev.req_help {
        app.cmdbar.push_echo(EchoSource::System, help_text(), false);
    }
    for _ in 0..prev.req_undo {
        app.undo();
        app.cmdbar.push_echo(EchoSource::System, "UNDO", false);
    }
    for _ in 0..prev.req_redo {
        app.redo();
        app.cmdbar.push_echo(EchoSource::System, "REDO", false);
    }

    let model_changed = !prev.delta.is_empty() || prev.proj.levels.len() != app.proj.levels.len();
    if model_changed {
        app.snapshot();
        app.proj = prev.proj;
        app.changed();
        let msg = format!("{} ({})", label, prev.delta.summary());
        app.status = msg.clone();
        app.cmdbar.push_echo(source, msg, prev.err_count > 0);
    } else if !prev.req_help && prev.req_undo == 0 && prev.req_redo == 0 {
        for o in &prev.outcomes {
            if !o.ok {
                app.cmdbar.push_echo(source, format!("L{}: {}", o.line_no, o.message), true);
            }
        }
    }

    ScriptResult {
        delta: prev.delta,
        outcomes: prev.outcomes,
        ok_count: prev.ok_count,
        err_count: prev.err_count,
    }
}

// ---------------------------------------------------------------------------
// Bottom command-line console UI
// ---------------------------------------------------------------------------

impl App {
    pub fn echo(&mut self, source: EchoSource, text: impl Into<String>) {
        self.cmdbar.push_echo(source, text, false);
    }

    pub fn command_bar(&mut self, ui: &mut egui::Ui) {
        let mut run_cmd: Option<String> = None;
        let mut open_copilot = false;

        ui.vertical(|ui| {
            // Compact echo log (last 2 lines when expanded)
            if self.cmdbar.open {
                let start = self.cmdbar.log.len().saturating_sub(2);
                for entry in &self.cmdbar.log[start..] {
                    let col = if entry.is_err {
                        Color32::from_rgb(0xFF, 0x80, 0x80)
                    } else {
                        entry.source.color()
                    };
                    ui.label(
                        RichText::new(format!("{} {}", entry.source.prefix(), entry.text))
                            .size(11.0)
                            .monospace()
                            .color(col),
                    );
                }
            }

            // Input row
            ui.horizontal(|ui| {
                let toggle = if self.cmdbar.open { "⏷" } else { "⏶" };
                if ui.small_button(toggle).clicked() {
                    self.cmdbar.open = !self.cmdbar.open;
                }
                ui.label(
                    RichText::new(">")
                        .size(12.0)
                        .monospace()
                        .strong()
                        .color(Color32::from_rgb(0x7D, 0xE6, 0xA8)),
                );
                let resp = ui.add_sized(
                    [ui.available_width() - 110.0, 20.0],
                    egui::TextEdit::singleline(&mut self.cmdbar.input)
                        .font(egui::TextStyle::Monospace)
                        .hint_text(t("PlanScript 명령 입력 (HELP 도움말)...", "Enter PlanScript command (HELP for help)..."))
                        .text_color(Color32::from_rgb(0xEC, 0xF0, 0xF6)),
                );
                if self.cmdbar.focus_next {
                    resp.request_focus();
                    self.cmdbar.focus_next = false;
                }
                if resp.has_focus() {
                    if ui.input(|i| i.key_pressed(egui::Key::ArrowUp)) && !self.cmdbar.history.is_empty() {
                        let next = match self.cmdbar.hist_idx {
                            None => self.cmdbar.history.len() - 1,
                            Some(i) => i.saturating_sub(1),
                        };
                        self.cmdbar.hist_idx = Some(next);
                        self.cmdbar.input = self.cmdbar.history[next].clone();
                    }
                    if ui.input(|i| i.key_pressed(egui::Key::ArrowDown)) {
                        if let Some(i) = self.cmdbar.hist_idx {
                            if i + 1 < self.cmdbar.history.len() {
                                self.cmdbar.hist_idx = Some(i + 1);
                                self.cmdbar.input = self.cmdbar.history[i + 1].clone();
                            } else {
                                self.cmdbar.hist_idx = None;
                                self.cmdbar.input.clear();
                            }
                        }
                    }
                }
                if resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                    let line = self.cmdbar.input.trim().to_string();
                    if !line.is_empty() {
                        run_cmd = Some(line);
                        self.cmdbar.input.clear();
                    }
                    resp.request_focus();
                }

                let btn = egui::Button::new(
                    RichText::new(t("AI 코파일럿", "AI Copilot")).size(11.0).color(Color32::WHITE),
                )
                .fill(Color32::from_rgb(0x1E, 0x6E, 0x8C))
                .stroke(Stroke::new(1.0, Color32::from_rgb(0x3E, 0x9C, 0xBE)));
                if ui.add(btn).clicked() {
                    open_copilot = true;
                }
            });
        });

        if let Some(line) = run_cmd {
            self.cmdbar.history.push(line.clone());
            self.cmdbar.hist_idx = None;
            self.cmdbar.push_echo(EchoSource::User, line.clone(), false);
            apply_script(self, &line, EchoSource::User, "PlanScript");
        }
        if open_copilot {
            self.copilot.open = true;
        }
    }
}

// ---------------------------------------------------------------------------
// Unit tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_core_arch_and_mep_commands() {
        let proj = Project::blank();
        let script = r#"
# sample batch
// comment line
LEVEL "2F" elev=3600
WALL p1=(0,0) p2=(12000,0) h=3600 t=200 wt=ext
EQUIP type=ahu pos=(2000,1500) tag="AHU-2F-01"
TERMINAL pos=(6000,3000,2700) size=600 flow=600 sys=sa
DUCT from=(2000,1500,2800) to=(6000,1500,2800) w=600 h=400 sys=supply
PIPE from=(1000,1000,2600) to=(8000,1000,2600) dn=50 sys=cw
TRAY from=(0,2000,3400) to=(6000,2000,3400) w=300 h=100
LIGHT pos=(3000,2000,2700)
DIM a=(0,0) b=(12000,0) off=800
"#;
        let prev = preview_script(&proj, 0, script);
        assert_eq!(prev.err_count, 0, "unexpected errors: {:?}", prev.outcomes);
        assert_eq!(prev.delta.added.len(), 8);
        assert!(prev.delta.modified.is_empty());
        assert!(prev.delta.deleted.is_empty());
        // Original project is untouched
        assert!(proj.elements.is_empty());
    }

    #[test]
    fn move_resize_array_delete_diff() {
        let mut proj = Project::blank();
        let setup = "WALL p1=(0,0) p2=(5000,0)\nTERMINAL pos=(1000,1000,2700) size=600 flow=400\nPIPE from=(0,0,2600) to=(3000,0,2600) dn=50";
        let s1 = preview_script(&proj, 0, setup);
        proj = s1.proj;
        assert_eq!(proj.elements.len(), 3);

        let patch = "MOVE id=1 dx=0 dy=500\nRESIZE id=2 size=800 flow=600\nARRAY id=2 count=3 dx=2000 dy=0\nDELETE id=3";
        let p2 = preview_script(&proj, 0, patch);
        assert_eq!(p2.err_count, 0, "{:?}", p2.outcomes);
        assert_eq!(p2.delta.modified.len(), 2);
        assert_eq!(p2.delta.added.len(), 2);
        assert_eq!(p2.delta.deleted.len(), 1);
        assert_eq!(p2.delta.summary(), "+2 / ~2 / -1");
    }

    #[test]
    fn invalid_line_is_reported_without_mutating() {
        let proj = Project::blank();
        let script = "FOOBAR x=1\nWALL p1=(0,0)";
        let prev = preview_script(&proj, 0, script);
        assert_eq!(prev.err_count, 2);
        assert_eq!(prev.ok_count, 0);
        assert!(prev.delta.is_empty());
    }

    #[test]
    fn export_planscript_roundtrips_core_elements() {
        let src_script = r#"
WALL p1=(0,0) p2=(12000,0) h=3600 t=200 wt=ext
COLUMN p=(6000,0) w=500 d=500 h=3600
EQUIP type=ahu pos=(2000,2000) tag="AHU-1"
DUCT from=(2000,2000,2900) to=(8000,2000,2900) w=600 h=400 sys=sa
PIPE from=(1000,1000,2600) to=(9000,1000,2600) dn=80 sys=hws
TRAY from=(0,3000,3400) to=(8000,3000,3400) w=300 h=100
TERMINAL pos=(6000,2000,2700) size=600 flow=500 sys=sa
"#;
        let built = preview_script(&Project::blank(), 0, src_script);
        assert_eq!(built.err_count, 0);
        let exported = export_planscript(&built.proj, None);
        let replayed = preview_script(&Project::blank(), 0, &exported);
        assert_eq!(replayed.err_count, 0, "exported had errors:\n{exported}\n{:?}", replayed.outcomes);
        assert_eq!(replayed.proj.elements.len(), built.proj.elements.len());
    }

    #[test]
    fn autosize_command_runs_cleanly() {
        let mut proj = Project::blank();
        let s = preview_script(&proj, 0, "DUCT from=(0,0,2800) to=(5000,0,2800) w=300 h=200 sys=sa\nTERMINAL pos=(5000,0,2700) size=600 flow=1200 sys=sa");
        proj = s.proj;
        let res = preview_script(&proj, 0, "AUTOSIZE");
        assert_eq!(res.err_count, 0, "{:?}", res.outcomes);
    }

    #[test]
    fn wave5_commands_run_cleanly() {
        let proj = Project::blank();
        let script = r#"
SHAFT pos=(1000,1000) levels=2
PIPE from=(0,2000,2800) to=(6000,2000,2800) dn=80 sys=hws
TIE_IN pipe pos=(6000,4000,2800) size=80 clear=100
SPOOL
PDFPLOT title="Wave5 Test"
"#;
        let res = preview_script(&proj, 0, script);
        assert_eq!(res.err_count, 0, "{:?}", res.outcomes);
        assert!(res.ok_count >= 5);
    }

    #[test]
    fn wave7_commands_run_cleanly() {
        let proj = crate::sample::sample_project();
        let script = r#"
HVACLOAD
CARBON
TABCSV
KECPANEL
NFPC source_mpa=0.45
HUNTER
COBIE
"#;
        let res = preview_script(&proj, 0, script);
        assert_eq!(res.err_count, 0, "{:?}", res.outcomes);
        assert_eq!(res.ok_count, 7);
    }
}
