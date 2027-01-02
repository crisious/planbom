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
    /// A result that reports a problem (warning colour).
    pub warn: bool,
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
                warn: false,
            }],
            focus_next: false,
        }
    }
}

impl CmdBarUi {
    pub fn push_echo(&mut self, source: EchoSource, text: impl Into<String>, is_err: bool) {
        self.push_entry(EchoEntry { source, text: text.into(), is_err, warn: false });
    }

    pub fn push_entry(&mut self, e: EchoEntry) {
        self.log.push(e);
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
    pub artifact:Option<Artifact>,
    pub line_no: usize,
    pub raw: String,
    pub ok: bool,
    pub message: String,
    /// The command reports a problem (set by the command itself, 3).
    pub warn: bool,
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

mod commands;
mod edit;
pub use commands::{help_text,parse_line,ParsedCmd};
pub static COMMANDS:&[commands::CmdSpec]=commands::COMMANDS;

#[derive(Clone, Debug)]
pub struct Artifact{pub name:&'static str,pub mime:&'static str,pub bytes:Vec<u8>}
impl Artifact{
    fn new(name:&'static str,mime:&'static str,bytes:impl Into<Vec<u8>>)->Self{Self{name,mime,bytes:bytes.into()}}
}
#[derive(Default)]
struct CmdOutput{message:String,warn:bool,artifact:Option<Artifact>}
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
    let s=s.trim();
    let inner=if s.starts_with('(')||s.ends_with(')'){s.strip_prefix('(')?.strip_suffix(')')?}else{s};
    let parts: Vec<&str> = inner.split(',').collect();
    if parts.len() < 2 || parts.len() > 3 {
        return None;
    }
    let x = parse_f32(parts[0])?;
    let y = parse_f32(parts[1])?;
    let z = if parts.len() == 3 { Some(parse_f32(parts[2])?) } else { None };
    Some((p2(x, y), z))
}

fn parse_duct_sys(s: &str) -> Result<DuctSys,String> {
    Ok(match s.to_ascii_lowercase().as_str() {
        "return" | "ra" | "ret" => DuctSys::Return,
        "exhaust" | "ea" | "exh" => DuctSys::Exhaust,
        "supply"|"sa"|"sup" => DuctSys::Supply,
        _=>return Err(format!("허용하지 않는 값 {s}")),
    })
}

/// Pipe system names PIPE and RISER both take.
fn pipe_sys_named(s: &str) -> Option<PipeSys> {
    match s.to_ascii_lowercase().as_str() {
        "hws" | "hwsupply" | "supply" | "chws" => Some(PipeSys::HwSupply),
        "hwr" | "hwreturn" | "return" | "chwr" => Some(PipeSys::HwReturn),
        "cw" | "cold" | "coldwater" => Some(PipeSys::ColdWater),
        "hw" | "hot" | "hotwater" => Some(PipeSys::HotWater),
        "san" | "sanitary" | "drain" => Some(PipeSys::Sanitary),
        "fire" | "fp" => Some(PipeSys::Fire),
        _ => None,
    }
}

fn parse_pipe_sys(s:&str)->Result<PipeSys,String>{parse_riser_pipe_sys(s)}

/// Riser pipe system for `RISER PIPE sys=..`: the same names as PIPE; an unknown name is
/// an error instead of silently becoming hot-water supply.
/// 2g 3.7: the `sys=` word of a pipe system, as `PIPE` and `RISER` read it.
pub fn pipe_sys_word(p: PipeSys) -> &'static str {
    match p {
        PipeSys::HwSupply => "hws",
        PipeSys::HwReturn => "hwr",
        PipeSys::ColdWater => "cw",
        PipeSys::HotWater => "hw",
        PipeSys::Sanitary => "san",
        PipeSys::Fire => "fire",
    }
}

fn parse_riser_pipe_sys(s: &str) -> Result<PipeSys, String> {
    pipe_sys_named(s).ok_or_else(|| format!("RISER sys={s}: fire|fp, hws|supply, hwr|return, san|drain, cw|cold, hw|hot 중 하나여야 합니다"))
}

fn parse_wall_type(s: &str) -> Result<WallType,String> {
    Ok(match s.to_ascii_lowercase().as_str() {
        "ext" | "ext300" | "exterior" => WallType::Ext300,
        "part" | "part100" | "partition" => WallType::Part100,
        "parapet" => WallType::Parapet,
        "int"|"int200"|"interior" => WallType::Int200,
        _=>return Err(format!("허용하지 않는 값 {s}")),
    })
}

fn parse_equip_type(s: &str) -> Result<EquipType,String> {
    Ok(match s.to_ascii_lowercase().as_str() {
        "ahu" => EquipType::Ahu,
        "fan" | "ef" => EquipType::Fan,
        "pump" | "p" => EquipType::Pump,
        "chiller" | "ch" => EquipType::Chiller,
        "fcu" => EquipType::Fcu,
        _=>return Err(format!("허용하지 않는 값 {s}")),
    })
}

fn elem_fingerprint(e: &Element) -> String {
    serde_json::to_string(e).unwrap_or_default()
}

// ---------------------------------------------------------------------------
// Dry-run simulation (pure, never mutates caller's Project)
// ---------------------------------------------------------------------------

pub fn preview_script(orig: &Project, cur_level: usize, script: &str) -> ScriptPreview {
    preview_script_with(orig, cur_level, script, None)
}

