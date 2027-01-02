//! The automatic-design brief (stage 2 B1): reading a JSON object or a Korean sentence,
//! checking every value, and keeping where each value came from.
//!
//! The CLI (`--auto-bim`), the MCP tool `run_autonomous_bim` and the studio all read a
//! brief only through [`parse_brief_bytes`], [`parse_brief_text`] or [`brief_from_value`].
//! All problems are collected and reported at once; nothing is guessed silently.

use crate::autobim::{BimProgramBrief, BriefPreset, ExternalObstacle, CFM_TO_CMH};
use crate::autoroute::TieInPoint;
use crate::floorplan::RoomUsage;
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use std::collections::BTreeSet;

/// Which model an automatic design starts from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum BriefBase {
    /// A blank project: applying the result replaces the whole model.
    New,
    /// The model in use: its target levels must be empty.
    Current,
}

/// What a brief may contain. Every field is optional; unknown keys are refused.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(dead_code)] // the fields are read through the JSON object; the struct checks types
pub struct BriefInput {
    pub preset: Option<String>,
    pub base: Option<BriefBase>,
    pub project_name: Option<String>,
    pub natural_text: Option<String>,
    pub level: Option<usize>,
    pub levels: Option<usize>,
    pub width_mm: Option<f32>,
    pub depth_mm: Option<f32>,
    pub floor_height_mm: Option<f32>,
    pub rooms_x: Option<usize>,
    pub rooms_y: Option<usize>,
    pub corridor_mm: Option<f32>,
    pub terminal_spacing_mm: Option<f32>,
    pub cmh_per_terminal: Option<f32>,
    pub cfm_per_terminal: Option<f32>,
    pub room_usage: Option<RoomUsage>,
    pub include_duct: Option<bool>,
    pub include_pipe: Option<bool>,
    pub include_tray: Option<bool>,
    pub include_sleeves: Option<bool>,
    pub budget_krw: Option<f64>,
    pub target_score: Option<f32>,
    pub fire_supply_mpa: Option<f32>,
    pub underlay_path: Option<String>,
    pub raster_png_path: Option<String>,
    pub ref_ifc_path: Option<String>,
    pub external_obstacles: Option<Vec<ExternalObstacle>>,
    pub tie_ins: Option<Vec<TieInPoint>>,
    pub ref_obstacles: Option<Vec<([f32; 3], [f32; 3])>>,
}

/// A corridor is 0 (none) or this wide (mm). The low end is the smallest cell the plan
/// can lay out (1200 mm); no building can use a narrower one (7.2).
pub const CORRIDOR_RANGE_MM: (f32, f32) = (1_200.0, 6_000.0);
/// Diffuser spacing (mm); below 1200 mm no grid cell can be laid out (7.2).
pub const SPACING_RANGE_MM: (f32, f32) = (1_200.0, 10_000.0);

/// The number ranges of the brief (records-11): the value check, the messages and the
/// MCP schema read this one table. (key, low, high, integer)
pub const BRIEF_RANGES: [(&str, f64, f64, bool); 11] = [
    ("level", 0.0, 49.0, true),
    ("levels", 1.0, 50.0, true),
    ("width_mm", 4_000.0, 200_000.0, false),
    ("depth_mm", 4_000.0, 200_000.0, false),
    ("floor_height_mm", 3_000.0, 12_000.0, false),
    ("rooms_x", 1.0, 10.0, true),
    ("rooms_y", 1.0, 8.0, true),
    ("terminal_spacing_mm", SPACING_RANGE_MM.0 as f64, SPACING_RANGE_MM.1 as f64, false),
    ("cmh_per_terminal", 50.0, 5_000.0, false),
    ("target_score", 1.0, 100.0, false),
    ("fire_supply_mpa", 0.1, 2.0, false),
];

/// The range of a key in [`BRIEF_RANGES`].
pub fn brief_range(k: &str) -> (f64, f64) {
    BRIEF_RANGES.iter().find(|r| r.0 == k).map_or((f64::NEG_INFINITY, f64::INFINITY), |r| (r.1, r.2))
}

/// The largest budget a brief takes (원).
pub const BUDGET_MAX_KRW: f64 = 1e13;

/// JSON schema of the `brief` object (records-11): every key with its type, form and
/// range, from the same tables as the check; unknown keys are refused.
pub fn brief_schema() -> Value {
    let mut props = Map::new();
    let num = |k: &str| {
        let (lo, hi) = brief_range(k);
        let int = BRIEF_RANGES.iter().any(|r| r.0 == k && r.3);
        json!({ "type": if int { "integer" } else { "number" }, "minimum": lo, "maximum": hi, "description": key_takes(k) })
    };
    let point = json!({ "type": "array", "items": { "type": "number" }, "minItems": 3, "maxItems": 3 });
    for k in BRIEF_KEYS {
        let s = match k {
            _ if crate::engineering::KEYS.contains(&k) => crate::engineering::schema(k),
            "preset" => json!({ "type": "string", "enum": BriefPreset::ALL.iter().map(|p| p.id()).collect::<Vec<_>>(), "description": key_takes(k) }),
            "base" => json!({ "type": "string", "description": key_takes(k) }),
            "project_name" | "natural_text" | "underlay_path" | "raster_png_path" | "ref_ifc_path" => json!({ "type": "string", "description": key_takes(k) }),
            "room_usage" => json!({ "type": "string", "description": key_takes(k) }),
            "include_duct" | "include_pipe" | "include_tray" | "include_sleeves" => json!({ "type": "boolean" }),
            "corridor_mm" => json!({ "anyOf": [{ "const": 0 }, { "type": "number", "minimum": CORRIDOR_RANGE_MM.0, "maximum": CORRIDOR_RANGE_MM.1 }], "description": key_takes(k) }),
            "cfm_per_terminal" => json!({ "type": "number", "exclusiveMinimum": 0, "description": "CFM, CMH로 환산해 cmh_per_terminal 범위로 확인 (cmh_per_terminal과 함께 주지 않음)" }),
            "budget_krw" => json!({ "type": ["number", "null"], "exclusiveMinimum": 0, "maximum": BUDGET_MAX_KRW, "description": key_takes(k) }),
            "fire_supply_mpa" => {
                let mut v = num(k);
                v["type"] = json!(["number", "null"]);
                v
            }
            "external_obstacles" => json!({ "type": "array", "description": key_takes(k), "items": { "type": "object", "additionalProperties": false, "required": ["level", "cx", "cy", "hw", "hd"], "properties": {
                "level": { "type": "integer", "minimum": 0, "maximum": 49 }, "cx": { "type": "number" }, "cy": { "type": "number" }, "hw": { "type": "number", "exclusiveMinimum": 0 }, "hd": { "type": "number", "exclusiveMinimum": 0 } } } }),
            "tie_ins" => json!({ "type": "array", "description": key_takes(k), "items": { "type": "object", "additionalProperties": false, "required": ["name", "kind", "level", "x_mm", "y_mm", "elev_mm", "size_mm"], "properties": {
                "name": { "type": "string" }, "kind": { "type": "string", "description": "duct, pipe, tray (대소문자 무관) 또는 덕트, 배관, 트레이" }, "level": { "type": "integer", "minimum": 0, "maximum": 49 },
                "x_mm": { "type": "number", "description": format!("건물 외곽에서 {:.0} m 안", TIE_IN_REACH_MM / 1000.0) }, "y_mm": { "type": "number" }, "elev_mm": { "type": "number", "minimum": 0, "description": "층 바닥에서 잰 높이, 층고 이하" }, "size_mm": { "type": "number", "exclusiveMinimum": 0 } } } }),
            "ref_obstacles" => json!({ "type": "array", "description": key_takes(k), "items": { "type": "array", "items": point, "minItems": 2, "maxItems": 2 } }),
            _ => num(k),
        };
        props.insert(k.to_string(), s);
    }
    json!({ "type": "object", "additionalProperties": false, "properties": props })
}

/// Keys a brief may use, in the order of the README table.
pub const BRIEF_KEYS: [&str; 43] = [
    crate::engineering::KEYS[0], crate::engineering::KEYS[1], crate::engineering::KEYS[2], crate::engineering::KEYS[3], crate::engineering::KEYS[4], crate::engineering::KEYS[5], crate::engineering::KEYS[6], crate::engineering::KEYS[7], crate::engineering::KEYS[8], crate::engineering::KEYS[9],crate::engineering::KEYS[10],crate::engineering::KEYS[11],crate::engineering::KEYS[12],crate::engineering::KEYS[13],
    "preset",
    "base",
    "project_name",
    "natural_text",
    "level",
    "levels",
    "width_mm",
    "depth_mm",
    "floor_height_mm",
    "rooms_x",
    "rooms_y",
    "corridor_mm",
    "terminal_spacing_mm",
    "cmh_per_terminal",
    "cfm_per_terminal",
    "room_usage",
    "include_duct",
    "include_pipe",
    "include_tray",
    "include_sleeves",
    "budget_krw",
    "target_score",
    "fire_supply_mpa",
    "underlay_path",
    "raster_png_path",
    "ref_ifc_path",
    "external_obstacles",
    "tie_ins",
    "ref_obstacles",
];

/// A checked brief and where its values came from.
#[derive(Clone, Debug, PartialEq)]
pub struct ResolvedBrief {
    pub brief: BimProgramBrief,
    /// The preset the values started from (`None`: the default office values).
    pub preset: Option<BriefPreset>,
    pub base: Option<BriefBase>,
    /// Keys given directly (JSON keys, or values read from the sentence).
    pub explicit: BTreeSet<String>,
    /// What was changed or dropped while resolving (shown in the report).
    pub notes: Vec<String>,
    /// Parts of a sentence that were not understood (shown on screen and in the report).
    pub unparsed: Vec<String>,
    /// Drawings from `underlay_path`, linked only (`load_references`).
    pub underlays: crate::underlay::DrawingReferences,
    /// The sentence the brief was read from (shown above `사용한 입력`).
    pub sentence: Option<String>,
    /// How many of `brief.ref_obstacles` came from `ref_ifc_path` (the last ones).
    pub ifc_boxes: usize,
    /// fix-5a2 7: the element of each of those boxes (see `IfcSolids::owner`); empty when
    /// not known (then each box is its own obstacle).
    pub ifc_owner: Vec<u32>,
    /// Elements of `ref_ifc_path` whose shape could not be read.
    pub ifc_unreadable: usize,
    /// The storeys the model had before a `base=current` run (set by the run, 2c 2.1):
    /// a gap between two of them is a warning, not the run's fault.
    pub kept_levels: usize,
    /// 2d 1.1 (storeys-8): the storeys the run made (the model's numbers, moved with it
    /// when a storey is removed). A gap is critical only between two storeys runs made.
    pub made_levels: Vec<usize>,
}

impl Default for ResolvedBrief {
    fn default() -> Self {
        ResolvedBrief {
            brief: BimProgramBrief::default(),
            preset: None,
            base: None,
            explicit: BTreeSet::new(),
            notes: Vec::new(),
            unparsed: Vec::new(),
            underlays: Default::default(),
            sentence: None,
            ifc_boxes: 0,
            ifc_owner: Vec::new(),
            ifc_unreadable: 0,
            kept_levels: 0,
            made_levels: Vec::new(),
        }
    }
}

/// Every problem found in a brief.
#[derive(Clone, Debug, PartialEq)]
pub struct BriefError {
    pub problems: Vec<String>,
}

impl std::fmt::Display for BriefError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "브리프 문제 {}건: {}", self.problems.len(), self.problems.join(" / "))
    }
}

impl ResolvedBrief {
    /// A preset as a brief (studio preset buttons): every value from the preset.
    pub fn from_preset(p: BriefPreset) -> Self {
        ResolvedBrief { brief: BimProgramBrief::from_preset(p), preset: Some(p), ..ResolvedBrief::default() }
    }

    /// `직접 입력`, `프리셋` or `기본값` for a key.
    pub fn source(&self, key: &str) -> &'static str {
        if self.explicit.contains(key) {
            "직접 입력"
        } else if self.preset.is_some() {
            "프리셋"
        } else {
            "기본값"
        }
    }

    /// Problems of the values as they are now (studio edit fields): range checks, then
    /// the layout when the ranges are fine.
    pub fn problems(&self) -> Vec<String> {
        let mut p = check_values(&self.brief, &self.explicit);
        if p.is_empty() {
            p.extend(check_layout(&self.brief));
        }
        p
    }

    /// Rows of the `사용한 입력` table: (key, value, source).
    pub fn input_rows(&self) -> Vec<(&'static str, String, &'static str)> {
        let b = &self.brief;
        let onoff = |v: bool| if v { "포함" } else { "제외" }.to_string();
        let preset = match self.preset {
            Some(p) => format!("{} ({})", p.id(), p.label()),
            None => "없음 (기본 오피스 값)".to_string(),
        };
        let mut rows: Vec<(&'static str, String, &'static str)> = vec![
            ("preset", preset, if self.explicit.contains("preset") { "직접 입력" } else { "기본값" }),
            ("base", match self.base {
                Some(BriefBase::New) => "new".to_string(),
                Some(BriefBase::Current) => "current".to_string(),
                None => "지정 안 함".to_string(),
            }, if self.explicit.contains("base") { "직접 입력" } else { "기본값" }),
            ("project_name", b.project_name.clone(), self.source("project_name")),
            ("level", b.level.to_string(), self.source("level")),
            ("levels", b.levels.to_string(), self.source("levels")),
            ("width_mm", num(b.width_mm), self.source("width_mm")),
            ("depth_mm", num(b.depth_mm), self.source("depth_mm")),
            ("floor_height_mm", num(b.floor_height_mm), self.source("floor_height_mm")),
            ("rooms_x x rooms_y", format!("{} x {}", b.rooms_x, b.rooms_y), if self.explicit.contains("rooms_x") || self.explicit.contains("rooms_y") { "직접 입력" } else { self.source("rooms_x") }),
            // brief-21: what the model really has (one row of rooms makes no corridor)
            ("corridor_mm", if b.rooms_y == 1 || b.corridor_mm == 0.0 { "0 (복도 없음)".to_string() } else { num(b.corridor_mm) }, self.source("corridor_mm")),
            ("terminal_spacing_mm", format!("{} (자동 배치 최대 간격)", num(b.terminal_spacing_mm)), self.source("terminal_spacing_mm")),
            (
                "cmh_per_terminal",
                format!("{} CMH{}", num(b.cmh_per_terminal), if self.explicit.contains("cfm_per_terminal") { " (CFM에서 환산)" } else { "" }),
                if self.explicit.contains("cmh_per_terminal") || self.explicit.contains("cfm_per_terminal") { "직접 입력" } else { self.source("cmh_per_terminal") },
            ),
            ("room_usage", format!("{:?}", b.room_usage).to_lowercase(), self.source("room_usage")),
            ("include_duct", onoff(b.include_duct), self.source("include_duct")),
            ("include_pipe", onoff(b.include_pipe), self.source("include_pipe")),
            ("include_tray", onoff(b.include_tray), self.source("include_tray")),
            ("include_sleeves", onoff(b.include_sleeves), self.source("include_sleeves")),
            ("budget_krw", match b.budget_krw {
                Some(v) => num(v),
                None => "없음 (예산 비교 안 함)".to_string(),
            }, if b.budget_krw.is_none() && !self.explicit.contains("budget_krw") && self.notes.iter().any(|n| n.contains("원은 바뀐 모델(")) { "모델이 바뀌어 뺌" } else { self.source("budget_krw") }),
            ("target_score", num(b.target_score), self.source("target_score")),
            ("fire_supply_mpa", match b.fire_supply_mpa {
                Some(v) => num(v),
                None => "없음 (필요 급수압만 산출)".to_string(),
            }, self.source("fire_supply_mpa")),
        ];
        rows.extend(b.engineering.rows(b.room_usage == RoomUsage::Cleanroom));
        if let Some(p) = &b.underlay_path {
            rows.push(("underlay_path", p.clone(), "직접 입력"));
        }
        if let Some(p) = &b.ref_ifc_path {
            rows.push(("ref_ifc_path", p.clone(), "직접 입력"));
        }
        if !b.external_obstacles.is_empty() {
            rows.push(("external_obstacles", format!("{}개", b.external_obstacles.len()), "직접 입력"));
        }
        let direct = b.ref_obstacles.len().saturating_sub(self.ifc_boxes);
        if direct > 0 {
            rows.push(("ref_obstacles", format!("{direct}개"), "직접 입력"));
        }
        if self.ifc_boxes > 0 {
            rows.push(("ref_obstacles", format!("{}개", self.ifc_boxes), "ref_ifc_path"));
        }
        if !b.tie_ins.is_empty() {
            rows.push(("tie_ins", format!("{}개", b.tie_ins.len()), "직접 입력"));
        }
        rows
    }

    /// The `사용한 입력` table in Markdown, with the sentence it came from and the
    /// phrases not used.
    /// 2g 2.3: the table with the storey of `level` by its name in `p` (`3 (3F)`).
    pub fn input_table_md_in(&self, p: &crate::model::Project) -> String {
        let t = &p.run_table;
        let mut adjusted = self.clone();
        let mut inherited = Vec::new();
        for (key, share) in [("target_score", t.target()), ("fire_supply_mpa", t.pressure()), ("budget_krw", t.building.budgets.iter().find(|b| b.levels.contains(&self.brief.level)))] {
            if let Some(s) = share.filter(|s| Some(s.run_no) != t.last_run()) {
                match key {
                    "target_score" => adjusted.brief.target_score = s.value.unwrap_or_default() as f32,
                    "fire_supply_mpa" => adjusted.brief.fire_supply_mpa = s.value.map(|v|v as f32),
                    _ => {
                        adjusted.brief.budget_krw = s.value;
                        adjusted.notes.retain(|x| !x.contains("예산 비교 안 함"));
                    }
                }
                inherited.push((key, s.run_no));
            }
        }
        let mut plain = adjusted.input_table_md();
        for (key, no) in inherited {
            if let Some(line) = plain.lines().find(|line| line.starts_with(&format!("| {key} | "))) {
                if let Some((prefix,_)) = line.trim_end_matches(" |").rsplit_once(" | ") {
                    plain = plain.replacen(line, &format!("{prefix} | {} (실행 {}) |", md_cell(&t.run_label(no,p)), no+1),1);
                }
            }
        }
        match p.levels.get(self.brief.level) {
            Some(l) => plain.replacen(&format!("| level | {} |", self.brief.level), &format!("| level | {} ({}) |", self.brief.level, md_cell(&l.name)), 1),
            None => plain,
        }
    }

    pub fn input_table_md(&self) -> String {
        let cell = md_cell;
        let mut md = String::new();
        if let Some(s) = &self.sentence {
            md.push_str(&format!("원문: {}\n\n", cell(s)));
        }
        md.push_str("| 항목 | 값 | 출처 |\n| :--- | :--- | :--- |\n");
        for (k, v, s) in self.input_rows() {
            md.push_str(&format!("| {k} | {} | {s} |\n", cell(&v)));
        }
        if !self.unparsed.is_empty() {
            md.push_str(&format!("\n쓰지 않은 문구: {}\n", self.unparsed.iter().map(|u| format!("`{}`", cell(u))).collect::<Vec<_>>().join(", ")));
        }
        for n in &self.notes {
            md.push_str(&format!("\n- {n}"));
        }
        if !self.notes.is_empty() {
            md.push('\n');
        }
        md
    }
}

// ---------------------------------------------------------------------------
// Entry points
// ---------------------------------------------------------------------------

/// Read a brief file's bytes. A UTF-8 BOM is dropped; UTF-16 and other encodings are
/// refused.
pub fn parse_brief_bytes(bytes: &[u8]) -> Result<ResolvedBrief, BriefError> {
    let err = |m: String| Err(BriefError { problems: vec![m] });
    if bytes.starts_with(&[0xFF, 0xFE]) || bytes.starts_with(&[0xFE, 0xFF]) {
        return err("UTF-16 파일은 읽지 않습니다. UTF-8로 저장해 주세요.".to_string());
    }
    let body = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(bytes);
    if body.len() >= 4 && body.iter().take(64).filter(|&&b| b == 0).count() * 4 >= body.len().min(64) {
        return err("UTF-16으로 보이는 파일입니다 (0 바이트가 많음). UTF-8로 저장해 주세요.".to_string());
    }
    match std::str::from_utf8(body) {
        Ok(text) => parse_brief_text(text),
        Err(e) => err(format!("UTF-8이 아닌 파일입니다 ({} 바이트 위치). UTF-8로 저장해 주세요.", e.valid_up_to())),
    }
}

/// Read a brief from text: a JSON object (`{...}`) or a Korean sentence.
pub fn parse_brief_text(text: &str) -> Result<ResolvedBrief, BriefError> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Err(BriefError { problems: vec!["브리프가 비어 있습니다. `{}`는 기본 오피스입니다.".to_string()] });
    }
    if trimmed.starts_with('[') || trimmed.starts_with('"') {
        return Err(BriefError { problems: vec!["브리프 JSON은 객체(`{ ... }`)여야 합니다.".to_string()] });
    }
    if trimmed.starts_with('{') {
        let v: Value = serde_json::from_str(trimmed).map_err(|e| BriefError {
            problems: vec![format!("JSON 문법 오류 (줄 {}, 열 {}): {}", e.line(), e.column(), json_error_ko(&e))],
        })?;
        // serde keeps the last of two equal keys: refuse them (brief-12)
        let dup = duplicate_key_problems(trimmed);
        return match v.as_object() {
            Some(obj) => resolve(obj, dup, false),
            None => Err(BriefError { problems: vec!["브리프 JSON은 객체(`{ ... }`)여야 합니다.".to_string()] }),
        };
    }
    let parsed = parse_sentence(trimmed);
    let mut obj = parsed.values;
    obj.insert("natural_text".to_string(), json!(trimmed));
    let mut r = resolve(&obj, parsed.problems, true)?;
    r.explicit.remove("natural_text");
    r.unparsed = parsed.unparsed;
    r.notes.splice(0..0, parsed.notes);
    r.sentence = Some(trimmed.to_string());
    Ok(r)
}

/// Read a brief from a JSON value (MCP `brief` argument).
pub fn brief_from_value(v: &Value) -> Result<ResolvedBrief, BriefError> {
    match v.as_object() {
        Some(obj) => resolve(obj, Vec::new(), false),
        None => Err(BriefError { problems: vec!["브리프 JSON은 객체(`{ ... }`)여야 합니다.".to_string()] }),
    }
}

/// Read the files a brief names (desktop only; relative paths are from `base_dir`, the
/// brief file's folder). `underlay_path` is linked as an underlay only; `ref_ifc_path`
/// adds the boxes of its real extruded shapes to `ref_obstacles`.
pub fn load_references(rb: &mut ResolvedBrief, base_dir: Option<&std::path::Path>) -> Result<(), BriefError> {
    let mut problems = Vec::new();
    let paths = [rb.brief.underlay_path.clone(), rb.brief.ref_ifc_path.clone()];
    if cfg!(target_arch = "wasm32") {
        if paths.iter().any(|p| p.is_some()) {
            return Err(BriefError { problems: vec!["웹 버전에서는 underlay_path와 ref_ifc_path를 쓸 수 없습니다.".to_string()] });
        }
        return Ok(());
    }
    let full = |p: &str| {
        let p = std::path::Path::new(p);
        match base_dir {
            Some(d) if p.is_relative() => d.join(p),
            _ => p.to_path_buf(),
        }
    };
    if let Some(u) = &paths[0] {
        let path = full(u);
        match std::fs::read(&path) {
            Err(e) => problems.push(format!("underlay_path {}: 읽지 못함 ({e})", path.display())),
            Ok(bytes) => match crate::cad::load_bytes(&bytes) {
                Err(e) => problems.push(format!("underlay_path {}: 도면으로 읽지 못함 ({e:?})", path.display())),
                Ok(d) => {
                    let key = path.display().to_string();
                    rb.underlays.push(crate::underlay::Underlay {
                        name: crate::underlay::display_name(&key),
                        path: key,
                        level: rb.brief.level,
                        unit_mm: d.unit.mm,
                        offset: [0.0, 0.0],
                        rot_deg: 0.0,
                        visible: true,
                        halftone: true,
                        snap: true,
                        hidden_layers: Vec::new(),
                    }, &bytes);
                }
            },
        }
    }
    if let Some(r) = &paths[1] {
        let path = full(r);
        match std::fs::read_to_string(&path) {
            Err(e) => problems.push(format!("ref_ifc_path {}: 읽지 못함 ({e})", path.display())),
            Ok(text) => match crate::openbim::import_ifc_solids(&text) {
                Err(e) => problems.push(format!("ref_ifc_path {}: {e}", path.display())),
                Ok(s) if s.boxes.is_empty() && s.coverings.is_empty() => {
                    let what = if s.unread.is_empty() { String::new() } else { format!("; 못 읽은 형상: {}", s.unread_list()) };
                    problems.push(format!("ref_ifc_path {}: 형상 상자 0개 (못 읽은 요소 {}개, 벽류 {}개 제외{what})", path.display(), s.unreadable, s.walls_skipped))
                }
                Ok(s) => {
                    let ceil = if s.coverings.is_empty() { String::new() } else { format!(", 천장 {}개는 수평 덕트와 배관만 막음", s.coverings.len()) };
                    let slab = if s.slabs.is_empty() { String::new() } else { format!(", 그 가운데 바닥판 {}개는 입상이 지나감", s.slabs.len()) };
                    rb.notes.push(format!("참조 IFC {}: 장애물 상자 {}개{slab} (못 읽은 요소 {}개, 벽류 {}개는 관통 대상이라 제외{ceil})", path.display(), s.boxes.len(), s.unreadable, s.walls_skipped));
                    if !s.unread.is_empty() {
                        rb.notes.push(format!("참조 IFC {}: 못 읽은 형상 {}", path.display(), s.unread_list()));
                    }
                    if s.mapped_origin > 0 {
                        rb.notes.push(format!("참조 IFC {}: 매핑 원점이 있는 형상 {}개, 위치 확인 필요", path.display(), s.mapped_origin));
                    }
                    rb.notes.push("참조 IFC 장애물은 형상을 감싸는 축 방향 상자로 잡으므로 기울어진 부재는 실제보다 크게 피함".to_string());
                    rb.brief.ref_slabs.extend(s.slabs);
                    // owners go on after those already read, if all were known
                    let next = rb.ifc_owner.iter().max().map_or(0, |o| o + 1);
                    if rb.ifc_owner.len() == rb.ifc_boxes && s.owner.len() == s.boxes.len() {
                        rb.ifc_owner.extend(s.owner.iter().map(|o| o + next));
                    } else {
                        rb.ifc_owner.clear();
                    }
                    rb.ifc_boxes += s.boxes.len();
                    rb.ifc_unreadable += s.unreadable;
                    rb.brief.ref_obstacles.extend(s.boxes);
                    rb.brief.ref_coverings.extend(s.coverings);
                }
            },
        }
    }
    if problems.is_empty() {
        Ok(())
    } else {
        Err(BriefError { problems })
    }
}

/// Problems with the files a brief that failed its checks names (`underlay_path`,
/// `ref_ifc_path`), so they come in the same list (brief-10).
pub fn reference_file_problems(bytes: &[u8], base_dir: Option<&std::path::Path>) -> Vec<String> {
    let Some(obj) = std::str::from_utf8(bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(bytes)).ok().and_then(|t| serde_json::from_str::<Value>(t.trim()).ok()).and_then(|v| v.as_object().cloned()) else {
        return Vec::new();
    };
    reference_file_problems_of(&obj, base_dir)
}

/// [`reference_file_problems`] of a brief object (the MCP `brief` argument): the CLI
/// and MCP give the same list (brief-16).
pub fn reference_file_problems_of(obj: &Map<String, Value>, base_dir: Option<&std::path::Path>) -> Vec<String> {
    let path = |k: &str| obj.get(k).and_then(Value::as_str).map(str::to_string);
    let mut rb = ResolvedBrief::default();
    rb.brief.underlay_path = path("underlay_path");
    rb.brief.ref_ifc_path = path("ref_ifc_path");
    match load_references(&mut rb, base_dir) {
        Ok(()) => Vec::new(),
        Err(e) => e.problems,
    }
}

/// `참조 IFC에서 못 읽은 요소 n개: 간섭 확인 안 함` when shapes of `ref_ifc_path` were
/// not read (shown in the verdict reasons, on stderr and at the top of the report).
pub fn ifc_unread_line(n: usize) -> Option<String> {
    (n > 0).then(|| format!("참조 IFC에서 못 읽은 요소 {n}개: 간섭 확인 안 함"))
}

/// The reference files (`load_references`), then the obstacle boxes against the building
/// (brief-15): `상자 n개 중 건물 안 m개` goes to the notes; boxes given with none of them
/// in the building (other coordinates, a survey origin) are an input error. The CLI and
/// the MCP tools use this.
/// `open`: the open model; with base=current the heights come from its storeys
/// (tests-3), storeys it does not have yet stacked on its top one at the brief's height.
pub fn finish_references(rb: &mut ResolvedBrief, base_dir: Option<&std::path::Path>, open: Option<&crate::model::Project>) -> Result<(), BriefError> {
    load_references(rb, base_dir)?;
    let b = &rb.brief;
    let (w, d) = (b.width_mm, b.depth_mm);
    // 2g 5.3: the storeys the run really uses (on the open model: `run_storeys`), their
    // floors and ceilings; a storey is named by its name
    let cur = open.filter(|_| rb.base == Some(BriefBase::Current));
    let storeys: Vec<usize> = match cur {
        Some(p) => crate::autobim::run_storeys(p, b.level, b.levels.max(1), false).0,
        None => (b.level..b.level.saturating_add(b.levels.max(1))).collect(),
    };
    let intervals: Vec<_> = storeys.iter().map(|&i| {
        cur.map_or_else(|| (i as f32 * b.floor_height_mm, (i+1) as f32 * b.floor_height_mm),
            |p| crate::autobim::target_span(p, &storeys, i, b.floor_height_mm))
    }).collect();
    let z0 = intervals.iter().map(|x| x.0).fold(f32::INFINITY, f32::min);
    let z1 = intervals.iter().map(|x| x.1).fold(f32::NEG_INFINITY, f32::max);
    let sname = |i: usize| cur.filter(|p| i < p.levels.len()).map_or_else(|| format!("{}번 층", i), |p| p.level_name(i));
    let names = storeys.iter().map(|&i| sname(i)).collect::<Vec<_>>().join(", ");
    let mut off: Vec<String> = Vec::new();
    for (i, o) in b.external_obstacles.iter().enumerate().filter(|(_, o)| !storeys.contains(&o.level)) {
        off.push(format!("external_obstacles[{i}]: {}이 이번 실행의 층({names})에 없음", sname(o.level)));
    }
    for (i, t) in b.tie_ins.iter().enumerate().filter(|(_, t)| !storeys.contains(&t.level)) {
        off.push(format!("tie_ins[{i}] {}: {}이 이번 실행의 층({names})에 없음", t.name, sname(t.level)));
    }
    if !off.is_empty() {
        return Err(BriefError { problems: off });
    }
    let n = b.ref_obstacles.len() + b.external_obstacles.len();
    if n == 0 {
        return Ok(());
    }
    let ref_in = b.ref_obstacles.iter().filter(|(mn, mx)| mn[0] < w && mx[0] > 0.0 && mn[1] < d && mx[1] > 0.0 && intervals.iter().any(|&(low,high)| mn[2] < high && mx[2] > low)).count();
    let ext_in = b.external_obstacles.iter().filter(|o| storeys.contains(&o.level) && o.cx - o.hw < w && o.cx + o.hw > 0.0 && o.cy - o.hd < d && o.cy + o.hd > 0.0).count();
    let m = ref_in + ext_in;
    if m == 0 {
        let range = |lo: [f32; 3], hi: [f32; 3]| format!("x {:.0}~{:.0}, y {:.0}~{:.0}, z {:.0}~{:.0}", lo[0], hi[0], lo[1], hi[1], lo[2], hi[2]);
        let mut lo = [f32::INFINITY; 3];
        let mut hi = [f32::NEG_INFINITY; 3];
        for (mn, mx) in &b.ref_obstacles {
            for k in 0..3 {
                lo[k] = lo[k].min(mn[k]);
                hi[k] = hi[k].max(mx[k]);
            }
        }
        for o in &b.external_obstacles {
            lo[0] = lo[0].min(o.cx - o.hw);
            hi[0] = hi[0].max(o.cx + o.hw);
            lo[1] = lo[1].min(o.cy - o.hd);
            hi[1] = hi[1].max(o.cy + o.hd);
            lo[2] = lo[2].min(z0);
            hi[2] = hi[2].max(z1);
        }
        return Err(BriefError {
            problems: vec![format!(
                "장애물 상자 {n}개 중 건물 안 0개: 좌표 원점이 다를 수 있음. 상자 범위 {}, 건물 범위 {}",
                range(lo, hi),
                range([0.0, 0.0, z0], [w, d, z1])
            )],
        });
    }
    rb.notes.push(format!("장애물 상자 {n}개 중 건물 안 {m}개"));
    Ok(())
}

// ---------------------------------------------------------------------------
// Resolving and checking
// ---------------------------------------------------------------------------

impl BriefPreset {
    /// Name used in briefs (`"preset": "cleanroom"`).
    pub fn id(self) -> &'static str {
        match self {
            BriefPreset::OfficeStandard => "office",
            BriefPreset::PlantCleanroom => "cleanroom",
            BriefPreset::RemodelUnderlay => "remodel",
            BriefPreset::DataCenterN1 => "datacenter",
            BriefPreset::HospitalClean => "ward",
        }
    }
    /// A preset from its id or its Korean word.
    pub fn from_id(s: &str) -> Option<BriefPreset> {
        let s = s.trim().to_lowercase();
        BriefPreset::ALL.into_iter().find(|p| {
            p.id() == s
                || match p {
                    BriefPreset::OfficeStandard => s == "오피스",
                    BriefPreset::PlantCleanroom => s == "클린룸",
                    BriefPreset::RemodelUnderlay => s == "리모델링",
                    BriefPreset::DataCenterN1 => s == "데이터센터" || s == "서버실",
                    BriefPreset::HospitalClean => s == "병동" || s == "병원",
                }
        })
    }
}

fn preset_list() -> String {
    BriefPreset::ALL.iter().map(|p| p.id()).collect::<Vec<_>>().join(", ")
}

/// What a key takes, for the error messages (brief-19).
fn key_takes(k: &str) -> String {
    match k {
        "preset" => format!("프리셋 이름 ({})", preset_list()),
        "base" => "new 또는 current".to_string(),
        "project_name" | "natural_text" | "underlay_path" | "raster_png_path" | "ref_ifc_path" => "문자열".to_string(),
        "level" | "levels" | "rooms_x" | "rooms_y" => format!("{}~{} 정수", brief_range(k).0, brief_range(k).1),
        "width_mm" | "depth_mm" | "floor_height_mm" => format!("숫자 (mm, {}~{})", brief_range(k).0, brief_range(k).1),
        "corridor_mm" => format!("숫자 (mm, 0 또는 {:.0}~{:.0})", CORRIDOR_RANGE_MM.0, CORRIDOR_RANGE_MM.1),
        "terminal_spacing_mm" => format!("숫자 (mm, {}~{})", brief_range(k).0, brief_range(k).1),
        "cmh_per_terminal" => format!("숫자 (CMH, {}~{})", brief_range(k).0, brief_range(k).1),
        "cfm_per_terminal" => "숫자 (CFM)".to_string(),
        "room_usage" => "office, cleanroom, datacenter, ward (오피스, 사무실, 클린룸, 데이터센터, 병동)".to_string(),
        "include_duct" | "include_pipe" | "include_tray" | "include_sleeves" => "true 또는 false".to_string(),
        "budget_krw" => "숫자 (원) 또는 null".to_string(),
        "target_score" => format!("숫자 ({}~{})", brief_range(k).0, brief_range(k).1),
        "fire_supply_mpa" => format!("기준개수 x 80 L/min이 흐를 때 수원 노드 압력 (MPa, {}~{}) 또는 null", brief_range(k).0, brief_range(k).1),
        "external_obstacles" => "상자 목록 [{\"level\": 0, \"cx\": 3000, \"cy\": 4000, \"hw\": 500, \"hd\": 500}] (mm, 중심과 반폭)".to_string(),
        "tie_ins" => "연결점 목록 [{\"name\": \"EX-1\", \"kind\": \"duct\", \"level\": 0, \"x_mm\": 0, \"y_mm\": 8000, \"elev_mm\": 3300, \"size_mm\": 400}] (kind: duct, pipe, tray 또는 덕트, 배관, 트레이)".to_string(),
        "ref_obstacles" => "상자 목록 [[[0, 0, 2500], [1000, 1000, 3000]]] (mm, 아래 꼭짓점과 위 꼭짓점)".to_string(),
        _ => "알 수 없음".to_string(),
    }
}

/// `tie_ins` checked field by field (brief-11): `kind` in any case or in Korean,
/// `level` as `n` or `n.0`; every wrong field is named with the value received.
fn tie_ins_value(v: &Value) -> Result<Value, Vec<String>> {
    const FIELDS: [&str; 7] = ["name", "kind", "level", "x_mm", "y_mm", "elev_mm", "size_mm"];
    let Value::Array(items) = v else {
        return Err(vec![format!("`tie_ins` 값 {v}: 받을 수 있는 값은 {}", key_takes("tie_ins"))]);
    };
    let mut out = Vec::new();
    let mut problems = Vec::new();
    for (i, it) in items.iter().enumerate() {
        let Value::Object(o) = it else {
            problems.push(format!("tie_ins[{i}] 값 {it}: 객체여야 함 ({})", key_takes("tie_ins")));
            continue;
        };
        let mut t = Map::new();
        for f in o.keys() {
            if !FIELDS.contains(&f.as_str()) {
                problems.push(format!("tie_ins[{i}] 모르는 칸 `{f}`: 쓸 수 있는 칸은 {}", FIELDS.join(", ")));
            }
        }
        for f in FIELDS {
            let Some(fv) = o.get(f) else {
                problems.push(format!("tie_ins[{i}] `{f}` 없음"));
                continue;
            };
            let got = match f {
                "name" => fv.as_str().map(|s| json!(s)).ok_or("문자열"),
                "kind" => fv.as_str().and_then(crate::autoroute::TieInKind::from_word).map(|k| json!(k)).ok_or("duct, pipe, tray (덕트, 배관, 트레이) 가운데 하나"),
                "level" => fv.as_f64().filter(|x| x.fract() == 0.0 && (0.0..=49.0).contains(x)).map(|x| json!(x as u64)).ok_or("0~49 정수"),
                _ => fv.as_f64().filter(|x| x.is_finite()).map(|x| json!(x)).ok_or("숫자 (mm)"),
            };
            match got {
                Ok(g) => {
                    t.insert(f.to_string(), g);
                }
                Err(want) => problems.push(format!("tie_ins[{i}] `{f}` 값 {fv}: {want}여야 함")),
            }
        }
        out.push(Value::Object(t));
    }
    if problems.is_empty() { Ok(Value::Array(out)) } else { Err(problems) }
}

/// Integer keys take `3.0`; `room_usage` and `base` take any case and Korean words.
fn normalize_value(k: &str, v: &Value) -> Value {
    match (k, v) {
        ("level" | "levels" | "rooms_x" | "rooms_y", Value::Number(n)) if n.is_f64() => match n.as_f64() {
            Some(f) if f.fract() == 0.0 && (0.0..=1e15).contains(&f) => json!(f as u64),
            _ => v.clone(),
        },
        ("room_usage", Value::String(s)) => {
            let s = s.trim().to_lowercase();
            json!(match s.as_str() {
                "오피스" | "사무실" => "office",
                "클린룸" | "크린룸" => "cleanroom",
                "데이터센터" => "datacenter",
                "병동" => "ward",
                other => other,
            })
        }
        ("base", Value::String(s)) => {
            let s = s.trim().to_lowercase();
            json!(match s.as_str() {
                "새 모델" | "새" | "신규" => "new",
                "현재 모델" | "현재" => "current",
                other => other,
            })
        }
        _ => v.clone(),
    }
}

/// Keys of a JSON text that appear twice in one object, at any depth, as paths
/// (`levels`, `external_obstacles[0].cx`; brief-16, records-8). serde keeps the last
/// of two equal keys, so the CLI, the brief text and the MCP request check the text.
pub fn duplicate_keys(text: &str) -> Vec<String> {
    use serde::de::{DeserializeSeed, MapAccess, SeqAccess, Visitor};
    use std::cell::RefCell;
    struct Walk<'a> {
        path: String,
        out: &'a RefCell<Vec<String>>,
    }
    impl<'de> DeserializeSeed<'de> for Walk<'_> {
        type Value = ();
        fn deserialize<D: serde::Deserializer<'de>>(self, d: D) -> Result<(), D::Error> {
            d.deserialize_any(self)
        }
    }
    impl<'de> Visitor<'de> for Walk<'_> {
        type Value = ();
        fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
            f.write_str("JSON")
        }
        fn visit_bool<E>(self, _: bool) -> Result<(), E> {
            Ok(())
        }
        fn visit_i64<E>(self, _: i64) -> Result<(), E> {
            Ok(())
        }
        fn visit_u64<E>(self, _: u64) -> Result<(), E> {
            Ok(())
        }
        fn visit_f64<E>(self, _: f64) -> Result<(), E> {
            Ok(())
        }
        fn visit_str<E>(self, _: &str) -> Result<(), E> {
            Ok(())
        }
        fn visit_unit<E>(self) -> Result<(), E> {
            Ok(())
        }
        fn visit_none<E>(self) -> Result<(), E> {
            Ok(())
        }
        fn visit_map<A: MapAccess<'de>>(self, mut m: A) -> Result<(), A::Error> {
            let mut seen = BTreeSet::new();
            while let Some(k) = m.next_key::<String>()? {
                let p = if self.path.is_empty() { k.clone() } else { format!("{}.{k}", self.path) };
                if !seen.insert(k) && !self.out.borrow().contains(&p) {
                    self.out.borrow_mut().push(p.clone());
                }
                m.next_value_seed(Walk { path: p, out: self.out })?;
            }
            Ok(())
        }
        fn visit_seq<A: SeqAccess<'de>>(self, mut s: A) -> Result<(), A::Error> {
            let mut i = 0;
            while s.next_element_seed(Walk { path: format!("{}[{i}]", self.path), out: self.out })?.is_some() {
                i += 1;
            }
            Ok(())
        }
    }
    let out = RefCell::new(Vec::new());
    let mut de = serde_json::Deserializer::from_str(text);
    if (Walk { path: String::new(), out: &out }).deserialize(&mut de).is_err() {
        return Vec::new();
    }
    out.into_inner()
}

/// `k`이 두 번 나옴 lines for [`duplicate_keys`].
pub fn duplicate_key_problems(text: &str) -> Vec<String> {
    duplicate_keys(text).into_iter().map(|k| format!("`{k}`이 두 번 나옴: 하나만 적어 주세요")).collect()
}

/// Text put in a report (table cells, titles, list lines, notes; brief-19): line breaks
/// become spaces and markdown characters are escaped, so a name cannot start a heading
/// or a fake verdict line.
pub fn md_cell(s: &str) -> String {
    let mut o = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '\r' | '\n' => o.push(' '),
            '|' | '*' | '`' | '[' | ']' | '<' | '>' | '\\' => {
                o.push('\\');
                o.push(c);
            }
            _ => o.push(c),
        }
    }
    o
}

/// A JSON syntax error in Korean.
fn json_error_ko(e: &serde_json::Error) -> String {
    let m = e.to_string();
    let table: [(&str, &str); 9] = [
        ("trailing comma", "끝에 쉼표가 남음"),
        ("EOF while parsing", "닫는 괄호 전에 글이 끝남"),
        ("key must be a string", "키는 따옴표로 싼 문자열이어야 함"),
        ("expected `:`", "키 뒤에 `:`가 와야 함"),
        ("expected `,` or `}`", "값 뒤에 `,`나 `}`가 와야 함"),
        ("expected `,` or `]`", "값 뒤에 `,`나 `]`가 와야 함"),
        ("expected value", "값이 와야 할 자리에 다른 글자가 있음"),
        ("trailing characters", "닫는 괄호 뒤에 글자가 남음"),
        ("control character", "문자열 안에 줄바꿈 같은 제어 문자가 있음"),
    ];
    table.iter().find(|(en, _)| m.contains(en)).map_or_else(|| "JSON 문법이 맞지 않음".to_string(), |(_, ko)| ko.to_string())
}

/// The preset budget is for the preset's own building: when the width, depth, levels or
/// room grid really differ from the preset, it is dropped and the note says what changed
/// (brief-20). The CLI, the MCP tools and the studio all use this.
/// 2c 4.4 (appstate-5): the brief as it runs, with the preset budget worked out again from
/// the preset's values and the values now: a budget given directly stays; otherwise the
/// preset's budget is used while the model is the preset's and left out (with its note)
/// when it is not. The same rule as reading a brief (`drop_preset_budget`), so the studio
/// gives what the CLI gives for the same values.
pub fn with_preset_budget(rb: &ResolvedBrief) -> ResolvedBrief {
    let mut r = rb.clone();
    if r.explicit.contains("budget_krw") {
        return r;
    }
    r.notes.retain(|x| !(x.contains("예산") && x.contains("쓰지 않음")));
    r.brief.budget_krw = BimProgramBrief::from_preset(r.preset.unwrap_or(BriefPreset::OfficeStandard)).budget_krw;
    if let Some(n) = drop_preset_budget(&mut r.brief, r.preset) {
        r.notes.push(n);
    }
    r
}

/// 2c 4.5 (appstate-8): text typed in an integer field that the CLI would refuse as a
/// value of that type (a fraction, a negative number, not a number): the CLI's message.
/// A whole number out of range is let through; the checks name the range.
pub fn int_field_problem(k: &str, text: &str) -> Option<String> {
    let s = text.trim();
    let ok = s.parse::<f64>().is_ok_and(|v| v.fract() == 0.0 && v >= 0.0);
    (!ok).then(|| format!("`{k}` 값 {s}: 받을 수 있는 값은 {}", key_takes(k)))
}

pub fn drop_preset_budget(b: &mut BimProgramBrief, preset: Option<BriefPreset>) -> Option<String> {
    let base = BimProgramBrief::from_preset(preset.unwrap_or(BriefPreset::OfficeStandard));
    // the preset's budget is for the preset's model: any key but these changes the model
    const SAME_MODEL: [&str; 6] = ["project_name", "natural_text", "target_score", "fire_supply_mpa", "budget_krw", "underlay_path"];
    let (Ok(Value::Object(old)), Ok(Value::Object(new))) = (serde_json::to_value(&base), serde_json::to_value(&*b)) else {
        return None;
    };
    let show = |v: &Value| match v {
        Value::Number(n) => n.as_f64().map(|f| if f.fract() == 0.0 { format!("{f:.0}") } else { format!("{f:.1}") }).unwrap_or_default(),
        Value::Array(a) => format!("{}개", a.len()),
        Value::String(s) => s.clone(),
        Value::Null => "없음".to_string(),
        v => v.to_string(),
    };
    let mut changed = Vec::new();
    for (k, o) in old.iter().filter(|(k, _)| !SAME_MODEL.contains(&k.as_str())) {
        let n = new.get(k).unwrap_or(&Value::Null);
        let differs = match (o.as_f64(), n.as_f64()) {
            (Some(x), Some(y)) => (x - y).abs() > 1e-3 * x.abs().max(1.0),
            _ => o != n,
        };
        if differs {
            changed.push(format!("{k} {} -> {}", show(o), show(n)));
        }
    }
    for key in ["site","usage_loads","seismic_nonfire","fire_insulation"] {
        if let Some(v) = b.engineering.0.get(key) {
            if (key == "site" && v == "서울") || (matches!(key,"seismic_nonfire"|"fire_insulation") && v == false) { continue }
            changed.push(format!("{key} {v}"));
        }
    }
    if changed.is_empty() || b.budget_krw != base.budget_krw {
        return None;
    }
    let old = b.budget_krw.take()?;
    Some(format!(
        "{} 예산 {old:.0}원은 바뀐 모델({})에 쓰지 않음 (예산을 주지 않아 예산 비교 안 함)",
        if preset.is_some() { "프리셋" } else { "기본 오피스" },
        changed.join(", ")
    ))
}

fn resolve(obj: &Map<String, Value>, mut problems: Vec<String>, from_sentence: bool) -> Result<ResolvedBrief, BriefError> {
    // unknown keys and keys of the wrong type are left out; the rest is still checked so
    // every problem is in one list (brief-10)
    let unknown: Vec<&String> = obj.keys().filter(|k| !BRIEF_KEYS.contains(&k.as_str())).collect();
    if !unknown.is_empty() {
        problems.push(format!(
            "모르는 키 {}: 쓸 수 있는 키는 {}",
            unknown.iter().map(|k| format!("`{k}`")).collect::<Vec<_>>().join(", "),
            BRIEF_KEYS.join(", ")
        ));
    }
    let mut good = Map::new();
    let mut engineering = crate::engineering::Inputs::default();
    for (k, v) in obj.iter().filter(|(k, _)| BRIEF_KEYS.contains(&k.as_str())) {
        if crate::engineering::KEYS.contains(&k.as_str()) {
            engineering.0.insert(k.clone(),v.clone());
            continue;
        }
        // brief-11: tie-ins field by field, the wrong field and the value received
        if k == "tie_ins" && !v.is_null() {
            match tie_ins_value(v) {
                Ok(t) => {
                    good.insert(k.clone(), t);
                }
                Err(e) => problems.extend(e),
            }
            continue;
        }
        let v2 = normalize_value(k, v);
        let mut one = Map::new();
        one.insert(k.clone(), v2.clone());
        match serde_json::from_value::<BriefInput>(Value::Object(one)) {
            Ok(_) => {
                good.insert(k.clone(), v2);
            }
            Err(_) => problems.push(format!("`{k}` 값 {v}: 받을 수 있는 값은 {}", key_takes(k))),
        }
    }
    let mut notes = Vec::new();
    if !from_sentence && good.contains_key("natural_text") {
        if obj.len() == 1 {
            problems.push("natural_text만 있는 브리프: natural_text는 해석하지 않습니다. 문장을 JSON 없이 그대로 브리프로 넣어 주세요".to_string());
        } else {
            notes.push("natural_text는 메모로만 두고 해석하지 않음 (값은 JSON 키로 주세요)".to_string());
        }
    }
    let known: Map<String, Value> = good.iter().filter(|(_, v)| !v.is_null()).map(|(k, v)| (k.clone(), v.clone())).collect();
    let inp: BriefInput = match serde_json::from_value(Value::Object(known)) {
        Ok(i) => i,
        Err(e) => {
            problems.push(format!("브리프 읽기 실패: {e}"));
            BriefInput::default()
        }
    };
    let explicit: BTreeSet<String> = good
        .iter()
        .filter(|(k, v)| !v.is_null() || k.as_str() == "budget_krw")
        .map(|(k, _)| k.clone())
        .chain(engineering.0.keys().cloned())
        .collect();

    let preset = match &inp.preset {
        Some(name) => match BriefPreset::from_id(name) {
            Some(p) => Some(p),
            None => {
                problems.push(format!("없는 프리셋 `{name}`: {} 가운데 하나를 쓰세요", preset_list()));
                None
            }
        },
        None => None,
    };
    let mut b = BimProgramBrief::from_preset(preset.unwrap_or(BriefPreset::OfficeStandard));
    macro_rules! set {
        ($f:ident) => {
            if let Some(v) = inp.$f.clone() {
                b.$f = v;
            }
        };
    }
    set!(project_name);
    set!(level);
    set!(levels);
    set!(width_mm);
    set!(depth_mm);
    set!(floor_height_mm);
    set!(rooms_x);
    set!(rooms_y);
    set!(corridor_mm);
    set!(terminal_spacing_mm);
    set!(room_usage);
    set!(include_duct);
    set!(include_pipe);
    set!(include_tray);
    set!(include_sleeves);
    set!(target_score);
    set!(external_obstacles);
    set!(tie_ins);
    set!(ref_obstacles);
    if let Some(t) = &inp.natural_text {
        b.natural_text = t.clone();
    }
    b.engineering = engineering;
    b.fire_supply_mpa = inp.fire_supply_mpa;
    b.underlay_path = inp.underlay_path.clone();
    b.raster_png_path = inp.raster_png_path.clone();
    b.ref_ifc_path = inp.ref_ifc_path.clone();
    match (inp.cmh_per_terminal, inp.cfm_per_terminal) {
        (Some(_), Some(_)) => problems.push("cmh_per_terminal과 cfm_per_terminal을 함께 줄 수 없습니다. 하나만 주세요.".to_string()),
        (Some(q), None) => b.cmh_per_terminal = q,
        (None, Some(c)) => b.cmh_per_terminal = (c as f64 * CFM_TO_CMH) as f32,
        (None, None) => {}
    }
    if good.contains_key("budget_krw") {
        b.budget_krw = inp.budget_krw;
    } else if let Some(n) = drop_preset_budget(&mut b, preset) {
        notes.push(n);
    }
    problems.extend(check_values(&b, &explicit));
    if problems.is_empty() {
        problems.extend(check_layout(&b));
    }
    if !problems.is_empty() {
        return Err(BriefError { problems });
    }
    Ok(ResolvedBrief { brief: b, preset, base: inp.base, explicit, notes, unparsed: Vec::new(), underlays: Default::default(), sentence: None, ifc_boxes: 0, ifc_owner: Vec::new(), ifc_unreadable: 0, kept_levels: 0, made_levels: Vec::new() })
}

/// A value as given: no decimals when whole, all of them otherwise.
fn num<T: Into<f64> + std::fmt::Display + Copy>(v: T) -> String {
    let x: f64 = v.into();
    if (x - x.round()).abs() < 1e-9 {
        format!("{x:.0}")
    } else {
        format!("{v}")
    }
}

fn in_range(v: f32, lo: f32, hi: f32) -> bool {
    v.is_finite() && v >= lo && v <= hi
}

/// Range checks of the B1 table (all problems at once).
/// How far a tie-in may lie outside the building outline (brief-15).
pub const TIE_IN_REACH_MM: f32 = 50_000.0;