/// [`preview_script`] with the run record of the model (`BIMCHECK` scores with it).
pub fn preview_script_with(orig: &Project, cur_level: usize, script: &str, run: Option<&crate::autobim::RunRecord>) -> ScriptPreview {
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
    let mut run = run;

    let mut aliases=BTreeMap::new();
    for (line_no,trimmed) in commands::lines(script){
        let out=parse_line(trimmed).and_then(|parsed|{
            let cmd=parsed.spec.name;
            let mut result=CmdOutput::default();
            match cmd{
                "UNDO"=>{req_undo+=1;result.message=cmd.into();}
                "REDO"=>{req_redo+=1;result.message=cmd.into();}
                "HELP"=>{req_help=true;result.message=if let Some(s)=parsed.pos.first(){commands::spec(s)?.help()}else{help_text().into()};}
                _=>{
                    result=edit::execute(&mut proj,&mut active_level,parsed,&mut aliases,run)?;
                    if cmd=="CLEAR"&&orig.run_table!=proj.run_table{run=None;}
                }
            }
            Ok(result)
        });
        let (ok,res)=match out{
            Ok(r)=>{ok_count+=1;(true,r)}
            Err(message)=>{err_count+=1;(false,CmdOutput{message,..Default::default()})}
        };
        outcomes.push(LineOutcome{line_no,raw:trimmed.into(),ok,message:res.message,warn:res.warn,artifact:res.artifact});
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

pub(crate) fn compute_delta(before: &Project, after: &Project) -> StepDelta {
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
    let id=if let Some(id)=kv.get("eid").and_then(|v|parse_u64(v)){
        proj.next_id=proj.next_id.max(id+1);id
    }else{proj.new_id()};
    let mark = kv.get("mark").or_else(|| kv.get("tag")).cloned().unwrap_or_default();
    let note = kv.get("note").cloned().unwrap_or_default();
    proj.elements.push(Element { id, level, kind, mark, note });
    id
}

/// A command that makes or checks something sets `warn` when its result is a problem (3).
fn take(warn: &mut bool, o: crate::autobim::CmdOut) -> String {
    *warn = o.warn;
    o.text
}

fn exec_one(
    proj: &mut Project,
    level: &mut usize,
    cmd: &str,
    pos: &[String],
    kv: &BTreeMap<String, String>,
    warn: &mut bool,
    run: Option<&crate::autobim::RunRecord>,
    artifact:&mut Option<Artifact>,
) -> Result<String, String> {
    match cmd {
        "LEVEL" => {
            let name = kv.get("name").or_else(|| pos.first()).ok_or("LEVEL requires a name")?;
            // A numbered export can describe equal-elevation storeys in different buildings.
            // Only a pristine blank document may replace its placeholder storeys.
            if let Some(i)=kv.get("index").and_then(|v|v.parse::<usize>().ok()){
                let z=kv.get("elev").and_then(|s|parse_f32(s)).ok_or("index: elev 필수")?;
                let h=kv.get("h").and_then(|s|parse_f32(s)).ok_or("index: h 필수")?;
                if i==0 && crate::app::same_as_file(proj,&Project::blank()){
                    proj.levels.clear();proj.views.clear();
                }
                if i==proj.levels.len(){proj.push_level_at(name.clone(),z,h);}
                else if !proj.levels.get(i).is_some_and(|l|l.name==*name&&(l.elev-z).abs()<=0.001&&(l.height-h).abs()<=0.001){
                    return Err(format!("LEVEL #{i}: 기존 층과 다릅니다. 빈 프로젝트에서 실행하세요."));
                }
                *level=i;
                return Ok(format!("level -> {name} (#{i})"));
            }
            // 2c 2.3: storeys of the same name are told apart by floor height (`at=`, or
            // `elev=` when more than one has the name); `at=` with none there makes one
            let same: Vec<usize> = (0..proj.levels.len()).filter(|&i| proj.levels[i].name.eq_ignore_ascii_case(name)).collect();
            let at = kv.get("at").map(|s| parse_f32(s).ok_or_else(|| format!("LEVEL at={s}: 숫자(mm)가 아닙니다"))).transpose()?;
            let pick_by = at.or_else(|| (same.len() > 1).then(|| kv.get("elev").and_then(|s| parse_f32(s))).flatten());
            let found = match pick_by {
                Some(z) => same.iter().copied().find(|&i| (proj.levels[i].elev - z).abs() <= 0.5),
                None if same.len() > 1 => None,
                None => same.first().copied(),
            };
            if same.len() > 1 && found.is_none() && at.is_none() {
                let hs: Vec<String> = same.iter().map(|&i| format!("{:.0}", proj.levels[i].elev)).collect();
                return Err(format!("LEVEL \"{name}\": 같은 이름의 층이 {}개 (바닥 {} mm). at=바닥높이로 고르세요", same.len(), hs.join(", ")));
            }
            if let Some(i) = found {
                if let Some(z)=kv.get("elev").and_then(|s|parse_f32(s)){
                    if (proj.levels[i].elev-z).abs()>0.5 && proj.levels.iter().enumerate().any(|(j,l)|i!=j&&(l.elev-z).abs()<=1.){return Err("이미 있는 층 높이입니다.".into());}
                }
                *level = i;
                if let Some(e) = kv.get("elev").and_then(|s| parse_f32(s)) {
                    proj.levels[i].elev = e;
                }
                if let Some(h) = kv.get("h").or_else(|| kv.get("height")).and_then(|s| parse_f32(s)) {
                    proj.levels[i].height = h.max(1000.0);
                }
                Ok(format!("level -> {name} (#{i})"))
            } else {
                let elev = at.or_else(|| kv.get("elev").and_then(|s| parse_f32(s))).unwrap_or_else(|| proj.next_level_elev());
                let height = kv.get("h").or_else(|| kv.get("height")).and_then(|s| parse_f32(s)).unwrap_or(4000.0).max(1000.0);
                if proj.levels.iter().any(|l|(l.elev-elev).abs()<=1.){return Err("이미 있는 층 높이입니다.".into());}
                *level=proj.push_level_at(name.clone(),elev,height);
                Ok(format!("created level {name} (#{level}) elev={elev}"))
            }
        }
        "WALL" => {
            let (a, _) = kv.get("p1").or_else(|| kv.get("from")).or_else(|| kv.get("a")).and_then(|s| parse_pt(s)).ok_or("WALL requires p1=(x,y)")?;
            let (b, _) = kv.get("p2").or_else(|| kv.get("to")).or_else(|| kv.get("b")).and_then(|s| parse_pt(s)).ok_or("WALL requires p2=(x,y)")?;
            let wt = kv.get("wt").map(|s| parse_wall_type(s)).transpose()?.unwrap_or(WallType::Int200);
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
            let flip = kv.get("flip").and_then(|s|parse_bool_opt(s)).unwrap_or(false);
            proj.check_opening(host,d,w)?;
            if proj.get(host).unwrap().level!=*level{return Err("벽과 층이 다릅니다.".into());}
            let id = add_elem(proj, *level, Kind::Door { host, d, w, h, flip }, kv);
            Ok(format!("DOOR #{id}"))
        }
        "WINDOW" | "WIN" => {
            let host = kv.get("host").and_then(|s| parse_u64(s)).ok_or("WINDOW requires host=<id>")?;
            let d = kv.get("d").and_then(|s| parse_f32(s)).unwrap_or(1000.0);
            let w = kv.get("w").and_then(|s| parse_f32(s)).unwrap_or(1800.0).max(300.0);
            let h = kv.get("h").and_then(|s| parse_f32(s)).unwrap_or(1500.0).max(300.0);
            let sill = kv.get("sill").and_then(|s| parse_f32(s)).unwrap_or(900.0).max(0.0);
            proj.check_opening(host,d,w)?;
            if proj.get(host).unwrap().level!=*level{return Err("벽과 층이 다릅니다.".into());}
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
            let z = kv.get("z").and_then(|s| parse_f32(s)).or(za).or(zb).unwrap_or_else(|| crate::autobim::level_heights(proj, *level).hs.duct);
            let sys = kv.get("sys").map(|s| parse_duct_sys(s)).transpose()?.unwrap_or(DuctSys::Supply);
            let id = add_elem(proj, *level, Kind::Duct { a, b, w, h, z, sys }, kv);
            Ok(format!("DUCT #{id}"))
        }
        "PIPE" => {
            let (a, za) = kv.get("from").or_else(|| kv.get("a")).or_else(|| kv.get("p1")).and_then(|s| parse_pt(s)).ok_or("PIPE requires from=(x,y[,z])")?;
            let (b, zb) = kv.get("to").or_else(|| kv.get("b")).or_else(|| kv.get("p2")).and_then(|s| parse_pt(s)).ok_or("PIPE requires to=(x,y[,z])")?;
            let dia = kv.get("dn").or_else(|| kv.get("dia")).and_then(|s| parse_f32(s)).unwrap_or(50.0).max(10.0);
            let z = kv.get("z").and_then(|s| parse_f32(s)).or(za).or(zb).unwrap_or_else(|| crate::autobim::level_heights(proj, *level).hs.fire);
            let sys = kv.get("sys").map(|s| parse_pipe_sys(s)).transpose()?.unwrap_or(PipeSys::HwSupply);
            let id = add_elem(proj, *level, Kind::Pipe { a, b, dia, z, sys }, kv);
            Ok(format!("PIPE #{id}"))
        }
        "TRAY" => {
            let (a, za) = kv.get("from").or_else(|| kv.get("a")).or_else(|| kv.get("p1")).and_then(|s| parse_pt(s)).ok_or("TRAY requires from=(x,y[,z])")?;
            let (b, zb) = kv.get("to").or_else(|| kv.get("b")).or_else(|| kv.get("p2")).and_then(|s| parse_pt(s)).ok_or("TRAY requires to=(x,y[,z])")?;
            let w = kv.get("w").and_then(|s| parse_f32(s)).unwrap_or(300.0).max(50.0);
            let h = kv.get("h").and_then(|s| parse_f32(s)).unwrap_or(100.0).max(20.0);
            let z = kv.get("z").and_then(|s| parse_f32(s)).or(za).or(zb).unwrap_or_else(|| crate::autobim::level_heights(proj, *level).hs.tray);
            // 4C W2: `sys=power|comm`; a tray without it stays a power tray
            let sys = match kv.get("sys") {
                None => crate::model::TraySys::Power,
                Some(s) => crate::model::TraySys::from_key(s).ok_or_else(|| format!("TRAY sys must be power or comm, got {s}"))?,
            };
            let id = add_elem(proj, *level, Kind::Tray { a, b, w, h, z, sys }, kv);
            Ok(format!("TRAY #{id}"))
        }
        "EQUIP" => {
            let (p, _) = kv.get("pos").or_else(|| kv.get("p")).and_then(|s| parse_pt(s)).ok_or("EQUIP requires pos=(x,y)")?;
            let et = kv.get("type").map(|s| parse_equip_type(s)).transpose()?.unwrap_or(EquipType::Fcu);
            let et=kv.get("part").and_then(|s|parse_u64(s)).map(EquipType::Custom).unwrap_or(et);
            let (dw, dd, dh) = et.size();
            let w = kv.get("w").and_then(|s| parse_f32(s)).unwrap_or(dw).max(100.0);
            let d = kv.get("d").and_then(|s| parse_f32(s)).unwrap_or(dd).max(100.0);
            let h = kv.get("h").and_then(|s| parse_f32(s)).unwrap_or(dh).max(100.0);
            let rot=kv.get("radians").and_then(|s|parse_f32(s)).unwrap_or_else(||kv.get("rot").and_then(|s|parse_f32(s)).unwrap_or(0.).to_radians());
            let name = kv.get("name").or_else(|| kv.get("mark")).cloned().unwrap_or_else(|| et.prefix().into());
            let id = add_elem(proj, *level, Kind::Equip { p, w, d, h, rot, et, name }, kv);
            Ok(format!("EQUIP #{id}"))
        }
        "TERMINAL" | "AT" => {
            let (p, zp) = kv.get("pos").or_else(|| kv.get("p")).and_then(|s| parse_pt(s)).ok_or("TERMINAL requires pos=(x,y[,z])")?;
            let size = kv.get("size").and_then(|s| parse_f32(s)).unwrap_or(600.0).max(100.0);
            let flow = kv.get("flow").or_else(|| kv.get("flow_cmh")).and_then(|s| parse_f32(s)).unwrap_or(450.0).max(0.0);
            let z = kv.get("z").and_then(|s| parse_f32(s)).or(zp).unwrap_or(2700.0);
            let sys = kv.get("sys").map(|s| parse_duct_sys(s)).transpose()?.unwrap_or(DuctSys::Supply);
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
            let rot=kv.get("radians").and_then(|s|parse_f32(s)).unwrap_or_else(||kv.get("rot").and_then(|s|parse_f32(s)).unwrap_or(0.).to_radians());
            let id = add_elem(proj, *level, Kind::Light { p, w, d, z, rot }, kv);
            Ok(format!("LIGHT #{id}"))
        }
        "PANEL" => {
            let (p, _) = kv.get("pos").or_else(|| kv.get("p")).and_then(|s| parse_pt(s)).ok_or("PANEL requires pos=(x,y)")?;
            let w = kv.get("w").and_then(|s| parse_f32(s)).unwrap_or(800.0).max(100.0);
            let d = kv.get("d").and_then(|s| parse_f32(s)).unwrap_or(300.0).max(100.0);
            let h = kv.get("h").and_then(|s| parse_f32(s)).unwrap_or(1800.0).max(200.0);
            let rot=kv.get("radians").and_then(|s|parse_f32(s)).unwrap_or_else(||kv.get("rot").and_then(|s|parse_f32(s)).unwrap_or(0.).to_radians());
            let name = kv.get("name").or_else(|| kv.get("mark")).cloned().unwrap_or_else(|| "EP-1".into());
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
            let el=proj.get(id).cloned().ok_or_else(||format!("element #{id} not found"))?;
            let next=edit::moved(proj,el,p2(dx,dy))?;
            *proj.get_mut(id).unwrap()=next;
            Ok(format!("MOVE #{id} ({dx}, {dy})"))
        }
        "RESIZE" | "SET" => edit::set(proj,kv),
        "ARRAY" => {
            let id = kv.get("id").and_then(|s| parse_u64(s)).ok_or("ARRAY requires id=<id>")?;
            let count = kv.get("count").and_then(|s| parse_u64(s)).unwrap_or(2).clamp(1, 100) as usize;
            let dx = kv.get("dx").and_then(|s| parse_f32(s)).unwrap_or(1000.0);
            let dy = kv.get("dy").and_then(|s| parse_f32(s)).unwrap_or(0.0);
            let src = proj.elements.iter().find(|e| e.id == id).cloned().ok_or_else(|| format!("element #{id} not found"))?;
            let mut copies=vec![];
            for i in 1..count {copies.push(edit::moved(proj,src.clone(),p2(dx*i as f32,dy*i as f32))?);}
            for mut copy in copies{copy.id=proj.new_id();proj.elements.push(copy);}
            Ok(format!("ARRAY #{id} x{count}"))
        }
        "DELETE" | "DEL" => {
            let id=parse_u64(&kv["id"]).unwrap();
            if proj.get(id).is_none(){return Err(format!("element #{id} not found"));}
            let before=proj.elements.len();
            proj.remove(&[id].into_iter().collect());
            Ok(format!("DELETE #{id}, 문과 창 {}개 함께 삭제",before-proj.elements.len()-1))
        }
        "AUTOROUTE" => {
            let kind_str = pos.first().map(|s| s.to_ascii_uppercase()).unwrap_or_else(|| "DUCT".into());
            // defaults from the one heights function (1.6); a user z is checked against the
            // fixtures and the storey
            let st = crate::autobim::level_heights(proj, *level);
            let user_z = kv.get("z").and_then(|s| parse_f32(s));
            let (what, default_z, room) = match kind_str.as_str() {
                "PIPE" => ("소화배관", st.hs.fire, st.fire.clone()),
                "TRAY" => ("트레이", st.hs.tray, st.tray.clone()),
                _ => ("덕트", st.hs.duct, st.duct.clone()),
            };
            let z = user_z.unwrap_or(default_z);
            let storey = proj.levels.get(*level).map_or(0.0, |l| l.height);
            let low = crate::autobim::fixture_height(proj, *level).filter(|c| z < *c);
            let mut rep = if let (None, Some(why)) = (user_z, room) {
                // no room for this system: nothing is made, the fixtures stay unreached
                let mut r = crate::autoroute::RouteReport::default();
                r.unreached = crate::autoroute::route_targets(proj, *level, &kind_str);
                r.why(why);
                r
            } else if let Some(c) = low {
                let mut r = crate::autoroute::RouteReport::default();
                r.unreached = crate::autoroute::route_targets(proj, *level, &kind_str);
                r.why(format!("z={z:.0} mm가 기구 높이 {c:.0} mm보다 낮아 {what}{} 기구에 닿지 않음", crate::mepnet::iga(what)));
                r
            } else {
                match kind_str.as_str() {
                    "PIPE" => crate::autoroute::route_level_fire(proj, *level, z, &[]),
                    "TRAY" => crate::autoroute::route_level_trays(proj, *level, z, &[]),
                    _ => crate::autoroute::route_level_ducts(proj, *level, &crate::autoroute::DuctRouteOpts { z, h0: st.hs.h0, boxes: &[] }),
                }
            };
            if storey > 0.0 && z > storey {
                rep.why(format!("z={z:.0} mm가 층고 {storey:.0} mm 위 (층고 초과)"));
            }
            let noun = match kind_str.as_str() {
                "PIPE" => "pipes",
                "TRAY" => "trays",
                _ => "ducts",
            };
            let label = match kind_str.as_str() {
                "PIPE" | "TRAY" => kind_str.as_str(),
                _ => "DUCT",
            };
            // the new pieces against the other systems, in 3D (3)
            let clashes = crate::mepnet::clashing_pieces(proj, &rep.created.iter().copied().collect());
            rep.blocked += clashes.len();
            Ok(take(warn, crate::autobim::CmdOut::new(
                format!("AUTOROUTE {label} created {} {noun}{}{}", rep.created.len(), rep.tail(), crate::mepnet::clash_note(&clashes)),
                rep.warns(),
            )))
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
                .unwrap_or_else(|| crate::autobim::shaft_storeys(proj, Some(*level)).len().max(1));
            crate::autobim::macro_multi_story_shaft_in(proj, Some(*level), levels, p.x, p.y).map(|o| take(warn, o))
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
            let rep = crate::autoroute::route_tie_in(proj, &target, &[], clearance_mm)?;
            let made: std::collections::BTreeSet<u64> = proj.elements.iter().rev().take(rep.created).map(|e| e.id).collect();
            let mut clashes = crate::mepnet::clashing_pieces(proj, &made);
            for c in crate::bimcheck::engineering_clashes(proj,&Default::default()){
                use crate::clash::{Who,Group};
                if let (Who::Own(a),Who::Own(b))=(c.a,c.b){
                    if (c.groups.0==Group::Column||c.groups.1==Group::Column)&&(made.contains(&a)||made.contains(&b)){clashes.push((a,b));}
                }
            }
            Ok(take(warn, crate::autobim::CmdOut::new(
                format!("{} -> ({:.0},{:.0},{:.0}){}", rep.message(&target.name), p.x, p.y, elev_mm, crate::mepnet::clash_note(&clashes)),
                rep.blocked > 0 || rep.dz > 1.0 || !clashes.is_empty(),
            )))
        }
        "SPOOL" => {
            *artifact=Some(Artifact::new("spool-schedule.csv","text/csv",crate::fabspool::export_spool_schedule_csv(proj)));
            let report = crate::fabspool::analyze_fab_spools(proj);
            use crate::fabspool::SprinklerCoverageStatus as S;
            *warn = matches!(report.sprinkler_coverage_status, S::NotCovered | S::NeedsReview);
            Ok(format!(
                "SPOOL duct={} pipe={} fittings={} fd={} seismic={}t/{}l/{}v, 비소방 협의 {}구간 {}t/{}l, {}. 살수점검={}",
                report.duct_spools,
                report.pipe_spools,
                report.fittings_count,
                report.fire_dampers_fd,
                report.seismic_braces_transverse,
                report.seismic_braces_longitudinal,
                report.four_way,report.nonfire_runs,report.nonfire_transverse,report.nonfire_longitudinal,report.damper_note,
                report.coverage_note
            ))
        }
        "PDFPLOT" => {
            // the one sheet list of the ribbon, MCP and the delivery package (5B-2 V10)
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
            if let Some(v) = kv.get("sld").and_then(|s| parse_bool_opt(s)) {
                opts.include_sld = v;
            }
            if let Some(n) = kv.get("spools").and_then(|s| s.parse::<usize>().ok()) {
                opts.max_spool_sheets = n;
            }
            if let Some(mode) = kv.get("text_mode") {
                opts.text_mode = crate::pdfplot::PdfPlotExtOptions::text_mode_of(mode);
            }
            let out = crate::pdfplot::export_pdf(proj, &opts);
            let (pages, notes, len) = (out.sheets.len(), out.notes_text(), out.bytes.len());
            *artifact=Some(Artifact::new("drawings.pdf","application/pdf",out.bytes));
            Ok(format!("PDFPLOT generated {pages} pages ({len} bytes){notes}"))
        }
        "HVACLOAD" => {
            let s = crate::hvacload::summarize_hvac_loads(proj);
            Ok(format!("HVACLOAD {} rooms. {} {}", s.rooms.len(), s.summary(), s.basis_note))
        }
        "CARBON" => {
            let c = crate::hvacload::compute_embodied_carbon(proj);
            Ok(format!(
                "CARBON {:.1} kgCO2e ({:.2} tCO2e) - {}",
                c.total_co2e_kg,
                c.total_tco2e,
                c.basis_note
            ))
        }
        "TABCSV" => {
            use crate::hvacload::MechLawCheckStatus as S;
            let checks = crate::hvacload::evaluate_mech_law_checks(proj);
            let n = |st: S| checks.iter().filter(|r| r.status == st).count();
            let (csv, pumps) = crate::hvacload::tab_sheet(proj);
            let duties = if pumps.is_empty() { String::new() } else { format!("{} / ",pumps.join(" / ")) };
            *artifact=Some(Artifact::new("tab-balancing-sheet.csv","text/csv",csv.as_bytes()));
            let items=checks.iter().map(|r|format!("{} / {}: {}",r.stage,r.item,r.status.label_ko())).collect::<Vec<_>>().join(", ");
            Ok(format!(
                "TABCSV {duties}{} law checks: 확인 필요 {}, 양식만(미측정) {}, 미작성 {}, 해당 없음 {}; TAB 기록표 {} rows, 측정값 없음 ({} bytes) {items}",
                checks.len(),
                n(S::NeedsReview),
                n(S::FormOnly),
                n(S::Missing),
                n(S::NotApplicable),
                csv.lines().count().saturating_sub(1),
                csv.len()
            ))
        }
        "KECPANEL" => {
            // 4C W4 rule E12: the run record's supply_mode unless `supply=` overrides it here
            let supply = match kv.get("supply") {
                Some(s) => Some(crate::kecpanel::parse_supply_mode(s)?),
                None => None,
            };
            let rep = crate::kecpanel::evaluate_kec_project(proj, supply);
            *artifact=Some(Artifact::new("panel-schedule.csv","text/csv",crate::kecpanel::export_kec_panel_schedule_csv(&rep)));
            *warn = rep.violation_count > 0;
            Ok(format!(
                "KECPANEL {} panels ({} virtual), demand {:.1} kW (assumed), supply {}, incomer {}, violations {}, status {}{}{} - assumptions: {}",
                rep.panels.len(),
                rep.panels.iter().filter(|p| p.virtual_panel).count(),
                rep.total_demand_kw,
                rep.supply_mode.key(),
                crate::kecpanel::incomer_summary(&rep),
                rep.violation_count,
                rep.kec_status.name(),
                if rep.confirm_items.is_empty() { String::new() } else { format!(", 확인 항목: {}", rep.confirm_items.join(" / ")) },
                // 4C W6b (N1): how many notices (their text: the report, MCP evaluate_kec_panel)
                if rep.notices.is_empty() { String::new() } else { format!(", 알림 {}건", rep.notices.len()) },
                rep.assumptions.join(" ")
            ))
        }
        "NFPC" => {
            // Omitted: use the recorded pressure if available. Given: used as is,
            // so 0 or less is reported as not evaluable instead of silently replaced.
            let src = match kv.get("source_mpa") {
                None => None,
                Some(s) => Some(parse_f32(s).ok_or_else(|| format!("source_mpa: not a number: {s}"))?),
            };
            let rep = crate::nfpc::evaluate_project_nfpc103(proj, src);
            *warn = matches!(rep.status,crate::nfpc::NfpcStatus::NotEvaluable|crate::nfpc::NfpcStatus::Fail) || rep.shortfall_expected;
            Ok(format!("NFPC {}", rep.summary_line()))
        }
        "HUNTER" => {
            let san = crate::nfpc::evaluate_project_sanitary_units(proj);
            let dn = san
                .recommended_main_supply_dn_mm
                .map(|d| format!("DN{d:.0}"))
                .unwrap_or_else(|| "관경 없음".to_string());
            Ok(format!(
                "HUNTER FU {:.1}, DFU {:.1}, supply {}, {} - {}",
                san.total_supply_fu,
                san.total_drain_dfu,
                san.simultaneous_flow_lpm.map_or_else(||"산출 불가".into(),|v|format!("{v:.1} LPM")),
                dn,
                san.basis_note
            ))
        }
        "COBIE" => {
            let name = kv.get("title").map(|s| s.as_str()).unwrap_or(&proj.name);
            let (sum, json) =
                crate::openbim::export_cobie24_json(proj, name, &crate::openbim::cobie_created_on_now());
            *artifact=Some(Artifact::new("cobie-2.4.json","application/json",json.as_bytes()));
            // stage 5 O7: the problems and what is incomplete, without cell values
            Ok(format!("{} ({} bytes)", sum.line(), json.len()))
        }
        "EXPORT" => {
            let scope_lv = if pos.first().is_some_and(|s| s.eq_ignore_ascii_case("all")) {
                None
            } else {
                Some(*level)
            };
            let s = export_planscript(proj, scope_lv);
            let lines = s.lines().filter(|l| !l.trim().is_empty() && !l.trim().starts_with('#')).count();
            *artifact=Some(Artifact::new("export.planscript.txt","text/plain",s));
            Ok(format!("EXPORT {lines} commands"))
        }
        "ROUTE" => {
            let (a, za) = kv.get("from").or_else(|| kv.get("a")).and_then(|s| parse_pt(s)).ok_or("ROUTE requires from=(x,y[,z])")?;
            let (b, zb) = kv.get("to").or_else(|| kv.get("b")).and_then(|s| parse_pt(s)).ok_or("ROUTE requires to=(x,y[,z])")?;
            let z = kv.get("z").and_then(|s| parse_f32(s)).or(za).or(zb).unwrap_or_else(|| crate::autobim::level_heights(proj, *level).hs.duct);
            let segs = crate::autoroute::route_orthogonal(proj, *level, a, b);
            let kind_str = pos.first().map(|s| s.to_ascii_uppercase()).unwrap_or_else(|| "DUCT".into());
            if kind_str != "DUCT" && kind_str != "PIPE" {
                return Err(commands::route_kind_error(&pos[0]));
            }
            let mut made = std::collections::BTreeSet::new();
            for (p0, p1) in &segs {
                if kind_str == "PIPE" {
                    let dia = kv.get("dn").or_else(|| kv.get("dia")).and_then(|s| parse_f32(s)).unwrap_or(50.0).max(10.0);
                    let sys = kv.get("sys").map(|s| parse_pipe_sys(s)).transpose()?.unwrap_or(PipeSys::HwSupply);
                    made.insert(add_elem(proj, *level, Kind::Pipe { a: *p0, b: *p1, dia, z, sys }, kv));
                } else {
                    let w = kv.get("w").and_then(|s| parse_f32(s)).unwrap_or(400.0).max(50.0);
                    let h = kv.get("h").and_then(|s| parse_f32(s)).unwrap_or(300.0).max(50.0);
                    let sys = kv.get("sys").map(|s| parse_duct_sys(s)).transpose()?.unwrap_or(DuctSys::Supply);
                    made.insert(add_elem(proj, *level, Kind::Duct { a: *p0, b: *p1, w, h, z, sys }, kv));
                }
            }
            // the new pieces against the other systems in 3D, named (3)
            let mut clashes = crate::mepnet::clashing_pieces(proj, &made);
            for c in crate::bimcheck::engineering_clashes(proj,&Default::default()){
                use crate::clash::{Who,Group};
                if let (Who::Own(a),Who::Own(b))=(c.a,c.b){
                    if (c.groups.0==Group::Column||c.groups.1==Group::Column)&&(made.contains(&a)||made.contains(&b)){clashes.push((a,b));}
                }
            }
            let why = if segs.is_empty() { " (시작점과 끝점이 같아 만들 조각 없음)" } else { "" };
            Ok(take(warn, crate::autobim::CmdOut::new(
                format!("ROUTE {kind_str} created {} segments{why}{}", segs.len(), crate::mepnet::clash_note(&clashes)),
                segs.is_empty() || !clashes.is_empty(),
            )))
        }
        "CLEAR" => {
            let scope = pos.first().map(|s| s.to_ascii_lowercase()).unwrap_or_else(|| "level".into());
            if scope == "all" {
                proj.elements.clear();
                proj.run_table.clear_assignments(None);
                Ok("CLEAR all".into())
            } else {
                let lv = *level;
                proj.elements.retain(|e| e.level != lv);
                proj.run_table.clear_assignments(Some(lv));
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
            Ok(take(warn, crate::autobim::CmdOut::new(res.message(), res.remaining() > 0)))
        }
        "RISER" => {
            let (pt, _) = kv.get("at").or_else(|| pos.first().map(|s| s)).and_then(|s| parse_pt(s)).ok_or("RISER requires at=(x,y)")?;
            // 2g 1.2: without to=, the storey above must be one
            let to_lv = match kv.get("to").and_then(|s| s.parse::<usize>().ok()) {
                Some(t) => t,
                None => {
                    if let Some(m) = proj.next_storey_problem(*level, true) {
                        return Err(m);
                    }
                    proj.level_above(*level).unwrap_or(proj.levels.len())
                }
            };
            if kv.contains_key("to") && to_lv>=proj.levels.len(){return Err(format!("to={to_lv}: 0부터 {}까지",proj.levels.len()-1));}
            let kind_str = kv.get("kind").map(|s| s.to_ascii_uppercase()).unwrap_or_else(|| "PIPE".into());
            let rkind = match kind_str.as_str() {
                "DUCT" => crate::mepeng::RiserKind::DuctSupply,
                "TRAY" => crate::mepeng::RiserKind::Tray,
                "PIPE" => {
                    let sys = match kv.get("sys") {
                        None => PipeSys::HwSupply,
                        Some(s) => parse_riser_pipe_sys(s)?,
                    };
                    crate::mepeng::RiserKind::Pipe(sys)
                }
                other => return Err(format!("RISER kind={other}: PIPE, DUCT, TRAY 중 하나여야 합니다")),
            };
            let made = crate::mepeng::create_vertical_riser(proj, rkind, pt.x, pt.y, *level, to_lv);
            if let Some(reason) = made.conflict {
                return Err(reason);
            }
            let warn_it = (made.ids.is_empty() && made.selected.is_none()) || made.cut_from.is_some();
            let mut msg = made.message();
            // 2e 2.1: a pipe riser takes dn=; without it, the load joined to it sizes it;
            // with nothing joined, the default stays and the reply says so
            if let (crate::mepeng::RiserKind::Pipe(_), false) = (rkind, made.ids.is_empty()) {
                let ids: std::collections::BTreeSet<u64> = made.ids.iter().copied().collect();
                let set_dn = |proj: &mut Project, dn: f32| {
                    for &id in &ids {
                        if let Some(Kind::Pipe { dia, .. }) = proj.get_mut(id).map(|e| &mut e.kind) {
                            *dia = dn;
                        }
                    }
                };
                if let Some(dn) = kv.get("dn").and_then(|s| parse_f32(s)) {
                    set_dn(proj, dn);
                    msg.push_str(&format!(", DN{dn:.0} (준 값)"));
                } else {
                    let group = crate::mepnet::riser_groups(proj).into_iter().find(|g| g.stubs.iter().any(|s| ids.contains(&s.id)));
                    // 2g 3.3: two or more sources size it too (each feeding alone)
                    match group.filter(|g| g.need(1.0).is_some() && g.uncounted.is_none() && g.flow != crate::mepnet::Flow::Unknown) {
                        Some(g) => {
                            let done = crate::mepnet::size_new_risers_in(proj, &ids);
                            let dns: Vec<String> = done.iter().filter(|s| s.note.is_none()).map(|s| format!("{} DN{:.0}", proj.level_name(s.level), s.dn)).collect();
                            let none: Vec<String> = done.iter().filter_map(|s| s.note.clone()).collect();
                            let note = if g.flow == crate::mepnet::Flow::Many { "공급원이 2개 이상이라 각 공급원이 혼자 공급할 때 가장 큰 크기".to_string() } else { g.source_note(proj) };
                            if !dns.is_empty() {
                                msg.push_str(&format!(", 이어진 부하로 크기 정함 ({}; {note})", dns.join(", ")));
                            }
                            if !none.is_empty() {
                                msg.push_str(&format!(", {}", none.join(", ")));
                            }
                        }
                        None => {
                            let dn = ids.iter().next().and_then(|id| proj.get(*id)).map_or(100.0, |e| match e.kind {
                                Kind::Pipe { dia, .. } => dia,
                                _ => 100.0,
                            });
                            msg.push_str(&format!(", 이어진 부하를 셀 수 없어 기본 DN{dn:.0} (dn=으로 줄 수 있음)"));
                        }
                    }
                }
            }
            Ok(take(warn, crate::autobim::CmdOut::new(msg, warn_it)))
        }
        "BWO" => {
            let margin = kv.get("margin").and_then(|s| parse_f32(s)).unwrap_or(50.0);
            let ops = crate::mepeng::wall_sleeves(proj, margin);
            Ok(format!("BWO openings={}", ops.len()))
        }
        "HYDRONICS" => {
            let cfg = crate::mepeng::HydronicConfig::default();
            let rep = crate::mepeng::analyze_hydronics(proj, &cfg);
            let apply = pos.first().is_some_and(|s| s.eq_ignore_ascii_case("apply"));
            let changed = if apply {
                crate::mepeng::apply_recommended_pipe_sizes(proj, &rep)
            } else {
                0
            };
            if kv.get("index_run").and_then(|s| parse_bool_opt(s)).unwrap_or(false) {
                let crit = crate::mepeng::analyze_critical_index_runs(proj, &cfg);
                Ok(format!(
                    "HYDRONICS pipes={} resized={} max_tdh_m={} bv_picv={} ({})",
                    rep.rows.len(),
                    changed,
                    crit.max_tdh_m.map_or_else(||"N/A".into(),|x|format!("{x:.2}")),
                    crit.balancing_valves.len(),
                    crate::mepeng::hydronic_basis(&rep)
                ))
            } else {
                Ok(format!("HYDRONICS pipes={} resized={} ({})", rep.rows.len(), changed, crate::mepeng::hydronic_basis(&rep)))
            }
        }
        "AIRFLOW" => {
            let esp = kv.get("esp").and_then(|s| parse_bool_opt(s)).unwrap_or(false);
            if esp {
                let rep = crate::airflow::analyze_duct_esp_and_nc(proj);
                let basis=rep.basis.join(" / ");
                let Some(value)=rep.required_esp_pa else{
                    return Ok(format!("AIRFLOW esp_pa=unassessed peak_nc=unassessed unassessed_ducts={} ({basis})", rep.unassessed));
                };
                Ok(format!("AIRFLOW esp_pa={value:.1} peak_nc={:.1} nc_warn={} ({basis})",rep.peak_nc,rep.nc_warning_count))
            } else {
                let af = crate::airflow::compute(proj, &crate::airflow::Limits::default());
                let warn = af.ducts.iter().filter(|d| matches!(d.state, crate::airflow::State::Slow | crate::airflow::State::NoAir)).count();
                let fail = af.ducts.iter().filter(|d| matches!(d.state, crate::airflow::State::Fast | crate::airflow::State::Lossy)).count() + af.bounds.iter().filter(|b| b.short()).count();
                let mut text = format!("AIRFLOW ducts={} warn={warn} fail={fail} ({})", af.ducts.len(),crate::airflow::lim_basis(&Default::default()));
                for d in af.ducts.iter().filter(|d|d.source=="Q 태그" || d.conflict.is_some()).take(20) {
                    text.push_str(&format!(" / #{} {:.1} CMH {:.2} m/s {}",d.id,d.flow,d.v,d.basis()));
                }
                let skipped = af.ducts.iter().filter(|d| !d.measured()).count();
                if skipped > 0 {
                    text.push_str(&format!(" unassessed={skipped}"));
                }
                if af.parallel_design { text.push_str(" parallel_riser_split=assumed"); }
                for net in &af.bounds {
                    text.push_str(&format!(" · {}", net.description()));
                }
                Ok(text)
            }
        }
        "TRAYCHECK" => {
            // 4C W6b: the trays of the level (`all`: of every level), fed over the whole model
            let cfg = crate::mepeng::TrayConfig { level: kv.get("level").and_then(|s| s.parse::<usize>().ok()), ..Default::default() };
            let rep = crate::mepeng::analyze_cable_trays(proj, &cfg);
            let fails = rep.rows.iter().filter(|r| matches!(r.fill_status, crate::mepeng::CheckStatus::Over)).count();
            Ok(take(warn, crate::autobim::CmdOut::new(
                format!("TRAYCHECK trays={} fail={} ({})", rep.rows.len(), fails, crate::mepeng::tray_basis(&rep, cfg.cable_area_mm2)),
                fails > 0,
            )))
        }
        "ZONE_FLOOR" => {
            let lvl = kv.get("level").and_then(|s| s.parse::<usize>().ok()).unwrap_or(0);
            let w = kv.get("w").or_else(|| kv.get("width")).and_then(|s| parse_f32(s)).unwrap_or(24_000.0);
            let d = kv.get("d").or_else(|| kv.get("depth")).and_then(|s| parse_f32(s)).unwrap_or(16_000.0);
            let rx = kv.get("rooms_x").or_else(|| kv.get("rx")).and_then(|s| s.parse::<usize>().ok()).unwrap_or(3);
            let ry = kv.get("rooms_y").or_else(|| kv.get("ry")).and_then(|s| s.parse::<usize>().ok()).unwrap_or(2);
            let corr = kv.get("corridor").and_then(|s| parse_f32(s)).unwrap_or(2_400.0);
            crate::autobim::macro_zone_floor(proj, lvl, w, d, rx, ry, corr).map(|o| take(warn, o))
        }
        "AUTO_TERMINALS" => {
            let lvl = kv.get("level").and_then(|s| s.parse::<usize>().ok()).unwrap_or(0);
            let spacing = kv.get("spacing").and_then(|s| parse_f32(s)).unwrap_or(4_000.0);
            let num = |k: &str| -> Result<Option<f32>, String> {
                match kv.get(k) {
                    None => Ok(None),
                    Some(s) => parse_f32(s).map(Some).ok_or_else(|| format!("AUTO_TERMINALS {k}={s}: 숫자가 아닙니다")),
                }
            };
            let q = crate::autobim::terminal_cmh(num("cmh")?, num("cfm")?)?;
            crate::autobim::macro_auto_terminals(proj, lvl, spacing, q).map(|o| take(warn, o))
        }
        "AUTO_MEP_SYSTEM" => {
            let lvl = kv.get("level").and_then(|s| s.parse::<usize>().ok()).unwrap_or(0);
            let duct = kv.get("duct").map(|s| parse_bool_opt(s)==Some(true)).unwrap_or(true);
            let pipe = kv.get("pipe").map(|s| parse_bool_opt(s)==Some(true)).unwrap_or(true);
            let tray = kv.get("tray").map(|s| parse_bool_opt(s)==Some(true)).unwrap_or(true);
            crate::autobim::macro_auto_mep_system(proj, lvl, duct, pipe, tray).map(|o| take(warn, o))
        }
        "AUTO_SLEEVES" => {
            let lvl = kv.get("level").and_then(|s| s.parse::<usize>().ok());
            crate::autobim::refresh_sleeves(proj, lvl, kv.get("margin").and_then(|s|s.parse().ok()).unwrap_or(50.0)).map(|o| take(warn, o))
        }
        "BIMCHECK" => {
            // with the model's run record, or none (first reason `브리프 없이 채점함`);
            // the same names as every output (scoring-16)
            let card = crate::autobim::score_current(proj, run);
            let coverage = crate::coverage::warning(&card);
            *warn = !card.all_passed || coverage.is_some();
            let mut reasons = bimcheck_reasons(&card);
            if let Some(note) = coverage {
                reasons.push_str(" | ");
                reasons.push_str(note);
            }
            Ok(format!(
                "BIMCHECK verdict={} quality_score={:.1} model_basis_pct={:.1}% grade={} defects={} (정보 {}건) | {}",
                card.verdict.label(),
                card.total_score,
                card.model_basis_pct,
                card.grade_label(),
                card.defect_total,
                card.info_count(),
                reasons
            ))
        }
        _ => Err(format!("unknown command: {cmd}")),
    }
}

/// The first reason and, when that is not it, the one that decided the verdict (1.3).
fn bimcheck_reasons(card: &crate::bimcheck::BimScorecard) -> String {
    // 2d 2.6 (verdict-8): every reason that decides the verdict, each storey outside the
    // runs and what needs a check included
    let first = card.verdict_reasons.first().cloned().unwrap_or_else(|| card.headline());
    let decides = |r: &&String| ["심각 결함", "모델 값 항목", "품질 점수", "생성 실패", "평가 안 된 항목", "평가한 항목이 없음", "가정값으로 계산한 항목", "대상 밖", "확인 필요"].iter().any(|k| r.starts_with(k));
    let rest: Vec<&String> = card.verdict_reasons.iter().filter(decides).filter(|d| **d != first).collect();
    if rest.is_empty() {
        first
    } else {
        format!("{first} | 판정 이유: {}", rest.iter().map(|s| s.as_str()).collect::<Vec<_>>().join(" | "))
    }
}

// ---------------------------------------------------------------------------
// Bidirectional Model -> PlanScript serializer
// ---------------------------------------------------------------------------

/// Format a single element `Kind` as a `PlanScript` command line.
fn escaped(s:&str)->String{s.replace('\\',"\\\\").replace('"',"\"\"").replace('\n',"\\n")}
pub fn format_element_kind(kind: &Kind, mark: &str) -> String {
    let mark=escaped(mark);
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
            format!("WALL p1=({},{}) p2=({},{}) t={} h={} wt={wt_s}{mark_arg}", a.x, a.y, b.x, b.y, t, h)
        }
        Kind::Door { host, d, w, h, flip } => {
            format!("DOOR host={host} d={d} w={w} h={h} flip={flip}{mark_arg}")
        }
        Kind::Window { host, d, w, h, sill } => {
            format!("WINDOW host={host} d={d} w={w} h={h} sill={sill}{mark_arg}")
        }
        Kind::Column { p, w, d, h } => {
            format!("COLUMN p=({},{}) w={w} d={d} h={h}{mark_arg}", p.x, p.y)
        }
        Kind::Room { a, b, name, num } => {
            let (name,num)=(escaped(name),escaped(num));
            format!("ROOM a=({},{}) b=({},{}) name=\"{name}\" num=\"{num}\"{mark_arg}", a.x, a.y, b.x, b.y)
        }
        Kind::Grid { a, b, label } => {
            let label=escaped(label);
            format!("GRID a=({},{}) b=({},{}) label=\"{label}\"{mark_arg}", a.x, a.y, b.x, b.y)
        }
        Kind::Duct { a, b, w, h, z, sys } => {
            let sys_s = match sys {
                DuctSys::Supply => "sa",
                DuctSys::Return => "ra",
                DuctSys::Exhaust => "ea",
            };
            format!("DUCT from=({},{},{z}) to=({},{},{z}) w={w} h={h} sys={sys_s}{mark_arg}", a.x, a.y, b.x, b.y)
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
            format!("PIPE from=({},{},{z}) to=({},{},{z}) dn={dia} sys={sys_s}{mark_arg}", a.x, a.y, b.x, b.y)
        }
        Kind::Tray { a, b, w, h, z, sys } => {
            let sys_arg = if sys.is_power() { String::new() } else { format!(" sys={}", sys.key()) };
            format!("TRAY from=({},{},{z}) to=({},{},{z}) w={w} h={h}{sys_arg}{mark_arg}", a.x, a.y, b.x, b.y)
        }
        Kind::Equip { p, w, d, h, rot, et, name } => {
            let name=escaped(name);
            let et_s = match et {
                EquipType::Ahu => "ahu",
                EquipType::Fcu => "fcu",
                EquipType::Fan => "fan",
                EquipType::Pump => "pump",
                EquipType::Chiller => "chiller",
                EquipType::Custom(_) => "",
            };
            let kind=if let EquipType::Custom(id)=et{format!("part={id}")}else{format!("type={et_s}")};
            format!("EQUIP {kind} pos=({},{}) w={w} d={d} h={h} radians={rot} name=\"{name}\"{mark_arg}", p.x, p.y)
        }
        Kind::Terminal { p, size, flow, z, sys } => {
            let sys_s = match sys {
                DuctSys::Supply => "sa",
                DuctSys::Return => "ra",
                DuctSys::Exhaust => "ea",
            };
            format!("TERMINAL pos=({},{},{z}) size={size} flow={flow} sys={sys_s}{mark_arg}", p.x, p.y)
        }
        Kind::Sprinkler { p, z } => {
            format!("SPRINKLER pos=({},{},{z}){mark_arg}", p.x, p.y)
        }
        Kind::Light { p, w, d, z, rot } => {
            format!("LIGHT pos=({},{},{z}) w={w} d={d} radians={rot}{mark_arg}", p.x, p.y)
        }
        Kind::Panel { p, w, d, h, rot, name } => {
            let name=escaped(name);
            format!("PANEL pos=({},{}) w={w} d={d} h={h} radians={rot} name=\"{name}\"{mark_arg}", p.x, p.y)
        }
        Kind::Dim { a, b, off } => {
            format!("DIM a=({},{}) b=({},{}) off={off}", a.x, a.y, b.x, b.y)
        }
        Kind::Text { p, s, size } => {
            let s=escaped(s);
            format!("TEXT p=({},{}) s=\"{s}\" size={size}", p.x, p.y)
        }
    }
}

/// Serialize a `Project` (all levels when `level` is `None`, or a single level)
/// into executable `PlanScript` text.
pub fn export_planscript(proj: &Project, level: Option<usize>) -> String {
    let mut out=format!("# 빠짐: {}\n",omissions(proj).join(", "));
    let statement=|i:usize|{
        let l=&proj.levels[i];
        format!("LEVEL \"{}\" index={} elev={} h={}\n",escaped(&l.name),if level.is_some(){0}else{i},l.elev,l.height)
    };
    for i in 0..proj.levels.len(){if level.is_none_or(|lv|lv==i){out.push_str(&statement(i));}}
    let hosted:std::collections::BTreeSet<u64>=proj.elements.iter().filter_map(|e|match e.kind{Kind::Door{host,..}|Kind::Window{host,..}=>Some(host),_=>None}).collect();
    let mut last=None;
    for e in &proj.elements {
        if level.is_some_and(|lv|lv!=e.level)||e.level>=proj.levels.len(){continue;}
        if last!=Some(e.level){out.push_str(&statement(e.level));last=Some(e.level);}
        let mut text=format_element_kind(&e.kind,&e.mark);
        match e.kind {
            Kind::Wall{..} if hosted.contains(&e.id)=>text.push_str(&format!(" as=$w{}",e.id)),
            Kind::Door{host,..}|Kind::Window{host,..}=>text=text.replacen(&format!("host={host}"),&format!("host=$w{host}"),1),
            _=>{}
        }
        if !e.note.is_empty(){text.push_str(&format!(" note=\"{}\"",escaped(&e.note)));}
        out.push_str(&format!("{text} eid={}\n",e.id));
    }
    out
}
pub fn omissions(p:&Project)->Vec<String>{
    [("밑그림",p.underlays.len()),("단가",p.prices.len()),("뷰",p.views.len()),("사용자 부품 정의",p.parts.len()),("CAD 물량",p.cad_qty.len()),("NWD",p.nwlinks.len()),("실행 표",p.run_table.rows.len()),("BOM 초안",usize::from(p.bom_draft.is_some()))].iter().map(|(key,n)|format!("{key} {n}")).collect()
}

// ---------------------------------------------------------------------------
// Atomic transaction execution on App
// ---------------------------------------------------------------------------

/// Colour of a result line that reports a problem.
pub const WARN_COLOR: Color32 = Color32::from_rgb(0xFB, 0xBF, 0x24);

pub fn result_lines(outcomes: &[LineOutcome]) -> Vec<(String, bool)> {
    outcomes
        .iter()
        .filter(|o| o.ok)
        .map(|o| {
            (format!("L{}: {}", o.line_no, o.message), o.warn)
        })
        .collect()
}

/// Command-line lines for an applied script: the change summary (or the failed lines when
/// nothing changed), then what the generating and checking commands made or found, with
/// their reasons, in the warning colour when they report a problem.
pub fn script_echoes(prev: &ScriptPreview, source: EchoSource, label: &str, model_changed: bool) -> Vec<EchoEntry> {
    let mut out = Vec::new();
    if model_changed {
        out.push(EchoEntry { source, text: format!("{} ({})", label, prev.delta.summary()), is_err: prev.err_count > 0, warn: false });
    }
    for o in &prev.outcomes {
        out.push(EchoEntry{source,text:format!("L{}: {}",o.line_no,o.message),is_err:!o.ok,warn:o.warn});
    }
    out
}

impl ScriptPreview {
    /// Both the editor and the MCP server keep the active record outside Project.
    /// A reopened project has the table only and stays that way.
    pub fn update_record(&self, before: &Project, run: &mut Option<std::sync::Arc<crate::autobim::RunRecord>>) {
        if run.is_some() && before.run_table != self.proj.run_table {
            *run = crate::autobim::RunRecord::after_clear(&self.proj).map(std::sync::Arc::new);
        }
    }
}

pub(crate) fn commit_script(before:&Project,view:usize,run:Option<std::sync::Arc<crate::autobim::RunRecord>>,prev:&ScriptPreview,partial:bool)->Result<Option<UndoEntry>,String>{
    if prev.err_count!=0&&(!partial||prev.ok_count==0){return Err(format!("오류 {}줄, 적용하지 않음",prev.err_count));}
    Ok(UndoEntry::for_change(before,&prev.proj,!prev.delta.is_empty()||before.next_id!=prev.proj.next_id,view,run))
}

pub(crate) fn history(script:&str)->Vec<bool>{
    commands::lines(script).into_iter().filter_map(|(_,s)|match parse_line(s).ok()?.spec.name{"UNDO"=>Some(true),"REDO"=>Some(false),_=>None}).collect()
}

/// Simulate just the requested history edges. A later invalid line must not consume an undo.
pub fn preview_editor(app:&App,script:&str)->ScriptPreview{
    let steps=history(script);
    if steps.is_empty(){return preview_script_with(&app.proj,app.level(),script,app.run_record.as_deref());}
    let mut p=app.proj.clone();let mut run=app.run_record.clone();let mut cur=app.cur_view;
    let mut undo:Vec<_>=app.undo_stack.iter().rev().take(steps.len()).rev().cloned().collect();
    let mut redo:Vec<_>=app.redo_stack.iter().rev().take(steps.len()).rev().cloned().collect();
    for back in steps {
        let (from,to)=if back{(&mut undo,&mut redo)}else{(&mut redo,&mut undo)};
        let other=from.pop().and_then(|e|match e {
            UndoEntry::Whole(project,_,r)=>{cur=0;Some(UndoEntry::Whole(Box::new(std::mem::replace(&mut p,*project)),None,std::mem::replace(&mut run,r)))},
            _=>e.try_swap_into(&mut p,UndoSide{cur_view:&mut cur,run:&mut run}).ok()
        });
        let Some(other)=other else{
            let mut prev=preview_script(&app.proj,app.level(),"");
            prev.err_count=1;
            prev.outcomes.push(LineOutcome{ok:false,line_no:1,raw:script.into(),message:"되돌릴 수 있는 이력이 없습니다.".into(),warn:false,artifact:None});return prev;
        };
        to.push(other);
    }
    preview_script_with(&p,p.views.get(cur).map_or(0,|v|v.level),script,run.as_deref())
}
pub fn apply_script(app:&mut App,script:&str,source:EchoSource,label:&str)->ScriptResult{
    let prev=preview_editor(app,script);
    apply_preview(app,script,prev,source,label,false)
}
pub fn apply_preview(app:&mut App,script:&str,prev:ScriptPreview,source:EchoSource,label:&str,partial:bool)->ScriptResult{
    let allowed=prev.err_count==0||(partial&&prev.ok_count>0);
    if allowed{
        for undo in history(script){if undo{app.undo();}else{app.redo();}}
    }
    let action=commit_script(&app.proj,app.cur_view,app.run_record.clone(),&prev,partial);
    let echoes=script_echoes(&prev,source,label,matches!(action,Ok(Some(_))));
    match action{
        Err(msg)=>{app.cmdbar.push_echo(source,msg.clone(),true);app.status=msg;}
        Ok(entry)=>{
            if let Some(e)=entry{
                app.push_entry(e);
                prev.update_record(&app.proj,&mut app.run_record);
                app.proj=prev.proj;
                crate::parts::sync(&app.proj.parts);
                app.levels_changed();app.changed();
                app.status=format!("{} ({})",label,prev.delta.summary());
            }
            app.focus_script_level(prev.active_level);
            for artifact in prev.outcomes.iter().filter_map(|o|o.artifact.as_ref()){
                if source==EchoSource::User{
                    let ext=artifact.name.rsplit('.').next().unwrap_or("txt");
                    app.save_file(artifact.name,artifact.name,(artifact.mime,&[ext]),&artifact.bytes);
                }else{app.cmdbar.push_echo(source,"파일은 명령줄에서 저장하세요.",false);}
            }
        }
    }
    for e in echoes{app.cmdbar.push_entry(e);}
    ScriptResult{delta:if allowed{prev.delta}else{StepDelta::default()},outcomes:prev.outcomes,ok_count:prev.ok_count,err_count:prev.err_count}
}

// ---------------------------------------------------------------------------
// Bottom command-line console UI
// ---------------------------------------------------------------------------

impl App {
    pub(crate) fn focus_script_level(&mut self,level:usize){
        if self.level()!=level {
            if let Some(i)=self.proj.views.iter().position(|v|v.level==level){self.cur_view=i;}
        }
    }
    pub fn echo(&mut self, source: EchoSource, text: impl Into<String>) {
        self.cmdbar.push_echo(source, text, false);
    }

    pub fn command_bar(&mut self, ui: &mut egui::Ui) {
        let mut run_cmd: Option<String> = None;
        let mut open_copilot = false;

        ui.vertical(|ui| {
            // Scrollback includes the individual command failures.
            if self.cmdbar.open {
                egui::ScrollArea::vertical().max_height(70.).stick_to_bottom(true).show(ui,|ui|{
                let start = self.cmdbar.log.len().saturating_sub(200);
                for entry in &self.cmdbar.log[start..] {
                    let col = if entry.is_err {
                        Color32::from_rgb(0xFF, 0x80, 0x80)
                    } else if entry.warn {
                        WARN_COLOR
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
                });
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

    /// A4: RISER PIPE takes the system; an unknown one is an error, not hot water.
    #[test]
    fn riser_pipe_takes_the_system() {
        let prev = preview_script(&Project::blank(), 0, "RISER at=(1000,1000) to=1 sys=fire");
        assert_eq!(prev.err_count, 0, "{:?}", prev.outcomes);
        let sys: Vec<PipeSys> = prev.proj.elements.iter().filter_map(|e| match e.kind {
            Kind::Pipe { sys, .. } => Some(sys),
            _ => None,
        }).collect();
        assert!(!sys.is_empty() && sys.iter().all(|s| *s == PipeSys::Fire), "{sys:?}");
        let prev = preview_script(&Project::blank(), 0, "RISER at=(1000,1000) to=1 sys=steam");
        assert_eq!(prev.err_count, 1);
        assert!(prev.outcomes[0].message.contains("steam"), "{:?}", prev.outcomes);
        assert!(prev.proj.elements.is_empty());
        let prev = preview_script(&Project::blank(), 0, "RISER at=(1000,1000) to=1 kind=gas");
        assert_eq!(prev.err_count, 1, "{:?}", prev.outcomes);
    }

    /// Stage 2 fix (manual-2, manual-3): a router that makes nothing says why, in the
    /// warning colour; one that skips connected fixtures says how many; HELP lists what
    /// each generating command needs.
    #[test]
    fn command_results_say_why_nothing_was_made() {
        let one = |script: &str| -> (String, bool) {
            let prev = preview_script(&Project::blank(), 0, script);
            assert_eq!(prev.err_count, 0, "{:?}", prev.outcomes);
            let lines = result_lines(&prev.outcomes);
            assert_eq!(lines.len(),script.lines().count(),"{lines:?}");
            lines.last().unwrap().clone()
        };
        for (cmd, why) in [
            ("AUTOROUTE PIPE", "스프링클러 헤드 없음(이 명령은 소화배관만 만듦)"),
            ("AUTOROUTE DUCT", "디퓨저 없음(이 명령은 AHU/FCU, 송풍기에서 디퓨저로 가는 덕트만 만듦)"),
            ("AUTOROUTE TRAY", "조명이나 AHU 없음(이 명령은 분전반에서 조명과 AHU로 가는 트레이만 만듦)"),
        ] {
            let (text, warn) = one(cmd);
            assert!(text.starts_with("L1: ") && text.contains("created 0") && text.contains(why), "{cmd}: {text}");
            assert!(warn, "{cmd}: {text}");
        }
        // heads but no riser or fire pipe
        let (text, warn) = one("SPRINKLER pos=(3000,3000,2700)\nAUTOROUTE PIPE");
        assert!(text.contains("소화 입상이나 기존 소화배관이 없음") && text.contains("미도달 1") && warn, "{text}");
        // a second run skips what the first connected, and that is not a problem
        let floor = "ZONE_FLOOR w=24000 d=16000 rooms_x=3 rooms_y=2\nAUTO_TERMINALS cmh=550\nAUTO_MEP_SYSTEM\n";
        let prev = preview_script(&Project::blank(), 0, &format!("{floor}AUTOROUTE DUCT"));
        assert_eq!(prev.err_count, 0, "{:?}", prev.outcomes);
        let lines = result_lines(&prev.outcomes);
        let (text, warn) = lines.last().cloned().expect("result");
        let terminals = prev.proj.elements.iter().filter(|e| matches!(e.kind, Kind::Terminal { .. })).count();
        assert!(terminals > 0);
        assert!(text.contains(&format!("AUTOROUTE DUCT created 0 ducts, 이미 연결 {terminals}개, 미도달 0, 막힘 0")), "{text}");
        assert!(!warn, "{text}");
        assert!(lines.len() >= 4, "{lines:?}");
        // the command line shows them, a problem in the warning colour
        let prev = preview_script(&Project::blank(), 0, "WALL p1=(0,0) p2=(6000,0)\nAUTOROUTE PIPE");
        let echoes = script_echoes(&prev, EchoSource::User, "PlanScript", true);
        assert!(echoes[0].text.starts_with("PlanScript (") && !echoes[0].warn, "{echoes:?}");
        assert!(echoes.iter().any(|e| e.warn && !e.is_err && e.text.contains("스프링클러 헤드 없음")), "{echoes:?}");
        let prev = preview_script(&Project::blank(), 0, "AUTOROUTE DUCT");
        let echoes = script_echoes(&prev, EchoSource::Ai, "AI Copilot", false);
        assert!(echoes.len() == 1 && echoes[0].warn && echoes[0].text.contains("디퓨저 없음"), "{echoes:?}");
        let h = help_text();
        for need in ["SPRINKLER와 RISER kind=pipe sys=fire", "소화배관만 만듦", "PANEL과 LIGHT 또는 AHU", "TERMINAL과 EQUIP type=ahu|fcu", "필요: ROOM"] {
            assert!(h.contains(need), "help lacks {need}");
        }
    }

    /// Stage 2 fix: warning lines are the ones with a problem in them.
    #[test]
    fn result_warns_on_problems_only() {
        // 3 (commands-4..): each command sets its own flag; the same cases the word
        // search covered, now from the reports
        use crate::autoroute::RouteReport;
        let rep = |f: &dyn Fn(&mut RouteReport)| {
            let mut r = RouteReport { created: vec![1, 2, 3], ..Default::default() };
            f(&mut r);
            r.warns()
        };
        assert!(!rep(&|_| {}));
        assert!(!rep(&|r| {
            r.created.clear();
            r.skipped = 3;
        }));
        assert!(rep(&|r| r.unreached = vec![7, 8]));
        assert!(rep(&|r| r.blocked = 10));
        assert!(rep(&|r| r.why("공급 풍량 0이라 연결 안 함 1개".into())));
        assert!(rep(&|r| r.limited = true));
        let warns = |script: &str| {
            let prev = preview_script(&Project::blank(), 0, script);
            assert_eq!(prev.err_count, 0, "{:?}", prev.outcomes);
            result_lines(&prev.outcomes).iter().rev().take(1).map(|l| l.1).collect::<Vec<bool>>()
        };
        assert_eq!(warns("TRAYCHECK"), vec![false]);
        // a duct over a pipe crossing mid-span: resolved, no warning; a pipe too short to
        // bridge stays and warns
        let cross = "DUCT a=(0,1000) b=(4000,1000) w=400 h=300 z=2800
PIPE a=(2000,0) b=(2000,2000) dn=100 z=2800 sys=supply
CROSSING";
        assert_eq!(warns(cross), vec![false]);
        let short = "DUCT a=(0,1000) b=(4000,1000) w=400 h=300 z=2800
PIPE a=(2000,700) b=(2000,1300) dn=100 z=2800 sys=supply
CROSSING";
        assert_eq!(warns(short), vec![true]);
        // a TIE_IN that leaves a height to the connection point warns
        assert_eq!(warns("PIPE a=(0,0) b=(4000,0) dn=50 z=2800 sys=supply
TIE_IN pipe pos=(4000,2000,3300)"), vec![true]);
        assert_eq!(warns("PIPE a=(0,0) b=(4000,0) dn=50 z=2800 sys=supply
TIE_IN pipe pos=(4000,2000,2800)"), vec![false]);
        // commands-7: a new pipe through a duct at its height is named, whatever the
        // direction; one under it is clear
        let duct = "DUCT a=(0,1000) b=(4000,1000) w=400 h=300 z=2800
";
        let prev = preview_script(&Project::blank(), 0, &format!("{duct}ROUTE PIPE from=(2000,0) to=(2000,2000) z=2800 dn=100"));
        let lines = result_lines(&prev.outcomes);
        assert!(lines[1].1 && lines[1].0.contains("다른 계통과 겹침 1곳 (#2-#1)"), "{lines:?}");
        assert_eq!(warns(&format!("{duct}ROUTE PIPE from=(2000,0) to=(2000,2000) z=2500 dn=100")), vec![false]);
        assert_eq!(warns(&format!("{duct}ROUTE PIPE from=(0,1000) to=(3000,1000) z=2800 dn=100")), vec![true]);
    }

    /// Stage 2 fix (manual): RISER takes the PIPE names for the system.
    #[test]
    fn riser_takes_the_pipe_system_names() {
        for (name, want) in [("supply", PipeSys::HwSupply), ("hws", PipeSys::HwSupply), ("return", PipeSys::HwReturn), ("drain", PipeSys::Sanitary), ("cold", PipeSys::ColdWater), ("hot", PipeSys::HotWater), ("fp", PipeSys::Fire)] {
            let prev = preview_script(&Project::blank(), 0, &format!("RISER at=(1000,1000) to=1 sys={name}"));
            assert_eq!(prev.err_count, 0, "{name}: {:?}", prev.outcomes);
            assert!(prev.proj.elements.iter().all(|e| matches!(e.kind, Kind::Pipe { sys, .. } if sys == want)), "{name}");
            assert_eq!(parse_pipe_sys(name).unwrap(), want, "PIPE sys={name}");
        }
    }

    /// Stage 2 fix (router-3): AUTO_MEP_SYSTEM run twice gives the same counts: ducts,
    /// chilled water, fire pipes and trays already fed from their sources are skipped.
    #[test]
    fn auto_mep_system_twice_adds_nothing() {
        let floor = "ZONE_FLOOR w=24000 d=16000 rooms_x=3 rooms_y=2\nAUTO_TERMINALS cmh=550\nAUTO_MEP_SYSTEM\n";
        let count = |p: &Project| -> [usize; 4] {
            let mut c = [0usize; 4];
            for e in &p.elements {
                match e.kind {
                    Kind::Duct { .. } => c[0] += 1,
                    Kind::Pipe { sys: PipeSys::Fire, .. } => c[2] += 1,
                    Kind::Pipe { .. } => c[1] += 1,
                    Kind::Tray { .. } => c[3] += 1,
                    _ => {}
                }
            }
            c
        };
        let floor = floor.replace("AUTO_MEP_SYSTEM", "RISER at=(1500,6000) to=1 sys=hws\nRISER at=(1800,6000) to=1 sys=hwr\nAUTO_MEP_SYSTEM");
        let once = preview_script(&Project::blank(), 0, &floor);
        assert_eq!(once.err_count, 0, "{:?}", once.outcomes);
        let c1 = count(&once.proj);
        assert!(c1.iter().all(|n| *n > 0), "{c1:?}");
        let twice = preview_script(&once.proj, 0, "AUTO_MEP_SYSTEM");
        assert_eq!(twice.err_count, 0, "{:?}", twice.outcomes);
        assert_eq!(count(&twice.proj), c1, "{:?}", twice.outcomes);
    }

    /// A4: AUTO_TERMINALS takes cmh= or cfm= (converted), not both.
    #[test]
    fn auto_terminals_takes_cmh_or_cfm() {
        let floor = "ZONE_FLOOR w=24000 d=16000 rooms_x=3 rooms_y=2\n";
        let flows = |script: &str| -> (usize, Vec<f32>) {
            let prev = preview_script(&Project::blank(), 0, &format!("{floor}{script}"));
            let f = prev.proj.elements.iter().filter_map(|e| match e.kind {
                Kind::Terminal { flow, .. } => Some(flow),
                _ => None,
            }).collect();
            (prev.err_count, f)
        };
        let (err, f) = flows("AUTO_TERMINALS cfm=300");
        assert_eq!(err, 0);
        assert!(!f.is_empty() && f.iter().all(|q| (q - 509.7).abs() < 0.1), "{f:?}");
        let (err, f) = flows("AUTO_TERMINALS cmh=600");
        assert_eq!(err, 0);
        assert!(!f.is_empty() && f.iter().all(|q| *q == 600.0), "{f:?}");
        let (err, f) = flows("AUTO_TERMINALS");
        assert_eq!(err, 0);
        assert!(!f.is_empty() && f.iter().all(|q| *q == 250.0), "{f:?}");
        let (err, f) = flows("AUTO_TERMINALS cmh=600 cfm=300");
        assert_eq!(err, 1);
        assert!(f.is_empty());
    }

    /// A4: AUTOROUTE keeps its message and adds unreached / blocked counts.
    #[test]
    fn autoroute_reports_unreached_and_blocked() {
        let script = "EQUIP type=ahu pos=(2000,1500)\nTERMINAL pos=(6000,3000,2700) flow=600 sys=sa\nAUTOROUTE DUCT\nAUTOROUTE PIPE";
        let prev = preview_script(&Project::blank(), 0, script);
        assert_eq!(prev.err_count, 0, "{:?}", prev.outcomes);
        let duct = &prev.outcomes[2].message;
        assert!(duct.starts_with("AUTOROUTE DUCT created ") && duct.contains(", 미도달 0, 막힘 0"), "{duct}");
        // no heads and no fire riser: nothing to do, and it says why
        let pipe = &prev.outcomes[3].message;
        assert!(pipe.starts_with("AUTOROUTE PIPE created 0 pipes, 미도달 0, 막힘 0"), "{pipe}");
    }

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

    #[test]
    fn wave7_outputs_say_what_was_assumed() {
        let proj = crate::sample::sample_project();
        let msg = |line: &str| {
            let res = preview_script(&proj, 0, line);
            assert_eq!(res.err_count, 0, "{:?}", res.outcomes);
            format!("{:?}", res.outcomes)
        };
        let nfpc = msg("NFPC");
        assert!(nfpc.contains("급수압 미입력") && !nfpc.contains("0.45 MPa"), "{nfpc}");
        assert!(!nfpc.contains("pass="), "{nfpc}");
        let zero = msg("NFPC source_mpa=0");
        assert!(zero.contains("판정 불가") || zero.contains("해당 없음"), "{zero}");
        assert!(!zero.contains("0.45"), "a zero supply must not become 0.45: {zero}");
        let tab = msg("TABCSV");
        assert!(tab.contains("측정값 없음") && !tab.contains(" ok "), "{tab}");
        let kec = msg("KECPANEL");
        assert!(kec.contains("assumed") && !kec.contains("ok="), "{kec}");
        // The assumptions themselves, not a pointer to a report PlanScript does not return.
        assert!(!kec.contains("see report.assumptions"), "{kec}");
        assert!(kec.contains("Power factors") && kec.contains("Demand factors") && kec.contains("Voltage and phase"), "{kec}");
        assert!(kec.contains("_on_assumed_values") || kec.contains("not_applicable"), "{kec}");
        let hunter = msg("HUNTER");
        assert!(hunter.contains("추정값"), "{hunter}");
        let carbon = msg("CARBON");
        assert!(carbon.contains("고정 질량") && carbon.contains("간이 추정") && carbon.contains("디퓨저"), "{carbon}");
        let hvac = msg("HVACLOAD");
        assert!(hvac.contains(crate::hvacload::LOAD_BASIS_NOTE) && !hvac.contains("가상존"), "{hvac}");
        let spool = msg("SPOOL");
        let note = crate::fabspool::analyze_fab_spools(&proj).coverage_note;
        assert!(spool.contains(&format!("살수점검={note}")), "{spool}");
        assert!(spool.contains("NFPC 103 살수 계산 아님") && !spool.contains("coverage_ok"), "{spool}");

        // An empty model: virtual zones with their fixed area, no pipe size for sanitary.
        let blank = crate::model::Project::blank();
        let bmsg = |line: &str| format!("{:?}", preview_script(&blank, 0, line).outcomes);
        let bh = bmsg("HVACLOAD");
        assert!(bh.contains("실 없음") && bh.contains("해당 없음") && !bh.contains("100 m2 고정"), "{bh}");
        let bs = bmsg("HUNTER");
        assert!(bs.contains("관경 없음") && !bs.contains("DN"), "{bs}");
        let bk = bmsg("KECPANEL");
        assert!(bk.contains("not_applicable"), "{bk}");
        let mut lit = crate::model::Project::blank();
        lit.add(0, crate::model::Kind::Light { p: crate::model::p2(1000.0, 1000.0), w: 600.0, d: 600.0, z: 2700.0, rot: 0.0 });
        let lk = format!("{:?}", preview_script(&lit, 0, "KECPANEL").outcomes);
        assert!(lk.contains("(1 virtual)") && lk.contains("LP-1층"), "{lk}");
    }

    /// geometry-12 (1.4): lights and diffusers keep their bodies off the columns. A 500 mm
    /// column is put where AUTO_TERMINALS placed a light; run again, no light or diffuser
    /// overlaps it in plan.
    #[test]
    fn lights_and_diffusers_keep_off_the_columns() {
        let mut base = Project::blank();
        base.levels.truncate(1);
        base.levels[0].height = 3_900.0;
        let floor = "ZONE_FLOOR w=20000 d=12000 rooms_x=3 rooms_y=2\n";
        let first = preview_script(&base, 0, &format!("{floor}AUTO_TERMINALS cmh=550\n"));
        let spot = first.proj.elements.iter().find_map(|e| match &e.kind { Kind::Light { p, .. } => Some(*p), _ => None }).expect("a light");
        let mut with_col = preview_script(&base, 0, floor).proj;
        with_col.add(0, Kind::Column { p: spot, w: 500.0, d: 500.0, h: 3_900.0 });
        let second = preview_script(&with_col, 0, "AUTO_TERMINALS cmh=550\n");
        let mut seen = 0;
        for e in &second.proj.elements {
            let (q, hw, hd) = match &e.kind {
                Kind::Light { p, w, d, .. } => (*p, w * 0.5, d * 0.5),
                Kind::Terminal { p, size, .. } => (*p, size * 0.5, size * 0.5),
                _ => continue,
            };
            seen += 1;
            assert!(!((q.x - spot.x).abs() < hw + 250.0 && (q.y - spot.y).abs() < hd + 250.0), "#{} at {q:?} on the column at {spot:?}", e.id);
        }
        assert!(seen > 10, "{seen}");
    }

    /// 3 (commands-14): AUTO_TERMINALS skips a room only for supply diffusers. A room
    /// with only a return grille gets its supply; a room with one 100 CMH supply diffuser
    /// is kept as it is and named with its shortfall.
    #[test]
    fn auto_terminals_skip_only_rooms_with_supply() {
        let mut base = Project::blank();
        base.levels.truncate(1);
        base.levels[0].height = 3_900.0;
        let floor = "ZONE_FLOOR w=20000 d=12000 rooms_x=3 rooms_y=2
";
        let first = preview_script(&base, 0, &format!("{floor}AUTO_TERMINALS cmh=550
"));
        let ds: Vec<P2> = first.proj.elements.iter().filter_map(|e| match &e.kind { Kind::Terminal { p, .. } => Some(*p), _ => None }).collect();
        let (p1, p2_) = (ds[0], *ds.iter().find(|p| p.dist(ds[0]) > 9000.0).expect("a far diffuser"));
        let mut proj = preview_script(&base, 0, floor).proj;
        proj.add(0, Kind::Terminal { p: p1, size: 600.0, z: 2700.0, flow: 300.0, sys: DuctSys::Return });
        proj.add(0, Kind::Terminal { p: p2_, size: 600.0, z: 2700.0, flow: 100.0, sys: DuctSys::Supply });
        let second = preview_script(&proj, 0, "AUTO_TERMINALS cmh=550
");
        let room_of = |p: P2| {
            second.proj.elements.iter().find_map(|e| match &e.kind {
                Kind::Room { a, b, .. } if p.x >= a.x.min(b.x) && p.x <= a.x.max(b.x) && p.y >= a.y.min(b.y) && p.y <= a.y.max(b.y) => Some((*a, *b)),
                _ => None,
            })
        };
        let supply_near = |p: P2| {
            let (a, b) = room_of(p).expect("a room");
            let inside = |q: P2| q.x >= a.x.min(b.x) && q.x <= a.x.max(b.x) && q.y >= a.y.min(b.y) && q.y <= a.y.max(b.y);
            second.proj.elements.iter().filter(|e| matches!(e.kind, Kind::Terminal { p: q, sys: DuctSys::Supply, .. } if inside(q))).count()
        };
        assert!(supply_near(p1) >= 1, "the room with a return grille has no supply");
        assert_eq!(supply_near(p2_), 1, "the room with a supply diffuser was given more");
        let lines = result_lines(&second.outcomes);
        assert!(lines[0].1 && lines[0].0.contains(", 설치 100 CMH") && lines[0].0.contains(": 필요 "), "{lines:?}");
    }

    /// 3 (commands-17): RISER and SHAFT run twice at one spot add nothing the second time;
    /// a RISER past the top level is rejected, and the note and result give the real range.
    #[test]
    fn riser_and_shaft_run_twice_add_nothing() {
        let mut base = Project::blank();
        base.levels.truncate(2);
        let invalid=preview_script(&base,0,"RISER at=(1000,1000) to=5");
        assert_eq!(invalid.err_count,1);
        assert!(invalid.proj.elements.is_empty());
        let once = preview_script(&base, 0, "RISER at=(1000,1000) to=1");
        assert_eq!(once.proj.elements.len(), 2);
        assert!(once.proj.elements.iter().all(|e| e.note.starts_with("RISER 1층->2층 ")), "{:?}", once.proj.elements.iter().map(|e| &e.note).collect::<Vec<_>>());
        let l = result_lines(&once.outcomes);
        assert!(!l[0].1 && l[0].0.contains("(1층->2층)"), "{l:?}");
        let twice = preview_script(&once.proj, 0, "RISER at=(1000,1000) to=1");
        assert_eq!(twice.proj.elements.len(), 2);
        assert!(result_lines(&twice.outcomes)[0].0.contains("건너뛴 층 2개"));
        let shaft = preview_script(&base, 0, "SHAFT pos=(5000,5000) levels=2");
        let n = shaft.proj.elements.len();
        let again = preview_script(&shaft.proj, 0, "SHAFT pos=(5000,5000) levels=2");
        assert_eq!(again.proj.elements.len(), n);
        assert!(result_lines(&again.outcomes)[0].0.contains("요소 0개 생성, 같은 자리에 있어 건너뜀 2층"), "{:?}", result_lines(&again.outcomes));
    }

    /// 3 (commands-16): after a duct grows from 400 x 300 to 800 x 400, AUTO_SLEEVES again
    /// writes its marker's new size (margin 50 each side: 500 x 400 -> 900 x 500); a
    /// marker whose text the user changed is kept and named.
    #[test]
    fn sleeve_markers_follow_the_duct_size() {
        let s = "WALL p1=(2000,0) p2=(2000,4000) h=4000
DUCT a=(0,1000) b=(4000,1000) w=400 h=300 z=2800
DUCT a=(0,3000) b=(4000,3000) w=400 h=300 z=2800
AUTO_SLEEVES";
        let first = preview_script(&Project::blank(), 0, s);
        let texts = |p: &Project| p.elements.iter().filter_map(|e| match &e.kind { Kind::Text { s, .. } => Some(s.clone()), _ => None }).collect::<Vec<_>>();
        assert_eq!(texts(&first.proj), vec!["BWO-D 500x400", "BWO-D 500x400"]);
        let mut proj = first.proj.clone();
        for e in proj.elements.iter_mut() {
            match &mut e.kind {
                Kind::Duct { w, h, .. } => (*w, *h) = (800.0, 400.0),
                Kind::Text { s, p, .. } if p.y > 2000.0 => *s = "슬리브 S-2".into(),
                _ => {}
            }
        }
        let again = preview_script(&proj, 0, "AUTO_SLEEVES");
        assert_eq!(texts(&again.proj), vec!["BWO-D 900x500", "슬리브 S-2"]);
        let l = result_lines(&again.outcomes);
        assert!(l[0].1 && l[0].0.contains("크기를 고친 마커 1개") && l[0].0.contains("'슬리브 S-2', 필요 'BWO-D 900x500'"), "{l:?}");
    }

    /// Section 5 (command sweep): ZONE_FLOOR, AUTO_TERMINALS, AUTO_MEP_SYSTEM and
    /// AUTO_SLEEVES on 10 floor sizes x 9 storey heights. No vertical link is blocked (or
    /// the result says why a system was not made) and a second run adds nothing.
    #[test]
    fn command_sweep_sizes_and_storeys() {
        let sizes: [(f32, f32, usize, usize); 10] = [
            (12_000.0, 8_000.0, 2, 1),
            (16_000.0, 10_000.0, 2, 2),
            (20_000.0, 12_000.0, 3, 2),
            (24_000.0, 16_000.0, 3, 2),
            (30_000.0, 18_000.0, 4, 2),
            (36_000.0, 20_000.0, 4, 2),
            (40_000.0, 24_000.0, 5, 2),
            (48_000.0, 24_000.0, 6, 2),
            (60_000.0, 30_000.0, 6, 2),
            (24_000.0, 30_000.0, 3, 4),
        ];
        let storeys = [2_600.0f32, 2_700.0, 3_000.0, 3_200.0, 3_400.0, 4_000.0, 4_500.0, 5_000.0, 6_000.0];
        let cmds = "AUTO_TERMINALS cmh=550\nAUTO_MEP_SYSTEM\nAUTO_SLEEVES\n";
        let mut table = Vec::new();
        let mut bad = Vec::new();
        for &(w, d, rx, ry) in &sizes {
            for &h in &storeys {
                let mut base = Project::blank();
                base.levels.truncate(1);
                base.levels[0].height = h;
                let script = format!("ZONE_FLOOR w={w} d={d} rooms_x={rx} rooms_y={ry}\n{cmds}");
                let prev = preview_script(&base, 0, &script);
                let lines = result_lines(&prev.outcomes);
                let links = crate::mepnet::vertical_links(&prev.proj);
                let blocked = crate::mepnet::blocked_links(&prev.proj, &links, 1.0, &[]);
                let n1 = prev.proj.elements.len();
                let again = preview_script(&prev.proj, 0, cmds);
                let n2 = again.proj.elements.len();
                let skipped: Vec<String> = lines.iter().filter(|(t, _)| t.contains("공간 부족")).map(|(t, _)| t.clone()).collect();
                let all: std::collections::BTreeSet<u64> = prev.proj.elements.iter().map(|e| e.id).collect();
                let clashes = crate::mepnet::clashing_pieces(&prev.proj, &all);
                let made = |f: &dyn Fn(&Kind) -> bool| prev.proj.elements.iter().filter(|e| f(&e.kind)).count();
                let row = format!(
                    "{w:.0}x{d:.0} {rx}x{ry} H{h:.0}: 요소 {n1} -> {n2}, 덕트 {}, 배관 {}, 트레이 {}, 수직 {} 막힘 {}, 겹침 {}, 공간 부족 {}, 오류 {}",
                    made(&|k| matches!(k, Kind::Duct { .. })),
                    made(&|k| matches!(k, Kind::Pipe { .. })),
                    made(&|k| matches!(k, Kind::Tray { .. })),
                    links.len(),
                    blocked.len(),
                    clashes.len(),
                    skipped.len(),
                    prev.err_count
                );
                // no duct for the diffusers only with the reason in the result
                let no_duct_why = made(&|k| matches!(k, Kind::Terminal { .. })) > 0
                    && made(&|k| matches!(k, Kind::Duct { .. })) == 0
                    && !lines.iter().any(|(t, warn)| *warn && (t.contains("덕트 공간 부족") || t.contains("AHU ")));
                if n2 != n1 || !blocked.is_empty() || !clashes.is_empty() || prev.err_count > 0 || no_duct_why {
                    bad.push(format!("{row} {:?} {:?}", blocked.iter().take(3).map(|b| (b.link.run, b.by.label())).collect::<Vec<_>>(), lines));
                }
                table.push(row);
            }
        }
        eprintln!("COMMAND SWEEP\n{}", table.join("\n"));
        assert!(bad.is_empty(), "{}", bad.join("\n"));
    }
}

#[cfg(test)]
#[path="planscript/regress.rs"]
mod regress;