pub fn check_values(b: &BimProgramBrief, explicit: &BTreeSet<String>) -> Vec<String> {
    let mut p = Vec::new();
    b.engineering.check(&mut p);
    let rng = |k: &str| {
        let (lo, hi) = brief_range(k);
        (lo as f32, hi as f32)
    };
    let fits = |k: &str, v: f32| {
        let (lo, hi) = rng(k);
        in_range(v, lo, hi)
    };
    for (name, v) in [("width_mm", b.width_mm), ("depth_mm", b.depth_mm)] {
        if !fits(name, v) {
            p.push(format!("{name} {v:.0}: {:.0}~{:.0} mm여야 함", rng(name).0, rng(name).1));
        }
    }
    if !fits("floor_height_mm", b.floor_height_mm) {
        p.push(format!("floor_height_mm {:.0}: {:.0}~{:.0} mm여야 함", b.floor_height_mm, rng("floor_height_mm").0, rng("floor_height_mm").1));
    }
    if !fits("rooms_x", b.rooms_x as f32) {
        p.push(format!("rooms_x {}: {:.0}~{:.0}이어야 함", b.rooms_x, rng("rooms_x").0, rng("rooms_x").1));
    }
    if !fits("rooms_y", b.rooms_y as f32) {
        p.push(format!("rooms_y {}: {:.0}~{:.0}이어야 함", b.rooms_y, rng("rooms_y").0, rng("rooms_y").1));
    }
    let c = b.corridor_mm;
    if !(c == 0.0 || in_range(c, CORRIDOR_RANGE_MM.0, CORRIDOR_RANGE_MM.1)) {
        p.push(format!("corridor_mm {c:.0}: 0 또는 {:.0}~{:.0} mm여야 함", CORRIDOR_RANGE_MM.0, CORRIDOR_RANGE_MM.1));
    } else if b.rooms_y == 1 && c > 0.0 && explicit.contains("corridor_mm") {
        p.push(format!("corridor_mm {c:.0}: rooms_y=1이면 복도를 만들지 않으므로 주지 마세요 (또는 0)"));
    } else if b.rooms_y >= 2 && b.depth_mm.is_finite() {
        let nc = b.rooms_y.div_ceil(2) as f32;
        if nc * c > 0.45 * b.depth_mm + 0.01 {
            p.push(format!("복도 폭 합계 {:.0} mm (복도 {nc:.0}개 x {c:.0}): 깊이 {:.0} mm의 45% ({:.0} mm) 이하여야 함", nc * c, b.depth_mm, 0.45 * b.depth_mm));
        }
    }
    if !fits("terminal_spacing_mm", b.terminal_spacing_mm) {
        p.push(format!("terminal_spacing_mm {:.0}: {:.0}~{:.0} mm여야 함", b.terminal_spacing_mm, SPACING_RANGE_MM.0, SPACING_RANGE_MM.1));
    }
    if !fits("cmh_per_terminal", b.cmh_per_terminal) {
        p.push(format!("디퓨저 풍량 {:.1} CMH: {:.0}~{:.0} CMH여야 함 (CFM은 환산 뒤 값)", b.cmh_per_terminal, rng("cmh_per_terminal").0, rng("cmh_per_terminal").1));
    }
    if !fits("levels", b.levels as f32) {
        p.push(format!("levels {}: {:.0}~{:.0}이어야 함", b.levels, rng("levels").0, rng("levels").1));
    }
    if !fits("level", b.level.min(1_000_000) as f32) {
        p.push(format!("level {}: {:.0}~{:.0}여야 함", b.level, rng("level").0, rng("level").1));
    }
    if let Some(v) = b.budget_krw {
        if !(v.is_finite() && v > 0.0 && v <= BUDGET_MAX_KRW) {
            p.push(format!("budget_krw {v}: 0보다 크고 1e13 이하여야 함 (예산이 없으면 null)"));
        }
    }
    if !fits("target_score", b.target_score) {
        p.push(format!("target_score {}: {:.0}~{:.0}이어야 함", b.target_score, rng("target_score").0, rng("target_score").1));
    }
    if let Some(v) = b.fire_supply_mpa {
        if !fits("fire_supply_mpa", v) {
            p.push(format!("fire_supply_mpa {v}: {}~{} MPa여야 함", rng("fire_supply_mpa").0, rng("fire_supply_mpa").1));
        }
    }
    if b.project_name.trim().is_empty() {
        p.push("project_name이 비어 있음".to_string());
    }
    if b.raster_png_path.is_some() {
        p.push("raster_png_path: PNG 도면 참조는 지원하지 않습니다 (DXF/DWG는 underlay_path, 형상은 ref_ifc_path)".to_string());
    }
    if p.is_empty() {
        let area = b.width_mm as f64 * b.depth_mm as f64 * b.levels as f64 / 1e6;
        if area > 40_000.0 {
            p.push(format!("연면적 {area:.0} m2 (폭 x 깊이 x 층수): 40000 m2 이하여야 함"));
        }
        let s = b.terminal_spacing_mm;
        let n = (b.width_mm / s).ceil() as f64 * (b.depth_mm / s).ceil() as f64 * b.levels as f64;
        if n > 2_000.0 {
            p.push(format!("계획 디퓨저 약 {n:.0}개 (간격 {s:.0} mm, {}층): 2000개 이하여야 함. 간격을 넓히거나 면적을 줄이세요", b.levels));
        }
    }
    // 2g 5.3: the storeys of obstacles and tie-ins are checked with the model the run
    // uses (`finish_references`)
    for (i, o) in b.external_obstacles.iter().enumerate() {
        if ![o.cx, o.cy, o.hw, o.hd].iter().all(|v| v.is_finite()) || o.hw <= 0.0 || o.hd <= 0.0 {
            p.push(format!("external_obstacles[{i}]: 값이 유한하고 hw, hd가 0보다 커야 함"));
        }
    }
    for (i, (mn, mx)) in b.ref_obstacles.iter().enumerate() {
        if !mn.iter().chain(mx.iter()).all(|v| v.is_finite()) || (0..3).any(|k| mn[k] >= mx[k]) {
            p.push(format!("ref_obstacles[{i}]: 값이 유한하고 min < max여야 함"));
        }
    }
    for (i, t) in b.tie_ins.iter().enumerate() {
        let included = match t.kind {
            crate::autoroute::TieInKind::Pipe => b.include_pipe,
            crate::autoroute::TieInKind::Duct => b.include_duct,
            crate::autoroute::TieInKind::Tray => b.include_tray,
        };
        if !included {
            p.push(format!("tie_ins[{i}] {}: 제외한 계통({:?})의 연결점입니다. 계통을 포함하거나 연결점을 지우세요", t.name, t.kind));
        }
        if ![t.x_mm, t.y_mm, t.elev_mm, t.size_mm].iter().all(|v| v.is_finite()) || t.size_mm <= 0.0 {
            p.push(format!("tie_ins[{i}] {}: 값이 유한하고 size_mm가 0보다 커야 함", t.name));
        }
        if t.elev_mm.is_finite() && !(0.0..=b.floor_height_mm).contains(&t.elev_mm) {
            p.push(format!("tie_ins[{i}] {}: elev_mm {:.0}은 층 바닥에서 잰 높이로 0~{:.0} mm (층고)여야 함", t.name, t.elev_mm, b.floor_height_mm));
        }
        // brief-15: a point far off the building (survey coordinates) is an input error
        let off = |v: f32, hi: f32| (-v).max(v - hi).max(0.0);
        if t.x_mm.is_finite() && t.y_mm.is_finite() && (off(t.x_mm, b.width_mm) > TIE_IN_REACH_MM || off(t.y_mm, b.depth_mm) > TIE_IN_REACH_MM) {
            p.push(format!(
                "tie_ins[{i}] {}: 위치 ({:.0}, {:.0}) mm가 건물 범위 x 0~{:.0}, y 0~{:.0} mm에서 {:.0} m 넘게 떨어짐",
                t.name, t.x_mm, t.y_mm, b.width_mm, b.depth_mm, TIE_IN_REACH_MM / 1000.0
            ));
        }
    }
    p
}

/// `plan_level` errors, with the zone limit explained.
fn check_layout(b: &BimProgramBrief) -> Vec<String> {
    match crate::floorplan::plan_level(&crate::autobim::level_spec_for(b)) {
        Ok(_) => Vec::new(),
        Err(errs) => errs
            .into_iter()
            .map(|e| {
                if e.starts_with("구역을 ") {
                    // A terminal's design flow is fixed. Reducing it can require
                    // *more* terminals. Show a checked layout, never change the brief.
                    let mut spec = crate::autobim::level_spec_for(b);
                    let mut alternative = String::new();
                    while spec.rooms_x < brief_range("rooms_x").1 as usize {
                        spec.rooms_x += 1;
                        if let Ok(plan) = crate::floorplan::plan_level(&spec) {
                            let peak = plan.zones.iter().map(|z| z.cmh).fold(0.0_f32, f32::max);
                            alternative = format!(" 같은 크기에서 rooms_x={}로 바꾼 배치의 구역당 최대 풍량은 {peak:.0} CMH입니다.", spec.rooms_x);
                            break;
                        }
                    }
                    format!(
                        "{e}. 한도: AHU 구역 하나에 {:.0} CMH와 {:.0} m2, 구역은 rooms_x 수(최대 10)까지. 지금 값: 면적 {:.0} m2 ({:.0} x {:.0} mm), 실 {} x {}, 용도 {}, 디퓨저 {:.0} CMH. 바꿔 볼 값: 폭이나 깊이를 줄이거나 rooms_x를 늘리세요(최대 10).{alternative}{}",
                        crate::floorplan::ZONE_MAX_CMH,
                        crate::floorplan::ZONE_MAX_M2,
                        b.width_mm * b.depth_mm / 1e6,
                        b.width_mm,
                        b.depth_mm,
                        b.rooms_x,
                        b.rooms_y,
                        format!("{:?}", b.room_usage).to_lowercase(),
                        b.cmh_per_terminal,
                        if b.room_usage == crate::floorplan::RoomUsage::Office { "" } else { ". 용도 office는 실당 필요 풍량이 가장 적습니다" }
                    )
                } else {
                    format!("배치 계획: {e}")
                }
            })
            .collect(),
    }
}

// ---------------------------------------------------------------------------
// Korean sentences (stage 2B fix 1.1)
// ---------------------------------------------------------------------------
//
// A value is taken only when it is sure: a keyword and its number next to each other
// (only particles, `약`, `:` or `=` between), the unit of the right kind, every keyword
// of a clause on the same side of its number. Ranges, signs, bare `3층`, `지하` and
// numbers left over that could change the model are input errors; dates, phone
// numbers, head counts and other words are kept as `쓰지 않은 문구`.

/// What a sentence gave: brief keys, problems, the phrases not used and notes.
struct Sentence {
    values: Map<String, Value>,
    problems: Vec<String>,
    unparsed: Vec<String>,
    notes: Vec<String>,
}

/// What a number's unit says it is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum UKind {
    /// No unit.
    Bare,
    Len,
    Money,
    Air,
    Pressure,
    Floors,
    Grid,
    Score,
    Area,
    /// Letters that are no unit of a brief (명, 년, 월, 도, 개, 개소, 파이, ...).
    Other,
}

#[derive(Clone, Debug, PartialEq)]
enum T {
    /// A number, its unit in lower case (`""`: none) and what the unit is.
    Num { v: f64, unit: String, kind: UKind },
    /// Letters in lower case.
    Word(String),
    Sym(char),
}

#[derive(Clone, Debug)]
struct Tk {
    t: T,
    /// Character range in the text.
    s: usize,
    e: usize,
}

const UNIT_TABLE: [(&str, UKind); 24] = [
    ("mm", UKind::Len),
    ("cm", UKind::Len),
    ("미터", UKind::Len),
    ("m", UKind::Len),
    ("cmh", UKind::Air),
    ("cfm", UKind::Air),
    ("mpa", UKind::Pressure),
    ("천만원", UKind::Money),
    ("천만", UKind::Money),
    ("백만원", UKind::Money),
    ("백만", UKind::Money),
    ("억원", UKind::Money),
    ("억", UKind::Money),
    ("만원", UKind::Money),
    ("만", UKind::Money),
    ("천원", UKind::Money),
    ("천", UKind::Money),
    ("원", UKind::Money),
    ("층", UKind::Floors),
    ("실", UKind::Grid),
    ("구획", UKind::Grid),
    ("칸", UKind::Grid),
    ("점", UKind::Score),
    ("평", UKind::Area),
];

/// Endings split off a word or a number's unit (`층고는`, `3.3m로`).
const PARTICLES: [&str; 22] = ["으로", "에서", "이고", "이며", "입니다", "이다", "정도", "짜리", "은", "는", "이", "가", "을", "를", "의", "로", "에", "와", "과", "도", "씩", "인"];

/// Words that say a value is not given.
const NONE_WORDS: [&str; 5] = ["없음", "없이", "미정", "협의", "추후"];

/// Exclusion words, longest first.
const EXCLUDE_WORDS: [&str; 4] = ["미포함", "제외", "없이", "빼고"];

/// Lower case, full-width forms to ASCII, the multiplication signs to `×`, dashes to `-`.
fn norm_char(c: char) -> char {
    let c = match c {
        '\u{3000}' => ' ',
        '\u{FF01}'..='\u{FF5E}' => char::from_u32(c as u32 - 0xFEE0).unwrap_or(c),
        _ => c,
    };
    let c = match c {
        '\u{00D7}' | '\u{2715}' | '\u{2716}' | '*' => '×',
        '\u{2010}'..='\u{2015}' | '\u{2212}' => '-',
        '\u{301C}' => '~',
        _ => c,
    };
    let mut l = c.to_lowercase();
    match (l.next(), l.next()) {
        (Some(a), None) => a,
        _ => c,
    }
}

/// `w` is `key`, alone or with a particle after it.
fn stem_is(w: &str, key: &str) -> bool {
    w == key || w.strip_prefix(key).is_some_and(|rest| PARTICLES.contains(&rest))
}

fn particle(w: &str) -> bool {
    PARTICLES.contains(&w)
}

/// Date (`2026-12-05`, `2026.12.5`) and phone number (`010-1234-5678`) ranges.
fn strip_marks(lc: &[char]) -> Vec<(usize, usize)> {
    let n = lc.len();
    let d = |j: usize| j < n && lc[j].is_ascii_digit();
    let run = |mut j: usize| {
        let s = j;
        while d(j) {
            j += 1;
        }
        (j, j - s)
    };
    let mut out = Vec::new();
    let mut i = 0;
    while i < n {
        if !d(i) || (i > 0 && (d(i - 1) || lc[i - 1] == '.')) {
            i += 1;
            continue;
        }
        let (j1, n1) = run(i);
        let sep = lc.get(j1).copied();
        let mut hit = None;
        if let Some(sp) = sep.filter(|c| matches!(c, '-' | '.' | '/')) {
            let (j2, n2) = run(j1 + 1);
            if n2 > 0 && lc.get(j2) == Some(&sp) {
                let (j3, n3) = run(j2 + 1);
                let date = n1 == 4 && (1..=2).contains(&n2) && (1..=2).contains(&n3);
                let phone = sp == '-' && (2..=4).contains(&n1) && (3..=4).contains(&n2) && n3 == 4;
                if n3 > 0 && (date || phone) && !(lc.get(j3) == Some(&'.') && d(j3 + 1)) {
                    hit = Some(j3);
                }
            }
        }
        match hit {
            Some(e) => {
                out.push((i, e));
                i = e;
            }
            None => i = j1,
        }
    }
    out
}

fn best_unit(letters: &str) -> (&'static str, UKind) {
    UNIT_TABLE.iter().filter(|(u, _)| letters.starts_with(u)).max_by_key(|(u, _)| u.chars().count()).map_or(("", UKind::Bare), |&(u, k)| (u, k))
}

fn lex(lc: &[char], skip: &[(usize, usize)]) -> Vec<Tk> {
    let n = lc.len();
    let d = |j: usize| j < n && lc[j].is_ascii_digit();
    // an `x` between numbers: `24x16`, `24 x 16`, `W30m x D20m`
    let x_split = |j: usize| {
        if j >= n || lc[j] != 'x' {
            return false;
        }
        let mut k = j + 1;
        if k < n && lc[k] == ' ' {
            k += 1;
        }
        if k < n && matches!(lc[k], 'w' | 'd') {
            k += 1;
        }
        d(k)
    };
    let mut out: Vec<Tk> = Vec::new();
    let mut i = 0;
    while i < n {
        if let Some(&(_, e)) = skip.iter().find(|(s, _)| *s == i) {
            i = e;
            continue;
        }
        let c = lc[i];
        if c == '\n' || c == '\r' {
            out.push(Tk { t: T::Sym('\n'), s: i, e: i + 1 });
            i += 1;
        } else if c.is_whitespace() {
            i += 1;
        } else if c.is_ascii_digit() || (c == '.' && d(i + 1)) {
            let s = i;
            let mut txt = String::new();
            while i < n {
                let ch = lc[i];
                if ch.is_ascii_digit() || (ch == '.' && d(i + 1) && !txt.contains('.')) {
                    txt.push(ch);
                    i += 1;
                } else if ch == ',' && !txt.contains('.') && d(i + 1) && d(i + 2) && d(i + 3) && !d(i + 4) {
                    i += 1;
                } else {
                    break;
                }
            }
            let Ok(v) = txt.parse::<f64>() else {
                out.push(Tk { t: T::Word(txt), s, e: i });
                continue;
            };
            let num_end = i;
            let spaced = i < n && lc[i] == ' ';
            let mut j = if spaced { i + 1 } else { i };
            if j < n && (lc[j] == '㎡' || lc[j] == '%') {
                let kind = if lc[j] == '㎡' { UKind::Area } else { UKind::Other };
                out.push(Tk { t: T::Num { v, unit: lc[j].to_string(), kind }, s, e: j + 1 });
                i = j + 1;
                continue;
            }
            let ls = j;
            while j < n && lc[j].is_alphabetic() && !x_split(j) {
                j += 1;
            }
            let letters: String = lc[ls..j].iter().collect();
            let (mut unit, mut kind) = best_unit(&letters);
            let mut uend = ls + unit.chars().count();
            if unit == "m" && uend == j && j < n && (lc[j] == '2' || lc[j] == '\u{00B2}') && !d(j + 1) {
                (unit, kind) = ("m2", UKind::Area);
                j += 1;
                uend = j;
            }
            // `3200 cfm=800`: a unit word with `=` or `:` after it is a keyword
            let mut k = j;
            while k < n && lc[k] == ' ' {
                k += 1;
            }
            if spaced && k < n && matches!(lc[k], '=' | ':') {
                unit = "";
            }
            if unit.is_empty() {
                if spaced || letters.is_empty() {
                    out.push(Tk { t: T::Num { v, unit: String::new(), kind: UKind::Bare }, s, e: num_end });
                    i = num_end;
                } else if particle(&letters) && letters != "도" {
                    out.push(Tk { t: T::Num { v, unit: String::new(), kind: UKind::Bare }, s, e: num_end });
                    out.push(Tk { t: T::Word(letters), s: ls, e: j });
                    i = j;
                } else {
                    out.push(Tk { t: T::Num { v, unit: letters, kind: UKind::Other }, s, e: j });
                    i = j;
                }
                continue;
            }
            let rest: String = lc[uend.min(j)..j].iter().collect();
            if rest.starts_with('당') {
                out.push(Tk { t: T::Num { v, unit: letters, kind: UKind::Other }, s, e: j });
            } else {
                out.push(Tk { t: T::Num { v, unit: unit.to_string(), kind }, s, e: uend });
                if !rest.is_empty() {
                    out.push(Tk { t: T::Word(rest), s: uend, e: j });
                }
            }
            i = j;
        } else if c == 'x' && x_split(i) {
            out.push(Tk { t: T::Sym('×'), s: i, e: i + 1 });
            i += 1;
        } else if c.is_alphabetic() || c == '_' {
            let s = i;
            while i < n && (lc[i].is_alphabetic() || lc[i] == '_') && !(i > s && x_split(i)) {
                i += 1;
            }
            out.push(Tk { t: T::Word(lc[s..i].iter().collect()), s, e: i });
        } else {
            out.push(Tk { t: T::Sym(c), s: i, e: i + 1 });
            i += 1;
        }
    }
    out
}

fn to_mm(v: f64, unit: &str) -> f64 {
    match unit {
        "m" | "미터" => v * 1000.0,
        "cm" => v * 10.0,
        "mm" => v,
        _ if v < 100.0 => v * 1000.0,
        _ => v,
    }
}

fn money_mult(unit: &str) -> f64 {
    match unit.strip_suffix('원').unwrap_or(unit) {
        "억" => 1e8,
        "천만" => 1e7,
        "백만" => 1e6,
        "만" => 1e4,
        "천" => 1e3,
        _ => 1.0,
    }
}

fn preset_word(w: &str) -> Option<BriefPreset> {
    let table: [(&str, BriefPreset); 14] = [
        ("오피스", BriefPreset::OfficeStandard),
        ("사무실", BriefPreset::OfficeStandard),
        ("office", BriefPreset::OfficeStandard),
        ("클린룸", BriefPreset::PlantCleanroom),
        ("크린룸", BriefPreset::PlantCleanroom),
        ("cleanroom", BriefPreset::PlantCleanroom),
        ("병동", BriefPreset::HospitalClean),
        ("ward", BriefPreset::HospitalClean),
        ("데이터센터", BriefPreset::DataCenterN1),
        ("datacenter", BriefPreset::DataCenterN1),
        ("리모델링", BriefPreset::RemodelUnderlay),
        ("remodel", BriefPreset::RemodelUnderlay),
        ("크린 룸", BriefPreset::PlantCleanroom),
        ("클린 룸", BriefPreset::PlantCleanroom),
    ];
    table.iter().find(|(k, _)| stem_is(w, k)).map(|(_, p)| *p)
}

/// What a keyword sets.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Kw {
    Height,
    Corridor,
    Spacing,
    Air,
    Cfm,
    Cmh,
    Width,
    Depth,
    Budget,
    Supply,
    Target,
}

impl Kw {
    fn word(self) -> &'static str {
        match self {
            Kw::Height => "층고",
            Kw::Corridor => "복도",
            Kw::Spacing => "간격",
            Kw::Air => "풍량",
            Kw::Cfm => "cfm",
            Kw::Cmh => "cmh",
            Kw::Width => "폭",
            Kw::Depth => "깊이",
            Kw::Budget => "예산",
            Kw::Supply => "급수압",
            Kw::Target => "목표 점수",
        }
    }
    fn takes(self, kind: UKind, unit: &str) -> bool {
        match self {
            Kw::Height | Kw::Corridor | Kw::Spacing | Kw::Width | Kw::Depth => matches!(kind, UKind::Bare | UKind::Len),
            Kw::Air => matches!(kind, UKind::Bare | UKind::Air),
            Kw::Cfm => kind == UKind::Bare || unit == "cfm",
            Kw::Cmh => kind == UKind::Bare || unit == "cmh",
            Kw::Budget => matches!(kind, UKind::Bare | UKind::Money),
            Kw::Supply => matches!(kind, UKind::Bare | UKind::Pressure),
            Kw::Target => matches!(kind, UKind::Bare | UKind::Score),
        }
    }
}

fn keyword(w: &str) -> Option<Kw> {
    let table: [(&str, Kw); 19] = [
        ("층고", Kw::Height),
        ("height", Kw::Height),
        ("복도", Kw::Corridor),
        ("corridor", Kw::Corridor),
        ("간격", Kw::Spacing),
        ("spacing", Kw::Spacing),
        ("풍량", Kw::Air),
        ("airflow", Kw::Air),
        ("cfm", Kw::Cfm),
        ("cmh", Kw::Cmh),
        ("폭", Kw::Width),
        ("가로", Kw::Width),
        ("width", Kw::Width),
        ("깊이", Kw::Depth),
        ("세로", Kw::Depth),
        ("depth", Kw::Depth),
        ("예산", Kw::Budget),
        ("budget", Kw::Budget),
        ("급수압", Kw::Supply),
    ];
    if stem_is(w, "목표") || stem_is(w, "목표점수") || stem_is(w, "target") {
        return Some(Kw::Target);
    }
    table.iter().find(|(k, _)| stem_is(w, k)).map(|(_, kw)| *kw)
}

fn system_key(w: &str) -> Option<&'static str> {
    let table: [(&str, &str); 5] = [("덕트", "include_duct"), ("배관", "include_pipe"), ("트레이", "include_tray"), ("케이블트레이", "include_tray"), ("슬리브", "include_sleeves")];
    table.iter().find(|(k, _)| stem_is(w, k)).map(|(_, v)| *v)
}

/// Reading state of one sentence.
struct Reader {
    oc: Vec<char>,
    toks: Vec<Tk>,
    used: Vec<bool>,
    out: Sentence,
    presets: Vec<BriefPreset>,
    size_set: bool,
    /// Numbers left that could change the model.
    left_numbers: Vec<String>,
    /// Names written without quotes: the name's word as written and its tokens.
    bare: Vec<(String, usize, usize)>,
}

impl Reader {
    fn text(&self, a: usize, b: usize) -> String {
        if a > b || b >= self.toks.len() {
            return String::new();
        }
        self.oc[self.toks[a].s..self.toks[b].e].iter().collect::<String>().trim().to_string()
    }
    fn word(&self, i: usize) -> Option<&str> {
        match self.toks.get(i).map(|t| &t.t) {
            Some(T::Word(w)) => Some(w.as_str()),
            _ => None,
        }
    }
    fn sym(&self, i: usize) -> Option<char> {
        match self.toks.get(i).map(|t| &t.t) {
            Some(T::Sym(c)) => Some(*c),
            _ => None,
        }
    }
    fn num(&self, i: usize) -> Option<(f64, &str, UKind)> {
        match self.toks.get(i).map(|t| &t.t) {
            Some(T::Num { v, unit, kind }) => Some((*v, unit.as_str(), *kind)),
            _ => None,
        }
    }
    fn is_sep(&self, i: usize) -> bool {
        matches!(self.sym(i), Some(',' | ';' | '\n' | '.'))
    }
    fn filler(&self, i: usize) -> bool {
        match &self.toks[i].t {
            T::Word(w) => particle(w) || w == "약",
            T::Sym(c) => matches!(c, ':' | '='),
            _ => false,
        }
    }
    fn put(&mut self, key: &str, v: Value) {
        if self.out.values.contains_key(key) {
            self.out.problems.push(format!("`{key}` 값이 문장에 두 번 나옴"));
        } else {
            self.out.values.insert(key.to_string(), v);
        }
    }
    fn problem(&mut self, p: String) {
        self.out.problems.push(p);
    }

    /// `이름 ...`: up to the clause end, a size or a keyword; or the text in quotes.
    fn names(&mut self) {
        for i in 0..self.toks.len() {
            let Some(w) = self.word(i) else { continue };
            if self.used[i] || !(stem_is(w, "이름") || stem_is(w, "name") || stem_is(w, "프로젝트명")) {
                continue;
            }
            self.used[i] = true;
            let mut k = self.toks[i].e;
            while k < self.oc.len() && matches!(self.oc[k], ' ' | ':' | '=' | '：') {
                k += 1;
            }
            let close = match self.oc.get(k) {
                Some('"') => Some('"'),
                Some('\'') => Some('\''),
                Some('\u{201C}') => Some('\u{201D}'),
                Some('\u{2018}') => Some('\u{2019}'),
                Some('\u{300C}') => Some('\u{300D}'),
                Some('\u{300E}') => Some('\u{300F}'),
                _ => None,
            };
            if let Some(cq) = close {
                let Some(end) = (k + 1..self.oc.len()).find(|&j| self.oc[j] == cq) else {
                    self.problem("이름의 따옴표가 닫히지 않음".to_string());
                    continue;
                };
                let name: String = self.oc[k + 1..end].iter().collect::<String>().trim().to_string();
                for j in 0..self.toks.len() {
                    if self.toks[j].s >= k && self.toks[j].e <= end + 1 {
                        self.used[j] = true;
                    }
                }
                if name.is_empty() {
                    self.problem("따옴표 안의 이름이 비어 있음".to_string());
                } else {
                    self.put("project_name", json!(name));
                }
                continue;
            }
            let mut j = i + 1;
            while j < self.toks.len() && self.filler(j) {
                self.used[j] = true;
                j += 1;
            }
            let first = j;
            while j < self.toks.len() && !self.used[j] && !self.is_sep(j) {
                let size_start = matches!(self.num(j), Some((_, _, UKind::Len))) && (self.sym(j + 1) == Some('×') || self.word(j + 1).is_some_and(|w| w == "x"));
                if size_start || self.word(j).is_some_and(|w| keyword(w).is_some()) {
                    break;
                }
                j += 1;
            }
            if j == first {
                self.problem("`이름` 뒤에 이름이 없음".to_string());
                continue;
            }
            let name = self.text(first, j - 1);
            self.bare.push((self.text(i, i), first, j));
            let words: Vec<&str> = (first..j).filter_map(|q| self.word(q)).collect();
            let joined = words.join(" ");
            let has_usage = words.iter().any(|w| preset_word(w).is_some()) || preset_word(&joined).is_some() || joined.contains("클린 룸") || joined.contains("크린 룸") || joined.contains("데이터 센터");
            for q in first..j {
                self.used[q] = true;
            }
            if has_usage || name == "없음" {
                self.problem(format!("이름 `{name}`에 용도 낱말이나 `없음`이 있음: 이름은 따옴표로 적어 주세요 (예: 이름 \"{name}\")"));
            } else {
                self.put("project_name", json!(name));
            }
        }
    }

    /// `덕트 제외`, `덕트, 배관 제외`, `덕트와 배관 빼고`, `덕트제외`.
    fn exclusions(&mut self) {
        for i in 0..self.toks.len() {
            let Some(w) = self.word(i).map(str::to_string) else { continue };
            if self.used[i] {
                continue;
            }
            let (glued, rest) = {
                let mut found: Option<(Option<&'static str>, String)> = None;
                for ex in EXCLUDE_WORDS {
                    if let Some(r) = w.strip_prefix(ex) {
                        found = Some((None, r.to_string()));
                        break;
                    }
                    if let Some(pos) = w.find(ex) {
                        if let Some(k) = system_key(&w[..pos]) {
                            found = Some((Some(k), w[pos + ex.len()..].to_string()));
                            break;
                        }
                    }
                }
                match found {
                    Some(f) => f,
                    None => continue,
                }
            };
            // `복도 없이`, `예산 없이`: a keyword with no value, not an exclusion
            if glued.is_none() && w.starts_with("없이") && i > 0 && self.word(i - 1).is_some_and(|p| keyword(p).is_some()) {
                continue;
            }
            let neg = |s: &str| ["하지", "않", "말", "없음", "금지"].iter().any(|n| s.starts_with(n));
            let next_neg = self.word(i + 1).is_some_and(neg);
            let mut first = i;
            let mut keys: Vec<&'static str> = glued.into_iter().collect();
            let mut j = i;
            while j > 0 {
                let q = j - 1;
                if self.used[q] {
                    break;
                }
                if let Some(k) = self.word(q).and_then(system_key) {
                    keys.push(k);
                    first = q;
                    j = q;
                    continue;
                }
                let connector = matches!(self.sym(q), Some(',' | '/')) || self.word(q).is_some_and(|c| c == "및" || c == "그리고");
                if connector && q > 0 && self.word(q - 1).and_then(system_key).is_some() && !self.used[q - 1] {
                    j = q;
                    continue;
                }
                break;
            }
            let last = if next_neg { i + 1 } else { i };
            let phrase = self.text(first.min(i), last);
            for q in first.min(i)..=last {
                self.used[q] = true;
            }
            if neg(&rest) || next_neg {
                self.problem(format!("`{phrase}`: 뺀다는 뜻인지 아닌지 알 수 없음. 빼려면 `덕트 제외`, 넣으려면 아무것도 적지 마세요"));
            } else if keys.is_empty() {
                self.problem(format!("`{phrase}`: 뺄 계통을 알 수 없음. 덕트, 배관, 트레이, 슬리브 가운데에서 적어 주세요 (소화배관만 따로 뺄 수는 없음)"));
            } else {
                for k in keys {
                    if !self.out.values.contains_key(k) {
                        self.put(k, json!(false));
                    }
                }
            }
        }
    }

    /// The name written without quotes (`Reader::bare`) that token `q` is in.
    fn in_bare(&self, q: usize) -> Option<usize> {
        self.bare.iter().position(|&(_, a, b)| a <= q && q < b)
    }

    /// Phrases the reader does not read: a system's name with a word taking it out or
    /// keeping it in (`덕트 불필요`, `배관 빼 주세요`, `트레이: 필요 없음`, `슬리브 빼지
    /// 마세요`), storeys (`3개층`, `삼층`) and systems asked in (`Asks::Want`). Each but the
    /// last stops the sentence (`unread_problems` says what to write instead), and its words
    /// are taken so no value is read from them. A name in quotes is passed over, a name
    /// without quotes is not.
    fn unread_phrases(&mut self) -> Vec<Unread> {
        let n = self.toks.len();
        let mut found = Vec::new();
        let mut i = 0;
        while i < n {
            let name = self.in_bare(i);
            let free = |r: &Reader, q: usize| q < n && r.in_bare(q) == name && (name.is_some() || !r.used[q]);
            let word = |r: &Reader, q: usize| if free(r, q) { r.word(q).map(str::to_string) } else { None };
            let end = |r: &Reader, q: usize| q >= n || r.is_sep(q);
            if !free(self, i) {
                i += 1;
                continue;
            }
            let (n1, n2) = (word(self, i + 1), word(self, i + 2));
            let (n1, n2) = (n1.as_deref(), n2.as_deref());
            let mut first = i;
            let mut keys: Vec<&'static str> = Vec::new();
            // storeys: `3개층`, `3 개 층`, `삼층`, `세 층`, `세 개 층`
            let native = |w: &str| ["두", "세", "네", "다섯", "여섯", "일곱", "여덟", "아홉"].iter().position(|c| *c == w).map(|v| v as f64 + 2.0);
            let storeys = match (self.num(i), word(self, i)) {
                (Some((v, unit, UKind::Other)), _) if unit == "개층" || unit.strip_prefix("개층").is_some_and(particle) => Some((v, 0, true)),
                (Some((v, _, UKind::Bare)), _) if n1.is_some_and(|w| stem_is(w, "개층")) => Some((v, 1, true)),
                (Some((v, _, UKind::Bare)), _) if n1 == Some("개") && n2.is_some_and(|w| stem_is(w, "층")) => Some((v, 2, true)),
                (_, Some(w)) if "일이삼사오육칠팔구".chars().any(|c| stem_is(&w, &format!("{c}층")) || stem_is(&w, &format!("{c}개층"))) => {
                    // `이층` may be the storeys or the floor the words are about (`이층 병실`); `이개층` is the storeys
                    let sure = "일이삼사오육칠팔구".chars().any(|c| stem_is(&w, &format!("{c}개층")));
                    Some(("일이삼사오육칠팔구".chars().position(|c| w.starts_with(c)).unwrap_or(0) as f64 + 1.0, 0, sure))
                }
                (_, Some(w)) if native(&w).is_some() && n1.is_some_and(|a| stem_is(a, "층") || stem_is(a, "개층")) => native(&w).map(|v| (v, 1, true)),
                (_, Some(w)) if native(&w).is_some() && n1 == Some("개") && n2.is_some_and(|b| stem_is(b, "층")) => native(&w).map(|v| (v, 2, true)),
                _ => None,
            };
            let (asks, last) = if let Some((v, extra, mut sure)) = storeys {
                if i > 0 && word(self, i - 1).is_some_and(|w| w == "지상" || w == "총") {
                    first = i - 1;
                    sure = true;
                }
                (Asks::Levels(v, sure), i + extra)
            } else if let Some(w) = word(self, i) {
                // the word alone, or after a system's name in it (`덕트불필요`)
                let glued = match unread_form(&w, n1, n2) {
                    Some(f) => Some((f, None)),
                    None => SYSTEM_NAMES.iter().find_map(|s| {
                        let p = w.find(s)?;
                        unread_form(&w[p + s.len()..], n1, n2).map(|f| (f, Some((p, *s))))
                    }),
                };
                let Some(((asks, extra), glued)) = glued else {
                    i += 1;
                    continue;
                };
                // `소화배관불필요`: a system the reader does not know
                if !glued.is_some_and(|(p, _)| p > 0) {
                    // the systems before it, over marks and words between (`트레이: 필요 없음`,
                    // `트레이(생략)`, `배관 좀 빼 주세요`)
                    let mut j = i;
                    while j > i.saturating_sub(4) && free(self, j - 1) && (matches!(self.sym(j - 1), Some(':' | '(' | '-' | '=' | '→' | '>')) || self.word(j - 1).is_some_and(|a| ["꼭", "반드시", "모두", "전부", "다", "그냥", "아예", "일단", "일단은", "좀", "정말", "굳이", "전혀", "일절", "제발"].contains(&a))) {
                        j -= 1;
                    }
                    let skipped = j;
                    while j > 0 && free(self, j - 1) {
                        let q = j - 1;
                        if let Some(k) = self.word(q).and_then(joined_system) {
                            keys.insert(0, k);
                            first = q;
                            j = q;
                            continue;
                        }
                        let connector = matches!(self.sym(q), Some(',' | '/' | '·')) || self.word(q).is_some_and(|c| c == "및" || c == "그리고");
                        if connector && q > 0 && free(self, q - 1) && self.word(q - 1).and_then(joined_system).is_some() {
                            j = q;
                            continue;
                        }
                        break;
                    }
                    if keys.is_empty() && skipped < i {
                        // marks and words with no system before them: not one of these phrases
                        i += 1;
                        continue;
                    }
                    keys.extend(glued.and_then(|(_, s)| system_key(s)));
                    if keys.is_empty() {
                        // `소화배관 불필요`: a system the reader does not know; no system at
                        // all (`복도 필요 없음`): not one of these phrases
                        if asks != Asks::Want && i > 0 && word(self, i - 1).is_some_and(|w| SYSTEM_NAMES.iter().any(|s| w.contains(s))) {
                            first = i - 1;
                        } else {
                            i += 1;
                            continue;
                        }
                    }
                }
                let mut last = i + extra;
                let polite = |w: &str| ["주세요", "주십시오", "줘요", "줘", "것"].contains(&w);
                if asks == Asks::Want {
                    while word(self, last + 1).is_some_and(|w| polite(&w)) {
                        last += 1;
                    }
                    // asked in only when the clause ends there (`트레이 설치 공간 확보` is not)
                    if !end(self, last + 1) || name.is_some() || keys.is_empty() {
                        i += 1;
                        continue;
                    }
                } else {
                    // what follows and ends or may turn it (`함`, `안 되나요`, `마세요`, `아님`, `아니고 있음`,
                    // `취소`, `없게`), the closing mark of `트레이(생략)`, and systems after it
                    // (`배관 빼 주세요 그리고 트레이도`)
                    let mut no = false;
                    loop {
                        if let Some(w) = word(self, last + 1) {
                            let turns = polite(&w) || ["안", "함", "해", "해요", "합니다", "임", "입니다", "이에요", "예요", "이다", "하다"].contains(&w.as_str()) || (no && w.starts_with('있')) || ["않", "아니", "아닙", "아님", "아냐", "없", "마세", "마십", "마요", "말아", "말고", "되", "돼", "될", "됩", "된", "안되", "안돼", "안될", "취소", "금지", "주시", "주지", "주면", "주셔"].iter().any(|x| w.starts_with(x));
                            if turns {
                                no = w.starts_with("아니");
                                last += 1;
                                continue;
                            }
                        }
                        if free(self, last + 1) && self.sym(last + 1) == Some(')') && (first..=last).any(|q| self.sym(q) == Some('(')) {
                            last += 1;
                            continue;
                        }
                        let q = last + 1;
                        let joins = free(self, q) && (self.sym(q) == Some(',') || self.word(q).is_some_and(|c| ["그리고", "및", "또"].contains(&c)));
                        // only a system alone or with `도` that ends the sentence (`덕트 빼 주세요, 배관`,
                        // not `덕트 빼 주세요, 배관, 트레이는 그대로 둡니다`)
                        let trailing = |w: &str| if SYSTEM_NAMES.contains(&w) { system_key(w) } else { w.strip_suffix('도').filter(|s| SYSTEM_NAMES.contains(s)).and_then(system_key) };
                        let closes = |q: usize| q >= n || matches!(self.sym(q), Some('.' | '\n'));
                        if let Some(k) = (joins && free(self, q + 1)).then(|| self.word(q + 1).and_then(trailing)).flatten().filter(|_| closes(q + 2)) {
                            keys.push(k);
                            last = q + 1;
                            continue;
                        }
                        break;
                    }
                }
                (asks, last)
            } else {
                i += 1;
                continue;
            };
            let mut once: Vec<&'static str> = Vec::new();
            for k in keys {
                if !once.contains(&k) {
                    once.push(k);
                }
            }
            if asks != Asks::Want {
                for q in first..=last {
                    self.used[q] = true;
                }
            }
            let phrase = self.text(first, last);
            let in_name = name.map(|b| {
                let (field, a, e) = (self.bare[b].0.clone(), self.bare[b].1, self.bare[b].2);
                // the name as written without the phrase and the one pair of brackets right
                // around it (`남관(덕트 없음)`: `남관`); the other letters and spaces as written,
                // one space where the phrase stood between two
                let span = |x: usize, y: usize| self.oc[x..y].iter().collect::<String>();
                let (before, after) = (span(self.toks[a].s, self.toks[first].s), span(self.toks[last].e, self.toks[e - 1].e));
                let (mut before, mut after) = (before.as_str(), after.as_str());
                let (b, f) = (before.trim_end(), after.trim_start());
                if b.ends_with('(') && !b.ends_with("((") && f.starts_with(')') && !f.starts_with("))") {
                    before = &b[..b.len() - 1];
                    after = &f[1..];
                }
                let (b, f) = (before.trim_end(), after.trim_start());
                let gap = !b.is_empty() && !f.is_empty() && (b.len() < before.len() || f.len() < after.len());
                let rest = format!("{b}{}{f}", if gap { " " } else { "" }).trim().to_string();
                (field, self.text(a, e - 1), rest)
            });
            found.push(Unread { phrase, asks, keys: once, in_name });
            i = last + 1;
        }
        found
    }

    /// `3억~4억`, `3.3-3.6m`, `3부터 4까지`, `-4m`.
    fn ranges(&mut self) {
        for i in 0..self.toks.len() {
            if self.num(i).is_none() || self.used[i] {
                continue;
            }
            let joiner = self.sym(i + 1).is_some_and(|c| c == '~' || c == '-') || self.word(i + 1).is_some_and(|w| w == "부터" || w == "에서");
            if joiner && self.num(i + 2).is_some() {
                let mut last = i + 2;
                if self.word(i + 3).is_some_and(|w| stem_is(w, "까지") || w == "사이") {
                    last = i + 3;
                }
                let t = self.text(i, last);
                for q in i..=last {
                    self.used[q] = true;
                }
                self.problem(format!("`{t}`: 범위는 쓸 수 없음. 하나의 값으로 적어 주세요"));
                continue;
            }
            if i > 0 && self.sym(i - 1) == Some('-') && self.toks[i - 1].e == self.toks[i].s && (i == 1 || self.toks[i - 2].e < self.toks[i - 1].s || self.num(i - 2).is_none() && self.word(i - 2).is_none()) {
                let t = self.text(i - 1, i);
                self.used[i - 1] = true;
                self.used[i] = true;
                self.problem(format!("`{t}`: 음수는 쓸 수 없음"));
            }
        }
    }

    fn clause(&mut self, a: usize, b: usize) {
        if a >= b {
            return;
        }
        // underground levels
        for i in a..b {
            if !self.used[i] && self.word(i).is_some_and(|w| w.starts_with("지하")) {
                self.used[i] = true;
                self.problem("`지하` 층은 지원하지 않음 (지상 층만 만들 수 있음)".to_string());
            }
        }
        // usage words, two-word forms too (`클린 룸`, `데이터 센터`)
        for i in a..b {
            if self.used[i] {
                continue;
            }
            let Some(w) = self.word(i).map(str::to_string) else { continue };
            let pair = |r: &Reader, first: &[&str], second: &str| first.contains(&w.as_str()) && i + 1 < b && r.word(i + 1).is_some_and(|x| stem_is(x, second)) && !r.used[i + 1];
            let (p, n) = if let Some(p) = preset_word(&w) {
                (Some(p), 1)
            } else if pair(self, &["클린", "크린"], "룸") {
                (Some(BriefPreset::PlantCleanroom), 2)
            } else if pair(self, &["데이터"], "센터") {
                (Some(BriefPreset::DataCenterN1), 2)
            } else {
                (None, 0)
            };
            if let Some(p) = p {
                if !self.presets.contains(&p) {
                    self.presets.push(p);
                }
                for q in i..i + n {
                    self.used[q] = true;
                }
            }
        }
        self.sizes(a, b);
        self.floors(a, b);
        self.keywords(a, b);
        // what is left
        let mut i = a;
        while i < b {
            if self.used[i] || self.is_sep(i) {
                i += 1;
                continue;
            }
            let s = i;
            while i < b && !self.used[i] && !self.is_sep(i) {
                i += 1;
            }
            let meaningful = (s..i).any(|q| !self.filler(q) && !matches!(self.toks[q].t, T::Sym(_)));
            if !meaningful {
                continue;
            }
            let phrase = self.text(s, i - 1);
            if (s..i).any(|q| self.num(q).is_some_and(|(_, _, k)| k != UKind::Other)) {
                self.left_numbers.push(phrase);
            } else {
                self.out.unparsed.push(phrase);
            }
        }
    }

    /// `AxB` sizes and room grids, with `(W)`, `(D)`, `W30m`, `D20m` marks.
    fn sizes(&mut self, a: usize, b: usize) {
        let mark = |w: &str| -> Option<bool> {
            match w {
                "w" | "폭" | "가로" => Some(true),
                "d" | "깊이" | "세로" => Some(false),
                _ => None,
            }
        };
        let mut tag: std::collections::BTreeMap<usize, bool> = Default::default();
        for i in a..b {
            if self.num(i).is_none() || self.used[i] {
                continue;
            }
            if self.sym(i + 1) == Some('(') && self.sym(i + 3) == Some(')') && i + 3 < b {
                if let Some(m) = self.word(i + 2).and_then(mark) {
                    tag.insert(i, m);
                    for q in i + 1..=i + 3 {
                        self.used[q] = true;
                    }
                }
            }
            if i > a && self.toks[i - 1].e == self.toks[i].s && !self.used[i - 1] {
                if let Some(m) = self.word(i - 1).filter(|w| *w == "w" || *w == "d").and_then(mark) {
                    tag.insert(i, m);
                    self.used[i - 1] = true;
                }
            }
        }
        for t in a..b {
            if self.sym(t) != Some('×') || self.used[t] {
                continue;
            }
            let mut l = t;
            while l > a && self.used[l - 1] && self.num(l - 1).is_none() {
                l -= 1;
            }
            let mut r = t + 1;
            while r < b && self.used[r] && self.num(r).is_none() {
                r += 1;
            }
            let (Some(li), true) = (l.checked_sub(1), r < b) else { continue };
            let (Some((va, ua, ka)), Some((vb, ub, kb))) = (self.num(li).map(|(v, u, k)| (v, u.to_string(), k)), self.num(r).map(|(v, u, k)| (v, u.to_string(), k))) else { continue };
            if self.used[li] || self.used[r] {
                continue;
            }
            let txt = self.text(li, r);
            let next_word = self.word(r + 1).map(str::to_string);
            let grid_word = kb == UKind::Grid || next_word.as_deref().is_some_and(|w| ["실", "구획", "칸"].iter().any(|g| stem_is(w, g)));
            for q in li..=r {
                self.used[q] = true;
            }
            if ka == UKind::Len || kb == UKind::Len {
                if !(matches!(ka, UKind::Len | UKind::Bare) && matches!(kb, UKind::Len | UKind::Bare)) {
                    self.problem(format!("`{txt}`: 크기의 단위가 맞지 않음"));
                    continue;
                }
                let ua2 = if ka == UKind::Len { ua.clone() } else { ub.clone() };
                let ub2 = if kb == UKind::Len { ub.clone() } else { ua.clone() };
                let (mut wa, mut wb) = (to_mm(va, &ua2), to_mm(vb, &ub2));
                if tag.get(&li) == Some(&false) && tag.get(&r) != Some(&false) {
                    std::mem::swap(&mut wa, &mut wb);
                }
                self.put("width_mm", json!(wa));
                self.put("depth_mm", json!(wb));
                self.size_set = true;
            } else if ka == UKind::Bare && (kb == UKind::Bare || kb == UKind::Grid) && (grid_word || (self.size_set && va <= 10.0 && vb <= 10.0)) {
                if va.fract() != 0.0 || vb.fract() != 0.0 {
                    self.problem(format!("`{txt}`: 실 격자는 정수여야 함"));
                } else {
                    self.put("rooms_x", json!(va as u64));
                    self.put("rooms_y", json!(vb as u64));
                }
                if kb != UKind::Grid && grid_word && r + 1 < b {
                    self.used[r + 1] = true;
                }
            } else if ka == UKind::Bare && kb == UKind::Bare && va >= 1000.0 && vb >= 1000.0 {
                self.put("width_mm", json!(va));
                self.put("depth_mm", json!(vb));
                self.size_set = true;
            } else {
                self.problem(format!("`{txt}`: 크기인지 실 격자인지 알 수 없음. 크기는 `24m x 16m`, 격자는 `3x2실`처럼 적어 주세요"));
            }
        }
    }

    /// `지상 n층`, `총 n층`, `n개 층`, `n층 건물`, `n층 규모`, `n층 사옥`.
    fn floors(&mut self, a: usize, b: usize) {
        for i in a..b {
            if self.used[i] {
                continue;
            }
            let Some((v, unit, kind)) = self.num(i).map(|(v, u, k)| (v, u.to_string(), k)) else { continue };
            let counted = kind == UKind::Other && unit == "개" && i + 1 < b && self.word(i + 1).is_some_and(|w| stem_is(w, "층"));
            if kind != UKind::Floors && !counted {
                continue;
            }
            let before = i > a && !self.used[i - 1] && self.word(i - 1).is_some_and(|w| w == "지상" || w == "총");
            let after = !counted && i + 1 < b && !self.used[i + 1] && self.word(i + 1).is_some_and(|w| ["건물", "규모", "사옥"].iter().any(|k| stem_is(w, k)));
            let txt = self.text(if before { i - 1 } else { i }, if after || counted { i + 1 } else { i });
            if !(before || after || counted) {
                self.used[i] = true;
                self.problem(format!("`{txt}`: 층수인지 층 위치인지 알 수 없음. 층수는 `지상 3층`, `총 3층`, `3개 층`, `3층 건물`처럼 적어 주세요"));
                continue;
            }
            self.used[i] = true;
            if before {
                self.used[i - 1] = true;
            }
            if after || counted {
                self.used[i + 1] = true;
            }
            if v.fract() != 0.0 || v < 1.0 {
                self.problem(format!("`{txt}`: 층수는 1 이상의 정수여야 함"));
            } else {
                self.put("levels", json!(v as u64));
            }
        }
    }

    fn keywords(&mut self, a: usize, b: usize) {
        // (keyword, first token, last token)
        let mut kws: Vec<(Kw, usize, usize)> = Vec::new();
        let mut i = a;
        while i < b {
            if self.used[i] {
                i += 1;
                continue;
            }
            let Some(w) = self.word(i).map(str::to_string) else {
                i += 1;
                continue;
            };
            let mut kw = keyword(&w);
            // `디퓨저 550 CMH`: the fixture word with an airflow number
            if kw.is_none() && (stem_is(&w, "디퓨저") || stem_is(&w, "급기구")) {
                let mut j = i + 1;
                while j < b && self.filler(j) {
                    j += 1;
                }
                if self.num(j).is_some_and(|(_, _, k)| k == UKind::Air) {
                    kw = Some(Kw::Air);
                }
            }
            let Some(kw) = kw else {
                i += 1;
                continue;
            };
            let mut end = i;
            if kw == Kw::Corridor && i + 1 < b && self.word(i + 1).is_some_and(|x| stem_is(x, "폭") || stem_is(x, "너비")) {
                end = i + 1;
            }
            if kw == Kw::Target && i + 1 < b && self.word(i + 1).is_some_and(|x| stem_is(x, "점수")) {
                end = i + 1;
            }
            // what a spacing, airflow or pressure belongs to: nothing, or the diffusers
            // (`복도 없이 간격 3m`: a none word is no modifier)
            let prev = (i > a).then(|| i - 1).filter(|&p| !self.used[p] && self.word(p).is_some_and(|pw| !NONE_WORDS.iter().any(|n| pw.starts_with(n))));
            let mut start = i;
            let mut refused = false;
            if let Some(p) = prev {
                let pw = self.word(p).unwrap_or_default().to_string();
                match kw {
                    Kw::Spacing | Kw::Air if !stem_is(&w, "디퓨저") && !stem_is(&w, "급기구") => {
                        if ["디퓨저", "급기구", "개당", "대당"].iter().any(|k| stem_is(&pw, k)) {
                            start = p;
                        } else {
                            refused = true;
                        }
                    }
                    Kw::Supply => {
                        if stem_is(&pw, "소화") {
                            start = p;
                        } else {
                            refused = true;
                        }
                    }
                    _ => {}
                }
            }
            if !refused {
                kws.push((kw, start, end));
            }
            i = end + 1;
        }
        // `예산 미정`, `복도 없음`: no value
        let mut pending = Vec::new();
        for (kw, s, e) in kws {
            let mut j = e + 1;
            while j < b && self.filler(j) {
                j += 1;
            }
            let none = (j < b && !self.used[j]).then(|| self.word(j)).flatten().and_then(|w| NONE_WORDS.iter().find(|n| w.starts_with(*n)).copied());
            let Some(nw) = none else {
                pending.push((kw, s, e));
                continue;
            };
            for q in s..=j {
                self.used[q] = true;
            }
            match kw {
                Kw::Budget => {
                    self.put("budget_krw", Value::Null);
                    self.out.notes.push(format!("문장의 `예산 {nw}`: 예산 없음 (예산 비교 안 함)"));
                }
                Kw::Corridor => {
                    self.put("corridor_mm", json!(0.0));
                    self.out.notes.push(format!("문장의 `복도 {nw}`: 복도 없음 (0)"));
                }
                _ => self.out.notes.push(format!("문장의 `{} {nw}`: 주지 않은 것으로 함 (프리셋이나 기본값)", kw.word())),
            }
        }
        if pending.is_empty() {
            return;
        }
        // every keyword after its number, or every one before it
        let side = |r: &Reader, s: usize, e: usize, kw: Kw, after: bool| -> Option<usize> {
            let mut j = if after { e + 1 } else { s.checked_sub(1)? };
            loop {
                if j < a || j >= b || r.used[j] {
                    return None;
                }
                if r.filler(j) {
                    j = if after { j + 1 } else { j.checked_sub(1)? };
                    continue;
                }
                return r.num(j).filter(|(_, u, k)| kw.takes(*k, u)).map(|_| j);
            }
        };
        let pick = |after: bool| -> Option<Vec<usize>> {
            let v: Vec<usize> = pending.iter().map(|&(kw, s, e)| side(self, s, e, kw, after)).collect::<Option<Vec<_>>>()?;
            let set: BTreeSet<usize> = v.iter().copied().collect();
            (set.len() == v.len()).then_some(v)
        };
        let (fwd, back) = (pick(true), pick(false));
        let (nums, after) = match (fwd, back) {
            (Some(n), None) => (n, true),
            (None, Some(n)) => (n, false),
            (f, _) => {
                let names: Vec<String> = pending.iter().map(|(_, s, e)| format!("`{}`", self.text(*s, *e).replace('`', ""))).collect();
                let why = if f.is_some() { "숫자가 키워드 앞인지 뒤인지 정할 수 없음" } else { "키워드와 숫자가 바로 이어지지 않거나 순서가 섞여 있음" };
                self.problem(format!("{}: {why}. `층고 3.3m, 복도 2.4m`처럼 키워드 바로 뒤에 숫자를 적어 주세요", names.join(", ")));
                for &(_, s, e) in &pending {
                    for q in s..=e {
                        self.used[q] = true;
                    }
                }
                return;
            }
        };
        for (&(kw, s, e), &j) in pending.iter().zip(&nums) {
            for q in s..=e {
                self.used[q] = true;
            }
            self.used[j] = true;
            let Some((v, unit, _)) = self.num(j).map(|(v, u, k)| (v, u.to_string(), k)) else { continue };
            match kw {
                Kw::Height => self.put("floor_height_mm", json!(to_mm(v, &unit))),
                Kw::Corridor => self.put("corridor_mm", json!(to_mm(v, &unit))),
                Kw::Spacing => self.put("terminal_spacing_mm", json!(to_mm(v, &unit))),
                Kw::Width => self.put("width_mm", json!(to_mm(v, &unit))),
                Kw::Depth => self.put("depth_mm", json!(to_mm(v, &unit))),
                Kw::Air if unit == "cfm" => self.put("cfm_per_terminal", json!(v)),
                Kw::Air | Kw::Cmh => self.put("cmh_per_terminal", json!(v)),
                Kw::Cfm => self.put("cfm_per_terminal", json!(v)),
                Kw::Supply => self.put("fire_supply_mpa", json!(v)),
                Kw::Target => self.put("target_score", json!(v)),
                Kw::Budget => {
                    // `2억 5천`, `3억 2천만원`: big to small units, nothing between
                    let mut terms = vec![j];
                    if after {
                        let mut q = j + 1;
                        while q < b && !self.used[q] && self.num(q).is_some_and(|(_, _, k)| k == UKind::Money) {
                            terms.push(q);
                            q += 1;
                        }
                    } else {
                        let mut q = j;
                        while q > a && !self.used[q - 1] && self.num(q - 1).is_some_and(|(_, _, k)| k == UKind::Money) {
                            terms.insert(0, q - 1);
                            q -= 1;
                        }
                    }
                    let mut total = 0.0;
                    let mut last = f64::INFINITY;
                    let mut took = Vec::new();
                    for &q in &terms {
                        let Some((tv, tu, _)) = self.num(q) else { break };
                        let mut m = money_mult(tu);
                        // `2억 5천` is 2억 5천만
                        if !took.is_empty() && last >= 1e8 && tu == "천" {
                            m = 1e7;
                        }
                        if m >= last && !took.is_empty() {
                            break;
                        }
                        total += tv * m;
                        last = m;
                        took.push(q);
                    }
                    for q in &took {
                        self.used[*q] = true;
                    }
                    let t = self.text(*took.first().unwrap_or(&j), *took.last().unwrap_or(&j));
                    if total < 1e6 {
                        self.problem(format!("예산 `{t}`을 {total:.0}원으로 읽음: 100만원 이상이어야 함. `3억`, `2억 5천만원`처럼 단위를 붙여 주세요"));
                    } else {
                        self.put("budget_krw", json!(total));
                    }
                }
            }
        }
    }
}

/// What a phrase the reader does not read is about (`Reader::unread_phrases`).
#[derive(Clone, Copy, Debug, PartialEq)]
enum Asks {
    /// systems' names with a word taking them out or keeping them in (`덕트 불필요`,
    /// `배관 빼지 마세요`): the stop tells both ways to write it
    Systems,
    /// systems asked in at the end of a clause (`트레이 포함`): read as before, and a stop
    /// only where the use leaves the system out (the remodel's trays)
    Want,
    /// storeys: `3개층`, `세 층`; false: `삼층`, which may be the floor the words are about
    Levels(f64, bool),
}

/// A phrase the reader does not read.
struct Unread {
    /// as written
    phrase: String,
    asks: Asks,
    /// `include_*` of the systems named with it; none: a system the reader does not know
    keys: Vec<&'static str>,
    /// in a name written without quotes: the name's word, the name and the name without the
    /// phrase
    in_name: Option<(String, String, String)>,
}

/// Systems' names in a word, `케이블트레이` before `트레이`.
const SYSTEM_NAMES: [&str; 5] = ["케이블트레이", "덕트", "배관", "트레이", "슬리브"];

/// A system's name alone, with a particle or with `랑`, `하고`, `만`, `까지` (`덕트랑`,
/// `트레이만`, `배관까지는`).
fn joined_system(w: &str) -> Option<&'static str> {
    system_key(w).or_else(|| ["이랑", "랑", "하고", "만은", "만", "까지는", "까지"].iter().find_map(|j| w.strip_suffix(j)).filter(|s| SYSTEM_NAMES.contains(s)).and_then(system_key))
}

/// The first letter of a verb after `안` (`안 함`, `안 돼`, `안 넣음`); `안에`, `안쪽` are `inside`.
fn not_verb(s: Option<&str>) -> bool {
    s.and_then(|s| s.chars().next()).is_some_and(|c| "넣함합해한돼됨되된될쓰씀써깔달붙설둠두".contains(c))
}

/// One of the words the reader does not read after a system's name, from `w` (a word, or
/// what follows a system's name in it) and the next two words: what it is about and how
/// many words after `w` it takes. `제외`, `빼고`, `미포함`, `없이` are read as before.
fn unread_form(w: &str, n1: Option<&str>, n2: Option<&str>) -> Option<(Asks, usize)> {
    let starts = |s: Option<&str>, xs: &[&str]| s.is_some_and(|s| xs.iter().any(|x| s.starts_with(x)));
    let pre = |xs: &[&str]| xs.iter().any(|x| w.starts_with(x));
    // `안 함`, `안함`, `안 되나요`
    let not = |s: Option<&str>| s == Some("안") || s.and_then(|s| s.strip_prefix("안")).is_some_and(|t| not_verb(Some(t)));
    let s = Asks::Systems;
    if (stem_is(w, "필요") && starts(n1, &["없", "하지"]))
        || (w == "안" && not_verb(n1))
        || (w == "못" && starts(n1, &["넣"]))
        || (stem_is(w, "넣지") && starts(n1, &["않", "마", "말"]))
        || (stem_is(w, "빼지") && starts(n1, &["않", "마", "말"]))
        || (w == "빼" && starts(n1, &["주", "줘"]))
    {
        return Some((s, 1));
    }
    let taken = ["불필요", "필요없", "필요하지", "안넣", "못넣", "넣지않", "넣지마", "넣지말", "미설치", "미적용", "불포함", "생략", "삭제", "제거", "취소", "배제", "철거", "빠지", "빠져", "빠짐", "빠집", "빠진", "빠질", "뺄", "뺍", "뺐", "뺀", "뺌"];
    if (pre(&taken) && !w.starts_with("빠짐없"))
        || (w.starts_with("빼") && !pre(&["빼고", "빼곡"]))
        || (w.starts_with("없") && !w.starts_with("없이"))
        || (w != "안" && not(Some(w)))
        || stem_is(w, "말고")
        || stem_is(w, "대신")
    {
        return Some((s, 0));
    }
    // `포함하지 않음`, `포함 안 됨`, `설치 안 함`, `사용하지 않음`, `적용 안 함`, `시공 안 함`;
    // `제외 안 함` (`제외하지 않음` is read as before)
    for noun in ["포함", "제외", "설치", "사용", "적용", "시공"] {
        let Some(r) = w.strip_prefix(noun) else { continue };
        let bare = r.is_empty() || particle(r);
        if not(Some(r)) || (noun != "제외" && starts(Some(r), &["하지", "않", "말", "없음", "금지"])) {
            return Some((s, 0));
        }
        if bare && n1 == Some("안") {
            return Some((s, 1 + not_verb(n2) as usize));
        }
        if bare && (not(n1) || (noun != "제외" && starts(n1, &["하지", "않", "말", "없음", "금지"]))) {
            return Some((s, 1));
        }
        return ["포함", "설치"].contains(&noun).then_some((Asks::Want, 0));
    }
    ((w.starts_with("넣") && !w.starts_with("넣지")) || stem_is(w, "필요") || pre(&["필요하", "필요함", "필요합", "필요해"])).then_some((Asks::Want, 0))
}

/// `은`/`는`, `을`/`를` after `s`: its last syllable has a final consonant; a closing bracket
/// is passed over (`배관(생략)`은).
fn batchim(s: &str) -> bool {
    match s.trim_end_matches(')').chars().last() {
        Some(c @ '가'..='힣') => (c as u32 - 0xAC00) % 28 != 0,
        Some(c) => "013678".contains(c),
        None => false,
    }
}

/// What to write instead of the phrases the reader does not read: the phrases with the same
/// advice in one line, the lines in the order of the phrases. `levels`: the sentence gave the
/// storeys already.
fn unread_problems(found: &[Unread], preset: BriefPreset, levels: bool) -> Vec<String> {
    let base = BimProgramBrief::from_preset(preset);
    let kept = |k: &str| match k {
        "include_duct" => base.include_duct,
        "include_pipe" => base.include_pipe,
        "include_tray" => base.include_tray,
        _ => base.include_sleeves,
    };
    let word = |k: &str| match k {
        "include_duct" => "덕트",
        "include_pipe" => "배관",
        "include_tray" => "트레이",
        _ => "슬리브",
    };
    let list = |ks: &[&str]| ks.iter().map(|k| word(k)).collect::<Vec<_>>().join(", ");
    let topic = |s: &str| if batchim(s) { "은" } else { "는" };
    let object = |s: &str| if batchim(s) { "을" } else { "를" };
    let label = match preset {
        BriefPreset::OfficeStandard => "오피스",
        BriefPreset::PlantCleanroom => "클린룸",
        BriefPreset::RemodelUnderlay => "리모델링",
        BriefPreset::DataCenterN1 => "데이터센터",
        BriefPreset::HospitalClean => "병동",
    };
    let mut storeys = levels;
    let mut lines: Vec<(Vec<String>, String)> = Vec::new();
    for u in found {
        let (yes, no): (Vec<&str>, Vec<&str>) = u.keys.iter().partition(|k| kept(k));
        // what to write after a name in quotes, and the advice otherwise
        let (after, advice) = match u.asks {
            Asks::Levels(..) if storeys => (None, "층수는 이미 적었으니 이 말을 지워 주세요.".to_string()),
            Asks::Levels(v, sure) if v.fract() == 0.0 && v >= 1.0 => (
                Some(("층수를 적으려면".to_string(), format!("지상 {}층", v as u64))),
                if sure { format!("층수는 \"지상 {}층\"으로 적어 주세요.", v as u64) } else { format!("층수라면 \"지상 {}층\"으로 적고, 층 위치라면 이 말을 지워 주세요.", v as u64) },
            ),
            Asks::Levels(..) => (None, "층수는 1 이상의 정수로 \"지상 3층\"처럼 적어 주세요.".to_string()),
            _ if u.keys.is_empty() => (None, "어느 계통인지 알 수 없습니다. 빼려는 계통을 \"덕트 제외\"처럼 적거나 이 말을 지워 주세요.".to_string()),
            _ => {
                let mut a = String::new();
                let mut after = None;
                if !yes.is_empty() {
                    let y = list(&yes);
                    a += &format!("{y}{} 빼려면 \"{y} 제외\"로 적고, 넣으려면 이 말을 지워 주세요.", object(&y));
                    after = Some((format!("{y}{} 빼려면", object(&y)), format!("{y} 제외")));
                }
                if !no.is_empty() {
                    let x = list(&no);
                    let json = no.iter().map(|k| format!("\"{k}\": true")).collect::<Vec<_>>().join(", ");
                    if !a.is_empty() {
                        a += " ";
                    }
                    a += &format!("{label} 용도는 {x}{} 넣지 않습니다. ", object(&x));
                    if yes.is_empty() {
                        a += "이 말을 지워 주세요. ";
                    }
                    a += &format!("넣으려면 JSON 브리프에 {json}를 적어 주세요.");
                }
                (after, a)
            }
        };
        // a floor may be where the words are: the storeys are not given by it
        if matches!(u.asks, Asks::Levels(_, true)) {
            storeys = true;
        }
        // in a name without quotes: quote the name; to take the system out (or give the
        // storeys), quote the name without the phrase and write it after
        let advice = match (&u.in_name, after) {
            (Some((field, name, rest)), Some((lead, tail))) => {
                let rest = if rest.is_empty() { name } else { rest };
                format!("이름에 쓴 말이면 이름을 따옴표로 묶어 주세요: {field} \"{name}\". {lead} 이름을 묶고 그 뒤에 적어 주세요: {field} \"{rest}\", {tail}")
            }
            (Some((field, name, _)), None) => format!("{advice} 이름에 쓴 말이면 이름을 따옴표로 묶어 주세요: {field} \"{name}\""),
            (None, _) => advice,
        };
        match lines.iter_mut().find(|(_, a)| *a == advice) {
            Some((ps, _)) if ps.contains(&u.phrase) => {}
            Some((ps, _)) => ps.push(u.phrase.clone()),
            None => lines.push((vec![u.phrase.clone()], advice)),
        }
    }
    lines
        .into_iter()
        .map(|(ps, advice)| {
            let last = ps.last().cloned().unwrap_or_default();
            format!("{}{} 읽지 않습니다. {advice}", ps.iter().map(|p| format!("\"{p}\"")).collect::<Vec<_>>().join(", "), topic(&last))
        })
        .collect()
}

fn parse_sentence(text: &str) -> Sentence {
    let oc: Vec<char> = text.chars().collect();
    let lc: Vec<char> = oc.iter().map(|&c| norm_char(c)).collect();
    let skip = strip_marks(&lc);
    let toks = lex(&lc, &skip);
    let n = toks.len();
    let mut r = Reader {
        oc,
        toks,
        used: vec![false; n],
        out: Sentence { values: Map::new(), problems: Vec::new(), unparsed: Vec::new(), notes: Vec::new() },
        presets: Vec::new(),
        size_set: false,
        left_numbers: Vec::new(),
        bare: Vec::new(),
    };
    for &(s, e) in &skip {
        r.out.unparsed.push(r.oc[s..e].iter().collect());
    }
    r.names();
    let unread = r.unread_phrases();
    r.exclusions();
    r.ranges();
    let mut a = 0;
    for i in 0..=n {
        if i == n || r.is_sep(i) {
            r.clause(a, i);
            a = i + 1;
        }
    }
    let mut out = std::mem::replace(&mut r.out, Sentence { values: Map::new(), problems: Vec::new(), unparsed: Vec::new(), notes: Vec::new() });
    if !r.left_numbers.is_empty() {
        out.problems.push(format!(
            "모델이나 채점을 바꿀 수 있는 숫자를 쓰지 못함: {}. 키워드와 함께 `층고 3.3m`, `복도 2.4m`, `예산 3억`처럼 적어 주세요",
            r.left_numbers.iter().map(|s| format!("`{s}`")).collect::<Vec<_>>().join(", ")
        ));
    }
    if out.values.contains_key("cfm_per_terminal") && out.values.contains_key("cmh_per_terminal") {
        out.problems.push("CFM과 CMH를 함께 줄 수 없습니다. 하나만 주세요.".to_string());
        out.values.remove("cfm_per_terminal");
    }
    match r.presets.as_slice() {
        [] => {}
        [p] => {
            out.values.insert("preset".to_string(), json!(p.id()));
        }
        many => out.problems.push(format!(
            "용도 낱말이 {}가지 나옴 ({}): 하나만 쓰세요",
            many.len(),
            many.iter().map(|p| p.id()).collect::<Vec<_>>().join(", ")
        )),
    }
    let read_problems = !out.problems.is_empty();
    let preset = match r.presets.as_slice() {
        [p] => *p,
        _ => BriefPreset::OfficeStandard,
    };
    // asked in: a stop only when the use leaves the system out and the sentence did not put it in
    let base = BimProgramBrief::from_preset(preset);
    let kept = |k: &str| out.values.get(k) == Some(&json!(true)) || matches!(k, "include_duct" if base.include_duct) || matches!(k, "include_pipe" if base.include_pipe) || matches!(k, "include_tray" if base.include_tray) || matches!(k, "include_sleeves" if base.include_sleeves);
    let unread: Vec<Unread> = unread.into_iter().filter(|u| u.asks != Asks::Want || !u.keys.iter().all(|k| kept(k))).map(|u| Unread { asks: if u.asks == Asks::Want { Asks::Systems } else { u.asks }, ..u }).collect();
    if !unread.is_empty() {
        out.problems.splice(0..0, unread_problems(&unread, preset, out.values.contains_key("levels")));
    }
    if !read_problems {
        if out.values.is_empty() && out.notes.is_empty() && unread.is_empty() {
            out.problems.push(format!(
                "문장에서 읽은 값이 없음{}. 용도(오피스, 사무실, 클린룸, 병동, 데이터센터, 리모델링)와 `24m x 16m`, `지상 3층`, `층고 3.3m` 같은 값을 적어 주세요",
                if out.unparsed.is_empty() { String::new() } else { format!(" (쓰지 않은 문구: {})", out.unparsed.join(", ")) }
            ));
        } else if r.presets.is_empty() && !out.unparsed.is_empty() {
            out.problems.push(format!(
                "용도를 찾지 못했고 모르는 낱말이 있음: {}. 용도(오피스, 사무실, 클린룸, 병동, 데이터센터, 리모델링)를 적어 주세요",
                out.unparsed.iter().map(|s| format!("`{s}`")).collect::<Vec<_>>().join(", ")
            ));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ok(s: &str) -> ResolvedBrief {
        parse_brief_text(s).unwrap_or_else(|e| panic!("{s}: {e}"))
    }
    fn bad(s: &str) -> Vec<String> {
        match parse_brief_text(s) {
            Ok(r) => panic!("{s} should be refused, got {:?}", r.brief),
            Err(e) => e.problems,
        }
    }

    /// 6.3 (tests-7, brief-14), JSON only: the preset budget dropped by each size key,
    /// the combined limits just inside and just outside, a reference IFC by a path
    /// relative to the brief, and boxes on the edges of the building.
    #[test]
    fn input_limits_and_reference_boxes_at_their_edges() {
        let preset_budget = BimProgramBrief::from_preset(BriefPreset::OfficeStandard).budget_krw;
        assert!(preset_budget.is_some());
        for (k, v) in [("width_mm", 30000), ("depth_mm", 20000), ("rooms_x", 4), ("rooms_y", 1)] {
            let r = ok(&format!(r#"{{"preset":"office","{k}":{v}}}"#));
            assert_eq!(r.brief.budget_krw, None, "{k}");
            assert!(r.input_table_md().contains("모델이 바뀌어 뺌"), "{k}");
        }
        // (input, the mark of the message, refused): corridors, floor area, diffusers
        let msg = |s: &str| parse_brief_text(s).err().map(|e| e.problems).unwrap_or_default();
        for (s, mark, refused) in [
            (r#"{"preset":"office","depth_mm":10000,"rooms_y":2,"corridor_mm":4500}"#, "복도 폭 합계", false),
            (r#"{"preset":"office","depth_mm":10000,"rooms_y":2,"corridor_mm":4501}"#, "복도 폭 합계", true),
            (r#"{"preset":"office","depth_mm":10000,"rooms_y":3,"corridor_mm":2250}"#, "복도 폭 합계", false),
            (r#"{"preset":"office","depth_mm":10000,"rooms_y":3,"corridor_mm":2251}"#, "복도 폭 합계", true),
            (r#"{"preset":"office","width_mm":100000,"depth_mm":100000,"levels":4,"terminal_spacing_mm":10000}"#, "연면적", false),
            (r#"{"preset":"office","width_mm":100000,"depth_mm":100001,"levels":4,"terminal_spacing_mm":10000}"#, "연면적", true),
            (r#"{"preset":"office","width_mm":50000,"depth_mm":40000,"levels":4,"terminal_spacing_mm":2000}"#, "계획 디퓨저", false),
            (r#"{"preset":"office","width_mm":50001,"depth_mm":40000,"levels":4,"terminal_spacing_mm":2000}"#, "계획 디퓨저", true),
        ] {
            let p = msg(s);
            assert_eq!(p.iter().any(|m| m.starts_with(mark)), refused, "{s}: {p:?}");
        }
        // obstacles and tie-ins: no size, or a storey the brief does not make
        let p = msg(r#"{"preset":"office","external_obstacles":[{"level":0,"cx":6000,"cy":4000,"hw":0,"hd":600}]}"#);
        assert!(p.iter().any(|m| m.starts_with("external_obstacles[0]: 값이 유한하고")), "{p:?}");
        // 2g 5.3: the storey is checked with the storeys the run uses, by name
        let mut r = parse_brief_bytes(br#"{"preset":"office","tie_ins":[{"name":"T","kind":"Duct","level":3,"x_mm":0,"y_mm":1000,"elev_mm":2800,"size_mm":400}]}"#).unwrap();
        let p = finish_references(&mut r, None, None).unwrap_err().problems;
        assert!(p.iter().any(|m| m.contains("tie_ins[0] T: 3번 층이 이번 실행의 층(0번 층)에 없음")), "{p:?}");
        // a reference IFC next to the brief, by a relative path
        let dir = std::env::temp_dir().join(format!("planbom-63-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut one = crate::model::Project::blank();
        one.add(0, crate::model::Kind::Duct { a: crate::model::p2(2000.0, 2000.0), b: crate::model::p2(6000.0, 2000.0), w: 600.0, h: 400.0, z: 3000.0, sys: crate::model::DuctSys::Supply });
        std::fs::write(dir.join("a.ifc"), crate::openbim::export_ifc4(&one, "a")).unwrap();
        std::fs::write(dir.join("empty.ifc"), crate::openbim::export_ifc4(&crate::model::Project::blank(), "e")).unwrap();
        let mut r = ok(r#"{"preset":"office","ref_ifc_path":"a.ifc"}"#);
        finish_references(&mut r, Some(&dir), None).unwrap();
        assert_eq!(r.brief.ref_obstacles.len(), 1, "{:?}", r.brief.ref_obstacles);
        let (mn, mx) = r.brief.ref_obstacles[0];
        assert!((mn[0] - 2000.0).abs() < 1.0 && (mx[0] - 6000.0).abs() < 1.0 && (mn[1] - 1700.0).abs() < 1.0 && (mx[1] - 2300.0).abs() < 1.0, "{mn:?} {mx:?}");
        assert!(r.notes.iter().any(|n| n.contains("장애물 상자 1개")), "{:?}", r.notes);
        // the same path from another folder is not found; an empty model is refused
        let mut r = ok(r#"{"preset":"office","ref_ifc_path":"a.ifc"}"#);
        assert!(finish_references(&mut r, Some(&std::env::temp_dir()), None).is_err());
        let mut r = ok(r#"{"preset":"office","ref_ifc_path":"empty.ifc"}"#);
        let e = finish_references(&mut r, Some(&dir), None).unwrap_err().problems.join(" ");
        assert!(e.contains("empty.ifc") && (e.contains("형상 상자 0개") || e.contains("비어")), "{e}");
        std::fs::remove_dir_all(&dir).unwrap();
        // boxes: inside means overlapping 0~width, 0~depth and the storeys' heights
        let b = ok(r#"{"preset":"office"}"#).brief;
        let (w, d, h) = (b.width_mm, b.depth_mm, b.floor_height_mm);
        let boxes = |mn: [f32; 3], mx: [f32; 3]| {
            let mut r = ok(&format!(r#"{{"preset":"office","ref_obstacles":[[[{},{},{}],[{},{},{}]]]}}"#, mn[0], mn[1], mn[2], mx[0], mx[1], mx[2]));
            finish_references(&mut r, None, None).is_ok()
        };
        for (mn, mx, inside, case) in [
            ([w - 1.0, 1000.0, 500.0], [w + 500.0, 2000.0, 900.0], true, "x 끝 1 mm 안"),
            ([w, 1000.0, 500.0], [w + 500.0, 2000.0, 900.0], false, "x 끝에 닿음"),
            ([-500.0, 1000.0, 500.0], [1.0, 2000.0, 900.0], true, "x 0 1 mm 안"),
            ([-500.0, 1000.0, 500.0], [0.0, 2000.0, 900.0], false, "x 0에 닿음"),
            ([1000.0, d - 1.0, 500.0], [2000.0, d + 500.0, 900.0], true, "y 끝 1 mm 안"),
            ([1000.0, 90000.0, 500.0], [2000.0, 91000.0, 900.0], false, "y 90000"),
            ([1000.0, 1000.0, h - 1.0], [2000.0, 2000.0, h + 500.0], true, "z 끝 1 mm 안"),
            ([1000.0, 1000.0, h], [2000.0, 2000.0, h + 500.0], false, "z 층 위에 닿음"),
            ([1000.0, 1000.0, 50000.0], [2000.0, 2000.0, 50500.0], false, "z 50000"),
            ([1000.0, 1000.0, -500.0], [2000.0, 2000.0, 1.0], true, "z 0 1 mm 위"),
            ([1000.0, 1000.0, -500.0], [2000.0, 2000.0, 0.0], false, "z 바닥 아래"),
        ] {
            assert_eq!(boxes(mn, mx), inside, "{case}");
        }
    }

    /// brief-11, -15: tie-in kinds in any case or Korean, the wrong field named with
    /// its value, a point 50 m off the building refused; the examples the messages
    /// give pass as they are.
    #[test]
    fn tie_ins_take_the_words_their_messages_give() {
        let tie = |kind: &str, x: f64, y: f64| json!({ "tie_ins": [{ "name": "EX", "kind": kind, "level": 0, "x_mm": x, "y_mm": y, "elev_mm": 3300, "size_mm": 400 }] });
        for k in ["duct", "Duct", "DUCT", "덕트", "pipe", "배관", "tray", "트레이"] {
            assert!(brief_from_value(&tie(k, 0.0, 8000.0)).is_ok(), "{k}");
        }
        let e = brief_from_value(&tie("ductwork", 0.0, 8000.0)).unwrap_err().problems.join(" / ");
        assert!(e.contains("tie_ins[0] `kind` 값 \"ductwork\"") && e.contains("덕트"), "{e}");
        let e = brief_from_value(&json!({ "tie_ins": [{ "name": "EX", "kind": "duct", "level": 0.5, "x_mm": "0", "y_mm": 0, "elev_mm": 3300, "size_mm": 400, "z": 1 }] })).unwrap_err().problems.join(" / ");
        for want in ["tie_ins[0] `level` 값 0.5: 0~49 정수여야 함", "tie_ins[0] `x_mm` 값 \"0\": 숫자 (mm)여야 함", "tie_ins[0] 모르는 칸 `z`"] {
            assert!(e.contains(want), "{e} / {want}");
        }
        let e = brief_from_value(&json!({ "tie_ins": [{ "name": "EX", "kind": "duct" }] })).unwrap_err().problems.join(" / ");
        assert!(e.contains("tie_ins[0] `level` 없음") && e.contains("tie_ins[0] `size_mm` 없음"), "{e}");
        // 50 m off the outline (24 x 16 m office): just inside and just outside
        assert!(brief_from_value(&tie("duct", -50_000.0, 8000.0)).is_ok());
        assert!(brief_from_value(&tie("duct", 74_000.0, 66_000.0)).is_ok());
        let e = brief_from_value(&tie("duct", 2_140_000.0, 5_050_000.0)).unwrap_err().problems.join(" / ");
        assert!(e.contains("위치 (2140000, 5050000) mm가 건물 범위 x 0~24000, y 0~16000 mm에서 50 m 넘게 떨어짐"), "{e}");
        assert!(brief_from_value(&tie("duct", -50_001.0, 8000.0)).is_err());
        assert!(brief_from_value(&tie("duct", 0.0, 66_001.0)).is_err());
        // every example in the messages passes
        for k in ["tie_ins", "external_obstacles", "ref_obstacles"] {
            let text = key_takes(k);
            let start = text.find('[').unwrap();
            let mut depth = 0;
            let end = text[start..].char_indices().find(|&(_, c)| {
                depth += match c { '[' | '{' => 1, ']' | '}' => -1, _ => 0 };
                depth == 0
            }).unwrap().0 + start + 1;
            let ex: Value = serde_json::from_str(&text[start..end]).unwrap_or_else(|e| panic!("{k}: {e} in {text}"));
            let r = brief_from_value(&json!({ k: ex }));
            assert!(r.is_ok(), "{k}: {:?}", r.err().map(|e| e.problems));
        }
    }

    #[test]
    fn empty_object_is_the_default_office() {
        let r = ok("{}");
        assert_eq!(r.brief, BimProgramBrief::default());
        assert_eq!(r.preset, None);
        assert!(r.explicit.is_empty());
        assert_eq!(r.source("width_mm"), "기본값");
        assert_eq!(r.brief.budget_krw, Some(250_000_000.0));
    }

    /// Moved from autobim: a preset written as JSON reads back the same.
    #[test]
    fn brief_json_and_natural_text_roundtrip() {
        let orig = BimProgramBrief::from_preset(BriefPreset::PlantCleanroom);
        let json = orig.to_json_pretty().expect("serialize brief");
        let back = ok(&json);
        assert_eq!(back.brief, orig);

        assert!(bad("클린룸 28m x 18m 4x2 복도 2800 간격 3200 cfm=800 target=82").join(" ").contains("18000 CMH"));
        let r = ok("클린룸 28m x 18m 5x2 복도 2800 간격 3200 cfm=800 target=82");
        let b = &r.brief;
        assert_eq!(r.preset, Some(BriefPreset::PlantCleanroom));
        assert_eq!((b.width_mm, b.depth_mm), (28_000.0, 18_000.0));
        assert_eq!((b.rooms_x, b.rooms_y), (5, 2));
        assert_eq!((b.corridor_mm, b.terminal_spacing_mm), (2_800.0, 3_200.0));
        assert!((b.cmh_per_terminal - 1_359.2).abs() < 0.05, "{}", b.cmh_per_terminal);
        assert_eq!(b.target_score, 82.0);
        assert!(r.unparsed.is_empty(), "{:?}", r.unparsed);
        assert_eq!(r.source("width_mm"), "직접 입력");
        assert_eq!(r.source("floor_height_mm"), "프리셋");
        // size changed, no budget given: the preset budget is dropped and said so
        assert_eq!(b.budget_krw, None);
        assert!(r.notes.iter().any(|n| n.contains("예산")), "{:?}", r.notes);

        let r = ok("지상 3층 오피스 24x16m 3x2실 층고 3.3m 예산 3억");
        let b = &r.brief;
        assert_eq!(b.levels, 3);
        assert_eq!((b.width_mm, b.depth_mm), (24_000.0, 16_000.0));
        assert_eq!((b.rooms_x, b.rooms_y), (3, 2));
        assert_eq!(b.floor_height_mm, 3_300.0);
        assert_eq!(b.budget_krw, Some(300_000_000.0));
        assert!(r.unparsed.is_empty(), "{:?}", r.unparsed);
    }

    /// The brief as JSON values (budget `null` when none).
    /// 7.2 (tests-9): each key at its edges gives no range problem (the value is taken,
    /// or only a layout limit stops it, listed below), one step outside gives exactly one
    /// problem, the range one; the same through a sentence where a sentence can say it.
    /// Layout limits met at an edge (zone airflow, 1200 mm grid cell, plant room) are
    /// printed, not hidden: they are separate rules on the combination of values.
    #[test]
    fn input_ranges_edge_by_edge() {
        const LAYOUT_LIMITED: &[&str] = &[
            "JSON width_mm=4000",
            "JSON width_mm=200000",
            "JSON depth_mm=200000",
            "JSON rooms_x=1",
            "JSON rooms_y=1",
            "JSON rooms_y=8",
            "JSON corridor_mm=1200",
            "JSON terminal_spacing_mm=1200",
            "JSON cmh_per_terminal=5000",
            "문장 terminal_spacing_mm=1200",
            "문장 cmh_per_terminal=50",
            "문장 cmh_per_terminal=5000",
        ];
        // (key, low, high, below, above, extra keys, mark of the range message)
        let rows: [(&str, f64, f64, f64, f64, Value, &str); 14] = [
            ("width_mm", 4_000.0, 200_000.0, 3_999.0, 200_001.0, json!({}), "width_mm "),
            ("depth_mm", 4_000.0, 200_000.0, 3_999.0, 200_001.0, json!({}), "depth_mm "),
            ("floor_height_mm", 3_000.0, 12_000.0, 2_999.0, 12_001.0, json!({}), "floor_height_mm "),
            ("rooms_x", 1.0, 10.0, 0.0, 11.0, json!({"width_mm": 60000}), "rooms_x "),
            ("rooms_y", 1.0, 8.0, 0.0, 9.0, json!({"depth_mm": 60000}), "rooms_y "),
            ("corridor_mm", 1_200.0, 6_000.0, 1_199.0, 6_001.0, json!({"rooms_y": 2, "depth_mm": 20000}), "corridor_mm "),
            ("corridor_mm", 0.0, 0.0, -1.0, 1_000.0, json!({"rooms_y": 2, "depth_mm": 20000}), "corridor_mm "),
            ("terminal_spacing_mm", 1_200.0, 10_000.0, 1_199.0, 10_001.0, json!({}), "terminal_spacing_mm "),
            ("cmh_per_terminal", 50.0, 5_000.0, 49.0, 5_001.0, json!({}), "디퓨저 풍량 "),
            ("levels", 1.0, 50.0, 0.0, 51.0, json!({"terminal_spacing_mm": 10000}), "levels "),
            ("level", 0.0, 49.0, -1.0, 50.0, json!({}), "level "),
            ("budget_krw", 1.0, 1e13, 0.0, 1.1e13, json!({}), "budget_krw "),
            ("target_score", 1.0, 100.0, 0.0, 101.0, json!({}), "target_score "),
            ("fire_supply_mpa", 0.1, 2.0, 0.09, 2.01, json!({}), "fire_supply_mpa "),
        ];
        let close = |g: Option<f64>, v: f64| g.is_some_and(|g| (g - v).abs() <= 1e-6 * v.abs().max(1.0));
        let mut bad = Vec::new();
        let mut layout = Vec::new();
        let mut judge = |s: String, k: &str, v: f64, ok: bool, mark: &str, r: Result<ResolvedBrief, BriefError>| match (r, ok) {
            (Ok(r), true) if close(vals(&r).get(k).and_then(Value::as_f64), v) => {}
            (Err(e), true) if !e.problems.iter().any(|p| p.starts_with(mark) || p.contains("두 번")) => layout.push((format!("{} {k}={v}", if s.starts_with('{') { "JSON" } else { "문장" }), format!("{s}: {}", e.problems.join(" / ")))),
            (Err(e), false) if e.problems.len() == 1 && (e.problems[0].starts_with(mark) || e.problems[0].starts_with(&format!("`{k}` 값"))) => {}
            (r, _) => bad.push(format!("{s}: {:?}", r.map(|r| vals(&r).get(k).cloned()))),
        };
        for (k, lo, hi, below, above, extra, mark) in &rows {
            for (v, ok) in [(*lo, true), (*hi, true), (*below, false), (*above, false)] {
                let mut o = json!({"preset": "office", "rooms_x": 1, "rooms_y": 1});
                for (ek, ev) in extra.as_object().unwrap() {
                    o[ek] = ev.clone();
                }
                o[*k] = json!(v);
                let s = o.to_string();
                let r = parse_brief_text(&s);
                judge(s, k, v, ok, mark, r);
            }
        }
        // the sentence side, for the keys a sentence can carry
        let sent: [(&str, &str, &str, f64, f64, f64, f64, &str); 6] = [
            ("층고", "m", "floor_height_mm", 3.0, 12.0, 2.99, 12.01, "floor_height_mm "),
            ("복도", "m", "corridor_mm", 1.2, 6.0, 1.19, 6.01, "corridor_mm "),
            ("간격", "m", "terminal_spacing_mm", 1.2, 10.0, 1.19, 10.01, "terminal_spacing_mm "),
            ("풍량", "CMH", "cmh_per_terminal", 50.0, 5_000.0, 49.0, 5_001.0, "디퓨저 풍량 "),
            ("급수압", "MPa", "fire_supply_mpa", 0.1, 2.0, 0.09, 2.01, "fire_supply_mpa "),
            ("목표 점수", "", "target_score", 1.0, 100.0, 0.5, 101.0, "target_score "),
        ];
        for (w, u, k, lo, hi, below, above, mark) in sent {
            for (v, ok) in [(lo, true), (hi, true), (below, false), (above, false)] {
                let s = format!("오피스 24m x 16m 3x2실 {w} {v}{u}");
                let want = if u == "m" { v * 1000.0 } else { v };
                let r = parse_brief_text(&s);
                judge(s, k, want, ok, mark, r);
            }
        }
        assert!(bad.is_empty(), "{}건:\n{}", bad.len(), bad.join("\n"));
        // 7.2: an edge value is in range when some building can use it; the ones below
        // only fail with the other values of this table (a layout limit), and are fixed here
        for (_, why) in &layout {
            eprintln!("LAYOUT {why}");
        }
        let layout: Vec<&str> = layout.iter().map(|l| l.0.as_str()).collect();
        eprintln!("LAYOUT {layout:?}");
        assert_eq!(layout, LAYOUT_LIMITED, "edge values stopped by a layout limit");
    }

    /// 1.2: duplicates, every problem in one list (bad keys left out, then presets, ranges
    /// and reference files), Korean messages, `3.0`, Korean `room_usage` and `base`,
    /// `natural_text`, the preset budget rule, tie-in heights, obstacles in the building
    /// and the input table.
    #[test]
    fn json_checks_of_part_one_two() {
        let p = bad(r#"{"levels":2,"levels":3}"#);
        assert!(p.iter().any(|m| m.contains("`levels`이 두 번")), "{p:?}");
        // five kinds of mistakes and a missing file: all in one list
        let text = r#"{"widht_mm":1,"rooms_x":"x","levels":0,"preset":"hospital","target_score":200,"ref_ifc_path":"no-such-file.ifc"}"#;
        let mut p = bad(text);
        p.extend(reference_file_problems(text.as_bytes(), None));
        for want in ["widht_mm", "rooms_x", "levels 0", "office, cleanroom", "target_score 200", "no-such-file.ifc"] {
            assert!(p.iter().any(|m| m.contains(want)), "{want}: {p:?}");
        }
        assert!(p.iter().all(|m| m.chars().any(|c| ('가'..='힣').contains(&c))), "한국어가 아닌 문구: {p:?}");
        let rx = p.iter().find(|m| m.starts_with("`rooms_x`")).unwrap();
        assert!(rx.contains("정수"), "받을 수 있는 값이 없음: {rx}");
        let r = ok(r#"{"levels":3.0,"rooms_x":4.0}"#);
        assert_eq!((r.brief.levels, r.brief.rooms_x), (3, 4));
        assert!(!bad(r#"{"levels":2.5}"#).is_empty());
        let r = ok(r#"{"room_usage":"클린룸","base":"새 모델"}"#);
        assert_eq!((r.brief.room_usage, r.base), (RoomUsage::Cleanroom, Some(BriefBase::New)));
        let r = ok(r#"{"room_usage":"Ward","base":"NEW"}"#);
        assert_eq!((r.brief.room_usage, r.base), (RoomUsage::Ward, Some(BriefBase::New)));
        // natural_text alone is refused; with keys it is a note, never read
        assert!(bad(r#"{"natural_text":"오피스 3층"}"#)[0].contains("문장을 JSON 없이"));
        let r = ok(r#"{"natural_text":"오피스 3층","width_mm":30000}"#);
        assert_eq!(r.brief.levels, BimProgramBrief::default().levels);
        assert!(r.notes.iter().any(|n| n.contains("해석하지 않음")), "{:?}", r.notes);
        // budget: same sizes keep it, a changed size drops it with the change in the note
        assert_eq!(ok(r#"{"preset":"office","width_mm":24000}"#).brief.budget_krw, BimProgramBrief::default().budget_krw);
        let r = ok(r#"{"preset":"office","levels":3}"#);
        assert_eq!(r.brief.budget_krw, None);
        assert!(r.notes.iter().any(|n| n.contains("levels 1 -> 3")), "{:?}", r.notes);
        assert_eq!(ok(r#"{"preset":"office","levels":3,"budget_krw":5e8}"#).brief.budget_krw, Some(5e8));
        // tie-in height: inside the storey only
        let t = |e: f64| format!(r#"{{"tie_ins":[{{"name":"EX","kind":"Duct","x_mm":0,"y_mm":1000,"elev_mm":{e},"size_mm":400,"level":0}}]}}"#);
        assert!(parse_brief_text(&t(2800.0)).is_ok());
        let p = bad(&t(-10.0));
        assert!(p.iter().any(|m| m.contains("elev_mm") && m.contains("0~")), "{p:?}");
        let fh = BimProgramBrief::default().floor_height_mm as f64;
        assert!(parse_brief_text(&t(fh)).is_ok() && parse_brief_text(&t(fh + 1.0)).is_err());
        // obstacles: n boxes, m inside; none inside is an input error with both ranges
        let mut r = ok(r#"{"ref_obstacles":[[[1000,1000,500],[2000,2000,900]],[[90000,1000,500],[91000,2000,900]]]}"#);
        finish_references(&mut r, None, None).unwrap();
        assert!(r.notes.iter().any(|n| n == "장애물 상자 2개 중 건물 안 1개"), "{:?}", r.notes);
        let mut r = ok(r#"{"ref_obstacles":[[[90000,1000,500],[91000,2000,900]]]}"#);
        let e = finish_references(&mut r, None, None).unwrap_err().problems.join(" ");
        assert!(e.contains("건물 안 0개") && e.contains("x 90000~91000") && e.contains("건물 범위 x 0~24000"), "{e}");
        // the input table shows the values used
        let md = ok(r#"{"rooms_y":1,"corridor_mm":0,"terminal_spacing_mm":3250.5,"project_name":"A|B\nC"}"#).input_table_md();
        assert!(md.contains("0 (복도 없음)") && md.contains("3250.5") && md.contains("자동 배치 최대 간격"), "{md}");
        assert!(!md.contains("A|B") && !md.contains("B\nC"), "{md}");
    }

    fn vals(r: &ResolvedBrief) -> Map<String, Value> {
        serde_json::to_value(&r.brief).ok().and_then(|v| v.as_object().cloned()).unwrap_or_default()
    }

    /// 7.1: the sentences of the review (brief-1 to brief-9, brief-18, brief-24) and what
    /// each must give. `Ok` lists keys and values the brief must have (and that they were
    /// read, not preset); `Bad` a piece of the input error.
    #[test]
    fn sentence_table_takes_only_sure_values() {
        enum E {
            Ok(Vec<(&'static str, Value)>),
            Bad(&'static str),
        }
        use E::{Bad, Ok as Got};
        let n = |v: f64| json!(v);
        let cases: Vec<(&str, E)> = vec![
            // brief-1: ranges
            ("오피스 24m x 16m, 예산 3억~4억", Bad("범위")),
            ("오피스 24m x 16m 예산 3억-4억원 사이", Bad("범위")),
            ("지상 3층 오피스 예산 3~4억", Bad("범위")),
            ("오피스 예산 1억~1.2억", Bad("범위")),
            ("오피스 예산 3억부터 4억까지", Bad("범위")),
            ("오피스 예산 1억 2천만원", Got(vec![("budget_krw", n(120_000_000.0))])),
            // brief-2: money units
            ("오피스 예산 3 억", Got(vec![("budget_krw", n(300_000_000.0))])),
            ("오피스 예산 2.5 억", Got(vec![("budget_krw", n(250_000_000.0))])),
            ("오피스 예산 5천", Bad("5000원으로 읽음")),
            ("오피스 예산 250,000천원", Got(vec![("budget_krw", n(250_000_000.0))])),
            ("오피스 예산 2억 5천", Got(vec![("budget_krw", n(250_000_000.0))])),
            ("오피스 예산 약 3억 2천", Got(vec![("budget_krw", n(320_000_000.0))])),
            ("오피스 예산3.5억", Got(vec![("budget_krw", n(350_000_000.0))])),
            ("오피스 예산2.5억원", Got(vec![("budget_krw", n(250_000_000.0))])),
            ("오피스 예산1.5억", Got(vec![("budget_krw", n(150_000_000.0))])),
            ("오피스 예산 3억 원", Got(vec![("budget_krw", n(300_000_000.0))])),
            // brief-3: the side of the number
            ("오피스 24m x 16m, 2.4m 복도 3m 간격", Got(vec![("corridor_mm", n(2_400.0)), ("terminal_spacing_mm", n(3_000.0))])),
            ("오피스 2.4m 복도 3.9m 층고 3.5m 간격", Got(vec![("corridor_mm", n(2_400.0)), ("floor_height_mm", n(3_900.0)), ("terminal_spacing_mm", n(3_500.0))])),
            ("클린룸 30m x 20m 4.8m 층고 3m 복도", Got(vec![("floor_height_mm", n(4_800.0)), ("corridor_mm", n(3_000.0))])),
            ("오피스 층고 4.2m 2.4m 복도", Bad("순서")),
            // brief-4: dates, phone numbers, counts and units of other things
            ("오피스 200명 근무 예산 미정", Got(vec![("budget_krw", Value::Null)])),
            ("200명 근무 예산 미정", Bad("용도를 찾지 못했고")),
            ("오피스 2027년 3월 착공 예정 예산 협의", Got(vec![("budget_krw", Value::Null)])),
            ("오피스 담당 홍길동 010-1234-5678 예산 협의", Got(vec![("budget_krw", Value::Null)])),
            ("오피스 600㎡ 예산 협의", Bad("600㎡")),
            ("2026-12-05 회의 결과 오피스 24m x 16m 간격은 추후 결정", Got(vec![("width_mm", n(24_000.0))])),
            ("2026-12-05 오피스 24m x 16m 복도 폭은 협의", Got(vec![("corridor_mm", n(0.0))])),
            ("오피스 2027년 3월 준공 목표", Bad("목표")),
            ("오피스 냉방 목표 26도", Bad("목표")),
            ("오피스 디퓨저 550 CMH 250파이", Got(vec![("cmh_per_terminal", n(550.0))])),
            ("오피스 550 CMH 200개", Bad("550 CMH")),
            ("오피스 복도 2개소 폭 1.8m", Bad("복도")),
            // brief-5: a number right after letters
            ("오피스 급수압1.2MPa", Got(vec![("fire_supply_mpa", n(1.2))])),
            ("오피스 층고3.3m", Got(vec![("floor_height_mm", n(3_300.0))])),
            ("오피스 층고4.5m", Got(vec![("floor_height_mm", n(4_500.0))])),
            ("오피스 층고3300 복도2400", Got(vec![("floor_height_mm", n(3_300.0)), ("corridor_mm", n(2_400.0))])),
            ("지상3층 오피스 30m x 20m", Got(vec![("levels", json!(3)), ("width_mm", n(30_000.0)), ("depth_mm", n(20_000.0))])),
            // brief-6: exclusions
            ("오피스 덕트 제외하지 말고 전부 포함", Bad("뺀다는 뜻인지")),
            ("오피스 배관 제외 없음", Bad("뺀다는 뜻인지")),
            ("오피스 배관은 제외하지 않음", Bad("뺀다는 뜻인지")),
            ("오피스 트레이 제외 금지", Bad("뺀다는 뜻인지")),
            ("오피스 덕트 없이", Got(vec![("include_duct", json!(false))])),
            ("오피스 트레이 빼고", Got(vec![("include_tray", json!(false))])),
            ("오피스 덕트 미포함", Got(vec![("include_duct", json!(false))])),
            ("오피스 덕트제외", Got(vec![("include_duct", json!(false))])),
            ("오피스 슬리브 제외", Got(vec![("include_sleeves", json!(false))])),
            ("오피스 소화배관 제외", Bad("소화배관만")),
            ("오피스 스프링클러 제외", Bad("뺄 계통")),
            ("오피스 덕트, 배관 제외", Got(vec![("include_duct", json!(false)), ("include_pipe", json!(false))])),
            ("오피스 덕트와 배관 제외", Got(vec![("include_duct", json!(false)), ("include_pipe", json!(false))])),
            // brief-7: sizes, levels and usage words
            ("오피스 30 m x 20 m, 층고 4.2 m", Got(vec![("width_mm", n(30_000.0)), ("depth_mm", n(20_000.0)), ("floor_height_mm", n(4_200.0))])),
            ("오피스 폭 30m 깊이 20m", Got(vec![("width_mm", n(30_000.0)), ("depth_mm", n(20_000.0))])),
            ("오피스 가로 30m 세로 20m", Got(vec![("width_mm", n(30_000.0)), ("depth_mm", n(20_000.0))])),
            ("오피스 30m(W) x 20m(D)", Got(vec![("width_mm", n(30_000.0)), ("depth_mm", n(20_000.0))])),
            ("오피스 20m(D) x 30m(W)", Got(vec![("width_mm", n(30_000.0)), ("depth_mm", n(20_000.0))])),
            ("오피스 W30m x D20m", Got(vec![("width_mm", n(30_000.0)), ("depth_mm", n(20_000.0))])),
            ("오피스 24m＊16m", Got(vec![("width_mm", n(24_000.0)), ("depth_mm", n(16_000.0))])),
            ("사무실 30m x 20m 3층", Bad("층 위치")),
            ("오피스 총 3층", Got(vec![("levels", json!(3))])),
            ("오피스 5층 사옥", Got(vec![("levels", json!(5))])),
            ("오피스 3층 건물", Got(vec![("levels", json!(3))])),
            ("오피스 2개 층", Got(vec![("levels", json!(2))])),
            ("오피스 지하 1층 지상 3층", Bad("지하")),
            ("cleanroom 30m x 20m 4x2실", Got(vec![("room_usage", json!("cleanroom")), ("rooms_x", json!(4)), ("rooms_y", json!(2))])),
            ("크린룸 30m x 20m", Got(vec![("room_usage", json!("cleanroom"))])),
            ("클린 룸 30m x 20m", Got(vec![("room_usage", json!("cleanroom"))])),
            ("데이터 센터 30m x 18m", Got(vec![("room_usage", json!("datacenter"))])),
            ("사무실 30m x 20m", Got(vec![("room_usage", json!("office")), ("width_mm", n(30_000.0))])),
            ("안녕하세요 견적 문의드립니다", Bad("읽은 값이 없음")),
            ("hello world", Bad("읽은 값이 없음")),
            ("null", Bad("읽은 값이 없음")),
            ("true", Bad("읽은 값이 없음")),
            ("123", Bad("123")),
            // brief-8: modifiers
            ("오피스 기둥 간격 8m", Bad("8m")),
            ("오피스 스프링클러 헤드 간격 2.1m", Bad("2.1m")),
            ("오피스 조명 간격 2.4m", Bad("2.4m")),
            ("오피스 분전반 간격 5m", Bad("5m")),
            ("오피스 실당 풍량 1650CMH", Bad("1650CMH")),
            ("오피스 외기량 500CMH", Bad("500CMH")),
            ("오피스 옥내소화전 방수압 0.17MPa", Bad("0.17MPa")),
            ("오피스 급수 압력 0.35MPa", Bad("0.35MPa")),
            ("오피스 펌프 토출압 0.9MPa", Bad("0.9MPa")),
            ("오피스 총 풍량 4800CMH", Bad("4800CMH")),
            ("오피스 디퓨저 간격 3m", Got(vec![("terminal_spacing_mm", n(3_000.0))])),
            ("오피스 디퓨저 풍량 600CMH", Got(vec![("cmh_per_terminal", n(600.0))])),
            ("오피스 개당 풍량 600CMH", Got(vec![("cmh_per_terminal", n(600.0))])),
            ("오피스 소화 급수압 0.35MPa", Got(vec![("fire_supply_mpa", n(0.35))])),
            // brief-9: no value
            ("오피스 예산 없음", Got(vec![("budget_krw", Value::Null)])),
            ("오피스 복도 없음", Got(vec![("corridor_mm", n(0.0))])),
            ("리모델링 18m x 12m 복도 없이 간격 3m", Got(vec![("corridor_mm", n(0.0)), ("terminal_spacing_mm", n(3_000.0))])),
            ("오피스 층고 기존 유지", Bad("층고")),
            // brief-18: names
            ("오피스 이름 ABC Tower", Got(vec![("project_name", json!("ABC Tower"))])),
            ("오피스 name TestTower", Got(vec![("project_name", json!("TestTower"))])),
            ("오피스 이름 강남 A동 신축공사", Got(vec![("project_name", json!("강남 A동 신축공사"))])),
            ("오피스 이름 강남 A동 층고 4m", Got(vec![("project_name", json!("강남 A동")), ("floor_height_mm", n(4_000.0))])),
            ("오피스 이름 없음", Bad("따옴표")),
            ("이름 2공장 클린룸 30m x 20m", Bad("따옴표")),
            ("클린룸 이름 \"2공장 클린룸\" 30m x 20m", Got(vec![("project_name", json!("2공장 클린룸")), ("room_usage", json!("cleanroom"))])),
            // brief-24: cm and signs
            ("오피스 층고 330cm", Got(vec![("floor_height_mm", n(3_300.0))])),
            ("오피스 24m x 1600cm", Got(vec![("depth_mm", n(16_000.0))])),
            ("오피스 층고 -4m", Bad("음수")),
            ("오피스 -24m x 16m", Bad("음수")),
            ("오피스 층고 3.3~3.6m", Bad("범위")),
        ];
        let mut wrong = Vec::new();
        for (s, want) in &cases {
            match (parse_brief_text(s), want) {
                (Ok(r), Got(kv)) => {
                    let v = vals(&r);
                    for (k, x) in kv {
                        let got = v.get(*k).cloned().unwrap_or(Value::Null);
                        let same = match (got.as_f64(), x.as_f64()) {
                            (Some(a), Some(b)) => (a - b).abs() < 1e-6 * b.abs().max(1.0),
                            _ => &got == x,
                        };
                        if !same || !(r.explicit.contains(*k) || *k == "room_usage") {
                            wrong.push(format!("{s}: {k} = {got} (직접 {}), 기대 {x}", r.explicit.contains(*k)));
                        }
                    }
                }
                (Err(e), Bad(p)) => {
                    if !e.problems.iter().any(|q| q.contains(p)) {
                        wrong.push(format!("{s}: 오류에 `{p}` 없음: {:?}", e.problems));
                    }
                }
                (Ok(r), Bad(p)) => wrong.push(format!("{s}: `{p}` 오류여야 하는데 읽음 {:?} / 쓰지 않은 문구 {:?}", vals(&r), r.unparsed)),
                (Err(e), Got(_)) => wrong.push(format!("{s}: 오류 {:?}", e.problems)),
            }
        }
        assert!(wrong.is_empty(), "{} / {}건 틀림:\n{}", wrong.len(), cases.len(), wrong.join("\n"));
        // what was not used is kept
        let r = parse_brief_text("오피스 담당 홍길동 010-1234-5678 예산 협의").expect("ok");
        assert!(r.unparsed.iter().any(|u| u == "010-1234-5678"), "{:?}", r.unparsed);
        assert!(r.unparsed.iter().any(|u| u == "담당 홍길동"), "{:?}", r.unparsed);
        assert!(r.notes.iter().any(|n| n.contains("예산 협의")), "{:?}", r.notes);
        let r = parse_brief_text("오피스 디퓨저 550 CMH 250파이").expect("ok");
        assert_eq!(r.unparsed, vec!["250파이".to_string()]);
    }

    /// 7.1: 6 keywords in pairs, both orders, three separators and the unit written next to
    /// the number or after a space: 360 sentences, none read as another value.
    #[test]
    fn keyword_pairs_in_both_orders() {
        let kws: [(&str, &str, &str, &str, f64); 6] = [
            ("층고", "4.2", "m", "floor_height_mm", 4_200.0),
            ("복도", "2.4", "m", "corridor_mm", 2_400.0),
            ("간격", "3.6", "m", "terminal_spacing_mm", 3_600.0),
            ("풍량", "600", "CMH", "cmh_per_terminal", 600.0),
            ("예산", "3", "억", "budget_krw", 300_000_000.0),
            ("급수압", "0.35", "MPa", "fire_supply_mpa", 0.35),
        ];
        let mut count = 0;
        let mut wrong = Vec::new();
        for (i, a) in kws.iter().enumerate() {
            for (j, b) in kws.iter().enumerate() {
                if i == j {
                    continue;
                }
                for after in [true, false] {
                    for sep in [" ", ", ", "; "] {
                        for gap in ["", " "] {
                            let one = |k: &(&str, &str, &str, &str, f64)| if after { format!("{} {}{gap}{}", k.0, k.1, k.2) } else { format!("{}{gap}{} {}", k.1, k.2, k.0) };
                            let s = format!("오피스 {}{sep}{}", one(a), one(b));
                            count += 1;
                            match parse_brief_text(&s) {
                                Ok(r) => {
                                    let v = vals(&r);
                                    for k in [a, b] {
                                        let got = v.get(k.3).and_then(Value::as_f64);
                                        if got.is_none_or(|g| (g - k.4).abs() > 1e-6 * k.4) {
                                            wrong.push(format!("{s}: {} = {got:?}", k.3));
                                        }
                                    }
                                }
                                Err(e) => wrong.push(format!("{s}: {e}")),
                            }
                        }
                    }
                }
            }
        }
        assert_eq!(count, 360);
        assert!(wrong.is_empty(), "{}건:\n{}", wrong.len(), wrong.join("\n"));
    }

    /// The preset's budget is kept only when the model is the preset's: every key but the
    /// name, target score, fire supply pressure, base and budget changes it.
    #[test]
    fn preset_budget_only_for_the_preset_model() {
        let keep = [
            r#"{"preset":"office","project_name":"A"}"#,
            r#"{"preset":"office","target_score":95}"#,
            r#"{"preset":"office","fire_supply_mpa":0.5}"#,
            r#"{"preset":"office","base":"new"}"#,
            r#"{"preset":"office","natural_text":"메모"}"#,
        ];
        for s in keep {
            let r = parse_brief_text(s).expect(s);
            assert!(r.brief.budget_krw.is_some(), "{s}: the preset budget is kept");
        }
        let drop = [
            (r#"{"preset":"office","floor_height_mm":12000}"#, "floor_height_mm 3900 -> 12000"),
            (r#"{"preset":"office","corridor_mm":3000}"#, "corridor_mm"),
            (r#"{"preset":"office","terminal_spacing_mm":5000}"#, "terminal_spacing_mm"),
            (r#"{"preset":"office","cmh_per_terminal":400}"#, "cmh_per_terminal"),
            (r#"{"preset":"office","room_usage":"ward"}"#, "room_usage"),
            (r#"{"preset":"office","include_duct":false}"#, "include_duct"),
            (r#"{"preset":"office","level":1}"#, "level 0 -> 1"),
            (r#"{"preset":"office","tie_ins":[{"name":"T","kind":"Duct","level":0,"x_mm":1000,"y_mm":1000,"elev_mm":3000,"size_mm":300}]}"#, "tie_ins 0개 -> 1개"),
            (r#"{"preset":"office","external_obstacles":[{"level":0,"cx":5000,"cy":5000,"hw":500,"hd":500}]}"#, "external_obstacles"),
            (r#"{"preset":"office","width_mm":30000}"#, "width_mm 24000 -> 30000"),
        ];
        for (s, what) in drop {
            let r = parse_brief_text(s).expect(s);
            assert_eq!(r.brief.budget_krw, None, "{s}: the preset budget is not for this model");
            assert!(r.notes.iter().any(|n| n.contains("예산") && n.contains(what)), "{s}: {:?}", r.notes);
        }
        // a budget given with the change is kept
        let r = parse_brief_text(r#"{"preset":"office","floor_height_mm":12000,"budget_krw":300000000}"#).unwrap();
        assert_eq!(r.brief.budget_krw, Some(300_000_000.0));
    }

    /// All a sentence gives: the brief, the preset, the base, the keys given, the notes and
    /// the words left; or the problems.
    fn full_line(s: &str) -> String {
        match parse_brief_text(s) {
            Ok(r) => format!("OK {} | {:?} | {:?} | {:?} | {:?} | {:?}", serde_json::to_string(&r.brief).unwrap(), r.preset.map(|p| p.id()), r.base, r.explicit, r.notes, r.unparsed),
            Err(e) => format!("ERR {:?}", e.problems),
        }
    }

    /// brief3 v8, v8c: the sentences of the brief3 corpora and the v8c examples, the README and the presets
    /// (`brief_old_reader.tsv`: the sentence, FNV-1a of `full_line` by the old reader, 1 if
    /// it has a phrase the reader does not read) give what the old reader gave, or stop.
    #[test]
    fn sentences_read_as_the_old_reader_or_stop() {
        let fnv = |s: &str| s.bytes().fold(0xcbf2_9ce4_8422_2325u64, |h, b| (h ^ b as u64).wrapping_mul(0x100_0000_01b3));
        let (mut same, mut stops, mut wrong) = (0, 0, Vec::new());
        for line in include_str!("brief_old_reader.tsv").lines() {
            let f: Vec<&str> = line.split('\t').collect();
            let [s, h, stop] = f[..] else { panic!("{line}") };
            let s = s.replace('⏎', "\n");
            let now = full_line(&s);
            if stop == "1" {
                stops += 1;
                if !now.starts_with("ERR") || !now.contains("읽지 않습니다.") {
                    wrong.push(format!("멈추지 않음: {s} -> {now}"));
                }
            } else {
                same += 1;
                if format!("{:016x}", fnv(&now)) != h {
                    wrong.push(format!("옛 결과와 다름: {s} -> {now}"));
                }
            }
        }
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
        assert_eq!((same, stops), (639, 785));
    }

    /// brief3 v8c: one way of doing what a stop says, and what it means.
    #[derive(Clone, Debug, PartialEq)]
    enum Fix {
        /// the systems taken out (true) or kept (false)
        Sys(Vec<&'static str>, bool),
        /// the storeys given
        Levels(usize),
        /// the phrase taken away and nothing more said
        Gone,
        /// the name given
        Name(String),
    }

    fn system_word_key(y: &str) -> &'static str {
        match y {
            "덕트" => "include_duct",
            "배관" => "include_pipe",
            "트레이" => "include_tray",
            "슬리브" => "include_sleeves",
            _ => panic!("{y}"),
        }
    }

    /// The phrases a stop line quotes.
    fn stop_phrases(line: &str) -> Vec<String> {
        line.split_once(" 읽지 않습니다. ").map_or(vec![], |(head, _)| head.split('"').skip(1).step_by(2).map(str::to_string).collect())
    }

    /// The sentences doing what the stop line `line` says gives, word for word, each with
    /// what it means. The line must be one of the forms of the advice.
    fn follow(s: &str, line: &str) -> Vec<(String, Vec<Fix>)> {
        let (_, advice) = line.split_once(" 읽지 않습니다. ").unwrap_or_else(|| panic!("{line}"));
        let phrases = stop_phrases(line);
        let drop_all = |s: &str| phrases.iter().fold(s.to_string(), |s, p| s.replacen(p.as_str(), "", 1));
        let write = |s: &str, with: &str| phrases[1..].iter().fold(s.replacen(phrases[0].as_str(), with, 1), |s, p| s.replacen(p.as_str(), "", 1));
        let quote = "이름에 쓴 말이면 이름을 따옴표로 묶어 주세요: ";
        // the name form: quote the name, or quote the rest and write it after
        if let Some(rest) = advice.strip_prefix(quote) {
            let (field, name) = rest.split_once(" \"").unwrap_or_else(|| panic!("{line}"));
            let name = name.split('"').next().unwrap();
            let (lead, after) = rest.split_once(". ").unwrap().1.split_once(" 이름을 묶고 그 뒤에 적어 주세요: ").unwrap_or_else(|| panic!("{line}"));
            let (named, tail) = after.rsplit_once("\", ").unwrap_or_else(|| panic!("{line}"));
            let rest_name = named.strip_prefix(&format!("{field} \"")).unwrap_or_else(|| panic!("{line}"));
            let bare = format!("{field} {name}");
            assert!(s.contains(&bare), "{s}: {line}");
            let (kept, out) = match tail.strip_prefix("지상 ").and_then(|t| t.strip_suffix('층')) {
                Some(n) => {
                    assert_eq!(lead, "층수를 적으려면", "{line}");
                    (Fix::Gone, Fix::Levels(n.parse().unwrap()))
                }
                None => {
                    let y = tail.strip_suffix(" 제외").unwrap_or_else(|| panic!("{line}"));
                    assert!(lead.starts_with(y) && lead.ends_with(" 빼려면"), "{line}");
                    let keys: Vec<_> = y.split(", ").map(system_word_key).collect();
                    (Fix::Sys(keys.clone(), false), Fix::Sys(keys, true))
                }
            };
            return vec![
                (s.replacen(&bare, &format!("{field} \"{name}\""), 1), vec![Fix::Name(name.to_string()), kept]),
                (s.replacen(&bare, after, 1), vec![Fix::Name(rest_name.to_string()), out]),
            ];
        }
        let mut ways = Vec::new();
        // the other advice, with the quoting of a name after it
        let advice = match advice.split_once(&format!(" {quote}")) {
            Some((a, q)) => {
                let (field, name) = q.split_once(" \"").unwrap();
                let name = name.strip_suffix('"').unwrap();
                let bare = format!("{field} {name}");
                assert!(s.contains(&bare), "{s}: {line}");
                ways.push((s.replacen(&bare, &format!("{field} \"{name}\""), 1), vec![Fix::Name(name.to_string()), Fix::Gone]));
                a
            }
            None => advice,
        };
        let q: Vec<&str> = advice.split('"').skip(1).step_by(2).collect();
        if advice == "층수는 이미 적었으니 이 말을 지워 주세요." || advice == "어느 계통인지 알 수 없습니다. 빼려는 계통을 \"덕트 제외\"처럼 적거나 이 말을 지워 주세요." {
            ways.push((drop_all(s), vec![Fix::Gone]));
        } else if advice.starts_with("층수는 1 이상의 정수로") {
            // nothing to write word for word
        } else if let Some(n) = advice.strip_prefix("층수는 \"지상 ").and_then(|a| a.strip_suffix("층\"으로 적어 주세요.")) {
            ways.push((write(s, q[0]), vec![Fix::Levels(n.parse().unwrap())]));
        } else if let Some(n) = advice.strip_prefix("층수라면 \"지상 ").and_then(|a| a.strip_suffix("층\"으로 적고, 층 위치라면 이 말을 지워 주세요.")) {
            // brief3 v8d: the storeys, or the floor the words are about
            ways.push((write(s, q[0]), vec![Fix::Levels(n.parse().unwrap())]));
            ways.push((drop_all(s), vec![Fix::Gone]));
        } else if let Some(y) = q[0].strip_suffix(" 제외") {
            assert!(advice.starts_with(&format!("{y}{} 빼려면 \"{y} 제외\"로 적고, 넣으려면 이 말을 지워 주세요.", if batchim(y) { "을" } else { "를" })), "{line}");
            let keys: Vec<_> = y.split(", ").map(system_word_key).collect();
            ways.push((write(s, q[0]), vec![Fix::Sys(keys.clone(), true)]));
            ways.push((drop_all(s), vec![Fix::Sys(keys, false)]));
        } else {
            // the use leaves the system out: take the phrase away
            assert!(advice.contains(" 용도는 ") && advice.contains("이 말을 지워 주세요. 넣으려면 JSON 브리프에 "), "{line}");
            ways.push((drop_all(s), vec![Fix::Gone]));
        }
        ways
    }

    /// Every sentence doing what each stop of `s` says gives, with what it means and how it
    /// reads. Doing what one stop says must not bring a phrase that was not told.
    fn settle(s: &str, depth: usize) -> Vec<(String, Vec<Fix>, Result<ResolvedBrief, Vec<String>>)> {
        assert!(depth < 8, "{s}");
        let problems = match parse_brief_text(s) {
            Ok(r) => return vec![(s.to_string(), vec![], Ok(r))],
            Err(e) => e.problems,
        };
        let told: Vec<String> = problems.iter().flat_map(|p| stop_phrases(p)).collect();
        let Some(line) = problems.iter().find(|p| p.contains(" 읽지 않습니다. ")) else { return vec![(s.to_string(), vec![], Err(problems))] };
        let fixed = stop_phrases(line);
        let mut out = Vec::new();
        for (t, fixes) in follow(s, line) {
            assert_ne!(t, s, "{line}");
            if let Err(e) = parse_brief_text(&t) {
                for p in e.problems.iter().flat_map(|p| stop_phrases(p)) {
                    assert!(told.contains(&p) && !fixed.contains(&p), "{s} -> {t}: stops again on \"{p}\"");
                }
            }
            for (u, more, r) in settle(&t, depth + 1) {
                out.push((u, fixes.iter().cloned().chain(more).collect(), r));
            }
        }
        out
    }

    /// `s` stops, and each way of doing what the stops say reads as meant: the systems taken
    /// out or kept, the storeys, the name; every other value as with all the phrases taken
    /// away. The sentences and what they mean.
    fn reads_as_meant(s: &str) -> Vec<(String, Vec<Fix>)> {
        let paths = settle(s, 0);
        assert!(paths.iter().all(|p| !p.1.is_empty()), "{s} does not stop");
        // the reference: no system taken out, the fewest storeys written (storeys have one
        // way, but in a name two), no name changed
        let count = |f: &[Fix], m: fn(&Fix) -> bool| f.iter().filter(|f| m(f)).count();
        let refs: Vec<_> = paths.iter().filter(|p| count(&p.1, |f| matches!(f, Fix::Sys(_, true))) == 0).collect();
        let fewest = refs.iter().map(|p| count(&p.1, |f| matches!(f, Fix::Levels(_)))).min().unwrap_or_else(|| panic!("{s}: no way keeps the systems"));
        let refs: Vec<_> = refs.into_iter().filter(|p| count(&p.1, |f| matches!(f, Fix::Levels(_))) == fewest).collect();
        let unnamed: Vec<_> = refs.iter().copied().filter(|p| count(&p.1, |f| matches!(f, Fix::Name(_))) == 0).collect();
        let refs = if unnamed.is_empty() { refs } else { unnamed };
        assert_eq!(refs.len(), 1, "{s}: {:?}", paths.iter().map(|p| (&p.0, &p.1)).collect::<Vec<_>>());
        let first = refs[0];
        let json = |r: &ResolvedBrief| serde_json::to_value(&r.brief).unwrap();
        let reference = match &first.2 {
            Ok(r) => json(r),
            Err(p) => panic!("{s} -> {}: {p:?}", first.0),
        };
        let word = |k: &str| match k {
            "include_duct" => "덕트",
            "include_pipe" => "배관",
            "include_tray" => "트레이",
            _ => "슬리브",
        };
        for (t, fixes, r) in &paths {
            let r = r.as_ref().unwrap_or_else(|p| panic!("{s} -> {t}: {p:?}"));
            // the reference with the systems taken out and the storeys written as the reader
            // reads them
            let mut canon = first.0.clone();
            for f in fixes {
                match f {
                    Fix::Sys(keys, true) => canon += &format!(". {} 제외", keys.iter().map(|k| word(k)).collect::<Vec<_>>().join(", ")),
                    Fix::Levels(n) if !first.1.contains(f) => canon += &format!(". 지상 {n}층"),
                    _ => {}
                }
            }
            let mut want = if canon == first.0 { reference.clone() } else { json(&ok(&canon)) };
            for f in fixes {
                match f {
                    Fix::Sys(keys, out) => keys.iter().for_each(|k| assert_eq!(want[*k], !out, "{s} -> {t}: {canon}")),
                    Fix::Levels(n) => assert_eq!(want["levels"], *n, "{s} -> {t}: {canon}"),
                    Fix::Name(n) => want["project_name"] = n.as_str().into(),
                    Fix::Gone => {}
                }
            }
            let mut got = json(r);
            if !fixes.iter().any(|f| matches!(f, Fix::Name(_))) {
                got["project_name"] = want["project_name"].clone();
            }
            got["natural_text"] = want["natural_text"].clone();
            assert_eq!(got, want, "{s} -> {t}");
        }
        paths.into_iter().map(|(t, f, _)| (t, f)).collect()
    }

    /// brief3 v8, v8c: the owner's three sentences and the sentences of the v7 review stop,
    /// say both ways to write them, and read as meant written either way.
    #[test]
    fn misread_sentences_stop_with_what_to_write() {
        let cases: [(&str, &[&str]); 7] = [
            ("사무실 28m x 18m 3개층", &["\"3개층\"은 읽지 않습니다. 층수는 \"지상 3층\"으로 적어 주세요."]),
            ("사무실 28m x 18m 덕트 제외 안 함", &["\"덕트 제외 안 함\"은 읽지 않습니다. 덕트를 빼려면 \"덕트 제외\"로 적고, 넣으려면 이 말을 지워 주세요."]),
            ("사무실 28m x 18m. 트레이는 필요 없습니다.", &["\"트레이는 필요 없습니다\"는 읽지 않습니다. 트레이를 빼려면 \"트레이 제외\"로 적고, 넣으려면 이 말을 지워 주세요."]),
            ("병동 40m x 16m 복도 2.4m는 덕트 불필요", &["\"덕트 불필요\"는 읽지 않습니다. 덕트를 빼려면 \"덕트 제외\"로 적고, 넣으려면 이 말을 지워 주세요."]),
            ("병동 40m x 16m 복도 3m의 배관 필요 없음", &["\"배관 필요 없음\"은 읽지 않습니다. 배관을 빼려면 \"배관 제외\"로 적고, 넣으려면 이 말을 지워 주세요."]),
            ("병동 40m x 16m 지상 3층 건물, 복도 2.4m는 덕트 불필요", &["\"덕트 불필요\"는 읽지 않습니다. 덕트를 빼려면 \"덕트 제외\"로 적고, 넣으려면 이 말을 지워 주세요."]),
            ("병동 40m x 16m 지상 3층은 슬리브 안 넣음", &["\"슬리브 안 넣음\"은 읽지 않습니다. 슬리브를 빼려면 \"슬리브 제외\"로 적고, 넣으려면 이 말을 지워 주세요."]),
        ];
        for (s, want) in cases {
            assert_eq!(bad(s), want, "{s}");
            reads_as_meant(s);
        }
        let r = ok("병동 40m x 16m 복도 2.4m는 덕트 제외");
        assert!(!r.brief.include_duct && r.brief.corridor_mm == 2400.0);
        let r = ok("병동 40m x 16m 지상 3층은 슬리브 제외");
        assert!(!r.brief.include_sleeves && r.brief.levels == 3);
    }

    /// brief3 v8, v8c: for each system, particle, form and what follows it (words after the
    /// phrase, a name, signs between the system and the form), the stop quotes the phrase
    /// and says both ways; both, done word for word, read as the system taken out and kept,
    /// the other systems and values as they were. Storeys 1 to 9 likewise.
    #[test]
    fn what_to_write_reads_as_meant() {
        let forms = [
            "불필요", "불필요합니다", "불필요 함", "불필요임", "필요 없음", "필요없음", "필요 없습니다", "필요는 없어요", "안 넣음", "안넣음", "안 넣어요", "넣지 않음", "넣지않음", "넣지 마세요",
            "넣지 말아 주세요", "넣지 말 것", "넣지마", "포함하지 않음", "포함 금지", "없음", "없어요", "없습니다", "없다", "없게", "없애 주세요", "빼 주세요", "빼주세요", "빼 줘", "뺄게요",
            "뺍니다", "뺌", "빼기", "빼세요", "생략", "생략해 주세요", "삭제", "삭제합니다", "제거", "미설치", "취소", "배제", "불포함", "설치 안 함", "설치하지 않음", "설치하지 마세요", "설치안함",
            "필요하지 않음", "포함 안 됨", "포함 안 함", "못 넣어요", "말고", "대신", "빠짐", "꼭 빼 주세요", "모두 생략", "빼지 마세요", "빼지마세요", "빼지 말아 주세요", "빼지 말고", "제외 안 함",
            "제외안함", "제외 안함", "제외 안 해 주세요", "제외 안 합니다", "제외는 안 해요", "제외 안 돼", "제외는 안 돼요", "불필요하지 않습니다", "필요 없나요", "넣지 않으면", "안 넣으면",
            "불필요한가요", "없나요", "빼도 되나요", "삭제하지 마세요", "생략하지 마세요", "철거", "빠져도",
            // brief3 v8c: words after the form (A1, A3)
            "빼 주지 마세요", "빼 주시면 안 돼요", "빼 주시면 안 될까요", "불필요 아님", "없음 아니고 있음", "빠짐 없게", "빼면 안 되나요", "제외 안 되나요", "불필요 취소", "필요 없음 취소",
            "필요 없게", "생략 없이", "빼 주세요 마세요",
            // adverbs, one or more (5)
            "좀 빼 주세요", "정말 굳이 빼 주세요", "일절 전혀 필요 없음", "제발 빼 주세요", "일단은 생략", "전혀 필요 없음", "굳이 넣지 마세요",
            // not used (6)
            "사용 안 함", "사용하지 않음", "안 함", "안 해요", "안 씀", "적용 안 함", "미적용", "시공 안 함",
        ];
        // signs between the system and the form (4): written right after the system
        let signed = [": 필요 없음", ":필요 없음", "(생략)", " (필요 없음)", " - 없음", "=없음", " → 없음", " : 생략", "=생략", "(불필요)"];
        let systems = ["덕트", "배관", "트레이", "케이블트레이", "슬리브"];
        let mut phrases = Vec::new();
        for sys in systems {
            let topic = if batchim(sys) { "은" } else { "는" };
            for p in ["", topic, "도", "만", "까지", "까지는"] {
                phrases.extend(forms.iter().map(|f| format!("{sys}{p} {f}")));
            }
            phrases.extend(signed.iter().map(|f| format!("{sys}{f}")));
            phrases.extend(["불필요", "필요없음", "안넣음", "빼지마세요", "제외안함", "없음", "생략", "빼주세요", "미적용"].iter().map(|f| format!("{sys}{f}")));
        }
        let mut wrong = Vec::new();
        let mut checked = 0;
        for phrase in &phrases {
            for tail in ["", ", 층고 3.3m", " 층고 3.3m", ", 지상 2층 건물"] {
                for head in ["오피스 24m x 16m", "병동 36m x 14m 복도 3m,"] {
                    let s = format!("{head} {phrase}{tail}");
                    let p = match parse_brief_text(&s) {
                        Ok(_) => {
                            wrong.push(format!("멈추지 않음: {s}"));
                            continue;
                        }
                        Err(e) => e.problems,
                    };
                    if p.len() != 1 || stop_phrases(&p[0]) != [phrase.clone()] {
                        wrong.push(format!("{s}: {p:?}"));
                        continue;
                    }
                    match std::panic::catch_unwind(|| reads_as_meant(&s)) {
                        Ok(ways) if ways.len() == 2 => checked += 1,
                        Ok(ways) => wrong.push(format!("{s}: {ways:?}")),
                        Err(_) => wrong.push(format!("뜻대로 읽히지 않음: {s}")),
                    }
                }
            }
        }
        // in a name without quotes (A2): quote the name, or quote the rest and write the
        // system after it
        for sys in systems {
            for f in ["없음", "빼 주세요", "불필요", "빼지 마세요", "사용 안 함", "(생략)"] {
                let sp = if f.starts_with('(') { "" } else { " " };
                for (name, rest) in [(format!("북관 {sys}{sp}{f}"), "북관"), (format!("북관 {sys}{sp}{f} 센터"), "북관 센터")] {
                    for field in ["이름", "프로젝트명"] {
                        let s = format!("병동 36m x 14m {field} {name}");
                        let word = sys.trim_start_matches("케이블");
                        let o = if batchim(word) { "을" } else { "를" };
                        let want = format!("\"{sys}{sp}{f}\"{} 읽지 않습니다. 이름에 쓴 말이면 이름을 따옴표로 묶어 주세요: {field} \"{name}\". {word}{o} 빼려면 이름을 묶고 그 뒤에 적어 주세요: {field} \"{rest}\", {word} 제외", if batchim(f) { "은" } else { "는" });
                        let p = bad(&s);
                        if p != [want.clone()] {
                            wrong.push(format!("{s}: {p:?} != {want}"));
                            continue;
                        }
                        let ways = reads_as_meant(&s);
                        assert_eq!(ways.len(), 2, "{s}");
                        checked += 1;
                    }
                }
            }
        }
        assert!(wrong.is_empty(), "{}\n{} wrong", wrong.iter().take(40).cloned().collect::<Vec<_>>().join("\n"), wrong.len());
        assert_eq!(checked, phrases.len() * 8 + systems.len() * 6 * 2 * 2);
        // storeys, alone, after other values, in a name, given twice
        let mut storeys = Vec::new();
        for n in 1..=9usize {
            for form in ["{n}개층", "지상 {n}개층", "{n} 개층", "{n} 개 층", "총 {n}개층으로", "{n}개층은"] {
                storeys.push((form.replace("{n}", &n.to_string()), n));
            }
            let sino = "일이삼사오육칠팔구".chars().nth(n - 1).unwrap();
            storeys.extend([(format!("{sino}층"), n), (format!("지상 {sino}층"), n)]);
            if n > 1 {
                let native = ["두", "세", "네", "다섯", "여섯", "일곱", "여덟", "아홉"][n - 2];
                storeys.extend([(format!("{native} 층"), n), (format!("{native} 개 층"), n), (format!("총 {native} 개층"), n)]);
            }
        }
        for (phrase, n) in &storeys {
            for s in [format!("오피스 24m x 16m {phrase}"), format!("오피스 24m x 16m {phrase}, 덕트 제외"), format!("오피스 24m x 16m 층고 3.3m {phrase} 건물")] {
                let p = bad(&s);
                // brief3 v8d: `삼층` may be a floor: both ways
                let sure = !"일이삼사오육칠팔구".chars().any(|c| *phrase == format!("{c}층"));
                let advice = if sure { format!("층수는 \"지상 {n}층\"으로 적어 주세요.") } else { format!("층수라면 \"지상 {n}층\"으로 적고, 층 위치라면 이 말을 지워 주세요.") };
                assert_eq!(p, [format!("\"{phrase}\"{} 읽지 않습니다. {advice}", if batchim(phrase) { "은" } else { "는" })], "{s}");
                let ways = reads_as_meant(&s);
                let want = if sure { vec![vec![Fix::Levels(*n)]] } else { vec![vec![Fix::Levels(*n)], vec![Fix::Gone]] };
                assert_eq!(ways.iter().map(|w| w.1.clone()).collect::<Vec<_>>(), want, "{s}");
            }
        }
        // storeys given twice (9): the second is taken away
        for s in ["병동 36m x 14m 지상 3층, 1개층 바닥 높이", "병동 36m x 14m 3개층 건물, 1개층 바닥"] {
            assert!(bad(s).last().unwrap().ends_with("\"1개층\"은 읽지 않습니다. 층수는 이미 적었으니 이 말을 지워 주세요."), "{s}");
            for (t, _) in reads_as_meant(s) {
                assert_eq!(ok(&t).brief.levels, 3, "{t}");
            }
        }
        for s in ["병동 36m x 14m 이름 4개층 센터", "병동 36m x 14m 이름 북관 4개층", "병동 36m x 14m 프로젝트명 실제는 4개층 건물"] {
            let ways = reads_as_meant(s);
            assert_eq!(ways.len(), 2, "{s}");
            assert!(ways.iter().any(|w| w.1.contains(&Fix::Levels(4))), "{s}");
        }
        for (s, p) in [("오피스 24m x 16m 0개층", "0개층"), ("오피스 24m x 16m 2.5개층", "2.5개층")] {
            assert_eq!(bad(s), [format!("\"{p}\"은 읽지 않습니다. 층수는 1 이상의 정수로 \"지상 3층\"처럼 적어 주세요.")]);
        }
        // `한 층` is not counted (`한 층 더`); `없이`, `빼고`, `미포함` are read as before
        assert!(!full_line("오피스 24m x 16m 한 층 더").contains("읽지 않습니다"));
        for (s, k) in [("오피스 24m x 16m 트레이 없이", "tray"), ("오피스 24m x 16m 트레이없이", "tray"), ("오피스 24m x 16m 덕트 빼고", "duct"), ("오피스 24m x 16m 배관 미포함", "pipe")] {
            let r = ok(s);
            assert!(!full_line(s).contains("읽지 않습니다"), "{s}");
            assert!(!match k { "tray" => r.brief.include_tray, "duct" => r.brief.include_duct, _ => r.brief.include_pipe }, "{s}");
        }
        // the remodel has no trays: the stop says to take the phrase away, or the JSON brief
        let remodel = "리모델링 용도는 트레이를 넣지 않습니다. 이 말을 지워 주세요. 넣으려면 JSON 브리프에 \"include_tray\": true를 적어 주세요.";
        assert_eq!(bad("리모델링 18m x 12m 트레이는 빼지 말아 주세요"), [format!("\"트레이는 빼지 말아 주세요\"는 읽지 않습니다. {remodel}")]);
        assert_eq!(bad("리모델링 18m x 12m 트레이 빼 주세요"), [format!("\"트레이 빼 주세요\"는 읽지 않습니다. {remodel}")]);
        assert_eq!(
            bad("리모델링 18m x 12m 덕트, 트레이 제외 안 함"),
            ["\"덕트, 트레이 제외 안 함\"은 읽지 않습니다. 덕트를 빼려면 \"덕트 제외\"로 적고, 넣으려면 이 말을 지워 주세요. 리모델링 용도는 트레이를 넣지 않습니다. 넣으려면 JSON 브리프에 \"include_tray\": true를 적어 주세요."]
        );
        for s in ["리모델링 18m x 12m 트레이는 빼지 말아 주세요", "리모델링 18m x 12m 덕트, 트레이 제외 안 함", "리모델링 18m x 12m 트레이 포함, 층고 3.3m"] {
            for (t, _) in reads_as_meant(s) {
                assert!(!ok(&t).brief.include_tray, "{t}");
            }
        }
        assert!(parse_brief_text(r#"{"preset":"remodel","width_mm":18000,"depth_mm":12000,"include_tray":true}"#).unwrap().brief.include_tray);
    }

    /// brief3 v8c: the examples of the v8b review, 1 to 25, each as the review asked.
    #[test]
    fn review_examples_read_as_asked() {
        let both = |y: &str| format!("{y}{} 빼려면 \"{y} 제외\"로 적고, 넣으려면 이 말을 지워 주세요.", if batchim(y) { "을" } else { "를" });
        let stop = |p: &str, y: &str| format!("\"{p}\"{} 읽지 않습니다. {}", if batchim(p) { "은" } else { "는" }, both(y));
        let h = "병동 36m x 14m";
        // A1 (1 to 8), A3 (12, 13), 14 to 17, 23, 24: both ways, each read as meant
        for (n, tail, want) in [
            (1, "트레이 빼 주지 마세요", vec![stop("트레이 빼 주지 마세요", "트레이")]),
            (2, "배관 빼 주시면 안 돼요", vec![stop("배관 빼 주시면 안 돼요", "배관")]),
            (3, "슬리브 불필요 아님", vec![stop("슬리브 불필요 아님", "슬리브")]),
            (4, "트레이 없음 아니고 있음", vec![stop("트레이 없음 아니고 있음", "트레이")]),
            (5, "배관 말고 트레이 제외", vec![stop("배관 말고", "배관")]),
            (6, "배관 말고 나머지는 빼 주세요", vec![stop("배관 말고", "배관")]),
            (7, "배관 대신 덕트를 빼 주세요", vec![stop("배관 대신", "배관"), stop("덕트를 빼 주세요", "덕트")]),
            (8, "슬리브 빠짐 없게", vec![stop("슬리브 빠짐 없게", "슬리브")]),
            (12, "배관은 빼면 안 되나요", vec![stop("배관은 빼면 안 되나요", "배관")]),
            (13, "배관 제외 안 되나요", vec![stop("배관 제외 안 되나요", "배관")]),
            (14, "트레이: 필요 없음", vec![stop("트레이: 필요 없음", "트레이")]),
            (15, "트레이(생략)", vec![stop("트레이(생략)", "트레이")]),
            (16, "배관 좀 빼 주세요", vec![stop("배관 좀 빼 주세요", "배관")]),
            (17, "배관 사용 안 함", vec![stop("배관 사용 안 함", "배관")]),
            (19, "네 층", vec!["\"네 층\"은 읽지 않습니다. 층수는 \"지상 4층\"으로 적어 주세요.".to_string()]),
            (23, "트레이만 빼 주세요", vec![stop("트레이만 빼 주세요", "트레이")]),
            (24, "배관 빼 주세요 그리고 트레이도", vec![stop("배관 빼 주세요 그리고 트레이도", "배관, 트레이")]),
            (0, "배관 빼 주시면 안 될까요?", vec![stop("배관 빼 주시면 안 될까요", "배관")]),
            (0, "배관 말고 트레이", vec![stop("배관 말고", "배관")]),
            (0, "트레이 빼 주시고 배관은 넣어 주세요", vec![stop("트레이 빼 주시고", "트레이")]),
            (0, "트레이 없는 4개층 병동", vec![stop("트레이 없는", "트레이"), "\"4개층\"은 읽지 않습니다. 층수는 \"지상 4층\"으로 적어 주세요.".to_string()]),
        ] {
            let s = format!("{h} {tail}");
            assert_eq!(bad(&s), want, "{n}: {s}");
            reads_as_meant(&s);
        }
        // 5: `배관 말고` either way, `트레이 제외` read as before
        for (t, want) in [("배관 제외 트레이 제외", (false, false)), (" 트레이 제외", (true, false))] {
            let r = ok(&format!("{h} {t}"));
            assert_eq!((r.brief.include_pipe, r.brief.include_tray), want, "{t}");
        }
        // 13 is what 12 says to write: it stops, and what it says reads as meant
        assert!(!ok(&format!("{h} 배관 제외")).brief.include_pipe);
        // 24: the systems after it are in the advice
        let r = ok(&format!("{h} 배관, 트레이 제외"));
        assert!(!r.brief.include_pipe && !r.brief.include_tray && r.brief.include_duct && r.brief.include_sleeves);
        // A2 (9 to 11): the name form, either way read as meant
        let s = format!("{h} 이름 북관 트레이 없음");
        assert_eq!(bad(&s), ["\"트레이 없음\"은 읽지 않습니다. 이름에 쓴 말이면 이름을 따옴표로 묶어 주세요: 이름 \"북관 트레이 없음\". 트레이를 빼려면 이름을 묶고 그 뒤에 적어 주세요: 이름 \"북관\", 트레이 제외"]);
        assert_eq!(reads_as_meant(&s).iter().map(|w| w.1.clone()).collect::<Vec<_>>(), [
            vec![Fix::Name("북관 트레이 없음".into()), Fix::Sys(vec!["include_tray"], false)],
            vec![Fix::Name("북관".into()), Fix::Sys(vec!["include_tray"], true)],
        ]);
        let r = ok(&format!("{h} 이름 \"북관\", 트레이 제외"));
        assert!(r.brief.project_name == "북관" && !r.brief.include_tray);
        let s = format!("{h} 이름 4개층 센터");
        assert_eq!(bad(&s), ["\"4개층\"은 읽지 않습니다. 이름에 쓴 말이면 이름을 따옴표로 묶어 주세요: 이름 \"4개층 센터\". 층수를 적으려면 이름을 묶고 그 뒤에 적어 주세요: 이름 \"센터\", 지상 4층"]);
        let r = ok(&format!("{h} 이름 \"센터\", 지상 4층"));
        assert!(r.brief.project_name == "센터" && r.brief.levels == 4);
        // 25: the phrase is told first, then what the sentence had besides
        let p = bad(&format!("{h} 층당 500㎡ 4개층"));
        assert_eq!(p[0], "\"4개층\"은 읽지 않습니다. 층수는 \"지상 4층\"으로 적어 주세요.");
        assert!(p.len() == 2 && p[1].starts_with("모델이나 채점을 바꿀 수 있는 숫자를 쓰지 못함: `층당 500㎡"), "{p:?}");
        assert_eq!(bad(&format!("{h} 층당 500㎡ 지상 4층"))[0], p[1]);
        // 10, 11, 18, 20, 21, 22 and the remodel's words that are not asking: as the old
        // reader read them (the sentences are in `brief_old_reader.tsv` as not stopping)
        let tsv = include_str!("brief_old_reader.tsv");
        for tail in ["이름 북관 트레이 제외", "이름 \"북관\", 트레이 제외", "슬리브 X", "4F", "트레이 필요 여부 검토", "배관은 안에 배치"] {
            let s = format!("{h} {tail}");
            assert!(tsv.lines().any(|l| l.starts_with(&format!("{s}\t")) && l.ends_with("\t0")), "{s}");
            assert!(!full_line(&s).contains("읽지 않습니다"), "{s}");
        }
        for tail in ["기존 트레이 있음", "트레이 설치 공간 확보", "트레이 있는 쪽 보강", "트레이 필요 여부 검토"] {
            let s = format!("리모델링 30m x 15m {tail}");
            assert!(tsv.lines().any(|l| l.starts_with(&format!("{s}\t")) && l.ends_with("\t0")), "{s}");
            assert!(!ok(&s).brief.include_tray, "{s}");
        }
    }

    /// brief3 v8d: a system after the phrase is taken in with it only when it stands alone or
    /// with `도` and the sentence ends right after it; otherwise it is not in the advice, and
    /// taking the phrase out as told keeps it in. For every two systems and `,`, `및`,
    /// `그리고`, `또`.
    #[test]
    fn following_systems_join_only_at_the_end() {
        let h = "병동 36m x 14m";
        let words = ["덕트", "배관", "트레이", "케이블트레이", "슬리브"];
        let key = |w: &str| system_word_key(w.trim_start_matches("케이블"));
        let short = |w: &str| w.trim_start_matches("케이블").to_string();
        let mut checked = 0;
        for a in words {
            for b in words {
                if key(a) == key(b) {
                    continue;
                }
                let c = words.iter().copied().find(|c| key(c) != key(a) && key(c) != key(b)).unwrap();
                let (ta, tb) = (if batchim(a) { "은" } else { "는" }, if batchim(b) { "은" } else { "는" });
                let (sb, ob) = (if batchim(b) { "이" } else { "가" }, if batchim(b) { "을" } else { "를" });
                for join in [",", " 및", " 그리고", " 또"] {
                    let lead = format!("{a} 빼 주세요{join} {b}");
                    // taken in: the sentence ends at the system
                    for tail in ["", "도", ".", "도.", ". 층고 3.3m", "\n층고 3.3m"] {
                        let s = format!("{h} {lead}{tail}");
                        let phrase = format!("{lead}{}", tail.strip_prefix('도').map_or("", |_| "도"));
                        let both = format!("{}, {}", short(a), short(b));
                        let o = if batchim(&both) { "을" } else { "를" };
                        let p = bad(&s);
                        assert_eq!(p, [format!("\"{phrase}\"{} 읽지 않습니다. {both}{o} 빼려면 \"{both} 제외\"로 적고, 넣으려면 이 말을 지워 주세요.", if batchim(&phrase) { "은" } else { "는" })], "{s}");
                        reads_as_meant(&s);
                        checked += 1;
                    }
                    // not taken in: a particle but `도`, or more words, a comma or a system after it
                    for tail in ["만", tb, sb, ob, " 그대로", " 그대로 둡니다", ", 층고 3.3m", &format!(", {c}{ta}")[..], &format!(", {c}{tb} 그대로 둡니다")[..], &format!(" {c}")[..], &format!(", {c}")[..]] {
                        let s = format!("{h} {lead}{tail}");
                        let p = bad(&s);
                        let first = format!("\"{a} 빼 주세요\"{} 읽지 않습니다. {}{} 빼려면 \"{} 제외\"로 적고, 넣으려면 이 말을 지워 주세요.", if batchim("요") { "은" } else { "는" }, short(a), if batchim(&short(a)) { "을" } else { "를" }, short(a));
                        assert_eq!(p.first(), Some(&first), "{s}: {p:?}");
                        assert!(p.iter().all(|l| !l.contains(&format!("{}, {}", short(a), short(b)))), "{s}: {p:?}");
                        for (t, fixes) in reads_as_meant(&s) {
                            let r = serde_json::to_value(&ok(&t).brief).unwrap();
                            // as told, only the first system is taken out
                            if fixes.contains(&Fix::Sys(vec![key(a)], true)) {
                                assert_eq!(r[key(a)], false, "{s} -> {t}");
                            }
                            assert_eq!(r[key(b)], true, "{s} -> {t}");
                        }
                        checked += 1;
                    }
                }
            }
        }
        assert_eq!(checked, 18 * 4 * (6 + 11));
        // the review's three sentences, and `배관 빼 주세요 그리고 트레이도` as before
        for (tail, phrase, y) in [
            ("덕트 빼 주세요, 배관, 트레이는 그대로 둡니다", "덕트 빼 주세요", "덕트"),
            ("덕트 필요 없음, 배관, 슬리브 포함", "덕트 필요 없음", "덕트"),
            ("슬리브 생략, 덕트, 배관 넣어 주세요", "슬리브 생략", "슬리브"),
            ("덕트 빼 주세요 및 배관, 트레이는 그대로 둡니다", "덕트 빼 주세요", "덕트"),
            ("덕트 빼 주세요 그리고 배관, 트레이는 그대로 둡니다", "덕트 빼 주세요", "덕트"),
            ("덕트 빼 주세요 또 배관, 트레이는 그대로 둡니다", "덕트 빼 주세요", "덕트"),
            ("덕트 빼 주세요, 배관 제외", "덕트 빼 주세요", "덕트"),
            ("덕트 빼 주세요, 배관", "덕트 빼 주세요, 배관", "덕트, 배관"),
            ("배관 빼 주세요 그리고 트레이도", "배관 빼 주세요 그리고 트레이도", "배관, 트레이"),
        ] {
            let s = format!("{h} {tail}");
            let o = if batchim(y) { "을" } else { "를" };
            assert_eq!(bad(&s), [format!("\"{phrase}\"{} 읽지 않습니다. {y}{o} 빼려면 \"{y} 제외\"로 적고, 넣으려면 이 말을 지워 주세요.", if batchim(phrase) { "은" } else { "는" })], "{s}");
            reads_as_meant(&s);
        }
        let r = ok(&format!("{h} 덕트 제외, 배관, 트레이는 그대로 둡니다"));
        assert!(!r.brief.include_duct && r.brief.include_pipe && r.brief.include_tray);
        let r = ok(&format!("{h} 덕트 제외, 배관, 슬리브 포함"));
        assert!(!r.brief.include_duct && r.brief.include_pipe && r.brief.include_sleeves);
    }

    /// brief3 v8d: `이층`, `일층` may be the storeys or the floor the words are about: both ways;
    /// `지상 삼층`, `삼개층` are the storeys. The quote's particle after a bracket goes by the
    /// last letter in it; a name keeps no empty brackets; `금지` is in the phrase.
    #[test]
    fn small_v8d_fixes() {
        let h = "병동 36m x 14m";
        for (tail, p, n) in [("이층 병실", "이층", 2), ("일층 로비 천장", "일층", 1), ("삼층", "삼층", 3)] {
            let s = format!("{h} {tail}");
            assert_eq!(bad(&s), [format!("\"{p}\"은 읽지 않습니다. 층수라면 \"지상 {n}층\"으로 적고, 층 위치라면 이 말을 지워 주세요.")], "{s}");
            let ways = reads_as_meant(&s);
            assert_eq!(ways.iter().map(|w| w.1.clone()).collect::<Vec<_>>(), [vec![Fix::Levels(n)], vec![Fix::Gone]], "{s}");
        }
        for tail in ["지상 삼층", "삼개층"] {
            assert_eq!(bad(&format!("{h} {tail}")), [format!("\"{tail}\"은 읽지 않습니다. 층수는 \"지상 3층\"으로 적어 주세요.")]);
        }
        // storeys given: the floor is taken away; a floor does not give the storeys
        assert_eq!(bad(&format!("{h} 지상 3층, 일층 로비")), ["\"일층\"은 읽지 않습니다. 층수는 이미 적었으니 이 말을 지워 주세요."]);
        assert_eq!(bad(&format!("{h} 이층 병실, 3개층"))[1], "\"3개층\"은 읽지 않습니다. 층수는 \"지상 3층\"으로 적어 주세요.");
        for (tail, p) in [("배관(생략)", "배관(생략)\"은"), ("트레이(생략)", "트레이(생략)\"은"), ("덕트(불필요)", "덕트(불필요)\"는")] {
            assert!(bad(&format!("{h} {tail}"))[0].starts_with(&format!("\"{p} 읽지 않습니다.")), "{tail}");
        }
        for s in [format!("{h} 이름: 남관(덕트 없음)"), format!("{h} 이름 남관(덕트 없음)")] {
            assert_eq!(bad(&s), ["\"덕트 없음\"은 읽지 않습니다. 이름에 쓴 말이면 이름을 따옴표로 묶어 주세요: 이름 \"남관(덕트 없음)\". 덕트를 빼려면 이름을 묶고 그 뒤에 적어 주세요: 이름 \"남관\", 덕트 제외"], "{s}");
        }
        reads_as_meant(&format!("{h} 이름 남관(덕트 없음)"));
        let r = ok(&format!("{h} 이름 \"남관\", 덕트 제외"));
        assert!(r.brief.project_name == "남관" && !r.brief.include_duct);
        let s = format!("{h} 배관 삭제 금지");
        assert_eq!(bad(&s), ["\"배관 삭제 금지\"는 읽지 않습니다. 배관을 빼려면 \"배관 제외\"로 적고, 넣으려면 이 말을 지워 주세요."]);
        reads_as_meant(&s);
    }

    /// brief3 v8e: the name the advice says to quote is the name as written, less the phrase
    /// and the one pair of brackets right around it; the other letters and spaces stay, with
    /// one space where the phrase stood between two. Written as told, the name is that.
    #[test]
    fn name_advice_keeps_what_was_written() {
        let h = "클린룸 30m x 20m";
        for (name, phrase, rest) in [
            ("서관() 배관 없음", "배관 없음", "서관()"),
            ("서관 () 동 배관 없음", "배관 없음", "서관 () 동"),
            ("서관  B동 배관 없음", "배관 없음", "서관  B동"),
            ("서관(배관 없음)동", "배관 없음", "서관동"),
            ("서관(배관 없음)(B)", "배관 없음", "서관(B)"),
            ("서관 ( 배관 없음 ) 동", "배관 없음", "서관 동"),
            ("남관(덕트 없음)", "덕트 없음", "남관"),
            // merge 5A+171: an open bracket with no closing one stays
            ("북관 (덕트 없음", "덕트 없음", "북관 ("),
            ("북관 트레이 없음 센터", "트레이 없음", "북관 센터"),
            ("북관  트레이 없음  센터", "트레이 없음", "북관 센터"),
            // other letters in the brackets, square and double brackets: the brackets stay
            ("서관(B동 배관 없음)", "배관 없음", "서관(B동 )"),
            ("서관[배관 없음]", "배관 없음", "서관[]"),
            ("서관((배관 없음))", "배관 없음", "서관(())"),
        ] {
            let s = format!("{h} 이름 {name}");
            let p = bad(&s);
            assert_eq!(p.len(), 1, "{s}: {p:?}");
            assert!(p[0].starts_with(&format!("\"{phrase}\"")), "{s}: {p:?}");
            assert!(p[0].ends_with(&format!("이름 \"{name}\". {}를 빼려면 이름을 묶고 그 뒤에 적어 주세요: 이름 \"{rest}\", {} 제외", phrase.split(' ').next().unwrap(), phrase.split(' ').next().unwrap())) || p[0].ends_with(&format!("이름 \"{name}\". {}을 빼려면 이름을 묶고 그 뒤에 적어 주세요: 이름 \"{rest}\", {} 제외", phrase.split(' ').next().unwrap(), phrase.split(' ').next().unwrap())), "{s}: {p:?}");
            let ways = reads_as_meant(&s);
            assert_eq!(ways.iter().map(|w| w.1[0].clone()).collect::<Vec<_>>(), [Fix::Name(name.to_string()), Fix::Name(rest.to_string())], "{s}");
        }
        // `이름:` and the storeys the same way
        assert!(bad(&format!("{h} 이름: 남관(덕트 없음)"))[0].ends_with("덕트를 빼려면 이름을 묶고 그 뒤에 적어 주세요: 이름 \"남관\", 덕트 제외"));
        for (name, rest) in [("서관(3개층)", "서관"), ("서관 (3개층) 동", "서관 동"), ("서관() 3개층", "서관()"), ("서관  B동 3개층", "서관  B동")] {
            let s = format!("{h} 이름 {name}");
            assert_eq!(bad(&s), [format!("\"3개층\"은 읽지 않습니다. 이름에 쓴 말이면 이름을 따옴표로 묶어 주세요: 이름 \"{name}\". 층수를 적으려면 이름을 묶고 그 뒤에 적어 주세요: 이름 \"{rest}\", 지상 3층")], "{s}");
            let ways = reads_as_meant(&s);
            assert_eq!(ways[1].1, [Fix::Name(rest.to_string()), Fix::Levels(3)], "{s}");
        }
        // what the user wrote in quotes is the name, as before
        assert_eq!(ok(&format!("{h} 이름 \"서관()\", 배관 제외")).brief.project_name, "서관()");
    }

    /// brief3 v8: every phrase of a sentence at once, the same advice once, with the other
    /// problems after them; a system the reader does not know is not named.
    #[test]
    fn unread_phrases_are_told_at_once() {
        let other = bad("오피스 24m x 16m 층고 3~4m");
        let s = "오피스 24m x 16m 덕트 불필요, 배관 필요 없음, 덕트는 필요 없어요, 트레이 빼지 마세요, 3개층, 층고 3~4m, 덕트 불필요";
        let p = bad(s);
        let want = [
            "\"덕트 불필요\", \"덕트는 필요 없어요\"는 읽지 않습니다. 덕트를 빼려면 \"덕트 제외\"로 적고, 넣으려면 이 말을 지워 주세요.",
            "\"배관 필요 없음\"은 읽지 않습니다. 배관을 빼려면 \"배관 제외\"로 적고, 넣으려면 이 말을 지워 주세요.",
            "\"트레이 빼지 마세요\"는 읽지 않습니다. 트레이를 빼려면 \"트레이 제외\"로 적고, 넣으려면 이 말을 지워 주세요.",
            "\"3개층\"은 읽지 않습니다. 층수는 \"지상 3층\"으로 적어 주세요.",
        ];
        assert_eq!(p[..4], want, "{p:?}");
        assert_eq!(p[4..], other[..], "{p:?}");
        // several at once, each way read as meant
        for s in ["오피스 24m x 16m 덕트 불필요, 배관 빼지 마세요, 3개층", "오피스 24m x 16m 덕트 빼 줘, 배관", "오피스 24m x 16m 트레이 빼 주시고 배관은 넣어 주세요, 층고 3.3m"] {
            reads_as_meant(s);
        }
        assert_eq!(reads_as_meant("오피스 24m x 16m 덕트 불필요, 배관 빼지 마세요, 3개층").len(), 4);
        assert_eq!(bad("오피스 24m x 16m 덕트, 슬리브 필요 없음"), ["\"덕트, 슬리브 필요 없음\"은 읽지 않습니다. 덕트, 슬리브를 빼려면 \"덕트, 슬리브 제외\"로 적고, 넣으려면 이 말을 지워 주세요."]);
        assert_eq!(bad("오피스 24m x 16m 배관이랑 트레이는 안 넣어요"), ["\"배관이랑 트레이는 안 넣어요\"는 읽지 않습니다. 배관, 트레이를 빼려면 \"배관, 트레이 제외\"로 적고, 넣으려면 이 말을 지워 주세요."]);
        // systems the reader does not know
        let unknown = "어느 계통인지 알 수 없습니다. 빼려는 계통을 \"덕트 제외\"처럼 적거나 이 말을 지워 주세요.";
        for (s, p) in [
            ("오피스 24m x 16m 소화배관 필요 없음", "\"소화배관 필요 없음\"은"),
            ("오피스 24m x 16m 소화배관불필요", "\"소화배관불필요\"는"),
            ("오피스 24m x 16m 소화배관 빼지 마세요", "\"소화배관 빼지 마세요\"는"),
            ("오피스 24m x 16m 냉수배관 제외 안 돼요", "\"냉수배관 제외 안 돼요\"는"),
        ] {
            assert_eq!(bad(s), [format!("{p} 읽지 않습니다. {unknown}")], "{s}");
            let ways = reads_as_meant(s);
            assert_eq!(ways.len(), 1, "{s}");
        }
        // no system at all: as the old reader read it
        for s in ["오피스 24m x 16m 복도 필요 없음", "오피스 24m x 16m 덕트 교체 필요 없음", "오피스 24m x 16m 3개 층", "오피스 24m x 16m 3F", "오피스 24m x 16m 덕트 X", "오피스 24m x 16m 트레이 별도 발주"] {
            assert!(!full_line(s).contains("읽지 않습니다"), "{s}");
        }
    }

    /// brief3 v8: a name in quotes is a name; a company name with `불필요` is not a phrase;
    /// the JSON brief's name is not read; a name without quotes that has a phrase stops and
    /// (v8c) says to quote it, or to quote the rest and write the phrase after it.
    #[test]
    fn names_are_not_phrases() {
        for (s, name) in [
            ("오피스 24m x 16m 이름 \"필요 없음 센터\"", "필요 없음 센터"),
            ("오피스 24m x 16m 이름 \"덕트 불필요 센터\", 덕트 제외", "덕트 불필요 센터"),
            ("오피스 24m x 16m 이름 \"3개층 빌딩\"", "3개층 빌딩"),
            ("오피스 24m x 16m 이름 \"배관 빼지 마세요 타워\", 지상 2층", "배관 빼지 마세요 타워"),
            ("오피스 24m x 16m 이름 \"트레이 빼 주세요 안 되나요\"", "트레이 빼 주세요 안 되나요"),
            ("오피스 24m x 16m 이름 불필요건설 본사", "불필요건설 본사"),
            ("오피스 24m x 16m 이름 필요 없음 센터", "필요 없음 센터"),
        ] {
            assert_eq!(ok(s).brief.project_name, name, "{s}");
        }
        for s in ["오피스 24m x 16m 불필요건설 사옥", "불필요건설 오피스 24m x 16m 지상 2층", "오피스 24m x 16m 시공 불필요건설, 덕트 제외"] {
            assert!(!full_line(s).contains("읽지 않습니다"), "{s}");
        }
        for j in [r#"{"preset":"office","project_name":"덕트 불필요 3개층 센터"}"#, r#"{"project_name":"배관 빼지 마세요","levels":2}"#] {
            let r = parse_brief_text(j).unwrap_or_else(|e| panic!("{j}: {e}"));
            assert!(r.brief.project_name.contains(' ') && r.brief.include_duct && r.brief.include_pipe, "{j}");
        }
        assert_eq!(
            bad("오피스 24m x 16m 이름 덕트 불필요 센터"),
            ["\"덕트 불필요\"는 읽지 않습니다. 이름에 쓴 말이면 이름을 따옴표로 묶어 주세요: 이름 \"덕트 불필요 센터\". 덕트를 빼려면 이름을 묶고 그 뒤에 적어 주세요: 이름 \"센터\", 덕트 제외"]
        );
        assert_eq!(
            bad("오피스 24m x 16m 프로젝트명 실제는 4개층 건물"),
            ["\"4개층\"은 읽지 않습니다. 이름에 쓴 말이면 이름을 따옴표로 묶어 주세요: 프로젝트명 \"실제는 4개층 건물\". 층수를 적으려면 이름을 묶고 그 뒤에 적어 주세요: 프로젝트명 \"실제는 건물\", 지상 4층"]
        );
        // a phrase that is the whole name: the rest is the name
        assert_eq!(
            bad("오피스 24m x 16m 이름 덕트 불필요"),
            ["\"덕트 불필요\"는 읽지 않습니다. 이름에 쓴 말이면 이름을 따옴표로 묶어 주세요: 이름 \"덕트 불필요\". 덕트를 빼려면 이름을 묶고 그 뒤에 적어 주세요: 이름 \"덕트 불필요\", 덕트 제외"]
        );
        for s in ["오피스 24m x 16m 이름 덕트 불필요 센터", "오피스 24m x 16m 프로젝트명 실제는 4개층 건물, 층고 3.3m", "오피스 24m x 16m 이름 북관 트레이 빼 주지 마세요"] {
            assert_eq!(reads_as_meant(s).len(), 2, "{s}");
        }
    }

    /// brief3 v8b, v8c: a system asked in is read as before, since it is in by default,
    /// except where the use leaves it out (the remodel's trays) and the words asking end
    /// right after the system: there the sentence stops. Words that tell of trays without
    /// asking (`기존 트레이 있음`, `트레이 설치 공간 확보`) are read as before.
    #[test]
    fn asked_in_stops_only_where_the_use_leaves_it_out() {
        let remodel = "읽지 않습니다. 리모델링 용도는 트레이를 넣지 않습니다. 이 말을 지워 주세요. 넣으려면 JSON 브리프에 \"include_tray\": true를 적어 주세요.";
        for phrase in ["트레이 포함", "트레이 꼭 넣어 주세요", "트레이도 넣어 주세요", "트레이 넣어 주세요", "트레이 필요", "트레이 필요해요", "트레이 설치해 주세요", "트레이는 포함해 주세요"] {
            let p = bad(&format!("리모델링 18m x 12m {phrase}"));
            assert_eq!(p.len(), 1, "{phrase}: {p:?}");
            assert!(p[0].starts_with(&format!("\"{phrase}\"")) && p[0].ends_with(remodel), "{phrase}: {p:?}");
            // the office has trays: as before
            let s = format!("오피스 24m x 16m {phrase}");
            assert!(!full_line(&s).contains("읽지 않습니다") && ok(&s).brief.include_tray, "{s}");
        }
        for s in [
            "리모델링 18m x 12m 덕트 포함",
            "리모델링 18m x 12m 배관 꼭 넣어 주세요",
            "리모델링 18m x 12m 기존 트레이 있음",
            "리모델링 18m x 12m 트레이 있음",
            "리모델링 18m x 12m 트레이 있는 쪽 보강",
            "리모델링 18m x 12m 트레이 설치 공간 확보",
            "리모델링 18m x 12m 트레이 필요 여부 검토",
            "오피스 24m x 16m 덕트, 배관, 트레이 모두 포함해 주세요",
            "오피스 24m x 16m 덕트는 넣고 배관 제외",
        ] {
            assert!(!full_line(s).contains("읽지 않습니다"), "{s}");
        }
        for (s, phrase) in [
            ("오피스 24m x 16m 기존 덕트 삭제 후 신설", "덕트 삭제"),
            ("오피스 24m x 16m 배관 제거 구간", "배관 제거"),
            ("오피스 24m x 16m 기존 트레이 철거", "트레이 철거"),
        ] {
            let p = bad(s);
            assert_eq!(p.len(), 1, "{s}: {p:?}");
            assert!(p[0].starts_with(&format!("\"{phrase}\"")) && p[0].contains("제외\"로 적고, 넣으려면 이 말을 지워 주세요."), "{s}: {p:?}");
            reads_as_meant(s);
        }
        // the owner's four sentences
        for (s, want) in [
            ("사무실 28m x 18m 트레이 없음", "\"트레이 없음\"은 읽지 않습니다. 트레이를 빼려면 \"트레이 제외\"로 적고, 넣으려면 이 말을 지워 주세요."),
            ("사무실 28m x 18m 덕트 빼 주세요", "\"덕트 빼 주세요\"는 읽지 않습니다. 덕트를 빼려면 \"덕트 제외\"로 적고, 넣으려면 이 말을 지워 주세요."),
            ("사무실 28m x 18m 덕트는 뺄게요", "\"덕트는 뺄게요\"는 읽지 않습니다. 덕트를 빼려면 \"덕트 제외\"로 적고, 넣으려면 이 말을 지워 주세요."),
            ("사무실 28m x 18m 배관 생략", "\"배관 생략\"은 읽지 않습니다. 배관을 빼려면 \"배관 제외\"로 적고, 넣으려면 이 말을 지워 주세요."),
        ] {
            assert_eq!(bad(s), [want], "{s}");
            reads_as_meant(s);
        }
    }

    #[test]
    fn ambiguous_sentences_are_refused() {
        assert!(bad("8x6").iter().any(|p| p.contains("알 수 없음")));
        assert!(bad("3층에 배치").iter().any(|p| p.contains("`3층`") && p.contains("층 위치")));
        assert!(bad("병동 데이터센터").iter().any(|p| p.contains("용도 낱말이 2가지")));
        assert!(bad("cfm 800 cmh 900").iter().any(|p| p.contains("함께")));
    }

    #[test]
    fn sentence_leftovers_are_kept_not_guessed() {
        let r = ok("오피스 24m x 16m 창가 쪽 회의실");
        assert_eq!(r.unparsed, vec!["창가 쪽 회의실".to_string()]);
        // full-width digits, a multiplication sign and a thousands comma
        let r = ok("오피스 ２４m × 16m, 복도 2,400");
        assert_eq!((r.brief.width_mm, r.brief.depth_mm, r.brief.corridor_mm), (24_000.0, 16_000.0, 2_400.0));
    }

    #[test]
    fn json_problems_are_reported_all_at_once() {
        let p = bad(r#"{"widht_mm":1}"#);
        assert_eq!(p.len(), 1);
        assert!(p[0].contains("widht_mm") && p[0].contains("width_mm"), "{}", p[0]);
        let p = bad(r#"{"width_mm":1000,"levels":0}"#);
        assert_eq!(p.len(), 2, "{p:?}");
        let p = bad(r#"{"preset":"hospital"}"#);
        assert!(p[0].contains("office, cleanroom, remodel, datacenter, ward"), "{}", p[0]);
        let p = bad(r#"{"cmh_per_terminal":"abc","rooms_x":-1}"#);
        assert_eq!(p.len(), 2, "{p:?}");
        let p = bad("{\n  \"width_mm\": 24000,\n  oops\n}");
        assert!(p[0].contains("줄 3"), "{}", p[0]);
        assert!(bad("[1, 2]")[0].contains("객체"));
        assert!(bad("\"office\"")[0].contains("객체"));
        assert!(bad("   ")[0].contains("비어"));
        assert!(bad(r#"{"cfm_per_terminal":800,"cmh_per_terminal":900}"#)[0].contains("함께"));
        assert!(bad(r#"{"rooms_y":1,"corridor_mm":2000}"#)[0].contains("rooms_y=1"));
        assert!(bad(r#"{"raster_png_path":"a.png"}"#)[0].contains("PNG"));
    }

    #[test]
    fn nulls_budget_and_old_airflow_key() {
        let r = ok(r#"{"width_mm":null,"budget_krw":null}"#);
        assert_eq!(r.brief.width_mm, 24_000.0);
        assert_eq!(r.brief.budget_krw, None);
        let r = ok(r#"{"cfm_per_terminal":800}"#);
        assert!((r.brief.cmh_per_terminal - 1_359.2).abs() < 0.05);
        let r = ok(r#"{"preset":"datacenter","base":"new"}"#);
        assert_eq!(r.preset, Some(BriefPreset::DataCenterN1));
        assert_eq!(r.base, Some(BriefBase::New));
        assert_eq!(r.brief.budget_krw, Some(450_000_000.0));
    }

    #[test]
    fn bytes_keep_utf8_with_bom_and_refuse_utf16() {
        let mut b = vec![0xEF, 0xBB, 0xBF];
        b.extend_from_slice(b"{}");
        assert_eq!(parse_brief_bytes(&b).expect("bom").brief, BimProgramBrief::default());
        let u16: Vec<u8> = [0xFF, 0xFE, b'{', 0, b'}', 0].to_vec();
        assert!(parse_brief_bytes(&u16).unwrap_err().problems[0].contains("UTF-16"));
        let u16_nobom: Vec<u8> = [b'{', 0, b'}', 0].to_vec();
        assert!(parse_brief_bytes(&u16_nobom).unwrap_err().problems[0].contains("UTF-16"));
        assert!(parse_brief_bytes(&[b'{', 0xC3, b'}']).unwrap_err().problems[0].contains("UTF-8"));
    }

    /// 1.4: a floor the eight AHU zones cannot serve is an input error that says the
    /// limit, the current values and what to change.
    #[test]
    fn zone_limit_is_an_input_error() {
        let p = bad(r#"{"preset":"cleanroom","width_mm":80000,"depth_mm":50000}"#);
        assert_eq!(p.len(), 1, "{p:?}");
        assert!(p[0].contains("18000 CMH") && p[0].contains("80000") && p[0].contains("바꿔 볼 값"), "{}", p[0]);
        let p = bad(r#"{"width_mm":200000,"depth_mm":60000,"rooms_x":10,"rooms_y":4}"#);
        assert!(!p.is_empty());
    }
}
