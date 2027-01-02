//! Autonomous multi-CLI BIM design studio:
//! - Multi-input program brief (`BimProgramBrief`) & presets
//! - 4 deterministic high-level BIM macros (`macro_zone_floor`, `macro_auto_terminals`,
//!   `macro_auto_mep_system`, `macro_auto_sleeves`)
//! - 3-CLI adversarial draft / gate / repair / visual-audit state machine with
//!   dry-run + score-regression rollback guard and offline rule-based fallback
//! - Standard 9-file BIM delivery package & headless CLI entry point
//! - In-app egui studio window (`show_window`)
//!
//! Works on both desktop and `wasm32` (`std::fs`, `std::thread`, CLI execution,
//! and disk writes are gated with `#[cfg(not(target_arch = "wasm32"))]`).

use crate::aicli::{self,CliCancelHandle,ReadyCli,CliKind};
mod repair;
use crate::autoroute;
use crate::bimcheck::{
    evaluate_gates, format_run_report_md, BimCheckConfig, BimScorecard,
    GateInput, Verdict,
};
pub use crate::bimcheck::PipelineIssue;
use crate::brief::ResolvedBrief;
use crate::fabspool;
use crate::floorplan;
use crate::i18n::t;
use crate::kestimate;
use crate::mepeng;
use crate::model::{
    p2, DuctSys, EquipType, Kind, PipeSys, Project, P2,
};
use crate::openbim;
use crate::pdfplot;
use crate::planscript;
use crate::stepout;
use crate::theme;
use crate::ziputil;
use eframe::egui::{self, Color32, RichText};
use serde::{Deserialize, Serialize};
use std::io::Cursor;

// ---------------------------------------------------------------------------
// 1. Multi-input Program Brief & Presets (Phase 2)
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum BriefPreset {
    OfficeStandard,
    PlantCleanroom,
    RemodelUnderlay,
    DataCenterN1,
    HospitalClean,
}

impl BriefPreset {
    pub const ALL: [BriefPreset; 5] = [
        BriefPreset::OfficeStandard,
        BriefPreset::PlantCleanroom,
        BriefPreset::RemodelUnderlay,
        BriefPreset::DataCenterN1,
        BriefPreset::HospitalClean,
    ];

    pub fn label(self) -> &'static str {
        match self {
            BriefPreset::OfficeStandard => t("오피스", "Office"),
            BriefPreset::PlantCleanroom => t("클린룸", "Cleanroom"),
            BriefPreset::RemodelUnderlay => t("리모델링", "Remodel"),
            BriefPreset::DataCenterN1 => t("데이터센터(서버실)", "Data Center (server rooms)"),
            BriefPreset::HospitalClean => t("병동", "Ward"),
        }
    }
}

/// A plan box an automatic design keeps clear of, from the floor of its level to the
/// floor of the next.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ExternalObstacle {
    pub level: usize,
    pub cx: f32,
    pub cy: f32,
    pub hw: f32,
    pub hd: f32,
}

/// Structured multi-input BIM program brief. Read only through `crate::brief`
/// (no `Deserialize`, so nothing reads a brief past its checks).
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct BimProgramBrief {
    #[serde(flatten)]
    pub engineering: crate::engineering::Inputs,
    pub project_name: String,
    pub natural_text: String,
    pub level: usize,
    pub width_mm: f32,
    pub depth_mm: f32,
    pub floor_height_mm: f32,
    pub rooms_x: usize,
    pub rooms_y: usize,
    pub corridor_mm: f32,
    pub terminal_spacing_mm: f32,
    /// Airflow of one diffuser (CMH). A brief's `cfm_per_terminal` is converted
    /// (x 1.699011) by `crate::brief`.
    pub cmh_per_terminal: f32,
    /// What the rooms are used for: office, cleanroom, datacenter or ward.
    pub room_usage: crate::floorplan::RoomUsage,
    pub include_duct: bool,
    pub include_pipe: bool,
    pub include_tray: bool,
    pub include_sleeves: bool,
    pub budget_krw: Option<f64>,
    pub target_score: f32,
    /// Fire water supply pressure at the riser (MPa) for the NFPC 103 check; `None` uses
    /// the check's default and says so.
    pub fire_supply_mpa: Option<f32>,
    /// Optional DWG/DXF underlay path to reference during ingest.
    pub underlay_path: Option<String>,
    /// Raster PNG reference: refused by `crate::brief` (not supported).
    pub raster_png_path: Option<String>,
    /// Optional IFC4 / NWD reference path for obstacle AABB extraction.
    pub ref_ifc_path: Option<String>,
    /// Pre-parsed external obstacle AABBs (from IFC4/NWD/revdiff).
    pub external_obstacles: Vec<ExternalObstacle>,
    /// Number of stories to synthesize (default 1).
    pub levels: usize,
    /// Optional external tie-in points to route automatically.
    pub tie_ins: Vec<autoroute::TieInPoint>,
    /// Optional 3D reference obstacles `([min_x, min_y, min_z], [max_x, max_y, max_z])`,
    /// absolute heights.
    pub ref_obstacles: Vec<([f32; 3], [f32; 3])>,
    /// Ceilings (`IFCCOVERING`) of the reference IFC (brief-13): they block horizontal
    /// ducts and pipes only; vertical links and fixtures pass through. Read from the
    /// file, not a brief key, so it is not written out.
    #[serde(skip)]
    pub ref_coverings: Vec<([f32; 3], [f32; 3])>,
    /// 2d 4.2: the floor kinds among `ref_obstacles` (slabs, flooring): risers pass
    /// them, and what stands on the floor of a storey whose floor they are is noted only.
    #[serde(skip)]
    pub ref_slabs: Vec<([f32; 3], [f32; 3])>,
}

impl Default for BimProgramBrief {
    fn default() -> Self {
        Self::from_preset(BriefPreset::OfficeStandard)
    }
}

impl BimProgramBrief {
    pub fn from_preset(preset: BriefPreset) -> Self {
        match preset {
            BriefPreset::OfficeStandard => Self {
                project_name: "Office-L1-MEP".to_string(),
                natural_text: "오피스 기준층 24m x 16m, 3x2 실, 복도 2400mm, 덕트/배관/트레이와 관통 슬리브".to_string(),
                level: 0,
                width_mm: 24_000.0,
                depth_mm: 16_000.0,
                floor_height_mm: 3_900.0,
                rooms_x: 3,
                rooms_y: 2,
                corridor_mm: 2_400.0,
                terminal_spacing_mm: 4_000.0,
                cmh_per_terminal: 550.0,
                room_usage: crate::floorplan::RoomUsage::Office,
                include_duct: true,
                include_pipe: true,
                include_tray: true,
                include_sleeves: true,
                budget_krw: Some(250_000_000.0),
                target_score: 90.0,
                fire_supply_mpa: None,
                engineering: Default::default(),
                underlay_path: None,
                raster_png_path: None,
                ref_ifc_path: None,
                external_obstacles: Vec::new(),
                levels: 1,
                tie_ins: Vec::new(),
                ref_obstacles: Vec::new(),
                ref_coverings: Vec::new(),
                ref_slabs: Vec::new(),
            },
            BriefPreset::PlantCleanroom => Self {
                project_name: "Plant-Cleanroom-L1".to_string(),
                natural_text: "클린룸 30m x 20m, 4x2 실, 디퓨저 3000mm 간격, 덕트/배관/트레이와 관통 슬리브".to_string(),
                level: 0,
                width_mm: 30_000.0,
                depth_mm: 20_000.0,
                floor_height_mm: 4_800.0,
                rooms_x: 4,
                rooms_y: 2,
                corridor_mm: 3_000.0,
                terminal_spacing_mm: 3_000.0,
                cmh_per_terminal: 900.0,
                room_usage: crate::floorplan::RoomUsage::Cleanroom,
                include_duct: true,
                include_pipe: true,
                include_tray: true,
                include_sleeves: true,
                budget_krw: Some(650_000_000.0),
                target_score: 90.0,
                fire_supply_mpa: None,
                engineering: Default::default(),
                underlay_path: None,
                raster_png_path: None,
                ref_ifc_path: None,
                external_obstacles: Vec::new(),
                levels: 1,
                tie_ins: Vec::new(),
                ref_obstacles: Vec::new(),
                ref_coverings: Vec::new(),
                ref_slabs: Vec::new(),
            },
            BriefPreset::RemodelUnderlay => Self {
                project_name: "Remodel-Underlay-L1".to_string(),
                natural_text: "리모델링 18m x 12m, 2x2 실, 덕트/배관과 관통 슬리브 (트레이 제외)".to_string(),
                level: 0,
                width_mm: 18_000.0,
                depth_mm: 12_000.0,
                floor_height_mm: 3_600.0,
                rooms_x: 2,
                rooms_y: 2,
                corridor_mm: 2_000.0,
                terminal_spacing_mm: 3_500.0,
                cmh_per_terminal: 450.0,
                room_usage: crate::floorplan::RoomUsage::Office,
                include_duct: true,
                include_pipe: true,
                include_tray: false,
                include_sleeves: true,
                budget_krw: Some(150_000_000.0),
                target_score: 90.0,
                fire_supply_mpa: None,
                engineering: Default::default(),
                underlay_path: None,
                raster_png_path: None,
                ref_ifc_path: None,
                external_obstacles: Vec::new(),
                levels: 1,
                tie_ins: Vec::new(),
                ref_obstacles: Vec::new(),
                ref_coverings: Vec::new(),
                ref_slabs: Vec::new(),
            },
            BriefPreset::DataCenterN1 => Self {
                project_name: "DataCenter-MEP".to_string(),
                natural_text: "데이터센터(서버실) 30m x 18m, 3x2 서버실, 덕트/냉수 배관/트레이와 관통 슬리브".to_string(),
                level: 0,
                width_mm: 30_000.0,
                depth_mm: 18_000.0,
                floor_height_mm: 4_500.0,
                rooms_x: 3,
                rooms_y: 2,
                corridor_mm: 2_600.0,
                terminal_spacing_mm: 3_600.0,
                cmh_per_terminal: 650.0,
                room_usage: crate::floorplan::RoomUsage::Datacenter,
                include_duct: true,
                include_pipe: true,
                include_tray: true,
                include_sleeves: true,
                budget_krw: Some(450_000_000.0),
                target_score: 95.0,
                fire_supply_mpa: None,
                engineering: Default::default(),
                underlay_path: None,
                raster_png_path: None,
                ref_ifc_path: None,
                external_obstacles: Vec::new(),
                levels: 1,
                tie_ins: Vec::new(),
                ref_obstacles: Vec::new(),
                ref_coverings: Vec::new(),
                ref_slabs: Vec::new(),
            },
            BriefPreset::HospitalClean => Self {
                project_name: "Hospital-Clean-Ward".to_string(),
                natural_text: "병동 24m x 16m, 3x2 병실, 덕트/배관/트레이와 관통 슬리브".to_string(),
                level: 0,
                width_mm: 24_000.0,
                depth_mm: 16_000.0,
                floor_height_mm: 4_000.0,
                rooms_x: 3,
                rooms_y: 2,
                corridor_mm: 2_400.0,
                terminal_spacing_mm: 3_400.0,
                cmh_per_terminal: 550.0,
                room_usage: crate::floorplan::RoomUsage::Ward,
                include_duct: true,
                include_pipe: true,
                include_tray: true,
                include_sleeves: true,
                budget_krw: Some(320_000_000.0),
                target_score: 95.0,
                fire_supply_mpa: None,
                engineering: Default::default(),
                underlay_path: None,
                raster_png_path: None,
                ref_ifc_path: None,
                external_obstacles: Vec::new(),
                levels: 1,
                tie_ins: Vec::new(),
                ref_obstacles: Vec::new(),
                ref_coverings: Vec::new(),
                ref_slabs: Vec::new(),
            },
        }
    }

    pub fn to_json_pretty(&self) -> Result<String, String> {
        serde_json::to_string_pretty(self).map_err(|e| format!("JSON 직렬화 실패: {e}"))
    }

}

/// 1 CFM in CMH.
pub const CFM_TO_CMH: f64 = 1.699011;

/// Default airflow per diffuser when a command gives none (CMH).
pub const DEFAULT_CMH_PER_TERMINAL: f32 = 250.0;

/// Airflow per diffuser from a command's `cmh=` or `cfm=` value.
/// `cfm` is converted to CMH; giving both is an error, giving neither
/// uses [`DEFAULT_CMH_PER_TERMINAL`].
pub fn terminal_cmh(cmh: Option<f32>, cfm: Option<f32>) -> Result<f32, String> {
    match (cmh, cfm) {
        (Some(_), Some(_)) => Err("cmh와 cfm을 함께 줄 수 없습니다. 하나만 주세요.".to_string()),
        (Some(q), None) => Ok(q),
        (None, Some(c)) => Ok((c as f64 * CFM_TO_CMH) as f32),
        (None, None) => Ok(DEFAULT_CMH_PER_TERMINAL),
    }
}

// ---------------------------------------------------------------------------
// 2. Deterministic High-Level BIM Macros (Phase 2)
// ---------------------------------------------------------------------------

/// An equipment name from the storey's number (`storey_tag`: "AHU-L201", "EP-LB101"),
/// with the next free sequence number when another storey has the same number; and
/// the matching mark ("AHU-201").
fn storey_equip_name(proj: &Project, level: usize, prefix: &str) -> (String, String) {
    let tag = proj.storey_tag(level);
    let taken = |n: &str| proj.elements.iter().any(|e| matches!(&e.kind, Kind::Equip { name, .. } | Kind::Panel { name, .. } if name == n));
    let k = (1..).find(|k| !taken(&format!("{prefix}-L{tag}{k:02}"))).unwrap_or(1);
    (format!("{prefix}-L{tag}{k:02}"), format!("{prefix}-{tag}{k:02}"))
}

fn ensure_level(proj: &mut Project, level: usize, floor_height_mm: f32) {
    // mcp-9: stacked on the top storey, whatever the heights below; 2c 2.3: named on
    while proj.levels.len() <= level {
        let name = proj.next_level_name();
        proj.push_level(name, floor_height_mm);
    }
}

/// Macro 1: exterior walls, room rows on both sides of each corridor, partitions,
/// doors, perimeter columns and rooms named by use (`floorplan::plan_level`, walls and
/// rooms only: no mechanical room). Sizes outside the allowed ranges are errors.
/// A command's result: what it made, skipped or found, and whether that is a problem
/// (shown in the warning colour). Each command sets the flag itself (3).
#[derive(Clone, Debug, PartialEq)]
pub struct CmdOut {
    pub text: String,
    pub warn: bool,
}

impl CmdOut {
    pub fn new(text: String, warn: bool) -> Self {
        Self { text, warn }
    }
}

impl std::ops::Deref for CmdOut {
    type Target = str;
    fn deref(&self) -> &str {
        &self.text
    }
}

impl std::fmt::Display for CmdOut {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.text)
    }
}

pub fn macro_zone_floor(
    proj: &mut Project,
    level: usize,
    width_mm: f32,
    depth_mm: f32,
    rooms_x: usize,
    rooms_y: usize,
    corridor_mm: f32,
) -> Result<CmdOut, String> {
    let wall_h = proj.levels.get(level).map(|l| l.height).unwrap_or(3900.0);
    let spec = floorplan::LevelSpec {
        engineering: Default::default(),
        width_mm,
        depth_mm,
        height_mm: wall_h,
        rooms_x,
        rooms_y,
        corridor_mm,
        spacing_mm: 4000.0,
        cmh_per_terminal: 550.0,
        usage: floorplan::RoomUsage::Office,
        services: false,
        include_duct: false,
        include_pipe: false,
    };
    let plan = floorplan::plan_level(&spec).map_err(|e| e.join("; "))?;
    ensure_level(proj, level, wall_h);
    let placed = floorplan::apply_level_plan(proj, level, &plan);
    let mut msg = format!(
        "zone_floor {}: {:.0}x{:.0}mm, {}x{} 구획, 요소 {}개 생성",
        proj.level_name(level),
        width_mm,
        depth_mm,
        rooms_x,
        rooms_y,
        placed.count()
    );
    for n in &plan.notes {
        msg.push_str(&format!(", {n}"));
    }
    if !plan.issues.is_empty() {
        msg.push_str(&format!("; 문제: {}", plan.issues.iter().map(|i| i.message.as_str()).collect::<Vec<_>>().join("; ")));
    }
    Ok(CmdOut::new(msg, !plan.issues.is_empty()))
}

/// The rooms of a level as layout rooms (use from the name, corridor = a lobby/corridor
/// room, mechanical = a mechanical room), with their required air for a storey `h` high.
fn plan_rooms_of_level(proj: &Project, level: usize, _h: f32) -> Vec<floorplan::PlanRoom> {
    let loads: std::collections::HashMap<_,_>=crate::hvacload::room_airflow_rows(proj).into_iter().map(|r|(r.room_id,r)).collect();
    proj.elements
        .iter()
        .filter(|e| e.level == level)
        .filter_map(|e| match &e.kind {
            Kind::Room { a, b, name, .. } => {
                let (lo, hi) = (p2(a.x.min(b.x), a.y.min(b.y)), p2(a.x.max(b.x), a.y.max(b.y)));
                let load=loads.get(&e.id)?;
                let usage=load.usage;
                Some(floorplan::PlanRoom {
                    a: lo,
                    b: hi,
                    name: name.clone(),
                    usage,
                    mech: usage == crate::hvacload::RoomUsageKind::Mechanical,
                    corridor: usage == crate::hvacload::RoomUsageKind::Lobby,
                    required_cmh: load.supply_cmh,
                    chw_lpm: load.chilled_water_lpm,
                })
            }
            _ => None,
        })
        .collect()
}

/// Supply airflow of a level (CMH), the largest diffuser airflow on it, and the number of
/// air sources (AHU/FCU/custom units).
fn level_air(proj: &Project, level: usize) -> (f32, f32, usize) {
    let mut total = 0.0f32;
    let mut each = 0.0f32;
    let mut sources = 0usize;
    for e in proj.elements.iter().filter(|e| e.level == level) {
        match &e.kind {
            Kind::Terminal { flow, sys: DuctSys::Supply, .. } => {
                total += *flow;
                each = each.max(*flow);
            }
            Kind::Equip { et, .. } if matches!(et, EquipType::Ahu | EquipType::Fcu | EquipType::Custom(_)) => sources += 1,
            _ => {}
        }
    }
    (total, each, sources)
}

/// Highest diffuser, head or light face on the level (the fixture height services stack
/// over), if it has any.
pub fn fixture_height(proj: &Project, level: usize) -> Option<f32> {
    proj.elements
        .iter()
        .filter(|e| e.level == level)
        .filter_map(|e| match &e.kind {
            Kind::Terminal { z, .. } | Kind::Sprinkler { z, .. } | Kind::Light { z, .. } => Some(*z),
            _ => None,
        })
        .reduce(f32::max)
}

/// The one place service heights come from (1.6): the level's air gives the duct size,
/// the fixtures already there give the height they stack over (else the ceiling the air
/// allows, never under 2400 mm or storey - 300).
pub fn level_heights(proj: &Project, level: usize) -> floorplan::StackedHeights {
    let h = proj.levels.get(level).map_or(3900.0, |l| l.height);
    let (total, each, sources) = level_air(proj, level);
    let base = heights_for_air(h, total, each, sources);
    let c = fixture_height(proj, level).unwrap_or_else(|| base.ceiling.max(2400.0f32.min(h - 300.0)));
    floorplan::stack_heights(h, c, base.h0, if total > 0.0 { base.hd } else { 0.0 })
}

/// Heights for a level whose supply air is `total` CMH in diffusers of `each` CMH: the
/// air split over `sources` AHUs, or over as many 18,000 CMH zones as it needs.
fn heights_for_air(h: f32, total: f32, each: f32, sources: usize) -> floorplan::Heights {
    let n = sources.max((total / floorplan::ZONE_MAX_CMH - 1e-3).ceil().max(1.0) as usize);
    let share = (total / n as f32).min(floorplan::ZONE_MAX_CMH);
    floorplan::choose_heights(h, &[share], each)
}

/// Macro 2: in every room on `level`, sprinkler heads on a grid no coarser than 2970 mm,
/// diffusers (`cmh_per_terminal` CMH each) for the room's required air (none in a
/// mechanical room) moved off the heads and the fire pipes already on the level, and one
/// light per diffuser. Each room is done on its own: a kind the room already has is kept
/// and none of it is added; a room whose diffusers cannot be placed is named with the
/// reason and the other rooms are still done (heads are placed either way). Where the
/// grid would need cells under 1200 mm, the most diffusers that keep 1200 mm are placed
/// and the shortfall is reported. Heights come from each AHU's share of the air (at most
/// 18,000 CMH); fixtures never hang below 2400 mm (storey - 300 on a low storey).
/// A level without rooms is an error.
pub fn macro_auto_terminals(
    proj: &mut Project,
    level: usize,
    spacing_mm: f32,
    cmh_per_terminal: f32,
) -> Result<CmdOut, String> {
    if spacing_mm < 1000.0 {
        return Err("터미널 간격은 최소 1000mm 이상이어야 합니다.".to_string());
    }
    if !(cmh_per_terminal.is_finite() && cmh_per_terminal > 0.0) {
        return Err(format!("디퓨저 풍량 {cmh_per_terminal} CMH: 0보다 커야 합니다."));
    }
    let h = proj.levels.get(level).map(|l| l.height).unwrap_or(3900.0);
    let rooms = plan_rooms_of_level(proj, level, h);
    if rooms.is_empty() {
        return Err(format!("auto_terminals {}: 실(Room)이 없어 디퓨저/헤드/조명을 놓을 수 없습니다.", proj.level_name(level)));
    }
    let inside = |p: P2, r: &floorplan::PlanRoom| p.x >= r.a.x && p.x <= r.b.x && p.y >= r.a.y && p.y <= r.b.y;
    // the plan step (1.1): heads first, the fire pipes AUTO_MEP_SYSTEM would route to them
    // (on a copy, from the assumed riser when there is none), and the diffusers and lights
    // placed clear of those pipes
    let fire = {
        let mut sim = proj.clone();
        let c0 = level_heights(proj, level).hs.ceiling;
        for r in &rooms {
            let has = |f: &dyn Fn(&Kind) -> bool| proj.elements.iter().any(|e| e.level == level && f(&e.kind) && match &e.kind {
                Kind::Sprinkler { p, .. } | Kind::Terminal { p, .. } => inside(*p, r),
                _ => false,
            });
            let f = floorplan::room_fixtures(r, &floorplan::FixtureOpts { cmh_each: cmh_per_terminal, spacing: spacing_mm, fire: &[], cap_cells: true, heads: None, diffusers: None });
            if !has(&|k| matches!(k, Kind::Sprinkler { .. })) {
                for &p in &f.heads {
                    sim.add(level, Kind::Sprinkler { p, z: c0 });
                }
            }
            // first-pass diffusers, so the assumed AHU gets the size it will have
            if !has(&|k| matches!(k, Kind::Terminal { sys: DuctSys::Supply, .. })) {
                for &p in &f.diffusers {
                    sim.add(level, Kind::Terminal { p, size: 600.0, z: c0, flow: cmh_per_terminal, sys: DuctSys::Supply });
                }
            }
        }
        let _ = macro_auto_mep_system(&mut sim, level, false, true, false);
        // the fire pipes, and the columns, AHU and panel (assumed ones included) the
        // diffusers and lights keep off (1.4)
        let mut lines = floorplan::level_fire_lines(&sim, level);
        lines.extend(floorplan::keep_out_lines(&sim, level));
        lines
    };
    let mut plans = Vec::new();
    let mut issues = Vec::new();
    let mut skipped = [0usize; 3];
    let (mut total_cmh, old_each, sources) = level_air(proj, level);
    for r in &rooms {
        let pick = |f: &dyn Fn(&Kind) -> Option<P2>| -> Vec<P2> {
            proj.elements.iter().filter(|e| e.level == level).filter_map(|e| f(&e.kind)).filter(|p| inside(*p, r)).collect()
        };
        // only supply diffusers count: a room with return or exhaust grilles still gets
        // its supply (3, commands-14)
        let old_d = pick(&|k| match k {
            Kind::Terminal { p, sys: DuctSys::Supply, .. } => Some(*p),
            _ => None,
        });
        let old_q: f32 = proj
            .elements
            .iter()
            .filter(|e| e.level == level)
            .filter_map(|e| match &e.kind {
                Kind::Terminal { p, flow, sys: DuctSys::Supply, .. } if inside(*p, r) => Some(*flow),
                _ => None,
            })
            .sum();
        if !old_d.is_empty() && old_q + 0.5 < r.required_cmh {
            issues.push(format!("{}: 필요 {:.0}, 설치 {:.0} CMH", r.name, r.required_cmh, old_q));
        }
        let old_h = pick(&|k| match k {
            Kind::Sprinkler { p, .. } => Some(*p),
            _ => None,
        });
        let has_l = !pick(&|k| match k {
            Kind::Light { p, .. } => Some(*p),
            _ => None,
        })
        .is_empty();
        let (has_d, has_h) = (!old_d.is_empty(), !old_h.is_empty());
        let f = floorplan::room_fixtures(
            r,
            &floorplan::FixtureOpts {
                cmh_each: cmh_per_terminal,
                spacing: spacing_mm,
                fire: &fire,
                cap_cells: true,
                heads: has_h.then_some(old_h.as_slice()),
                diffusers: has_d.then_some(old_d.as_slice()),
            },
        );
        issues.extend(f.issues.iter().map(|i| i.message.clone()));
        skipped[0] += usize::from(has_d);
        skipped[1] += usize::from(has_h);
        skipped[2] += usize::from(has_l);
        total_cmh += f.diffusers.len() as f32 * cmh_per_terminal;
        plans.push((f, has_l));
    }
    let hs = heights_for_air(h, total_cmh, cmh_per_terminal.max(old_each), sources);
    let lowest = 2400.0f32.min(h - 300.0);
    let c = hs.ceiling.max(lowest);
    if hs.ceiling < lowest - 0.5 {
        issues.push(format!(
            "덕트 공간 부족: 기구를 {lowest:.0} mm에 달면 천장 위 {:.0} mm가 남지만 필요한 높이는 {:.0} mm (덕트 {:.0} mm)",
            h - lowest,
            h - hs.ceiling,
            hs.hd
        ));
    }
    let (mut nd, mut ns, mut nl) = (0usize, 0usize, 0usize);
    let mut new_lights = std::collections::BTreeSet::new();
    for (f, has_l) in plans {
        for &p in &f.diffusers {
            proj.add(level, Kind::Terminal { p, size: 600.0, z: c, flow: cmh_per_terminal, sys: DuctSys::Supply });
            nd += 1;
        }
        for &p in &f.heads {
            proj.add(level, Kind::Sprinkler { p, z: c });
            ns += 1;
        }
        if !has_l {
            for (p, s) in f.lights.iter().map(|p| (*p, 600.0)).chain(f.small_lights.iter().map(|p| (*p, 300.0))) {
                new_lights.insert(proj.add(level, Kind::Light { p, w: s, d: s, z: c, rot: 0.0 }));
                nl += 1;
            }
        }
    }
    // the plan step (1.1): the routes AUTO_MEP_SYSTEM would make, on a copy (with its
    // assumed sources), and the new lights moved off the drops they would block
    let settled = floorplan::settle_fixtures(proj, level, &rooms, &new_lights, &mut |sim: &mut Project| {
        let _ = macro_auto_mep_system(sim, level, true, true, true);
    });
    issues.extend(settled.issues.iter().map(|i| i.message.clone()));
    let mut msg = format!("auto_terminals {}: 디퓨저 {}개, 스프링클러 {}개, 조명 {}개 배치, 기구 높이 {:.0} mm", proj.level_name(level), nd, ns, nl, c);
    if settled.moved > 0 {
        msg.push_str(&format!(", 덕트와 배관 경로를 미리 계산해 옮긴 조명 {}개", settled.moved));
    }
    if skipped.iter().any(|&n| n > 0) {
        msg.push_str(&format!(
            " (이미 있어 건너뛴 실: 디퓨저 {}곳, 헤드 {}곳, 조명 {}곳)",
            skipped[0], skipped[1], skipped[2]
        ));
    }
    if hs.ceiling >= lowest - 0.5 {
        for i in floorplan::ceiling_issues(&hs) {
            issues.push(i.message);
        }
    }
    let warn = !issues.is_empty();
    if warn {
        msg.push_str(&format!("; 문제: {}", issues.join("; ")));
    }
    Ok(CmdOut::new(msg, warn))
}

/// Make the AHU, panel and fire riser a level's routes start from when there are none,
/// at assumed places next to the lowest room (the same offsets as a mechanical room).
fn ensure_mep_sources(proj: &mut Project, level: usize, include_pipe: bool) -> Vec<String> {
    let mut notes = Vec::new();
    let h = proj.levels.get(level).map(|l| l.height).unwrap_or(3900.0);
    let rooms = plan_rooms_of_level(proj, level, h);
    let (x0, y0, rd) = rooms
        .iter()
        .min_by(|p, q| (p.a.y, p.a.x).partial_cmp(&(q.a.y, q.a.x)).unwrap_or(std::cmp::Ordering::Equal))
        .map_or((0.0, 0.0, 6800.0), |r| (r.a.x, r.a.y, r.d()));
    let cmh: f32 = proj
        .elements
        .iter()
        .filter(|e| e.level == level)
        .filter_map(|e| match &e.kind {
            Kind::Terminal { flow, sys: DuctSys::Supply, .. } => Some(*flow),
            _ => None,
        })
        .sum();
    let has_source = proj.elements.iter().any(|e| {
        e.level == level && matches!(&e.kind, Kind::Equip { et, .. } if matches!(et, EquipType::Ahu | EquipType::Fcu | EquipType::Custom(_)))
    });
    if !has_source {
        let chw: f32 = rooms.iter().filter(|r| !r.mech).map(|r| r.chw_lpm).sum();
        let depth = (((cmh / 9000.0 / 1.2) * 1000.0 / 50.0).ceil() * 50.0).clamp(900.0, 3000.0);
        // 2c: named by the storey's number like the rooms, never twice in the model
        let (name, mark) = storey_equip_name(proj, level, "AHU");
        let id = proj.add(level, Kind::Equip { p: p2(x0 + 2000.0, y0 + 2200.0), w: 2600.0, d: depth, h: 1600.0, rot: 0.0, et: EquipType::Ahu, name });
        if let Some(e) = proj.get_mut(id) {
            e.mark = mark;
            e.note = format!("가정 위치 CHW={chw:.1}LPM");
        }
        notes.push(format!("AHU #{id} 가정 위치"));
    }
    if !proj.elements.iter().any(|e| e.level == level && matches!(e.kind, Kind::Panel { .. })) {
        let (name, _) = storey_equip_name(proj, level, "EP");
        let id = proj.add(level, Kind::Panel { p: p2(x0 + 3750.0, y0 + rd - 1800.0), w: 250.0, d: 600.0, h: 1800.0, rot: 0.0, name });
        if let Some(e) = proj.get_mut(id) {
            e.note = "가정 위치".to_string();
        }
        notes.push(format!("분전반 #{id} 가정 위치"));
    }
    if include_pipe && !proj.elements.iter().any(|e| e.level == level && matches!(e.kind, Kind::Pipe { sys: PipeSys::Fire, .. })) {
        let heads = proj.elements.iter().filter(|e| e.level == level && matches!(e.kind, Kind::Sprinkler { .. })).count();
        if heads > 0 {
            let (total, each, sources) = level_air(proj, level);
            let hs = heights_for_air(h, total, each, sources);
            let spec = mepeng::RiserSpec {
                kind: mepeng::RiserKind::Pipe(PipeSys::Fire),
                x: x0 + 500.0,
                y: y0 + rd - 600.0,
                z_by_level: vec![hs.fire],
                size_by_level: vec![(crate::nfpc::nfpc103_recommended_dn_for_heads(heads), 0.0)],
                dir: p2(-1.0, 0.0),
                levels: vec![level],
                tag: vec![format!("HEADS={heads} 가정 위치")],
            };
            let ids = mepeng::create_riser_stubs(proj, &spec);
            notes.push(format!("소화 입상 {}개 가정 위치", ids.len()));
        }
    }
    notes
}

/// Macro 3: route ducts, fire pipes, chilled water (when the level has chilled water
/// riser stubs) and cable trays with the `autoroute` level routers. Missing AHU, panel or
/// fire riser are made at assumed places; elements already there are not moved or resized.
pub fn macro_auto_mep_system(
    proj: &mut Project,
    level: usize,
    include_duct: bool,
    include_pipe: bool,
    include_tray: bool,
) -> Result<CmdOut, String> {
    let lvl_h = proj.levels.get(level).map(|l| l.height).unwrap_or(3900.0);
    ensure_level(proj, level, lvl_h);
    // AUTO_TERMINALS previews fire routes with ducts off, but needs the AHU footprint.
    let notes = ensure_mep_sources(proj, level, include_pipe);
    let st = level_heights(proj, level);
    let hs = st.hs;
    let mut parts = Vec::new();
    let mut tails = Vec::new();
    // a system with no room under the storey is skipped, with the storey it needs
    let (include_duct, include_pipe, include_tray) = (
        include_duct && st.duct.as_ref().map(|w| tails.push(w.clone())).is_none(),
        include_pipe && st.fire.as_ref().map(|w| tails.push(w.clone())).is_none(),
        include_tray && st.tray.as_ref().map(|w| tails.push(w.clone())).is_none(),
    );
    // warns on a skipped system, an unreached or blocked fixture, or a blocked drop
    let skipped_any = !tails.is_empty();
    let mut route_warn = false;
    let mut made = std::collections::BTreeSet::new();
    if include_pipe {
        let r = autoroute::route_level_fire(proj, level, hs.fire, &[]);
        let mut n = r.created.len();
        tails.push(format!("소화{}", r.tail()));
        route_warn |= r.warns();
        made.extend(r.created.iter().copied());
        let has_chw = proj.elements.iter().any(|e| {
            e.level == level && e.note.starts_with("RISER ") && matches!(&e.kind, Kind::Pipe { sys: PipeSys::HwSupply | PipeSys::HwReturn, .. })
        });
        if has_chw {
            let h = autoroute::route_level_hydronic(proj, level, hs.hydronic, hs.drain, &[]);
            n += h.created.len();
            tails.push(format!("냉온수{}", h.tail()));
            route_warn |= h.warns();
            made.extend(h.created.iter().copied());
        } else {
            tails.push("냉온수 입상이 없어 냉온수 배관 생략".to_string());
        }
        parts.push(format!("배관 {n}개"));
    }
    if include_duct {
        let r = autoroute::route_level_ducts(proj, level, &autoroute::DuctRouteOpts { z: hs.duct, h0: hs.h0, boxes: &[] });
        parts.push(format!("덕트 {}개", r.created.len()));
        tails.push(format!("덕트{}", r.tail()));
        route_warn |= r.warns();
        made.extend(r.created.iter().copied());
    }
    if include_tray {
        let r = autoroute::route_level_trays(proj, level, hs.tray, &[]);
        parts.push(format!("트레이 {}개", r.created.len()));
        tails.push(format!("트레이{}", r.tail()));
        route_warn |= r.warns();
        made.extend(r.created.iter().copied());
    }
    let links: Vec<crate::mepnet::VerticalLink> = crate::mepnet::vertical_links(proj).into_iter().filter(|l| l.level == level).collect();
    let blocked = crate::mepnet::blocked_links(proj, &links, 1.0, &[]).len();
    if blocked > 0 {
        tails.push(format!("막힌 수직 연결 {blocked}곳"));
    }
    // the new pieces against every other system, the ones made in this run too (3)
    let clashes = crate::mepnet::clashing_pieces(proj, &made);
    if !clashes.is_empty() {
        tails.push(crate::mepnet::clash_note(&clashes).trim_start_matches(", ").to_string());
    }
    let mut msg = format!("auto_mep_system {}: {} [{}]", proj.level_name(level), parts.join(", "), tails.join(" | "));
    if !notes.is_empty() {
        msg.push_str(&format!(" ({})", notes.join(", ")));
    }
    Ok(CmdOut::new(msg, skipped_any || route_warn || blocked > 0 || !clashes.is_empty()))
}

/// Refresh only untouched automatic markers. The editor and AUTO_SLEEVES
/// reconcile the same physical openings used for scoring and pricing.
pub fn macro_auto_sleeves(proj: &mut Project, level: Option<usize>) -> Result<CmdOut, String> {
    refresh_sleeves(proj, level, 50.0)
}

pub(crate) fn refresh_sleeves(proj: &mut Project, level: Option<usize>, margin: f32) -> Result<CmdOut, String> {
    let in_scope = |l: usize| level.is_none_or(|x| x == l);
    let mut groups = mepeng::wall_sleeves(proj, margin);
    groups.retain(|g| in_scope(g.op.level));
    let mut stale = std::collections::BTreeSet::new();
    let mut differs = Vec::new();
    let mut resized = 0;
    let mut merged = 0;
    let mut used = vec![false; groups.len()];
    let mut markers: Vec<_> = proj.elements.iter_mut().filter_map(|e| {
        let Kind::Text { p, s, .. } = &e.kind else { return None };
        if !in_scope(e.level) { return None; }
        let ids = mepeng::bwo_marker_ids(&e.note);
        if ids.is_none() && !s.starts_with("BWO-") { return None; }
        let rank = if ids.is_none() { 2 } else if mepeng::managed_bwo(e) { 1 } else { 0 };
        Some((rank, *p, ids, e))
    }).collect();
    // Named hand annotations have priority. A marker can occupy at most
    // one group, even if an older binding spans two different elevations.
    markers.sort_by_key(|(rank, _, _, e)| (*rank, e.id));
    for (rank, p, ids, e) in markers {
        let Kind::Text { s, .. } = &e.kind else { continue };
        let Some((wall, services)) = ids else {
            if let Some((i,_)) = groups.iter().enumerate()
                .filter(|(i,g)| !used[*i] && g.op.level == e.level && p.dist(g.op.center) < 150.)
                .min_by(|(_,a),(_,b)| p.dist(a.op.center).total_cmp(&p.dist(b.op.center))) {
                used[i] = true;
            }
            continue;
        };
        let found = groups.iter().enumerate().filter(|(i,g)| {
            g.op.level == e.level && g.op.wall_id == wall
                && (rank == 0 || (!used[*i] && g.near_marker(p)))
                && g.services.iter().any(|id| services.contains(id))
        }).min_by(|(_,a),(_,b)| p.dist(a.op.center).total_cmp(&p.dist(b.op.center)));
        let Some((i,g)) = found else {
            if rank == 1 { stale.insert(e.id); }
            else { differs.push(format!("설비가 없어진 표식 #{} '{}'", e.id, s)); }
            continue;
        };
        used[i] = true;
        let want = &g.op.label;
        if rank == 0 {
            if services != g.services || s != want || !g.near_marker(p) || e.note.contains(" AUTO_BWO=") {
                differs.push(format!("#{} '{}', 필요 '{}'", e.id, s, want));
            }
            continue;
        }
        if s != want {
            if let Kind::Text { s, .. } = &mut e.kind { s.clone_from(want); }
            resized += 1;
        }
        merged += g.services.iter().filter(|id| !services.contains(id)).count();
        mepeng::bind_bwo(e, wall, &g.services);
    }
    if !stale.is_empty() { proj.remove(&stale); }
    let mut created = 0;
    for (g, covered) in groups.iter().zip(used) {
        if !covered {
            merged += g.services.len() - 1;
            mepeng::place_sleeve(proj, g);
            created += 1;
        }
    }
    let mut msg = format!(
        "auto_sleeves: 신규 슬리브 마커 {}개 생성 (중복 제외), 지운 옛 마커 {}개, 합친 개구부 {}개 (같은 벽·계통, 평면 거리와 단면 높이 틈 각 50 mm 이내)",
        created,
        stale.len(),
        merged
    );
    if resized > 0 {
        msg.push_str(&format!(", 크기를 고친 마커 {resized}개"));
    }
    if !differs.is_empty() {
        msg.push_str(&format!(", 수동·수정·이전 표식이라 그대로 둔 마커 {}개 ({})", differs.len(), differs.join("; ")));
    }
    if proj.elements.iter().all(|e| !matches!(e.kind, Kind::Wall { .. })) {
        msg.push_str(" (벽이 없어 관통부 없음)");
    }
    Ok(CmdOut::new(msg, !differs.is_empty()))
}

pub(crate) const SHAFT_DUCT_WIDTH: f32 = 400.;
pub(crate) const SHAFT_CLEARANCE: f32 = 100.;

/// Macro 5: riser stubs of a vertical shaft on levels 1..=`levels` at one plan position
/// (supply/return ducts, cold/hot/sanitary pipes, cable tray: 200 mm `RISER` stubs) and a
/// slab sleeve text per level. No equipment, panels or diffusers are made.
pub fn macro_multi_story_shaft(
    proj: &mut Project,
    levels: usize,
    shaft_x_mm: f32,
    shaft_y_mm: f32,
) -> Result<CmdOut, String> {
    macro_multi_story_shaft_in(proj, None, levels, shaft_x_mm, shaft_y_mm)
}

/// Existing floors of a single building. Ambiguity is reported by the macro.
pub(crate) fn shaft_storeys(proj: &Project, at: Option<usize>) -> Vec<usize> {
    let cols = proj.storey_columns();
    let mut choices = cols.iter().filter(|c| at.is_none_or(|l| c.contains(&l)));
    match (choices.next(), choices.next()) {
        (Some(c), None) => c.clone(),
        _ => Vec::new(),
    }
}

/// 2g 1.1: `SHAFT` in the building of storey `at` (the command's storey); with
/// several buildings and no storey, or a storey shared by them, nothing is made.
pub fn macro_multi_story_shaft_in(
    proj: &mut Project,
    at: Option<usize>,
    levels: usize,
    shaft_x_mm: f32,
    shaft_y_mm: f32,
) -> Result<CmdOut, String> {
    if levels == 0 {
        return Err("층수는 1 이상이어야 합니다.".to_string());
    }
    // Level creation, reused landing notes and six systems form one command.
    let mut trial = proj.clone();
    let result = build_shaft(&mut trial, at, levels, shaft_x_mm, shaft_y_mm)?;
    *proj = trial;
    Ok(result)
}

struct ShaftSelection {
    order: Vec<usize>,
    route: Vec<usize>,
    alternatives: Vec<String>,
    pinned: bool,
}

// Inspect each complete group before clipping the requested drawing count.
// The MCP response must use the same drawings as PlanScript and the model.
fn shaft_selection(proj: &Project, mut order: Vec<usize>, at: Option<usize>, levels: usize) -> Result<ShaftSelection, String> {
    if levels > order.len() {
        return Err("SHAFT 대상 층을 확인할 수 없습니다".into());
    }
    // Different drawings within 1 mm share a physical floor (storeys_next).
    // Draw all requested stubs, but use only the command's explicit landing
    // at such an elevation. Never choose between drawings by list order.
    let mut route = Vec::new();
    let mut alternatives = Vec::new();
    let mut pinned = false;
    let mut i = 0;
    while i < levels {
        let z = proj.levels[order[i]].elev;
        let mut end = i + 1;
        while end < order.len() && proj.levels[order[end]].elev <= z + 1.0 {
            end += 1;
        }
        if end > i + 1 {
            let Some(pick) = (i..end).find(|&k| Some(order[k]) == at) else {
                let names = order[i..end].iter().map(|&l| proj.level_name(l)).collect::<Vec<_>>();
                return Err(format!("SHAFT 같은 높이의 층이 여러 개입니다 ({}). 연결할 층에서 실행하세요", names.join(", ")));
            };
            pinned = true;
            if end > levels {
                // A partial group can take the selected drawing alone. If
                // more slots remain, there is no basis to pick the others.
                if levels != i + 1 {
                    return Err("SHAFT 같은 높이의 나머지 도면을 고를 수 없습니다. 이 높이의 도면을 모두 포함하세요".into());
                }
                order[i] = order[pick];
                route.push(i);
                break;
            }
            route.push(pick);
            alternatives.extend((i..end).filter(|&k| k != pick).map(|k| proj.level_name(order[k])));
        } else {
            route.push(i);
        }
        i = end;
    }
    order.truncate(levels);
    Ok(ShaftSelection { order, route, alternatives, pinned })
}

#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn shaft_level_names(proj: &Project, at: Option<usize>, levels: usize) -> Result<Vec<String>, String> {
    let selected = shaft_selection(proj, shaft_storeys(proj, at), at, levels)?;
    Ok(selected.order.into_iter().map(|l| proj.level_name(l)).collect())
}

fn build_shaft(proj: &mut Project, at: Option<usize>, levels: usize, shaft_x_mm: f32, shaft_y_mm: f32) -> Result<CmdOut, String> {
    let default_h = proj.levels.first().map(|l| l.height).unwrap_or(3900.0);
    let cols = proj.storey_columns();
    let order: Vec<usize> = if cols.len() > 1 {
        let mine: Vec<&Vec<usize>> = cols.iter().filter(|c| at.is_some_and(|a| c.contains(&a))).collect();
        let [col] = mine.as_slice() else {
            let names: Vec<String> = cols.iter().filter_map(|c| c.iter().find(|&&l| proj.storey_head(l).is_some()).and_then(|&l| proj.storey_head(l))).collect();
            return Err(format!("동이 {}개({})라 SHAFT가 어느 동인지 정할 수 없습니다. 그 동의 층에서 실행하세요", cols.len(), names.join(", ")));
        };
        let mut col: Vec<usize> = col.to_vec();
        while col.len() < levels {
            let top = *col.last().unwrap();
            if cols.iter().filter(|c| c.contains(&top)).count() > 1 {
                return Err("공용층 위에 만들 층의 동을 정할 수 없습니다. 해당 동의 층을 먼저 추가하세요".into());
            }
            let (elev, name) = proj.next_level_in(top);
            col.push(proj.push_level_at(name, elev, default_h));
        }
        col
    } else {
        ensure_level(proj, levels - 1, default_h);
        // 2c 2.1: the lowest `levels` storeys by floor height, from the bottom up
        proj.levels_by_height()
    };
    let ShaftSelection { order, route, alternatives, pinned } = shaft_selection(proj, order, at, levels)?;
    let hs: Vec<f32> = order.iter().map(|&l| proj.levels[l].height).collect();
    let z = |f: &dyn Fn(f32) -> f32| hs.iter().map(|h| f(*h)).collect::<Vec<f32>>();
    let z_duct = z(&|h| (h - 800.0).max(2400.0));
    let z_ra = z(&|h| (h - 800.0).max(2400.0) + 350.0);
    let z_pipe = z(&|h| (h - 1150.0).max(2100.0));
    let z_san = z(&|h| ((h - 1150.0).max(2100.0) - 150.0).max(1800.0));
    let z_tray = z(&|h| (h - 500.0).max(2700.0));
    let east = p2(1.0, 0.0);
    let n = levels;
    // Leave the same clear strip as between the two nominal duct sections.
    // A reused supply landing can be wider on any floor. All tray stubs
    // must share one axis, even on floors with a smaller section.
    let supply_y = -300.;
    let supply_w = SHAFT_DUCT_WIDTH;
    let tray_w = 400.;
    let clearance = SHAFT_CLEARANCE;
    let supply_out = p2(shaft_x_mm + mepeng::RISER_STUB_MM * 0.5, shaft_y_mm + supply_y);
    let widest = proj.elements.iter().filter(|e| order.contains(&e.level))
        .filter_map(crate::mepnet::run_of)
        .filter(|r| r.class == crate::mepnet::RunClass::Duct(DuctSys::Supply)
            && r.riser && r.out.is_some_and(|o| o.dist(supply_out) < 1.))
        .map(|r| r.w).fold(supply_w, f32::max);
    let tray_y = supply_y - (widest + tray_w) * 0.5 - clearance;
    let tray_out = p2(supply_out.x, shaft_y_mm + tray_y);
    // Do not bypass a conflicting old landing by drawing another tray
    // through it. A different OUT is a different physical riser.
    for r in proj.elements.iter().filter(|e| order.contains(&e.level) && matches!(e.kind, Kind::Tray { .. }))
        .filter_map(crate::mepnet::run_of).filter(|r| r.riser) {
        let Some(o) = r.out else { continue };
        if o.dist(tray_out) < 1. {
            if o.y + r.w * 0.5 > supply_out.y - widest * 0.5 - clearance {
                return Err(format!("SHAFT {} 기존 트레이 #{}와 급기 입상 사이 여유가 부족합니다", proj.level_name(r.level), r.id));
            }
        } else if (o.x - tray_out.x).abs() < (r.w + tray_w) * 0.5 && (o.y - tray_out.y).abs() < (r.w + tray_w) * 0.5 {
            return Err(format!("SHAFT {} 기존 트레이 입상 #{}와 자리가 겹칩니다", proj.level_name(r.level), r.id));
        }
    }
    let stubs: [(mepeng::RiserKind, f32, &Vec<f32>, (f32, f32), &str); 6] = [
        (mepeng::RiserKind::DuctSupply, supply_y, &z_duct, (supply_w, 300.0), ""),
        (mepeng::RiserKind::DuctReturn, 200.0, &z_ra, (400.0, 300.0), ""),
        (mepeng::RiserKind::Pipe(PipeSys::ColdWater), 450.0, &z_pipe, (100.0, 0.0), ""),
        (mepeng::RiserKind::Pipe(PipeSys::HotWater), 600.0, &z_pipe, (100.0, 0.0), ""),
        (mepeng::RiserKind::Pipe(PipeSys::Sanitary), 800.0, &z_san, (100.0, 0.0), "SLOPE=2%"),
        (mepeng::RiserKind::Tray, tray_y, &z_tray, (tray_w, 100.0), ""),
    ];
    let mut new_stubs = Vec::new();
    // tests-19: one riser over all the storeys, its note naming the whole span
    let mut paths = Vec::new();
    for (kind, dy, zs, size, tag) in stubs {
        let mut tags = vec![tag.to_string(); n.min(order.len())];
        if pinned {
            // Pin the adjacent landings to the selected drawing after reload.
            for pair in route.windows(2) {
                for (from, to, key) in [(pair[0], pair[1], "UP"), (pair[1], pair[0], "DOWN")] {
                    if Some(order[to]) == at {
                        let name = mepeng::riser_level_word(&proj.level_name(order[to]));
                        if !tags[from].is_empty() { tags[from].push(' '); }
                        tags[from].push_str(&format!("{key}={name}"));
                    }
                }
            }
        }
        let spec = mepeng::RiserSpec {
            kind,
            x: shaft_x_mm - mepeng::RISER_STUB_MM * 0.5,
            y: shaft_y_mm + dy,
            z_by_level: zs.iter().take(n).copied().collect(),
            size_by_level: vec![size; n.min(order.len())],
            dir: east,
            levels: order.iter().take(n).copied().collect(),
            tag: tags,
        };
        let (new, path) = mepeng::draw_stubs(proj, &spec)
            .map_err(|e| format!("SHAFT {} 생성 취소. {e}",kind.code()))?;
        if path.len() != levels {
            return Err(format!("SHAFT {} 생성 취소. {levels}개 층 중 {}개만 확인됨",kind.code(),path.len()));
        }
        new_stubs.extend(new);
        paths.push((kind,path));
    }
    // Count neither new elements nor unrelated links as proof of completion.
    let links = crate::mepnet::riser_links(proj);
    let shaft: std::collections::BTreeSet<_> = paths.iter().flat_map(|(_, ids)| ids.iter().copied()).collect();
    let mut verified = 0;
    for (kind,path) in paths {
        for pair in route.windows(2) {
            let (i,j) = (pair[0],pair[1]);
            if !links.iter().any(|l| l.lower == path[i] && l.upper == path[j]) {
                return Err(format!("SHAFT {} 생성 취소. {}에서 {}까지 입상 연결이 확인되지 않습니다 (#{} → #{})",
                    kind.code(),proj.level_name(order[i]),proj.level_name(order[j]),path[i],path[j]));
            }
            verified += 1;
        }
    }
    // Validate the real sections on both sides of each slab before
    // committing. Unrelated defects elsewhere do not veto this command.
    let tol = BimCheckConfig::default().clash_tolerance_mm;
    let groups = crate::mepnet::riser_groups(proj);
    for gap in crate::mepnet::riser_gaps(proj, &groups, tol, &[]) {
        if gap.stubbed && shaft.contains(&gap.stub_id) {
            if let Some(by) = gap.by {
                return Err(format!("SHAFT {} 입상 #{} 생성 취소. {}와 간섭합니다", proj.level_name(gap.level), gap.stub_id, by.label()));
            }
        }
    }
    if let Some((l,run,stub)) = crate::mepnet::runs_through_risers(proj, tol).into_iter()
        .find(|(_,run,stub)| shaft.contains(run) || shaft.contains(stub)) {
        return Err(format!("SHAFT {} 생성 취소. #{}와 입상 #{}가 간섭합니다", proj.level_name(l), run, stub));
    }
    // OUT only covers the vertical section. Check each new horizontal
    // approach against the complete trial model, including other new runs.
    // Reused stubs keep their geometry, so old pairs cannot get worse.
    for &id in &new_stubs {
        if let Some((other, [xy, z])) = crate::clash::run_partners(proj, id, tol).into_iter().next() {
            let stub = proj.get(id).unwrap();
            let obstacle = proj.get(other).unwrap();
            let system = crate::mepnet::run_of(stub).unwrap().class.label();
            let depth = xy.min(z);
            let limit = tol.max(crate::clash::CONTACT_MM);
            let mut shown = format!("{depth:.3}");
            if shown.parse::<f32>().is_ok_and(|mm| mm <= limit) {
                shown = depth.to_string();
            }
            return Err(format!("SHAFT {} {system} 수평부 #{id} 생성 취소. {} {} #{other} 간섭 (침투 깊이 {shown}mm, 허용 {limit}mm 초과)",
                proj.level_name(stub.level), proj.level_name(obstacle.level), obstacle.cat().name()));
        }
    }
    let mut created = new_stubs.len();
    let mut skipped = 0usize;
    for &lvl in &order {
        let s = format!("BWO-SHAFT-{}", proj.level_name(lvl).split_whitespace().collect::<Vec<_>>().join("_"));
        let at = p2(shaft_x_mm, shaft_y_mm);
        // a second run at the same spot adds nothing (3, commands-17)
        if proj.elements.iter().any(|e| e.level == lvl && matches!(&e.kind, Kind::Text { p, s: t, .. } if p.dist(at) < 1.0 && *t == s)) {
            skipped += 1;
            continue;
        }
        let id = proj.add(lvl, Kind::Text { p: at, s, size: 2.5 });
        if let Some(e) = proj.get_mut(id) {
            e.note = "BWO-SLAB shaft".to_string();
        }
        created += 1;
    }
    Ok(CmdOut::new(
        format!(
            "multi_story_shaft: {}층 입상 샤프트(x={:.0}, y={:.0}) 요소 {}개 생성{}, 층간 연결 {verified}개 확인{}",
            levels,
            shaft_x_mm,
            shaft_y_mm,
            created,
            if skipped > 0 { format!(", 같은 자리에 있어 건너뜀 {}층", skipped) } else { String::new() },
            if alternatives.is_empty() { String::new() } else {
                format!(". 같은 높이의 {}에는 스텁만 표시하고 층간 연결에서 제외했습니다", alternatives.join(", "))
            }
        ),
        !alternatives.is_empty(),
    ))
}

// ---------------------------------------------------------------------------
// 3. 3-CLI Adversarial Cross-Verification & Self-Repair State Machine (Phase 4)
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum AutoBimStage {
    Idle,
    IngestInputs,
    /// The offline rule pipeline's draft (studio-15).
    RuleDraft,
    EvaluateGates,
    #[serde(alias="CodexRepair",alias="ClaudeDraft",alias="AntigravityVisualAudit")]
    AiRepair,
    Completed,
    Cancelled,
    Failed,
}

impl AutoBimStage {
    pub fn label(self) -> &'static str {
        match self {
            AutoBimStage::Idle => t("대기", "Idle"),
            AutoBimStage::IngestInputs => t("다중 입력 수집", "Ingest Inputs"),
            AutoBimStage::RuleDraft => t("규칙 초안", "Rule draft"),
            AutoBimStage::EvaluateGates => t("품질 게이트 검증", "Evaluate Quality Gates"),
            AutoBimStage::AiRepair => t("AI 수정", "AI repair"),
            AutoBimStage::Completed => t("완료", "Completed"),
            AutoBimStage::Cancelled => t("취소됨", "Cancelled"),
            AutoBimStage::Failed => t("실패", "Failed"),
        }
    }
}

/// Machine-readable audit event exported to `agent-trace.jsonl`.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct AgentTraceEvent {
    #[serde(default,skip_serializing_if="Option::is_none")]
    pub ai:Option<repair::AiCallRecord>,
    pub stage: String,
    pub role: String,
    pub cli: String,
    pub elapsed_ms: u64,
    /// `None` (null) when the model was not built (mcp-6).
    #[serde(default)]
    pub score_before: Option<f32>,
    #[serde(default)]
    pub score_after: Option<f32>,
    pub defects_remaining: usize,
    pub rolled_back: bool,
    pub summary: String,
    /// The last line of a run (mcp-16): the verdict and both numbers, as everywhere.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub verdict: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quality_score: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model_basis_pct: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub grade: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub critical_defects: Option<usize>,
}

impl AgentTraceEvent {
    /// A step of a run with its scores.
    pub fn step(stage: &str, role: &str, cli: &str, before: Option<f32>, card: Option<&BimScorecard>, summary: String) -> Self {
        AgentTraceEvent {
            ai:None,
            stage: stage.to_string(),
            role: role.to_string(),
            cli: cli.to_string(),
            elapsed_ms: 0,
            score_before: before,
            score_after: card.map(|c| c.total_score),
            defects_remaining: card.map_or(0, |c| c.defect_total),
            rolled_back: false,
            summary,
            verdict: None,
            quality_score: None,
            model_basis_pct: None,
            grade: None,
            critical_defects: None,
        }
    }
    /// The summary line that ends a run's trace: verdict, `quality_score`,
    /// `model_basis_pct`, `grade` and critical defects; no score when nothing was built.
    pub fn summary_line(card: &BimScorecard, built: bool) -> Self {
        let mut e = Self::step("Summary", "summary", "-", None, built.then_some(card), card.verdict_reasons.first().cloned().unwrap_or_default());
        e.score_after = None;
        if built {
            e.summary = card.headline();
            e.quality_score = Some(card.total_score);
            e.model_basis_pct = Some(card.model_basis_pct);
            e.grade = Some(card.grade_label());
            e.critical_defects = Some(card.critical_defects());
        }
        e.verdict = Some(card.verdict.label().to_string());
        e
    }
}

/// The names every output uses for a scorecard (scoring-16): `verdict` (Korean),
/// `quality_score`, `model_basis_pct`, `grade` (`A (조건부)`); all null and the
/// first reason `생성 실패: ...` when the model was not built.
pub fn card_json(card: &BimScorecard, built: bool) -> serde_json::Value {
    serde_json::json!({
        "verdict": card.verdict.label(),
        "quality_score": built.then_some(card.total_score),
        "model_basis_pct": built.then_some(card.model_basis_pct),
        "grade": built.then(|| card.grade_label()),
        "headline": if built { card.headline() } else { card.verdict_reasons.first().cloned().unwrap_or_default() },
        "verdict_reasons": card.verdict_reasons,
        "critical_defects": card.critical_defects(),
        "defect_total": card.defect_total,
        // 2f 1.6 (checks-6): information lines are not faults
        "info_defects": card.info_count(),
    })
}

/// First line of a scoring with no run record.
pub const NO_BRIEF_LINE: &str = "브리프 없이 채점함(예산, 목표 점수, 참조 상자 확인 안 함)";

/// What a run leaves with its model (item 2): the brief and its text, the boxes, the
/// issues, notes and trace, the scorecard, the levels it scored and the model right
/// after it. The CLI, the MCP server, the studio and the App keep one; it goes into the
/// `Whole` and `Model` undo entries, and a new or opened project drops it. 2f 1: what scoring
/// needs of every run is the model's table (`Project::run_table`), saved with it.
#[derive(Clone, Debug)]
pub struct RunRecord {
    pub brief: ResolvedBrief,
    /// The brief as given (sentence or JSON text), when there was one.
    pub raw: Option<String>,
    pub obstacles: Vec<([f32; 3], [f32; 3])>,
    pub issues: Vec<PipelineIssue>,
    pub notes: Vec<String>,
    pub trace: Vec<AgentTraceEvent>,
    pub scorecard: BimScorecard,
    pub levels: crate::model::Storeys,
    pub model: Project,
    pub built: bool,
    pub summary: String,
    pub check_cfg: BimCheckConfig,
}

impl RunRecord {
    pub fn of(res: &AutoBimResult, raw: Option<String>, base_cfg: &BimCheckConfig) -> Self {
        RunRecord {
            brief: res.brief.clone(),
            raw,
            obstacles: res.obstacles.clone(),
            issues: res.issues.clone(),
            notes: res.notes.clone(),
            trace: res.trace_events.clone(),
            scorecard: res.scorecard.clone(),
            levels: res.levels.clone(),
            model: res.project.clone(),
            built: res.built,
            summary: res.summary.clone(),
            check_cfg: check_cfg_for(&res.brief, base_cfg),
        }
    }
    /// 2f 1.3: the record of a run: its card is `점수(모델, 표)`, the same function as
    /// after a storey delete, on open and in `BIMCHECK`, whether or not runs came before.
    /// With storeys of other runs in the table, the summary and the trace give the
    /// bundle's verdict, and this run's own lines say `이번 실행만 보면` (records-10).
    pub fn finish(mut self) -> Self {
        if !self.built {
            return self;
        }
        let card = self.score(&self.model);
        for n in self.model.run_table.notes() {
            if !self.notes.contains(&n) {
                self.notes.push(n);
            }
        }
        let others = self.model.run_table.rows.iter().any(|r| !self.levels.contains(&r.level));
        let last_summary = self.trace.iter().rposition(|e| e.stage == "Summary");
        if others {
            // 2d 1.2: one verdict for the bundle; this run's own is kept and marked
            let own = self.summary.split_once(": ").map_or(self.summary.as_str(), |x| x.1).to_string();
            self.summary = format!("{}: 앞 실행과 합친 결과 {} | 이번 실행만 보면: {own}", package_name(None, &self.model, &self.brief).replace(['\r', '\n'], " "), card.headline());
            if let Some(i) = last_summary {
                let e = &mut self.trace[i];
                e.summary = format!("이번 실행만 보면: {}", e.summary);
            }
            self.trace.push(AgentTraceEvent::summary_line(&card, self.built));
        } else if let Some(i) = last_summary {
            // one run: its line is the table's card (the same, scored the same way)
            self.trace[i] = AgentTraceEvent::summary_line(&card, self.built);
        }
        self.scorecard = card;
        self
    }
    /// CLEAR keeps the levels and may leave a different run in charge. Rebuild
    /// the current report from the surviving rows, just as when opening a file.
    /// The old model, raw brief and trace remain in the undo entry only.
    pub fn after_clear(p: &Project) -> Option<Self> {
        let table = &p.run_table;
        let brief = table.report_brief()?;
        let last = table.last_run()?;
        let entry = table.log.iter().find(|e| e.run_no == last)?;
        let levels = crate::model::Storeys(table.rows.iter().filter(|r| r.run_no == last).map(|r| r.level).collect());
        let issues = entry.issues.iter().filter(|i| i.level.is_none_or(|l| levels.contains(&l))).cloned().collect();
        let mut notes = entry.notes.clone();
        for note in table.notes() {
            if !notes.contains(&note) {
                notes.push(note);
            }
        }
        let scorecard = score_current(p, None);
        Some(Self {
            check_cfg: check_cfg_for(&brief, &BimCheckConfig::default()),
            brief, raw: None, obstacles: table.obstacles(p), issues, notes,
            trace: vec![AgentTraceEvent::summary_line(&scorecard, true)],
            summary: scorecard.headline(), scorecard, levels, model: p.clone(), built: true,
        })
    }

    /// The record after storey `i` was removed (2c 3.2, 2f 1.5): the model's table moves
    /// with it (a removed storey's row goes with its tie-ins and obstacles); `None` when
    /// no storey of any run is left. The record is scored again (tests-1).
    pub fn without_level(&self, i: usize) -> Option<RunRecord> {
        let mut r = self.clone();
        // (a storey added after the run is past the list of the run's model)
        let map = crate::undo::LevelMap::removed(r.model.levels.len().max(i + 1), i);
        if i < r.model.levels.len() {
            r.model.remove_level(i);
        } else {
            r.model.run_table.renumber(&map);
        }
        if r.model.run_table.rows.is_empty() {
            return None;
        }
        r.levels = crate::model::Storeys(self.levels.iter().filter_map(|x| map.get(x)).collect());
        let mut promoted: Option<String> = None;
        if r.levels.is_empty() {
            // undo-4: the last run with storeys left stands for the record
            let t = &r.model.run_table;
            if let Some(run) = t.rows.iter().map(|x| x.run_no).max() {
                let label = t.run_label(run, &r.model);
                promoted = Some(format!("{}의 층을 모두 지워 {label}을 기록으로 씀", self.earlier_label()));
                r.levels = crate::model::Storeys(t.rows.iter().filter(|x| x.run_no == run).map(|x| x.level).collect());
                r.issues = t.log.iter().find(|e| e.run_no == run).map(|e| e.issues.clone()).unwrap_or_default();
                r.notes = t.log.iter().find(|e| e.run_no == run).map(|e| e.notes.clone()).unwrap_or_default();
                r.raw = None;
            }
        }
        if let Some(rb) = r.model.run_table.report_brief() {
            r.brief = rb;
            r.check_cfg = check_cfg_for(&r.brief, &BimCheckConfig::default());
            r.obstacles = r.model.run_table.obstacles(&r.model);
            r.levels = crate::model::Storeys(r.model.run_table.rows.iter().filter(|x| Some(x.run_no) == r.model.run_table.last_run()).map(|x| x.level).collect());
            if let Some(entry) = r.model.run_table.log.iter().find(|e| Some(e.run_no) == r.model.run_table.last_run()) {
                r.issues = entry.issues.iter().filter(|i| i.level.is_none_or(|l| r.levels.contains(&l))).cloned().collect();
            }
        }
        // tests-1: the stored card is the one of the model without the storey
        r.scorecard = r.score(&r.model);
        let name = package_name(None, &r.model, &r.brief).replace(['\r', '\n'], " ");
        r.summary = match &promoted {
            Some(p) => format!("{name}: {} ({p})", r.scorecard.headline()),
            None => format!("{name}: 층을 지운 뒤 {}", r.scorecard.headline()),
        };
        if let Some(p) = promoted {
            r.notes.push(p);
        }
        r.trace.push(AgentTraceEvent::summary_line(&r.scorecard, r.built));
        Some(r)
    }
    /// How the reasons name this run ("1층~3층 실행").
    fn earlier_label(&self) -> String {
        format!("{} 실행", crate::bimcheck::storeys_label(&self.model, &self.levels))
    }
    /// `점수(모델, 표)`: the model scored with its own table (2f 1.3).
    fn score(&self, p: &Project) -> BimScorecard {
        score_with_table(p, &self.check_cfg)
    }
    /// The model is still the one the run made: elements, storeys, table and prices.
    pub fn same_model(&self, p: &Project) -> bool {
        serde_json::to_vec(p).ok() == serde_json::to_vec(&self.model).ok()
    }
    /// The run's own scorecard for its model; a changed model is scored again with its
    /// table (what the model shows is found anew).
    pub fn card_for(&self, p: &Project) -> BimScorecard {
        if self.same_model(p) {
            return self.scorecard.clone();
        }
        self.score(p)
    }
}

/// 2f 1.3: a model scored with its table (the one function for every output).
pub fn score_with_table(p: &Project, cfg: &BimCheckConfig) -> BimScorecard {
    evaluate_gates(&GateInput { table: Some(&p.run_table), ..GateInput::plain(p, cfg) })
}

/// Score a model as every output does: with its run table, or without one (then the
/// first reason is [`NO_BRIEF_LINE`]).
pub fn score_current(p: &Project, rec: Option<&RunRecord>) -> BimScorecard {
    match rec {
        Some(r) => r.card_for(p),
        None if !p.run_table.rows.is_empty() => score_with_table(p, &BimCheckConfig::default()),
        None => {
            let mut card = crate::bimcheck::evaluate_bim_gates(p, &BimCheckConfig::default());
            card.verdict_reasons.insert(0, NO_BRIEF_LINE.to_string());
            card
        }
    }
}

/// The delivery package of a model, from its run record when there is one (the same
/// files as the CLI), else scored without a brief.
/// The package's name (records-3): the tool's argument, then a project name given in
/// the brief, then (base=current) the open project's name, then the preset's name.
pub fn package_name(arg: Option<&str>, p: &Project, rb: &ResolvedBrief) -> String {
    let given = |s: &str| !s.trim().is_empty();
    match arg {
        Some(a) if given(a) => a.to_string(),
        _ if rb.explicit.contains("project_name") && given(&rb.brief.project_name) => rb.brief.project_name.clone(),
        _ if rb.base == Some(crate::brief::BriefBase::Current) && given(&p.name) => p.name.clone(),
        _ => rb.brief.project_name.clone(),
    }
}

/// The storeys and building values with their source runs.
pub(crate) fn storey_sources(p: &Project) -> String {
    let t = &p.run_table;
    if t.rows.is_empty() { return String::new(); }
    let last = t.last_run();
    let mut rows: Vec<&crate::runtable::Row> = t.rows.iter().collect();
    rows.sort_by(|a, b| p.levels.get(a.level).map_or(0.0, |x| x.elev).total_cmp(&p.levels.get(b.level).map_or(0.0, |x| x.elev)));
    let mut md = String::from("층마다 쓴 실행의 값 (아래 표는 마지막 실행의 값):\n\n| 층 | 실행 | preset | 층고 | 개당 풍량 | 포함 계통 |\n| :--- | :--- | :--- | ---: | ---: | :--- |\n");
    // one line for storeys in a row of the same run with the same values
    let cells = |r: &crate::runtable::Row| {
        let sys: Vec<&str> = [(r.include_duct, "덕트"), (r.include_pipe, "배관"), (r.include_tray, "트레이"), (r.include_sleeves, "슬리브")].iter().filter(|x| x.0).map(|x| x.1).collect();
        format!("{} | {:.0} | {:.0} | {}", r.preset.clone().unwrap_or_else(|| "기본값".to_string()), r.floor_height_mm, r.cmh_per_terminal, if sys.is_empty() { "없음".to_string() } else { sys.join(", ") })
    };
    let mut lines: Vec<(Vec<usize>, usize, String)> = Vec::new();
    for r in rows {
        let c = cells(r);
        match lines.last_mut() {
            Some(l) if l.1 == r.run_no && l.2 == c => l.0.push(r.level),
            _ => lines.push((vec![r.level], r.run_no, c)),
        }
    }
    for (ls, run, c) in lines {
        // 2g 2.4: the storey and the run are kept apart; a `|` in a name is written as `\|`
        let cell = |s: String| s.replace('|', "\\|");
        let who = cell(format!("{}{}", t.run_label(run, p), if Some(run) == last { ", 마지막 실행" } else { "" }));
        md.push_str(&format!("| {} | {who} | {c} |\n", cell(crate::bimcheck::storeys_label(p, &crate::model::Storeys(ls)))));
    }
    md.push('\n');
    // 2f 1.2: the building's values and the run each came from
    let mut vals: Vec<String> = Vec::new();
    for (what, s, unit) in [("목표 점수", t.target(), ""), ("급수압", t.pressure(), " MPa")] {
        if let Some(s) = s {
            if let Some(v) = s.value {
                vals.push(format!("{what} {}{unit} ({}{})", if unit.is_empty() { format!("{v:.1}") } else { format!("{v:.2}") }, t.run_label(s.run_no, p), if s.given { "" } else { ", 프리셋 값" }));
            }
        }
    }
    for b in &t.building.budgets {
        let on = crate::bimcheck::storeys_label(p, &crate::model::Storeys(b.levels.clone()));
        vals.push(match b.value {
            Some(v) => format!("예산 {v:.0}원 ({on}, {}{})", t.run_label(b.run_no, p), if b.given { "" } else { ", 프리셋 값" }),
            None => format!("예산 비교 안 함 ({on}, {})", t.run_label(b.run_no, p)),
        });
    }
    if !vals.is_empty() {
        md.push_str(&format!("건물 전체에 쓴 값: {}\n\n", vals.join(", ")));
    }
    // records-9: what the earlier runs met and assumed, while their storeys remain
    for e in t.log.iter().filter(|e| Some(e.run_no) != last && t.alive(e.run_no)) {
        let on = crate::model::Storeys(t.rows.iter().filter(|r| r.run_no == e.run_no).map(|r| r.level).collect());
        let head = format!("실행 {} ({})", e.run_no + 1, crate::bimcheck::storeys_label(p, &on));
        let live: Vec<String> = e.issues.iter().filter(|i| i.level.is_none_or(|l| t.row(l).is_some_and(|r| r.run_no == e.run_no))).map(|i| i.line(p)).collect();
        if !live.is_empty() {
            md.push_str(&format!("{head}의 문제:\n\n"));
            for l in live {
                md.push_str(&format!("- {}\n", l.replace(['\r','\n'], " ")));
            }
            md.push('\n');
        }
        if !e.notes.is_empty() {
            md.push_str(&format!("{head}의 가정:\n\n"));
            for n in &e.notes {
                md.push_str(&format!("- {}\n", n.replace(['\r','\n'], " ")));
            }
            md.push('\n');
        }
    }
    md
}

/// Put [`storey_sources`] under the report's `사용한 입력`.
fn with_storey_sources(mut pkg: DeliveryPackage, p: &Project) -> DeliveryPackage {
    let src = storey_sources(p);
    if !src.is_empty() {
        if let Some((_, md)) = pkg.files.iter_mut().find(|(k, _)| k == "bim-verification-report.md") {
            *md = String::from_utf8_lossy(md).replacen("## 사용한 입력\n\n", &format!("## 사용한 입력\n\n{src}"), 1).into_bytes();
        }
    }
    pkg
}

/// Only refresh generated measurements for the run's surviving floors. A record
/// rebuilt after CLEAR may match the model but still contain the original log's
/// notes, just like an opened file. Leave the log, brief and sizing events intact.
fn current_report_notes(p: &Project, levels: &crate::model::Storeys, notes: &[String], edited: bool) -> Vec<String> {
    let links: Vec<_> = crate::mepnet::vertical_links(p).into_iter().filter(|l| levels.contains(&l.level)).collect();
    let stubs: usize = crate::mepnet::level_nets(p).iter().filter(|n| levels.contains(&n.level))
        .map(|n| n.runs.iter().filter(|r| r.riser).count()).sum();
    let widest = crate::bimcheck::max_diffuser_spacing(p, Some(levels));
    notes.iter().map(|n| {
        if n.starts_with("수직 연결 ") {
            if let Some((_, tail)) = n.split_once(" m, 모델 요소 아님") {
                return format!("{}{tail}", crate::mepnet::links_summary(&links));
            }
        }
        if let Some(old) = n.strip_prefix("입상 스텁 ") {
            // "N개의 크기를 ..." records the number resized, not a count of stubs.
            if let Some((count, _)) = old.split_once("개, ") {
                if count.parse::<usize>().is_ok_and(|k| edited || k != stubs) {
                    return format!("지금 모델의 입상 스텁 {stubs}개 (실행 직후: {old})");
                }
            }
        }
        if (n.starts_with("디퓨저 자동 배치 최대 간격 ") || n.starts_with("디퓨저 간격 "))
            && n.contains("실제 최대 간격") {
            let Some((s, room, l)) = &widest else {
                return "지금 모델에 디퓨저 간격을 잴 실이 없음".to_string();
            };
            let now = format!("실제 최대 간격 {s:.0} mm ({} {room})", p.level_name(*l));
            if edited || !n.ends_with(&now) {
                return format!("지금 모델의 디퓨저 {now}");
            }
        }
        if edited && (n.contains("tie-in") || n.starts_with("TIE_IN ")) {
            return format!("실행 직후 (tie-in은 브리프 조건으로 다시 셈): {n}");
        }
        n.clone()
    }).collect()
}

/// `name`: the tool's argument, if any (records-3, see [`package_name`]).
pub fn package_current(p: &Project, name: Option<&str>, rec: Option<&RunRecord>, summary: &str) -> DeliveryPackage {
    let card = score_current(p, rec);
    match rec {
        Some(r) if r.same_model(p) => {
            let notes = current_report_notes(p, &r.levels, &r.notes, false);
            with_storey_sources(build_delivery_package_with_trace(p, &package_name(name, p, &r.brief), &card, &r.summary, &r.trace, &notes, &r.issues, Some(&r.brief)), p)
        }
        Some(r) => {
            // records-2: the model changed after the run; one verdict in the package,
            // the run's own lines kept and marked as right after the run
            let summary = format!("실행 직후 결과: {}

지금 모델 (실행 뒤 바뀜, 다시 채점): {}", r.summary, card.headline());
            let mut trace = r.trace.clone();
            if let Some(last) = trace.iter_mut().rev().find(|e| e.stage == "Summary") {
                last.summary = format!("실행 직후 결과: {}", last.summary);
            }
            let mut now = AgentTraceEvent::summary_line(&card, true);
            now.summary = format!("실행 뒤 모델이 바뀜, 다시 채점: {}", card.headline());
            trace.push(now);
            let notes = current_report_notes(p, &r.levels, &r.notes, true);
            // what the model shows is counted again by the gates; only what it cannot show
            // is listed, marked as the run's
            let run_only: Vec<PipelineIssue> = r.issues.iter().filter(|i| i.kind == crate::bimcheck::IssueKind::Run).cloned().collect();
            let mut pkg = build_delivery_package_with_trace(p, &package_name(name, p, &r.brief), &card, &summary, &trace, &notes, &run_only, Some(&r.brief));
            if let Some((_, md)) = pkg.files.iter_mut().find(|(k, _)| k == "bim-verification-report.md") {
                *md = String::from_utf8_lossy(md).replace("\n## 문제 목록\n", "\n## 실행 때의 문제 (지금 모델에서는 확인 안 함)\n").into_bytes();
            }
            with_storey_sources(pkg, p)
        }
        None if p.run_table.report_brief().is_some() => {
            let rb = p.run_table.report_brief().unwrap();
            let t = &p.run_table;
            let entry = t.log.iter().find(|e| Some(e.run_no) == t.last_run()).unwrap();
            let issues = entry.issues.iter().filter(|i| i.level.is_none_or(|l| t.row(l).is_some_and(|r| r.run_no == entry.run_no))).cloned().collect::<Vec<_>>();
            let levels = crate::model::Storeys(t.rows.iter().filter(|r| r.run_no == entry.run_no).map(|r| r.level).collect());
            let mut notes = current_report_notes(p, &levels, &entry.notes, false);
            for note in t.notes() {
                if !notes.contains(&note) {
                    notes.push(note);
                }
            }
            with_storey_sources(build_delivery_package_with_trace(p, &package_name(name,p,&rb), &card, &card.headline(), &[AgentTraceEvent::summary_line(&card,true)], &notes, &issues, Some(&rb)), p)
        }
        None => build_delivery_package(p, name.filter(|n| !n.trim().is_empty()).unwrap_or(&p.name), &card, summary),
    }
}

/// Serialize a slice of `AgentTraceEvent` records as JSON Lines (`.jsonl`).
pub fn agent_trace_to_jsonl(events: &[AgentTraceEvent]) -> String {
    let mut out = String::new();
    for ev in events {
        if let Ok(line) = serde_json::to_string(ev) {
            out.push_str(&line);
            out.push('\n');
        }
    }
    out
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct AutoBimIteration {
    pub index: usize,
    pub stage: AutoBimStage,
    pub cli_used: Option<String>,
    pub score_before: f32,
    pub score_after: f32,
    pub accepted: bool,
    pub rollback_reason: Option<String>,
    pub summary: String,
    pub elapsed_ms: u64,
    /// The step's script was thrown away and the model went back to the previous state.
    /// Offline drafts with problems are kept as they are, so they are not rolled back.
    #[serde(default)]
    pub rolled_back: bool,
}

impl AutoBimIteration {
    /// Status word for the studio log: `ROLLBACK` only when the model was put back.
    pub fn status(&self) -> &'static str {
        if self.rolled_back {
            "ROLLBACK"
        } else if self.accepted {
            "OK"
        } else {
            "문제 있음"
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct AutoBimConfig {
    /// If true, skip local CLI calls and run the deterministic offline rule engine.
    pub offline_mode: bool,
    /// One provider per run. The settings file never grants unattended access.
    pub max_repair_iters: usize,
    #[serde(skip)]
    pub available_clis:Vec<ReadyCli>,
    #[serde(skip)]
    pub approval:Option<aicli::Consent>,
    #[serde(skip)]
    pub headless:bool,
    /// Gate thresholds; the target score, budget and fire supply pressure come from the
    /// brief (`check_cfg_for`).
    pub check_cfg: BimCheckConfig,
}

impl Default for AutoBimConfig {
    fn default() -> Self {
        Self {
            offline_mode: true,
            max_repair_iters: 2,
            available_clis: Vec::new(),approval:None,headless:false,
            check_cfg: BimCheckConfig::default(),
        }
    }
}

#[derive(Clone, Debug)]
pub struct AutoBimResult {
    pub project: Project,
    pub scorecard: BimScorecard,
    pub initial_score: f32,
    pub final_score: f32,
    pub passed: bool,
    pub stage: AutoBimStage,
    pub iterations: Vec<AutoBimIteration>,
    pub trace_events: Vec<AgentTraceEvent>,
    pub summary: String,
    /// Problems the rule pipeline ran into (unreached targets, blocked pieces, layout errors).
    pub issues: Vec<PipelineIssue>,
    /// What the rule pipeline assumed or left out (report section "가정과 제외").
    pub notes: Vec<String>,
    /// The brief the run was made from (exports use it, not the text box).
    pub brief: ResolvedBrief,
    /// The boxes routing and scoring used.
    pub obstacles: Vec<([f32; 3], [f32; 3])>,
    /// The model was built (false: `PIPELINE_STEP_FAILED` before any change).
    pub built: bool,
    /// 2e 1.1: the storeys the run designed, lowest first.
    pub levels: crate::model::Storeys,
}

/// Check thresholds for a brief: its target score, budget and fire supply pressure on
/// top of `base`.
pub fn check_cfg_for(rb: &ResolvedBrief, base: &BimCheckConfig) -> BimCheckConfig {
    BimCheckConfig {
        min_pass_score: rb.brief.target_score,
        target_budget_krw: rb.brief.budget_krw,
        fire_supply_mpa: rb.brief.fire_supply_mpa,
        ..base.clone()
    }
}

/// The one box list routing and scoring use: the brief's absolute boxes (and those read
/// from `ref_ifc_path`), and each plan obstacle from the floor of its level to the floor
/// of the next.
pub fn obstacle_list(proj: &Project, brief: &BimProgramBrief) -> Vec<([f32; 3], [f32; 3])> {
    let mut out = brief.ref_obstacles.clone();
    for o in &brief.external_obstacles {
        let (z0, h) = proj.levels.get(o.level).map_or((o.level as f32 * brief.floor_height_mm, brief.floor_height_mm), |l| (l.elev, l.height));
        out.push(([o.cx - o.hw, o.cy - o.hd, z0], [o.cx + o.hw, o.cy + o.hd, z0 + h]));
    }
    out
}

/// An element of another storey whose height reaches into a run's storeys (4.1, mcp-3;
/// 2c 1.1): its real turned outline and absolute heights, and how far it reaches in.
#[derive(Clone, Debug)]
pub struct Reach {
    pub id: u64,
    pub level: usize,
    pub group: crate::clash::Group,
    pub foot: [P2; 4],
    pub z: (f32, f32),
    /// How far into the run's heights (mm)
    pub depth: f32,
    /// From a storey below (it rises), or above (it hangs down)
    pub below: bool,
}

impl Reach {
    /// Within one storey this would stop a route: columns, equipment and runs (walls and
    /// fixtures are passed through or placed around, 2c 1.1).
    pub fn blocks_routes(&self) -> bool {
        use crate::clash::Group;
        matches!(self.group, Group::Column | Group::Equip | Group::Duct | Group::Pipe | Group::Tray)
    }
    /// Boxes along the real outline for routing: a turned element is cut into short
    /// pieces so the boxes stay close to it (2c 1.1).
    pub fn route_boxes(&self) -> Vec<([f32; 3], [f32; 3])> {
        let f = &self.foot;
        let (e1, e2) = (f[1] - f[0], f[3] - f[0]);
        let (l1, l2) = (e1.len(), e2.len());
        let (long, short, along) = if l1 >= l2 { (l1, l2, e1) } else { (l2, l1, e2) };
        let across = if l1 >= l2 { e2 } else { e1 };
        let piece = short.max(300.0);
        let k = ((long / piece).ceil() as usize).clamp(1, 400);
        // 2e 3.1: a touch within 10 mm is no clash, so it does not turn a route aside
        let (z0, z1) = if self.z.1 - self.z.0 > 20.0 { (self.z.0 + 10.0, self.z.1 - 10.0) } else { self.z };
        (0..k)
            .map(|i| {
                let (t0, t1) = (i as f32 / k as f32, (i + 1) as f32 / k as f32);
                let ps = [f[0] + along * t0, f[0] + along * t1, f[0] + along * t1 + across, f[0] + along * t0 + across];
                let (mut a, mut b) = (ps[0], ps[0]);
                for p in &ps[1..] {
                    a = p2(a.x.min(p.x), a.y.min(p.y));
                    b = p2(b.x.max(p.x), b.y.max(p.y));
                }
                ([a.x, a.y, z0], [b.x, b.y, z1])
            })
            .collect()
    }
}

/// 4.1, mcp-3: the elements of storeys outside `range` whose height reaches into the
/// heights of the storeys in it (a two-storey column, a tall plant item, a riser, a wall
/// drawn taller than its storey).
pub fn reaching_elements(proj: &Project, range: &crate::model::Storeys) -> Vec<Reach> {
    // 2c 2.1: by height, whatever the order of the list
    let lvls: Vec<&crate::model::Level> = range.iter().filter_map(|i| proj.levels.get(i)).collect();
    if lvls.is_empty() {
        return Vec::new();
    }
    let lo = lvls.iter().map(|l| l.elev).fold(f32::INFINITY, f32::min);
    let hi = lvls.iter().map(|l| l.elev + l.height).fold(f32::NEG_INFINITY, f32::max);
    let mut out = Vec::new();
    for s in crate::clash::own_solids(proj, &std::collections::BTreeSet::new()) {
        let (Some(lvl), crate::clash::Who::Own(id)) = (s.level, s.who) else { continue };
        if range.contains(&lvl) || s.z.1 <= lo + 1.0 || s.z.0 >= hi - 1.0 {
            continue;
        }
        // 2e 3.5: from a storey below it rises (its top over the target floor), from one
        // above it hangs down (the target top over its bottom)
        let below = proj.levels.get(lvl).is_some_and(|l| l.elev < lo);
        let depth = if below { s.z.1 - lo } else { hi - s.z.0 };
        out.push(Reach { id, level: lvl, group: s.group, foot: s.foot, z: s.z, depth, below });
    }
    out
}

/// Make room for `count` levels from `start`, `height_mm` high. A new model (`fresh`,
/// `base=new`) gets exactly those levels and fresh views. Otherwise (`base=current`, studio-3)
/// the storeys there are kept, even with no elements: each target storey must be empty and
/// already `height_mm` high, and only the missing ones are added on top, with their views.
/// What [`prepare_levels`] has to say when it went ahead (2c 2.4): storeys kept with
/// only text, dimensions or grids on them, and empty storeys made below the run's.
/// 2e 1.1: the storeys a run of `n` storeys from `start` designs: `start` and those
/// above it by floor height, then new ones on top (indices past the list) when there are
/// not enough. A new model, or a `start` past the list, has them in list order.
pub fn run_storeys(proj: &Project, start: usize, n: usize, fresh: bool) -> crate::model::Storeys {
    if fresh || start >= proj.levels.len() {
        return (start..start + n).into();
    }
    let mut s = proj.storeys_up(start, n);
    // A shared roof can sit one or more missing floors above the shorter tower.
    if let Some(k) = s.0.windows(2).position(|pair| {
        let (a, b) = (&proj.levels[pair[0]], &proj.levels[pair[1]]);
        b.elev > a.elev + a.height + 1.0 && matches!(b.name.trim().to_ascii_lowercase().as_str(),
            "옥상" | "옥상층" | "공용 옥상" | "rf" | "roof" | "shared roof")
            && proj.storey_columns().iter().filter(|c| c.contains(&pair[1])).count() > 1
    }) {
        s.0.truncate(k + 1);
    }
    let mut next = proj.levels.len();
    while s.len() < n {
        s.0.push(next);
        next += 1;
    }
    s
}

/// Existing floors retain their own height. New floors start at the top
/// of the last selected floor, including any empty floors before the run.
pub(crate) fn target_span(proj: &Project, want: &[usize], i: usize, h: f32) -> (f32,f32) {
    if let Some(level) = proj.levels.get(i) {
        return (level.elev, level.elev + level.height);
    }
    let start = want.iter().rev().find_map(|&l| proj.levels.get(l))
        .map_or_else(|| proj.next_level_elev(), |l| l.elev + l.height);
    let floor = start + (i - proj.levels.len()) as f32 * h;
    (floor, floor + h)
}

pub fn prepare_levels(proj: &mut Project, start: usize, count: usize, height_mm: f32, fresh: bool) -> Result<Vec<String>, String> {
    if fresh {
        proj.levels = (0..start + count)
            .map(|i| crate::model::Level { name: format!("{}F", i + 1), elev: i as f32 * height_mm, height: height_mm })
            .collect();
        proj.make_default_views();
        return Ok(Vec::new());
    }
    let mut errs = Vec::new();
    let mut said = Vec::new();
    let want = run_storeys(proj, start, count, false);
    // 2g 1.2: the storey above is not one (two buildings over a shared basement, two
    // storeys on one floor): nothing is made
    for (k, lvl) in want.iter().enumerate() {
        if k + 1 < count && lvl < proj.levels.len() && want.0.get(k + 1).is_none_or(|&n| n >= proj.levels.len()) {
            if let Some(m) = proj.next_storey_problem(lvl, true) {
                return Err(m);
            }
        }
    }
    for lvl in want.iter() {
        let Some(l) = proj.levels.get(lvl) else { continue };
        let on: Vec<&crate::model::Element> = proj.elements.iter().filter(|e| e.level == lvl).collect();
        let soft = |e: &&crate::model::Element| matches!(e.kind, Kind::Text { .. } | Kind::Dim { .. } | Kind::Grid { .. });
        let hard: Vec<&&crate::model::Element> = on.iter().filter(|e| !soft(e)).collect();
        if !hard.is_empty() {
            let mut by: Vec<(&str, usize)> = Vec::new();
            for e in &hard {
                let k = e.cat().name();
                match by.iter_mut().find(|(n, _)| *n == k) {
                    Some(x) => x.1 += 1,
                    None => by.push((k, 1)),
                }
            }
            let what: Vec<String> = by.iter().map(|(k, n)| format!("{k} {n}개")).collect();
            errs.push(format!("{}에 요소가 이미 있음: {}. 그 요소를 지우거나 브리프의 level을 빈 층으로 바꾸세요", l.name, what.join(", ")));
        } else if !on.is_empty() {
            said.push(format!("{}의 문자, 치수, 그리드 {}개는 그대로 두고 설계함", l.name, on.len()));
        }
        if (l.height - height_mm).abs() > 0.5 {
            errs.push(format!("{} 층고 {:.0} mm가 요청한 {:.0} mm와 다름", l.name, l.height, height_mm));
        }
    }
    if !errs.is_empty() {
        return Err(errs.join("; "));
    }
    let mut empty = Vec::new();
    let need = want.top().map_or(0, |t| t + 1);
    if need > proj.levels.len() && proj.storey_columns().len() > 1 {
        let last = want.0.iter().rev().copied().find(|&l| l < proj.levels.len());
        if let Some(roof) = last.and_then(|l| proj.level_above(l)).map(|l| &proj.levels[l]) {
            if target_span(proj, &want.0, need - 1, height_mm).1 > roof.elev + 1.0 {
                return Err(format!("새로 만들 층이 {} 높이를 넘어갑니다", roof.name));
            }
        }
        if shaft_storeys(proj, last).is_empty() {
            return Err("새 층을 추가할 동을 정할 수 없습니다. 해당 동의 시작층을 지정하세요".into());
        }
    }
    while proj.levels.len() < need {
        // 2g 1.1: on top of the run's building
        let (elev, _) = target_span(proj, &want.0, proj.levels.len(), height_mm);
        let below = want.0.iter().copied().rev().find(|&x| x < proj.levels.len());
        let name = below.map_or_else(|| proj.next_level_name(), |l| proj.next_name_from(l));
        let i = proj.push_level_at(name, elev, height_mm);
        if i < start {
            let l = &proj.levels[i];
            empty.push(format!("{} (바닥 {:.0}, 층고 {:.0})", l.name, l.elev, l.height));
        }
    }
    if !empty.is_empty() {
        said.push(format!("함께 만든 빈 층 {}개: {}", empty.len(), empty.join(", ")));
    }
    Ok(said)
}

/// What the rule pipeline produced.
struct PipelineOutcome {
    card: BimScorecard,
    /// The boxes routing and scoring used.
    obstacles: Vec<([f32; 3], [f32; 3])>,
    issues: Vec<PipelineIssue>,
    /// Assumptions and exclusions (`AutoBimResult::notes`).
    notes: Vec<String>,
    /// The layout could not be planned; the project was not touched.
    failed: bool,
    /// Cancelled between storeys (studio-14).
    cancelled: bool,
}

pub(crate) fn level_spec_for(brief: &BimProgramBrief) -> floorplan::LevelSpec {
    floorplan::LevelSpec {
        engineering: brief.engineering.clone(),
        width_mm: brief.width_mm,
        depth_mm: brief.depth_mm,
        height_mm: brief.floor_height_mm,
        rooms_x: brief.rooms_x,
        rooms_y: brief.rooms_y,
        corridor_mm: brief.corridor_mm,
        spacing_mm: brief.terminal_spacing_mm,
        cmh_per_terminal: brief.cmh_per_terminal,
        usage: brief.room_usage,
        services: true,
        include_duct: brief.include_duct,
        include_pipe: brief.include_pipe,
    }
}

/// Issues of a level router's report; a limited candidate search goes to `assume`.
fn route_issues(stage: &str, level: usize, name: &str, r: &autoroute::RouteReport, out: &mut Vec<PipelineIssue>, assume: &mut Vec<String>) {
    if r.limited {
        assume.push(format!("{name} {stage}: {}", autoroute::LIMITED_NOTE));
    }
    if !r.unreached.is_empty() {
        out.push(PipelineIssue::new(stage, Some(level), format!("미도달 {}개", r.unreached.len()), true).kind(crate::bimcheck::IssueKind::Unreached).ids(r.unreached.clone()));
    }
    if r.blocked > 0 {
        out.push(PipelineIssue::new(stage, Some(level), format!("막힘 {}구간", r.blocked), true).kind(crate::bimcheck::IssueKind::Blocked).ids(r.blocked_ids.clone()));
    }
    if let Some(why) = &r.reason {
        out.push(PipelineIssue::new(stage, Some(level), why.clone(), !r.unreached.is_empty()).kind(if r.unreached.is_empty() { crate::bimcheck::IssueKind::Run } else { crate::bimcheck::IssueKind::Unreached }).ids(r.unreached.clone()));
    }
}

/// The riser stubs of all levels, at the same plan positions on each: fire per fire zone,
/// chilled water supply/return and condensate per AHU zone. Supply comes from below the
/// lowest level, so each level's size is for that level and all above it.
fn place_risers(proj: &mut Project, plan: &floorplan::LevelPlan, range: &crate::model::Storeys) -> usize {
    let n = range.len();
    let west = p2(-1.0, 0.0);
    let hs = &plan.heights;
    let mut made = 0usize;
    let ups = |i: usize| (n - i) as f32;
    if plan.include_pipe {
        for (f, fz) in plan.fire_zones.iter().enumerate() {
            let spec = mepeng::RiserSpec {
                kind: mepeng::RiserKind::Pipe(PipeSys::Fire),
                x: fz.riser.x,
                y: fz.riser.y,
                z_by_level: vec![hs.fire; n],
                size_by_level: (0..n).map(|i| (crate::nfpc::nfpc103_recommended_dn_for_heads(fz.heads * (n - i)), 0.0)).collect(),
                dir: west,
                levels: range.0.clone(),
                tag: (0..n).map(|i| format!("HEADS={} FZ={}", fz.heads * (n - i), f + 1)).collect(),
            };
            made += mepeng::create_riser_stubs(proj, &spec).len();
        }
    }
    if plan.include_pipe && plan.include_duct {
        for (q, z) in plan.zones.iter().enumerate() {
            // the stub points away from the AHU, so the route from its inner end does not
            // run back over it (0.2)
            let away = |p: P2| if z.ahu.y <= p.y { p2(0.0, 1.0) } else { p2(0.0, -1.0) };
            for (sys, p) in [(PipeSys::HwSupply, z.chw_supply_riser), (PipeSys::HwReturn, z.chw_return_riser)] {
                let spec = mepeng::RiserSpec {
                    kind: mepeng::RiserKind::Pipe(sys),
                    x: p.x,
                    y: p.y,
                    z_by_level: vec![hs.hydronic; n],
                    size_by_level: (0..n).map(|i| (mepeng::recommend_pipe_dn(z.chw_lpm * ups(i), 120.0, 1.8, 350.0), 0.0)).collect(),
                    dir: away(p),
                    levels: range.0.clone(),
                    tag: (0..n).map(|i| format!("Q={:.1}LPM ZONE={}", z.chw_lpm * ups(i), q + 1)).collect(),
                };
                made += mepeng::create_riser_stubs(proj, &spec).len();
            }
            let spec = mepeng::RiserSpec {
                kind: mepeng::RiserKind::Pipe(PipeSys::Sanitary),
                x: z.drain_riser.x,
                y: z.drain_riser.y,
                z_by_level: vec![hs.drain; n],
                size_by_level: vec![(40.0, 0.0); n],
                dir: away(z.drain_riser),
                levels: range.0.clone(),
                tag: vec![format!("ZONE={}", q + 1); n],
            };
            made += mepeng::create_riser_stubs(proj, &spec).len();
        }
    }
    made
}

/// Execute the offline deterministic rule-based BIM generation pipeline (stage 2 A5):
/// plan every level first, then build levels, risers, routes, tie-ins and sleeves.
fn run_offline_rule_pipeline(
    proj: &mut Project,
    rb: &ResolvedBrief,
    check_cfg: &BimCheckConfig,
    iterations: &mut Vec<AutoBimIteration>,
    trace_events: &mut Vec<AgentTraceEvent>,
    cancelled: &dyn Fn() -> bool,
) -> PipelineOutcome {
    let brief = &rb.brief;
    let n = brief.levels.max(1);
    let start = brief.level;
    // 2e 1.1: the storeys from `level` up by floor height, new ones on top
    let range = run_storeys(proj, start, n, rb.base != Some(crate::brief::BriefBase::Current));
    let score = |proj: &Project, obstacles: &[([f32; 3], [f32; 3])], issues: &[PipelineIssue]| {
        evaluate_gates(&GateInput { proj, cfg: check_cfg, obstacles, table: None, levels: Some(range.clone()), brief: Some(rb), issues })
    };
    let s0 = score(proj, &brief.ref_obstacles, &[]).total_score;
    let mut notes = rb.notes.clone();
    let mut issues: Vec<PipelineIssue> = Vec::new();
    let record = |iterations: &mut Vec<AutoBimIteration>, trace_events: &mut Vec<AgentTraceEvent>, card: &BimScorecard, issues: &[PipelineIssue], summary: String, built: bool| {
        let accepted = !issues.iter().any(|i| i.critical);
        iterations.push(AutoBimIteration {
            index: iterations.len() + 1,
            stage: AutoBimStage::RuleDraft,
            cli_used: Some("offline-rules".to_string()),
            score_before: s0,
            score_after: card.total_score,
            accepted,
            rollback_reason: (!accepted).then(|| format!("심각한 문제 {}건", issues.iter().filter(|i| i.critical).count())),
            summary: summary.clone(),
            elapsed_ms: 0,
            rolled_back: false,
        });
        // mcp-6: a run that built nothing has no score in its trace
        trace_events.push(AgentTraceEvent::step(&format!("{:?}", AutoBimStage::RuleDraft), "draft", "offline-rules", built.then_some(s0), built.then_some(card), summary));
    };
    let fail = |issues: Vec<PipelineIssue>, iterations: &mut Vec<AutoBimIteration>, trace_events: &mut Vec<AgentTraceEvent>, proj: &Project| {
        let card = score(proj, &brief.ref_obstacles, &issues);
        let summary = issues.iter().map(|i| i.line(proj)).collect::<Vec<_>>().join(" | ");
        record(iterations, trace_events, &card, &issues, summary, false);
        PipelineOutcome { card, obstacles: brief.ref_obstacles.clone(), issues, notes: rb.notes.clone(), failed: true, cancelled: false }
    };

    // 1. plan before touching the project
    let plan = match floorplan::plan_level(&level_spec_for(brief)) {
        Ok(p) => p,
        Err(errs) => {
            let issues = errs.into_iter().map(|e| PipelineIssue::new("plan_level", None, e, true)).collect();
            return fail(issues, iterations, trace_events, proj);
        }
    };
    // 2. levels
    let mut level_notes = match prepare_levels(proj, start, n, brief.floor_height_mm, rb.base != Some(crate::brief::BriefBase::Current)) {
        Err(e) => return fail(vec![PipelineIssue::new("prepare_levels", None, e, true)], iterations, trace_events, proj),
        Ok(said) => said,
    };
    // 2c 2.4: the new plan against the outline of the storey just below
    if let Some(below) = proj.level_below(start).filter(|_| rb.base == Some(crate::brief::BriefBase::Current)) {
        let (mut lo, mut hi) = (p2(f32::INFINITY, f32::INFINITY), p2(f32::NEG_INFINITY, f32::NEG_INFINITY));
        for e in proj.elements.iter().filter(|e| e.level == below) {
            // 2e 1.3: the storey's outline from its walls and rooms; none: nothing said
            let pts: Vec<P2> = match &e.kind {
                Kind::Wall { a, b, .. } | Kind::Room { a, b, .. } => vec![*a, *b],
                _ => continue,
            };
            for q in pts {
                lo = p2(lo.x.min(q.x), lo.y.min(q.y));
                hi = p2(hi.x.max(q.x), hi.y.max(q.y));
            }
        }
        // 2e 1.3: the share of the new plan that stands over the storey below
        let area = brief.width_mm * brief.depth_mm;
        if area > 0.0 && lo.x < hi.x && lo.y < hi.y {
            let ix = (hi.x.min(brief.width_mm) - lo.x.max(0.0)).max(0.0);
            let iy = (hi.y.min(brief.depth_mm) - lo.y.max(0.0)).max(0.0);
            let share = ix * iy / area;
            if share < 0.9 {
                level_notes.push(format!(
                    "주의: 새 평면의 {:.0}%만 아래 {} 위에 있음 (새 평면 x 0~{:.0}, y 0~{:.0} mm, 아래 층 x {:.0}~{:.0}, y {:.0}~{:.0} mm)",
                    (share * 100.0).round(), proj.level_name(below), brief.width_mm, brief.depth_mm, lo.x, hi.x, lo.y, hi.y
                ));
            }
        }
    }
    // fixture problems are reported per level once the fixtures are really placed
    for i in plan.issues.iter().filter(|i| !floorplan::FIXTURE_CODES.contains(&i.code)) {
        issues.push(PipelineIssue::new("plan_level", None, format!("{} {}", i.code, i.message), i.critical).kind(if i.code == "CEILING_LOW" { crate::bimcheck::IssueKind::DuctHeight } else { crate::bimcheck::IssueKind::Run }));
    }
    notes.extend(plan.notes.iter().cloned());
    // deliverables-6: say what was left out, and only state assumptions for systems built
    let mut left_out = Vec::new();
    if !brief.include_tray {
        left_out.push("트레이 제외: 케이블 트레이와 전기 배선 경로를 만들지 않음 (조명과 분전반은 배치)".to_string());
    }
    if !brief.include_sleeves {
        left_out.push("슬리브 제외: 벽·슬래브 자동 표식 생략, 벽 관통 슬리브와 내화 충전은 견적에서 제외 (수동 표식 유지)".to_string());
    }
    notes.extend(left_out.iter().cloned());
    if brief.include_duct {
        notes.push("리턴 공기는 천장 속 리턴으로 가정(리턴 덕트 없음)".to_string());
    }
    let mut assume: Vec<String> = rb.notes.clone();
    assume.extend(plan.notes.iter().cloned());
    assume.extend(level_notes);
    rb.underlays.link_to(proj);
    for u in rb.underlays.iter() {
        assume.push(format!("언더레이 {}를 {}에 연결만 함 (벽을 만들거나 경로 회피에 쓰지 않음, 단위 {:.0} mm로 가정)", u.name, proj.level_name(u.level), u.unit_mm));
    }
    // the boxes of the record: the brief's and the reference IFC's only (2b 1.1); the
    // elements of other storeys are found again in the model when it is scored
    let obstacles = obstacle_list(proj, brief);
    let mut route_boxes = obstacles.clone();
    // 4.1, mcp-3, 2c 1.1: elements of other storeys that reach up (or down) into the
    // target storeys and would stop a route within one storey are in the way, by their
    // real outline; the model is scored with them again (CLASH_HARD_3D,
    // VERTICAL_LINK_BLOCKED, the LEVEL_REACH warning)
    for r in reaching_elements(proj, &range) {
        if r.blocks_routes() {
            route_boxes.extend(r.route_boxes());
        }
    }
    if !brief.external_obstacles.is_empty() {
        assume.push(format!("평면 장애물 {}개는 그 층 바닥부터 위층 바닥까지로 봄", brief.external_obstacles.len()));
    }
    assume.extend(left_out);
    if brief.include_duct {
        assume.push("리턴 공기는 천장 속 리턴으로 가정(리턴 덕트 없음)".to_string());
    }
    // 3. levels from the plan (no diffusers or lights yet), then the riser stubs the
    //    routes start from and a slab sleeve marker per zone on each upper level
    let mut placed_base = Vec::new();
    for i in 0..n {
        placed_base.push(floorplan::apply_level_base(proj, range.0[i], &plan));
    }
    let first_new_id = proj.next_id;
    let risers = place_risers(proj, &plan, &range);
    if risers > 0 {
        // 2c 2.2: the source is under the lowest storey only when nothing is below
        match proj.level_below(start) {
            None => {
                notes.push(format!("입상 스텁 {risers}개 (공급원은 최하층 아래로 가정)"));
                assume.push(format!("입상 스텁 {risers}개, 공급원은 최하층 아래로 가정(입상 바깥 끝은 모델 밖)"));
            }
            Some(b) => {
                notes.push(format!("입상 스텁 {risers}개 (아래 {}부터는 기존 입상에 잇거나 새로 이어야 함, 건물 전체로 검사)", proj.level_name(b)));
                assume.push(format!("입상 스텁 {risers}개, 아래층({})과 이어지는지는 건물 전체로 검사", proj.level_name(b)));
            }
        }
    }
    for i in (1..n).filter(|_| risers > 0 && brief.include_sleeves) {
        for (q, z) in plan.zones.iter().enumerate() {
            let id = proj.add(range.0[i], Kind::Text { p: p2(z.mech_x + 1000.0, plan.rd - 300.0), s: "BWO-SLAB".to_string(), size: 2.5 });
            if let Some(e) = proj.get_mut(id) {
                e.note = format!("BWO-SLAB risers ZONE={}", q + 1);
            }
        }
    }
    let boxes: Vec<autoroute::ObstacleBox3> = route_boxes.iter().map(|(mn, mx)| autoroute::ObstacleBox3 { min: *mn, max: *mx }).collect();
    let hs = plan.heights;
    let mut new_ducts = std::collections::BTreeSet::new();
    for i in 0..n {
        // studio-14: a cancel is seen before each storey
        if cancelled() {
            let card = score(proj, &brief.ref_obstacles, &issues);
            return PipelineOutcome { card, obstacles, issues, notes: assume, failed: true, cancelled: true };
        }
        let lvl = range.0[i];
        // 4. fire pipes first, then the diffusers and lights clear of them, then the rest.
        // Stage 2B fix 0 (1.4 revised): the space over an AHU is free outside its vertical
        // links, but the supply duct is made after the fire pipes: they keep clear the spot
        // where it will drop into the AHU, its centre (the duct root), a square as wide as
        // the duct for the zone airflow (which way it leaves is not known yet), with 50 mm
        // round it, from the AHU top to the storey height
        if brief.include_pipe {
            let mut fire_boxes = boxes.clone();
            if brief.include_duct {
                let (elev, h) = proj.levels.get(lvl).map_or((0.0, brief.floor_height_mm), |l| (l.elev, l.height));
                let lim = crate::airflow::Limits::default();
                for z in &plan.zones {
                    let half = crate::airflow::suggest(z.cmh as f64, hs.h0, &lim).0 * 0.5 + 50.0;
                    fire_boxes.push(autoroute::ObstacleBox3 { min: [z.ahu.x - half, z.ahu.y - half, elev + floorplan::AHU_H_MM], max: [z.ahu.x + half, z.ahu.y + half, elev + h] });
                }
            }
            let r = autoroute::route_level_fire(proj, lvl, hs.fire, &fire_boxes);
            route_issues("fire", lvl, &proj.level_name(lvl), &r, &mut issues, &mut assume);
            notes.push(format!("{} 소화배관 {}개(간선 {}개)", proj.level_name(lvl), r.created.len(), r.trunks));
        }
        let (fx, fx_issues) = floorplan::place_level_fixtures(proj, lvl, &plan);
        // 2d 2.2: a diffuser place not filled is kept with its cell and counted again on
        // the model; the issue line stays for the run's list
        let mut cells = fx.missing_diffusers.iter();
        for it in fx_issues {
            let mut i = PipelineIssue::new("fixtures", Some(lvl), format!("{} {}", it.code, it.message), it.critical).kind(crate::bimcheck::IssueKind::Fixtures);
            if it.code == "FIXTURE_NO_ROOM" {
                if let Some((room, p, (hx, hy), planned)) = cells.next() {
                    i = i.cell(crate::bimcheck::FixtureCell { room: room.clone(), kind: "디퓨저".into(), at: [p.x, p.y], half: hx.min(*hy), planned: *planned, hx: *hx, hy: *hy });
                }
            }
            issues.push(i);
        }
        let base = &placed_base[i];
        notes.push(format!(
            "{}: 실 {}개, 디퓨저 {}개, 헤드 {}개, 조명 {}개, AHU {}대",
            proj.level_name(lvl),
            base.rooms.len(),
            fx.diffusers.len(),
            base.heads.len(),
            fx.lights.len(),
            base.ahus.len()
        ));
        if brief.include_duct {
            let r = autoroute::route_level_ducts(proj, lvl, &autoroute::DuctRouteOpts { z: hs.duct, h0: hs.h0, boxes: &boxes });
            route_issues("ducts", lvl, &proj.level_name(lvl), &r, &mut issues, &mut assume);
            let tallest = r.created.iter().filter_map(|id| proj.get(*id)).filter_map(|e| match &e.kind {
                Kind::Duct { h, .. } => Some(*h),
                _ => None,
            });
            let tallest = tallest.fold(0.0f32, f32::max);
            new_ducts.extend(r.created.iter().copied());
            if tallest > hs.hd + 0.5 {
                issues.push(PipelineIssue::new("ducts", Some(lvl), format!("덕트 높이 {tallest:.0} mm가 높이 계산에 쓴 {:.0} mm보다 큼", hs.hd), true).kind(crate::bimcheck::IssueKind::DuctHeight).height(hs.hd).ids(r.created.clone()));
            }
            notes.push(format!("{} 덕트 {}개", proj.level_name(lvl), r.created.len()));
        }
        if brief.include_tray && brief.include_duct {
            // Only panels placed in this run may move. Keep the wall, door
            // approach and equipment footprint. A vertical tray cannot go
            // through a wide duct even at the end of the original panel.
            for (&id,z) in base.panels.iter().zip(&plan.zones) {
                let blocked=|p:P2|proj.elements.iter().any(|e|e.level==lvl && matches!(e.kind,
                    Kind::Duct{a,b,w,h,z,..} if z+h*0.5>1800. && z-h*0.5<hs.tray-50.
                        && crate::model::seg_dist(p,a,b)<w*0.5+75.));
                if ![-150.,0.,150.].into_iter().all(|dy|blocked(p2(z.panel.x,z.panel.y+dy))) {continue;}
                let Some(room)=plan.rooms.iter().find(|r|r.mech && (r.a.x-z.mech_x).abs()<0.5) else {continue};
                let replacement=(1..=18).flat_map(|k|[k as f32*50.,-(k as f32)*50.]).map(|dy|p2(z.panel.x,z.panel.y+dy)).find(|&p|{
                    p.y>=room.a.y+500. && p.y<=room.b.y-900. && !blocked(p)
                    && ((p.y-z.ahu.y).abs()>=300.+0.5*z.ahu_d || p.x-125.-z.ahu.x-z.ahu_w*0.5>=floorplan::PANEL_FRONT_MM)
                    && proj.elements.iter().filter(|e|e.level==lvl).all(|e|!matches!(e.kind,Kind::Pipe{a,b,dia,..} if crate::model::seg_dist(p,a,b)<305.+crate::mepdim::steel_width(dia)*0.5))
                });
                if let Some(q)=replacement {
                    if let Some(Kind::Panel{p,..})=proj.get_mut(id).map(|e|&mut e.kind){
                        notes.push(format!("분전반 #{id} 트레이 수직 인출부 덕트 이격 확보, 기계실 벽을 따라 {:.0} mm 이동",p.dist(q)));
                        *p=q;
                    }
                }
            }
        }
        if brief.include_pipe && brief.include_duct {
            let r = autoroute::route_level_hydronic(proj, lvl, hs.hydronic, hs.drain, &boxes);
            route_issues("hydronic", lvl, &proj.level_name(lvl), &r, &mut issues, &mut assume);
            notes.push(format!("{} 냉온수/응축수 {}개", proj.level_name(lvl), r.created.len()));
        }
        let (moved, li) = floorplan::clear_lights(proj, lvl, &plan);
        if moved > 0 {
            notes.push(format!("{} 덕트와 배관 아래를 피해 옮긴 조명 {moved}개", proj.level_name(lvl)));
        }
        for it in li {
            issues.push(PipelineIssue::new("fixtures", Some(lvl), format!("{} {}", it.code, it.message), it.critical).kind(crate::bimcheck::IssueKind::Fixtures));
        }
        // the plan step (1.1), as AUTO_TERMINALS uses it: the trays on a copy, and the
        // lights moved off any drop they would leave blocked
        if brief.include_tray {
            let movable: std::collections::BTreeSet<u64> = fx.lights.iter().copied().collect();
            let st = floorplan::settle_fixtures(proj, lvl, &plan.rooms, &movable, &mut |sim: &mut Project| {
                autoroute::route_level_trays(sim, lvl, hs.tray, &boxes);
            });
            if st.moved > 0 {
                notes.push(format!("{} 트레이 경로를 미리 계산해 옮긴 조명 {}개", proj.level_name(lvl), st.moved));
            }
            for it in st.issues {
                issues.push(PipelineIssue::new("fixtures", Some(lvl), format!("{} {}", it.code, it.message), it.critical).kind(crate::bimcheck::IssueKind::Fixtures));
            }
        }
        if brief.include_tray {
            let r = autoroute::route_level_trays(proj, lvl, hs.tray, &boxes);
            route_issues("trays", lvl, &proj.level_name(lvl), &r, &mut issues, &mut assume);
            notes.push(format!("{} 트레이 {}개", proj.level_name(lvl), r.created.len()));
        }
    }
    // A shallow branch centred on a deeper duct can leave the diffuser
    // neck behind that duct. Use the parent depth for the affected takeoff
    // so the centreline stays continuous and both soffits meet. Keep the
    // full section within the reserved band, before sleeves and tie-ins.
    if !new_ducts.is_empty() {
        use crate::mepnet::{run_of, shadowed_links, vertical_links, box_quad, quads_overlap};
        let links = vertical_links(proj);
        for (link, by) in shadowed_links(proj, &links, BimCheckConfig::default().clash_tolerance_mm) {
            if !new_ducts.contains(&link.run) || !new_ducts.contains(&by)
                || !link.fixture.is_some_and(|id| proj.get(id).is_some_and(|e| matches!(e.kind, Kind::Terminal { .. }))) {
                continue;
            }
            let Some(branch) = proj.get(link.run).and_then(run_of) else { continue };
            let Some(parent) = proj.get(by).and_then(run_of) else { continue };
            let bottom = parent.base;
            if parent.z != branch.z || parent.h > hs.hd || bottom <= link.z_bot || bottom >= branch.base
                || branch.w > parent.w || branch.a.dist(parent.b) > 1. { continue; }
            let elev = proj.levels[link.level].elev;
            let q = branch.quad();
            let top = parent.zr().1;
            if boxes.iter().any(|b| b.min[2] < elev + top && b.max[2] > elev + bottom
                && quads_overlap(&q, &box_quad(b.min[0], b.min[1], b.max[0], b.max[1]), 0.)) { continue; }
            if proj.elements.iter().filter(|e| e.level == link.level).filter_map(run_of).any(|r|
                r.class != branch.class && r.zr().1 > bottom && r.zr().0 < top
                    && quads_overlap(&q, &r.quad(), 0.)) { continue; }
            if let Some(Kind::Duct { h, .. }) = proj.get_mut(link.run).map(|e| &mut e.kind) {
                *h = parent.h;
            }
        }
    }
    // 5. tie-ins, then the sleeves once
    for tie in &brief.tie_ins {
        match autoroute::route_tie_in(proj, tie, &route_boxes, 50.0) {
            Ok(rep) => {
                if rep.blocked > 0 {
                    // 2d 2.1: the blocked pieces are counted again like any other blocked piece
                    issues.push(PipelineIssue::new("tie_in", Some(tie.level), rep.message(&tie.name), true).kind(crate::bimcheck::IssueKind::Blocked).ids(rep.blocked_ids.clone()));
                }
                notes.push(rep.message(&tie.name));
                // brief-17: the height difference is in the report too
                assume.push(rep.message(&tie.name));
            }
            Err(e) => issues.push(PipelineIssue::new("tie_in", Some(tie.level), e, true).kind(crate::bimcheck::IssueKind::TieIn)),
        }
    }
    // 2e 2.4: the new riser stubs carry what the whole building puts on them, the
    // storeys there before too, counted on the model once it is routed; the stubs there
    // before are not changed (an undersized one is a defect with a SET to fix it)
    let new_stubs: std::collections::BTreeSet<u64> = proj.elements.iter().filter(|e| e.id >= first_new_id && e.note.starts_with("RISER ")).map(|e| e.id).collect();
    // The saved run is finalized after scoring. Use its inputs during sizing
    // too, or the AHU and the riser are calculated for different cities.
    if !brief.engineering.0.is_empty() {
        proj.run_table=proj.run_table.with_run(proj,rb,&range,&rb.made_levels,&issues,&assume,Vec::new());
    }
    let resized = crate::mepnet::size_new_risers(proj, &new_stubs);
    if resized > 0 {
        assume.push(format!("입상 스텁 {resized}개의 크기를 지금 모델의 부하(위아래 층 포함)로 정함"));
    }
    if brief.include_sleeves {
        // studio-7: only the target storeys get (or lose) markers
        for lvl in range.iter() {
            match macro_auto_sleeves(proj, Some(lvl)) {
                Ok(m) => {
                    if m.warn {
                        assume.push(format!("{} {}", proj.level_name(lvl), m.text));
                    }
                    notes.push(m.text);
                }
                Err(e) => issues.push(PipelineIssue::new("sleeves", Some(lvl), e, true).kind(crate::bimcheck::IssueKind::Sleeves)),
            }
        }
    }
    // brief-16: the spacing only sets the grid; the report says how wide it really is
    if let Some((s, room, lvl)) = crate::bimcheck::max_diffuser_spacing(proj, Some(&range)) {
        assume.push(format!("디퓨저 자동 배치 최대 간격 {:.0} mm, 실제 최대 간격 {s:.0} mm ({} {room})", brief.terminal_spacing_mm, proj.level_name(lvl)));
    }
    // 6. score
    // 2c 2.4: this run's storeys only
    let links: Vec<crate::mepnet::VerticalLink> = crate::mepnet::vertical_links(proj).into_iter().filter(|l| range.contains(&l.level)).collect();
    if !links.is_empty() {
        assume.push(format!("{} (이번 실행 층만, 견적에는 수평 구간과 같은 단가, 할증, 손실률로 포함)", crate::mepnet::links_summary(&links)));
    }
    let card = score(proj, &obstacles, &issues);
    let mut summary = notes.join(" | ");
    if !issues.is_empty() {
        summary.push_str(&format!(" | 문제 {}건: {}", issues.len(), issues.iter().map(|i| i.line(proj)).collect::<Vec<_>>().join("; ")));
    }
    record(iterations, trace_events, &card, &issues, summary, true);
    PipelineOutcome { card, obstacles, issues, notes: assume, failed: false, cancelled: false }
}

/// 2f 2.2: risers an earlier run made, unchanged since (the as-made values in the table
/// still match), grown to the load storeys added by this run put on them. Never shrunk;
/// one that would clash after growing is left as it is (and stays critical). Returns the
/// model and separate size and flow notes for the answer and the report.
fn grow_earlier_risers(proj: &Project, base: &Project, range: &crate::model::Storeys, rb: &ResolvedBrief, tolerance: f32) -> Option<(Project, Vec<String>)> {
    let made: std::collections::BTreeMap<u64, &crate::runtable::RiserMade> = base.run_table.rows.iter().filter(|r| !range.contains(&r.level)).flat_map(|r| r.risers.iter().map(|m| (m.id, m))).collect();
    if made.is_empty() {
        return None;
    }
    // (id, storey, name, from, to)
    let mut grow: Vec<(u64, usize, String, f32, f32)> = Vec::new();
    let mut updated_tags = Vec::new();
    for gr in crate::mepnet::riser_groups(proj) {
        if !gr.sized() {
            continue;
        }
        for s in &gr.stubs {
            let Some(need) = gr.need(s.carried) else { continue };
            let (Some(m), Some(e)) = (made.get(&s.id), proj.get(s.id)) else { continue };
            // Earlier automatic Q tags are snapshots of the floors then served.
            // Refresh only unchanged, recorded runs. User edits remain authoritative.
            if !m.unchanged(e) || !matches!(e.kind, Kind::Pipe { .. }) { continue; }
            if matches!(e.kind, Kind::Pipe {sys:PipeSys::HwSupply | PipeSys::HwReturn,..})
                && s.carried > 0. && mepeng::pipe_q_lpm(&e.note).is_some() {
                let new = format!("Q={:.1}LPM", s.carried);
                let note = e.note.split_whitespace().map(|token| if token.starts_with("Q=") {new.as_str()} else {token}).collect::<Vec<_>>().join(" ");
                if note != e.note { updated_tags.push((e.id, note)); }
            }
            if s.size + 0.5 < need {
                let name = gr.stub_name(proj, s);
                let name = name.split(" 입상 #").next().unwrap_or(&name).to_string();
                grow.push((s.id, s.level, name, s.size, need));
            }
        }
    }
    if grow.is_empty() && updated_tags.is_empty() {
        return None;
    }
    // a grown riser that now clashes with something it did not clash with is not grown
    let table = base.run_table.with_run(proj, rb, range, &rb.made_levels, &[], &[], Vec::new());
    let obstacles = table.obstacles(proj);
    let references = |p: &Project, id| crate::bimcheck::pipe_reference_partners(p, id, tolerance.max(0.0), &obstacles, &table.building);
    let mut checked = proj.clone();
    grow.retain(|g| {
        let (refs, path) = references(&checked, g.0);
        let before = crate::clash::run_partners(&checked, g.0, tolerance);
        let Some(Kind::Pipe { dia, .. }) = checked.get_mut(g.0).map(|e| &mut e.kind) else { return false };
        let old = *dia;
        *dia = g.4;
        if crate::clash::run_partners(&checked, g.0, tolerance).iter().all(|(id,d)|
            before.get(id).is_some_and(|prev| d[0] <= prev[0] && d[1] <= prev[1])) {
            let (after, gaps) = references(&checked, g.0);
            if after.iter().all(|(id, depth)| refs.get(id).is_some_and(|old| (0..3).all(|k| depth[k] <= old[k])))
                && gaps.iter().all(|gp| gp.covered_by(&path)) {
                return true;
            }
        }
        if let Some(Kind::Pipe { dia, .. }) = checked.get_mut(g.0).map(|e| &mut e.kind) { *dia = old; }
        false
    });
    if grow.is_empty() && updated_tags.is_empty() { return None; }
    let tag_count = updated_tags.len();
    for (id, note) in updated_tags {
        if let Some(e) = checked.get_mut(id) { e.note = note; }
    }
    let mut levels: Vec<usize> = grow.iter().map(|g| g.1).collect();
    levels.sort_by(|a, b| proj.levels.get(*a).map_or(0.0, |x| x.elev).total_cmp(&proj.levels.get(*b).map_or(0.0, |x| x.elev)));
    levels.dedup();
    let names: Vec<String> = levels.iter().map(|&l| proj.level_name(l)).collect();
    let each: Vec<String> = grow.iter().map(|g| format!("{} DN{:.0}에서 DN{:.0}", g.2, g.3, g.4)).collect();
    let mut changes = Vec::new();
    if !grow.is_empty() {
        changes.push(format!("{} 입상 {}개를 키움: {}", names.join(", "), grow.len(), each.join(", ")));
    }
    if tag_count > 0 {
        changes.push(format!("추가 층 부하를 반영해 자동 생성 입상 {tag_count}개의 Q 갱신"));
    }
    Some((checked, changes))
}

/// Run the full 3-CLI autonomous BIM state machine (with offline fallback). The run is
/// scored once per step with one check input (brief, levels, boxes, issues); every
/// output of the run uses `AutoBimResult::scorecard`.
pub fn run_autonomous_bim_loop(
    base_proj: &Project,
    rb: &ResolvedBrief,
    cfg: &AutoBimConfig,
    cancel: Option<&CliCancelHandle>,
) -> AutoBimResult {
    // 2c 2.1: the storeys there before a base=current run go with the record
    let mut rb_kept = rb.clone();
    if rb.base == Some(crate::brief::BriefBase::Current) {
        rb_kept.kept_levels = base_proj.levels.len();
    }
    let range = run_storeys(base_proj, rb.brief.level, rb.brief.levels.max(1), rb.base != Some(crate::brief::BriefBase::Current));
    rb_kept.made_levels = crate::bimcheck::made_by(&rb_kept, &range);
    // 2f 1.2: reference boxes and ceilings not written are the earlier runs', whole; the
    // new placement avoids them
    let given_refs = rb.explicit.contains("ref_obstacles") || rb.explicit.contains("ref_ifc_path");
    if rb.base == Some(crate::brief::BriefBase::Current) && !given_refs {
        let b = &base_proj.run_table.building;
        if !b.ref_boxes.is_empty() || !b.ref_coverings.is_empty() {
            rb_kept.brief.ref_obstacles = b.ref_boxes.clone();
            rb_kept.ifc_boxes = b.ref_ifc_boxes;
            rb_kept.ifc_owner = b.ref_ifc_owner.clone();
            rb_kept.brief.ref_coverings = b.ref_coverings.clone();
            rb_kept.brief.ref_slabs = b.ref_slabs.clone();
        }
    }
    let rb = &rb_kept;
    let brief = &rb.brief;
    let check_cfg = check_cfg_for(rb, &cfg.check_cfg);
    let mut proj = base_proj.clone();
    // studio-16: a new model carries the brief's name (saved file, model.planbom)
    if rb.base != Some(crate::brief::BriefBase::Current) && !brief.project_name.trim().is_empty() {
        proj.name = brief.project_name.clone();
    }
    // Stage 5 O1: a new model's GUID comes from the confirmed brief; a run on the
    // current model keeps the model's.
    if rb.base != Some(crate::brief::BriefBase::Current) || proj.guid.is_empty() {
        let text = serde_json::to_string(brief).unwrap_or_default();
        proj.guid = crate::openbim::ifc_guid_from_bytes(format!("brief:{text}").as_bytes());
    }
    let mut iterations = Vec::new();
    let mut trace_events = Vec::new();
    let initial_card = evaluate_gates(&GateInput { proj: &proj, cfg: &check_cfg, obstacles: &brief.ref_obstacles, table: None, levels: Some(range.clone()), brief: Some(rb), issues: &[] });
    let initial_score = initial_card.total_score;
    let is_cancelled = || cancel.is_some_and(|h| h.is_cancelled());
    let done = |mut project: Project, mut card: BimScorecard, stage: AutoBimStage, iterations: Vec<AutoBimIteration>, mut trace_events: Vec<AgentTraceEvent>, summary: String, issues: Vec<PipelineIssue>, notes: Vec<String>, obstacles: Vec<([f32; 3], [f32; 3])>, built: bool| {
        // 2f 1: the run goes into the model's table (a new model starts a new one)
        if built {
            let risers: Vec<crate::runtable::RiserMade> = project.elements.iter().filter(|e| range.contains(&e.level) && e.note.starts_with("RISER ")).map(crate::runtable::RiserMade::of).collect();
            project.run_table = base_proj.run_table.with_run(&project, rb, &range, &rb.made_levels, &issues, &notes, risers);
            // 2f 2.2: a riser of an earlier run this run grew is as made again
            for row in project.run_table.rows.iter_mut().filter(|r| !range.contains(&r.level)) {
                for m in row.risers.iter_mut() {
                    if let (Some(now), Some(was)) = (project.elements.iter().find(|e| e.id == m.id), base_proj.elements.iter().find(|e| e.id == m.id)) {
                        if m.unchanged(was) && !m.unchanged(now) {
                            *m = crate::runtable::RiserMade::of(now);
                        }
                    }
                }
            }
        }
        let mut summary = summary;
        if built {
            let actual = score_with_table(&project, &check_cfg);
            let target = project.run_table.target().and_then(|s| s.value).unwrap_or(check_cfg.min_pass_score as f64);
            if actual.headline() != card.headline() || (target - check_cfg.min_pass_score as f64).abs() > 0.0001 {
                summary = format!("{}: {:.1} -> {:.1} ({}, 목표 {target:.1}, 반복 {}회)", package_name(None, &project, rb).replace(['\r','\n'], " "), initial_score, actual.total_score, actual.headline(), iterations.len());
                if !issues.is_empty() { summary.push_str(&format!(", 문제 {}건: {}", issues.len(), issues.iter().map(|i| i.line(&project)).collect::<Vec<_>>().join("; "))); }
            }
            card = actual;
        }
        // mcp-6: nothing built: no score or grade anywhere, the first reason says why
        if !built {
            let why = issues.iter().filter(|i| i.critical).map(|i| i.line(&project)).collect::<Vec<_>>().join("; ");
            let why = if why.is_empty() { summary.clone() } else { why };
            // only the failure and its causes: there is no model to compare with the brief;
            // a cancel is not a failure (studio-14)
            card.verdict_reasons = if matches!(stage, AutoBimStage::Cancelled) { vec![format!("취소됨: {summary}")] } else { vec![format!("생성 실패: {why}")] };
            card.defects.retain(|d| d.code != "BRIEF_MISMATCH");
            card.grade = "-".to_string();
            // 1.2: a run that built nothing fails, whatever the empty model scores
            if !matches!(stage, AutoBimStage::Cancelled) {
                card.verdict = Verdict::Fail;
                card.all_passed = false;
            }
        }
        trace_events.push(AgentTraceEvent::summary_line(&card, built));
        AutoBimResult {
        project,
        final_score: card.total_score,
        passed: card.verdict == Verdict::Pass && stage == AutoBimStage::Completed,
        scorecard: card,
        initial_score,
        stage,
        iterations,
        trace_events,
        summary,
        issues,
        notes,
        brief: rb.clone(),
        obstacles,
        built,
        levels: range.clone(),
    }
    };

    // Stage 1: IngestInputs
    if is_cancelled() {
        return done(proj, initial_card, AutoBimStage::Cancelled, iterations, trace_events, "사용자 요청으로 취소되었습니다.".to_string(), Vec::new(), Vec::new(), brief.ref_obstacles.clone(), false);
    }


    // Always start from the deterministic draft.
    let outcome = run_offline_rule_pipeline(&mut proj, rb, &check_cfg, &mut iterations, &mut trace_events, &is_cancelled);
    let mut issues = outcome.issues;
    let mut notes = outcome.notes;
    let obstacles = outcome.obstacles;
    if outcome.cancelled {
        return done(base_proj.clone(), outcome.card, AutoBimStage::Cancelled, iterations, trace_events, "사용자 요청으로 취소되었습니다.".to_string(), issues, notes, obstacles, false);
    }
    if outcome.failed {
        let summary = format!(
            "{}: 생성 실패, 모델을 바꾸지 않음 ({})",
            brief.project_name.replace(['\r', '\n'], " "),
            issues.iter().map(|i| i.line(&proj)).collect::<Vec<_>>().join("; ")
        );
        return done(proj, outcome.card, AutoBimStage::Failed, iterations, trace_events, summary, issues, notes, obstacles, false);
    }
    let score = |p: &Project| evaluate_gates(&GateInput { proj: p, cfg: &check_cfg, obstacles: &obstacles, table: None, levels: Some(range.clone()), brief: Some(rb), issues: &issues });
    let mut cur_card = outcome.card;
    // 2f 2.2: risers of earlier runs grow with the storeys added (one undo step with the run)
    if rb.base == Some(crate::brief::BriefBase::Current) {
        if let Some((grown, changes)) = grow_earlier_risers(&proj, base_proj, &range, rb, check_cfg.clash_tolerance_mm) {
            proj = grown;
            cur_card = score(&proj);
            notes.extend(changes);
        }
    }
    if !cfg.offline_mode && !is_cancelled(){
        if let Some(cli)=cfg.available_clis.first().filter(|c|c.can_edit()){
            let local=CliCancelHandle::new();
            let token=cancel.unwrap_or(&local);
            let empty=Project::blank();
            let before=if rb.base==Some(crate::brief::BriefBase::Current){base_proj}else{&empty};
            let stage=repair::Repair{before,range:range.clone(),obstacles:&obstacles,cfg:&check_cfg,cli,max:cfg.max_repair_iters,cancel:token};
            let grade=|p:&Project,current:&[PipelineIssue]|evaluate_gates(&GateInput{proj:p,cfg:&check_cfg,obstacles:&obstacles,table:None,levels:Some(range.clone()),brief:Some(rb),issues:current});
            let mut ask=|req:&aicli::CliRequest,c:&CliCancelHandle|{
                if let Some(ui)=&cfg.approval{return ui.send(req,c);}
                if cfg.headless{
                    eprintln!("{} {} · {} · {} bytes",req.cli.kind.id(),req.cli.version,req.cli.vendor(),req.bytes());
                    aicli::run_cli(req,c)
                }else{aicli::CliRun::empty(req,aicli::CliOutcome::Cancelled)}
            };
            stage.run(&mut proj,&mut cur_card,&mut issues,&mut notes,&mut iterations,&mut trace_events,&grade,&mut ask);
        }
    }
    let critical = issues.iter().filter(|i| i.critical).count();
    // records-11: the name every file of the package uses
    let mut summary = format!(
        "{}: {:.1} -> {:.1} ({}, 목표 {:.1}, 반복 {}회)",
        package_name(None, base_proj, rb).replace(['\r', '\n'], " "),
        initial_score,
        cur_card.total_score,
        cur_card.headline(),
        check_cfg.min_pass_score,
        iterations.len()
    );
    if !issues.is_empty() {
        summary.push_str(&format!(", 문제 {}건(심각 {critical}): {}", issues.len(), issues.iter().map(|i| i.line(&proj)).collect::<Vec<_>>().join("; ")));
    }
    done(proj, cur_card, if is_cancelled(){AutoBimStage::Cancelled}else{AutoBimStage::Completed}, iterations, trace_events, summary, issues, notes, obstacles, true)
}

// ---------------------------------------------------------------------------
// 4. Lightweight Plan/Iso3D PNG Renderer & Delivery Package (Phase 5)
// ---------------------------------------------------------------------------

fn encode_png_rgba(w: u32, h: u32, rgba: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    {
        let mut encoder = png::Encoder::new(Cursor::new(&mut out), w, h);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        if let Ok(mut writer) = encoder.write_header() {
            let _ = writer.write_image_data(rgba);
        }
    }
    out
}

fn draw_line(buf: &mut [u8], w: i32, h: i32, x0: i32, y0: i32, x1: i32, y1: i32, col: [u8; 4]) {
    let mut x = x0;
    let mut y = y0;
    let dx = (x1 - x0).abs();
    let sx = if x0 < x1 { 1 } else { -1 };
    let dy = -(y1 - y0).abs();
    let sy = if y0 < y1 { 1 } else { -1 };
    let mut err = dx + dy;
    for _ in 0..4096 {
        if x >= 0 && x < w && y >= 0 && y < h {
            let idx = ((y * w + x) * 4) as usize;
            buf[idx..idx + 4].copy_from_slice(&col);
        }
        if x == x1 && y == y1 {
            break;
        }
        let e2 = 2 * err;
        if e2 >= dy {
            err += dy;
            x += sx;
        }
        if e2 <= dx {
            err += dx;
            y += sy;
        }
    }
}

/// Pure-Rust offscreen 2D plan of one level, encoded to PNG (the MCP render tool and the
/// delivery bundle's views/plan.png; moved here from mcp.rs, which is not in the wasm build).
pub fn render_plan_png(proj: &Project, level: usize, width: usize, height: usize) -> Vec<u8> {
    render_plan_png_named(proj, level, width, height, None)
}

/// The storey of the delivery bundle's views/plan.png (5B-2 fix): the lowest at or above
/// the ground (floor height 0 or more), else the lowest.
pub fn bundle_plan_level(proj: &Project) -> usize {
    let order = proj.levels_by_height();
    order.iter().copied().find(|&l| proj.levels[l].elev >= 0.0).or_else(|| order.first().copied()).unwrap_or(0)
}

/// 5 x 7 glyphs (rows top down, 5 low bits) of the ASCII the plan picture's storey name
/// uses; lower case is drawn as upper case, anything else as a blank.
fn glyph5x7(c: char) -> [u8; 7] {
    match c.to_ascii_uppercase() {
        '0' => [14, 17, 19, 21, 25, 17, 14],
        '1' => [4, 12, 4, 4, 4, 4, 14],
        '2' => [14, 17, 1, 2, 4, 8, 31],
        '3' => [31, 2, 4, 2, 1, 17, 14],
        '4' => [2, 6, 10, 18, 31, 2, 2],
        '5' => [31, 16, 30, 1, 1, 17, 14],
        '6' => [6, 8, 16, 30, 17, 17, 14],
        '7' => [31, 1, 2, 4, 8, 8, 8],
        '8' => [14, 17, 17, 14, 17, 17, 14],
        '9' => [14, 17, 17, 15, 1, 2, 12],
        'A' => [14, 17, 17, 31, 17, 17, 17],
        'B' => [30, 17, 17, 30, 17, 17, 30],
        'C' => [14, 17, 16, 16, 16, 17, 14],
        'D' => [28, 18, 17, 17, 17, 18, 28],
        'E' => [31, 16, 16, 30, 16, 16, 31],
        'F' => [31, 16, 16, 30, 16, 16, 16],
        'G' => [14, 17, 16, 23, 17, 17, 15],
        'H' => [17, 17, 17, 31, 17, 17, 17],
        'I' => [14, 4, 4, 4, 4, 4, 14],
        'J' => [7, 2, 2, 2, 2, 18, 12],
        'K' => [17, 18, 20, 24, 20, 18, 17],
        'L' => [16, 16, 16, 16, 16, 16, 31],
        'M' => [17, 27, 21, 21, 17, 17, 17],
        'N' => [17, 17, 25, 21, 19, 17, 17],
        'O' => [14, 17, 17, 17, 17, 17, 14],
        'P' => [30, 17, 17, 30, 16, 16, 16],
        'Q' => [14, 17, 17, 17, 21, 18, 13],
        'R' => [30, 17, 17, 30, 20, 18, 17],
        'S' => [15, 16, 16, 14, 1, 1, 30],
        'T' => [31, 4, 4, 4, 4, 4, 4],
        'U' => [17, 17, 17, 17, 17, 17, 14],
        'V' => [17, 17, 17, 17, 17, 10, 4],
        'W' => [17, 17, 17, 21, 21, 21, 10],
        'X' => [17, 17, 10, 4, 10, 17, 17],
        'Y' => [17, 17, 17, 10, 4, 4, 4],
        'Z' => [31, 1, 2, 4, 8, 16, 31],
        '(' => [2, 4, 8, 8, 8, 4, 2],
        ')' => [8, 4, 2, 2, 2, 4, 8],
        '[' => [14, 8, 8, 8, 8, 8, 14],
        ']' => [14, 2, 2, 2, 2, 2, 14],
        '+' => [0, 4, 4, 31, 4, 4, 0],
        '-' => [0, 0, 0, 31, 0, 0, 0],
        '.' => [0, 0, 0, 0, 0, 12, 12],
        ',' => [0, 0, 0, 0, 12, 4, 8],
        ':' => [0, 12, 12, 0, 12, 12, 0],
        '/' => [0, 1, 2, 4, 8, 16, 0],
        '_' => [0, 0, 0, 0, 0, 0, 31],
        '#' => [10, 10, 31, 10, 31, 10, 10],
        _ => [0; 7],
    }
}

/// `render_plan_png` with `label` (the storey's name) written at the top left, in 5 x 7
/// glyphs at twice their size on a white box.
pub fn render_plan_png_named(proj: &Project, level: usize, width: usize, height: usize, label: Option<&str>) -> Vec<u8> {
    let mut pixels = vec![248u8; width * height * 4];
    for p in pixels.chunks_exact_mut(4) {
        p[0] = 248;
        p[1] = 250;
        p[2] = 252;
        p[3] = 255;
    }

    let (mut min_x, mut min_y, mut max_x, mut max_y) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
    for e in proj.elements.iter().filter(|e| e.level == level) {
        for pt in proj.elem_points(e) {
            min_x = min_x.min(pt.x);
            min_y = min_y.min(pt.y);
            max_x = max_x.max(pt.x);
            max_y = max_y.max(pt.y);
        }
    }
    if min_x > max_x {
        min_x = 0.0;
        min_y = 0.0;
        max_x = 10000.0;
        max_y = 8000.0;
    }
    let pad = 0.1 * (max_x - min_x).max(max_y - min_y).max(1000.0);
    min_x -= pad;
    min_y -= pad;
    max_x += pad;
    max_y += pad;
    let sx = (width as f32) / (max_x - min_x).max(1.0);
    let sy = (height as f32) / (max_y - min_y).max(1.0);
    let s = sx.min(sy);
    let ox = (width as f32 - (max_x - min_x) * s) * 0.5;
    let oy = (height as f32 - (max_y - min_y) * s) * 0.5;

    let to_px = |p: P2| -> (i32, i32) {
        let x = (ox + (p.x - min_x) * s) as i32;
        let y = (height as f32 - (oy + (p.y - min_y) * s)) as i32;
        (x, y)
    };

    let put = |buf: &mut [u8], x: i32, y: i32, rgb: [u8; 3]| {
        if x >= 0 && y >= 0 && (x as usize) < width && (y as usize) < height {
            let idx = ((y as usize) * width + (x as usize)) * 4;
            buf[idx] = rgb[0];
            buf[idx + 1] = rgb[1];
            buf[idx + 2] = rgb[2];
            buf[idx + 3] = 255;
        }
    };

    let draw_line = |buf: &mut [u8], a: (i32, i32), b: (i32, i32), rgb: [u8; 3]| {
        let dx = (b.0 - a.0).abs();
        let dy = (b.1 - a.1).abs();
        let steps = dx.max(dy).max(1);
        for i in 0..=steps {
            let t = i as f32 / steps as f32;
            let x = (a.0 as f32 + (b.0 - a.0) as f32 * t) as i32;
            let y = (a.1 as f32 + (b.1 - a.1) as f32 * t) as i32;
            put(buf, x, y, rgb);
            put(buf, x + 1, y, rgb);
            put(buf, x, y + 1, rgb);
        }
    };

    for e in proj.elements.iter().filter(|e| e.level == level) {
        match &e.kind {
            Kind::Wall { a, b, .. } => draw_line(&mut pixels, to_px(*a), to_px(*b), [40, 48, 60]),
            Kind::Duct { a, b, .. } => draw_line(&mut pixels, to_px(*a), to_px(*b), [47, 47, 200]),
            Kind::Pipe { a, b, .. } => draw_line(&mut pixels, to_px(*a), to_px(*b), [208, 36, 140]),
            Kind::Tray { a, b, .. } => draw_line(&mut pixels, to_px(*a), to_px(*b), [120, 120, 120]),
            Kind::Equip { p, w, d, rot, .. } => {
                let c = crate::model::rect_corners(*p, *w, *d, *rot);
                for i in 0..4 {
                    draw_line(&mut pixels, to_px(c[i]), to_px(c[(i + 1) % 4]), [16, 130, 90]);
                }
            }
            Kind::Terminal { p, .. } | Kind::Sprinkler { p, .. } | Kind::Light { p, .. } => {
                let (cx, cy) = to_px(*p);
                for dy in -3..=3 {
                    for dx in -3..=3 {
                        put(&mut pixels, cx + dx, cy + dy, [16, 150, 180]);
                    }
                }
            }
            _ => {}
        }
    }

    if let Some(text) = label {
        let (k, x0, y0) = (2usize, 6usize, 6usize);
        let n = text.chars().count();
        let (bw, bh) = ((n * 6 + 2) * k, 9 * k);
        for y in y0.saturating_sub(k)..(y0 + bh).min(height) {
            for x in x0.saturating_sub(k)..(x0 + bw).min(width) {
                let i = (y * width + x) * 4;
                pixels[i..i + 4].copy_from_slice(&[255, 255, 255, 255]);
            }
        }
        for (ci, c) in text.chars().enumerate() {
            for (row, bits) in glyph5x7(c).iter().enumerate() {
                for col in 0..5 {
                    if bits & (16 >> col) == 0 {
                        continue;
                    }
                    for dy in 0..k {
                        for dx in 0..k {
                            let (x, y) = (x0 + k + (ci * 6 + col) * k + dx, y0 + row * k + dy);
                            if x < width && y < height {
                                let i = (y * width + x) * 4;
                                pixels[i..i + 4].copy_from_slice(&[30, 36, 46, 255]);
                            }
                        }
                    }
                }
            }
        }
    }
    let mut out = Vec::new();
    {
        let mut enc = png::Encoder::new(&mut out, width as u32, height as u32);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        if let Ok(mut w) = enc.write_header() {
            let _ = w.write_image_data(&pixels);
        }
    }
    out
}

fn render_iso3d_png(proj: &Project, w: u32, h: u32) -> Vec<u8> {
    let mut buf = vec![0xF0u8; (w * h * 4) as usize];
    for p in buf.chunks_exact_mut(4) {
        p[0] = 0xEC;
        p[1] = 0xF0;
        p[2] = 0xF6;
        p[3] = 255;
    }
    let iso = |x: f32, y: f32, z: f32| -> (f32, f32) {
        ((x - y) * 0.866, (x + y) * 0.45 - z * 0.8)
    };
    let mut min_u = f32::MAX;
    let mut min_v = f32::MAX;
    let mut max_u = f32::MIN;
    let mut max_v = f32::MIN;
    let mut segs: Vec<((f32, f32), (f32, f32), [u8; 4])> = Vec::new();
    for e in &proj.elements {
        let elev = proj.levels.get(e.level).map(|l| l.elev).unwrap_or(0.0);
        if let Some((a, b)) = e.ends() {
            let (z, col) = match &e.kind {
                Kind::Wall { h: wh, .. } => (elev + *wh * 0.5, [0x2A, 0x2F, 0x3A, 255]),
                Kind::Duct { z, .. } => (elev + *z, [0x2F, 0x4F, 0xC8, 255]),
                Kind::Pipe { z, .. } => (elev + *z, [0x1E, 0x8C, 0x3C, 255]),
                Kind::Tray { z, .. } => (elev + *z, [0xC8, 0x7A, 0x00, 255]),
                _ => (elev, [0x66, 0x6E, 0x7A, 255]),
            };
            let u0 = iso(a.x, a.y, z);
            let u1 = iso(b.x, b.y, z);
            min_u = min_u.min(u0.0).min(u1.0);
            max_u = max_u.max(u0.0).max(u1.0);
            min_v = min_v.min(u0.1).min(u1.1);
            max_v = max_v.max(u0.1).max(u1.1);
            segs.push((u0, u1, col));
        }
    }
    if min_u >= max_u || min_v >= max_v {
        return encode_png_rgba(w, h, &buf);
    }
    let pad = 24.0;
    let scale = ((w as f32 - pad * 2.0) / (max_u - min_u).max(1.0))
        .min((h as f32 - pad * 2.0) / (max_v - min_v).max(1.0));
    for (p0, p1, col) in segs {
        let x0 = (pad + (p0.0 - min_u) * scale) as i32;
        let y0 = (pad + (p0.1 - min_v) * scale) as i32;
        let x1 = (pad + (p1.0 - min_u) * scale) as i32;
        let y1 = (pad + (p1.1 - min_v) * scale) as i32;
        draw_line(&mut buf, w as i32, h as i32, x0, y0, x1, y1, col);
    }
    encode_png_rgba(w, h, &buf)
}

/// Complete standard BIM delivery package containing the 12 required deliverables.
#[derive(Clone, Debug)]
pub struct DeliveryPackage {
    pub files: Vec<(String, Vec<u8>)>,
    pub scorecard: BimScorecard,
}

pub fn build_delivery_package(
    proj: &Project,
    project_name: &str,
    card: &BimScorecard,
    result_summary: &str,
) -> DeliveryPackage {
    build_delivery_package_with_trace(proj, project_name, card, result_summary, &[], &[], &[], None)
}

/// The package of a finished run: its model, its one scorecard, its brief and issues.
pub fn build_run_package(res: &AutoBimResult) -> DeliveryPackage {
    with_storey_sources(build_delivery_package_with_trace(&res.project, &package_name(None, &res.project, &res.brief), &res.scorecard, &res.summary, &res.trace_events, &res.notes, &res.issues, Some(&res.brief)), &res.project)
}

/// What a run that could not build the model writes: the report (first line `생성 실패`,
/// no score) and the trace. No drawings, IFC, estimate, COBie or ZIP.
pub fn failed_run_files(res: &AutoBimResult) -> Vec<(String, Vec<u8>)> {
    let why = res.issues.iter().filter(|i| i.critical).map(|i| i.line(&res.project)).collect::<Vec<_>>().join("; ");
    let mut md = format!("# 생성 실패: {why}\n\n");
    md.push_str(&format!("- **판정**: 미달 (모델을 만들지 못함)\n- **품질 점수**: -\n- **모델 값으로 확인한 비율**: -\n- **심각 문제**: {}건\n", res.issues.iter().filter(|i| i.critical).count()));
    md.push_str("\n## 문제 목록\n\n");
    for i in &res.issues {
        md.push_str(&format!("- {}\n", i.line(&res.project)));
    }
    md.push_str("\n## 사용한 입력\n\n");
    md.push_str(&res.brief.input_table_md_in(&res.project));
    md.push_str("\nPDF, IFC, 견적, COBie, ZIP은 만들지 않았습니다.\n");
    vec![
        ("bim-verification-report.md".to_string(), md.into_bytes()),
        ("agent-trace.jsonl".to_string(), agent_trace_to_jsonl(&res.trace_events).into_bytes()),
    ]
}

/// Files a delivery package writes (to warn about files of an earlier run).
pub const DELIVERY_FILE_NAMES: [&str; 27] = [
    "model.planbom",
    "model.ifc",
    "model.step",
    "issues.bcfzip",
    "estimate.c3r.xml",
    "estimate.csv",
    "views/plan.png",
    "views/iso3d.png",
    "bim-verification-report.md",
    "drawings.pdf",
    "spool-schedule.csv",
    "schedule-4d.csv",
    "agent-trace.jsonl",
    "tab-balancing-sheet.csv",
    "panel-schedule.csv",
    "cobie-2.4.json",
    "cobie/Contact.csv",
    "cobie/Facility.csv",
    "cobie/Floor.csv",
    "cobie/Space.csv",
    "cobie/Zone.csv",
    "cobie/Type.csv",
    "cobie/Component.csv",
    "cobie/System.csv",
    "cobie/Connection.csv",
    "cobie/Attribute.csv",
    "delivery-package.zip",
];

pub fn build_delivery_package_with_trace(
    proj: &Project,
    project_name: &str,
    card: &BimScorecard,
    result_summary: &str,
    trace_events: &[AgentTraceEvent],
    notes: &[String],
    issues: &[PipelineIssue],
    inputs: Option<&ResolvedBrief>,
) -> DeliveryPackage {
    // 5A-1 review A1: a generated project without a GUID gets one from its content, so
    // two different packages share no GlobalId and the same package comes out the same.
    let with_guid;
    let proj = if proj.guid.is_empty() {
        let mut p = proj.clone();
        p.guid = openbim::ifc_guid_from_bytes(&serde_json::to_vec(proj).unwrap_or_default());
        with_guid = p;
        &with_guid
    } else {
        proj
    };
    let model_json = serde_json::to_vec_pretty(proj).unwrap_or_else(|_| b"{}".to_vec());
    let ifc = openbim::export_ifc4(proj, project_name);
    let step = stepout::export_project_step(proj, None);

    // stage 5 O9: at most 50 issues, about the model.ifc of this package
    let bcf_issues = openbim::issues_from_defects(proj, &card.defects, "model.ifc");
    let bcf_cut = openbim::bcf_cut_note(card.defects.len());
    // stage 5 O11: a BCF file a plain ZIP cannot hold is left out and said in the report
    let (bcf_zip, bcf_error) = match openbim::export_bcf_zip(&bcf_issues) {
        Ok(z) => (Some(z), None),
        Err(e) => (None, Some(e)),
    };

    let est_cfg = kestimate::EstimateConfig::default();
    let est = kestimate::compute_korean_estimate(proj, &est_cfg);
    let c3r_xml = kestimate::export_c3r_xml(&est, project_name);
    let est_csv = kestimate::export_estimate_csv(&est);

    // 5B-2 V9: the plan of one storey only (the old picture drew every level on top of
    // each other); 5B-2 fix: the lowest at or above the ground, its name written in it
    let plan_level = bundle_plan_level(proj);
    let plan_png = render_plan_png_named(proj, plan_level, 640, 420, Some(&pdfplot::plan_png_label(proj, plan_level)));
    let iso_png = render_iso3d_png(proj, 640, 420);

    // the sheets every way out uses (5B-2 V10); only the name is this package's
    let pdf_opts = pdfplot::PdfPlotExtOptions {
        project_name: project_name.to_string(),
        ..pdfplot::PdfPlotExtOptions::default()
    };
    let drawings_pdf = pdfplot::export_project_pdf_ext(proj, &pdf_opts);
    let spool_csv = fabspool::export_spool_schedule_csv(proj);
    let sched_4d = kestimate::build_project_4d_schedule(proj);
    let sched_4d_csv = kestimate::export_4d_schedule_csv(&sched_4d);
    let hvac_sum = crate::hvacload::summarize_hvac_loads(proj);
    let carbon_rep = crate::hvacload::compute_embodied_carbon(proj);
    let tab_csv = crate::hvacload::export_tab_balancing_csv(proj);
    let kec_rep = crate::kecpanel::evaluate_kec_project(proj, None);
    let panel_csv = crate::kecpanel::export_kec_panel_schedule_csv(&kec_rep);
    // Missing supply pressure is never replaced with a presumed pump value.
    // 2f 1.6 (records-9): the supply pressure the gate used (the table's lowest)
    let mpa = if proj.run_table.rows.is_empty() { inputs.and_then(|r| r.brief.fire_supply_mpa) } else { proj.run_table.pressure().and_then(|s| s.value).map(|m| m as f32) };
    let nfpc_rep = crate::nfpc::evaluate_project_nfpc103(proj, mpa);
    // stage 5 O12: the 10 CSV sheets go in cobie/, from the same pass as the JSON
    let (cobie_sum, cobie_json, cobie_csvs) = openbim::export_cobie24_all(proj, project_name, &openbim::cobie_created_on_now());
    let trace_jsonl = if trace_events.is_empty() {
        agent_trace_to_jsonl(&[AgentTraceEvent::step("DeliveryPackage", "export", "offline-rules", Some(card.total_score), Some(card), result_summary.to_string()), AgentTraceEvent::summary_line(card, true)])
    } else {
        agent_trace_to_jsonl(trace_events)
    };

    let mut report_md = format_run_report_md(project_name, card, issues, inputs, proj);
    report_md.push_str(&repair::usage(trace_events));
    report_md.push_str(&format!(
        "\n## 납품 묶음 안내\n\n이 묶음의 판정은 **{}** 입니다 ({}). 품질 점수와 모델 값으로 확인한 비율을 함께 보세요.\n",
        card.verdict.label(),
        card.headline()
    ));
    // stage 5 O7: the COBie faults and what only a person can give (no cell values)
    report_md.push_str(&format!("\n## COBie 2.4\n\n- {}\n", crate::brief::md_cell(&cobie_sum.line())));
    for p in &cobie_sum.problem_list {
        report_md.push_str(&format!("- {}\n", crate::brief::md_cell(p)));
    }
    let risers = crate::mepnet::riser_links(proj);
    if !risers.is_empty() {
        report_md.push_str("\n## 층간 입상 물량\n\n");
        report_md.push_str(&crate::mepnet::riser_summary(&risers));
        report_md.push_str(". 수평 스텁과 층내 수직 연결(VL)은 별도입니다. 층간 입상(RS)은 두 연결점의 표고 차와 작은 쪽 단면으로 계상합니다. 기존 규격 단가와 손실률을 쓰며 작업 높이는 상단 층 바닥 기준입니다. 입상의 계통별 보온·도장과 연결 이음쇠, 소방 버팀대, 층간 덕트 방화댐퍼 및 탄소 추정은 별도 합산합니다. STEP과 직관 스풀은 그려진 부재만 포함합니다. IFC에는 하단 부재의 별도 입상 수량으로 기록합니다.\n\n|계통|하단 ID|상단 ID|단면(mm)|실연장(m)|\n|---|---:|---:|---|---:|\n");
        for link in risers {
            let section = match link.class {
                crate::mepnet::RunClass::Pipe(_) => format!("DN{}", link.w),
                _ => format!("{}×{}", link.w, link.h),
            };
            report_md.push_str(&format!("|{}|{}|{}|{section}|{:.3}|\n", link.class.label(), link.lower, link.upper, link.len_mm / 1000.));
        }
    }
    report_md.push_str("\n## Wave 7 Engineering Summary\n\n");
    report_md.push_str(&engineering_summary_md(&hvac_sum, &carbon_rep, &kec_rep, &nfpc_rep));
    report_md.push_str("\n### 계산 근거\n\n");
    report_md.push_str(&calculation_notes(proj,&nfpc_rep));
    for s in est.basis.iter().chain(&sched_4d.basis) {report_md.push_str(&format!("- {s}\n"));}
    report_md.push_str(&format!("- {}\n- {}\n",crate::autoroute::SHEET_BASIS,crate::nfpc::SCHEDULE_BASIS));
    if !result_summary.trim().is_empty() {
        report_md.push_str("\n## Run Summary\n\n");
        report_md.push_str(&result_summary.lines().map(crate::brief::md_cell).collect::<Vec<_>>().join("\n"));
        report_md.push('\n');
    }
    if !notes.is_empty() || bcf_error.is_some() || bcf_cut.is_some() {
        report_md.push_str("\n## 가정과 제외\n\n");
        for n in notes {
            report_md.push_str(&format!("- {}\n", crate::brief::md_cell(n)));
        }
        if let Some(c) = &bcf_cut {
            report_md.push_str(&format!("- issues.bcfzip: {}\n", crate::brief::md_cell(c)));
        }
        if let Some(e) = &bcf_error {
            report_md.push_str(&format!("- issues.bcfzip을 만들지 못함: {}\n", crate::brief::md_cell(e)));
        }
    }

    let mut package = DeliveryPackage {
        files: vec![
            ("model.planbom".to_string(), model_json),
            ("model.ifc".to_string(), ifc.into_bytes()),
            ("model.step".to_string(), step.into_bytes()),
            ("estimate.c3r.xml".to_string(), c3r_xml.into_bytes()),
            ("estimate.csv".to_string(), est_csv.into_bytes()),
            ("views/plan.png".to_string(), plan_png),
            ("views/iso3d.png".to_string(), iso_png),
            ("bim-verification-report.md".to_string(), report_md.into_bytes()),
            ("drawings.pdf".to_string(), drawings_pdf),
            ("spool-schedule.csv".to_string(), spool_csv.into_bytes()),
            ("schedule-4d.csv".to_string(), sched_4d_csv.into_bytes()),
            ("agent-trace.jsonl".to_string(), trace_jsonl.into_bytes()),
            ("tab-balancing-sheet.csv".to_string(), tab_csv.into_bytes()),
            ("panel-schedule.csv".to_string(), panel_csv.into_bytes()),
            ("cobie-2.4.json".to_string(), cobie_json.into_bytes()),
        ],
        scorecard: card.clone(),
    };
    for (name, text) in cobie_csvs {
        package.files.push((format!("cobie/{}", name.trim_start_matches("cobie_")), text.into_bytes()));
    }
    // in its old place, after the STEP file
    if let Some(z) = bcf_zip {
        package.files.insert(3, ("issues.bcfzip".to_string(), z));
    }
    package
}

fn calculation_notes(p: &Project, nfpc: &crate::nfpc::ProjectNfpc103Report) -> String {
    use std::fmt::Write;
    let mut s = String::new();
    s.push_str("- NFPC 103 별표 1 가란, NFTC 103 표 2.1.1.1은 지시서 입력값, 표 원문 대조 전. 특수가연물과 무대부 1.7 m 범위 미지원.\n");
    s.push_str("- 소방시설의 내진설계 기준 제10조, 제11조, 제13조. 직선 구간 예비 하한, 입상에서 1.2 m 이하 분기 면제는 4방향 지지와 하중 전달 가정, 수직 1 m 이하 제외 가정. 현장 확인 필요.\n");
    for a in &nfpc.assumptions {
        let _ = writeln!(s, "- {a}");
    }
    for c in &nfpc.checks {
        let _ = writeln!(
            s,
            "- {} {} {} / {} {} {:?}",
            c.code, c.verdict, c.measured, c.limit, c.basis, c.element_ids
        );
    }
    if let Some(c) = &nfpc.critical_check {
        let _ = writeln!(
            s,
            "- 불리한 헤드 경로, 수원부터 구간별 DN / 길이 m / L/min / 등가길이 m / 직관 MPa / 이음쇠 MPa"
        );
        for e in &c.sections {
            let _ = writeln!(
                s,
                "  - #{} {} / {:.4} / {:.2} / {:.4} / {:.7} / {:.7}",
                e.id, e.dn_mm, e.length_m, e.flow_lpm, e.equivalent_m, e.pipe_mpa, e.fitting_mpa
            );
        }
    }
    for line in crate::fabspool::fire_compartments(p) {
        let _ = writeln!(s, "- 방화구획 제14조 {line}");
    }
    let air = crate::airflow::analyze_duct_esp_and_nc(p);
    for line in air.basis {
        let _ = writeln!(s, "- 정압 {line}");
    }
    let water = crate::mepeng::analyze_critical_index_runs(p, &Default::default());
    for x in water.index_runs {
        let _ = writeln!(
            s,
            "- {} 양정 {:.3} m, 연장 {:.3} m, 직관 {:.2} Pa, 정수두 {:.2} m, {}",
            x.sys_label, x.required_tdh_m, x.total_length_m, x.friction_loss_pa, x.static_head_m, x.basis
        );
    }
    for x in water.notes {
        let _ = writeln!(s, "- {x}");
    }
    let a = crate::nfpc::evaluate_project_sanitary_units(p);
    let field = |x: Option<f32>| x.map_or_else(|| "미산정".into(), |x| format!("{x:.2}"));
    let _ = writeln!(
        s,
        "- Hunter {} FU, {} L/min, {} Su, {} DFU, 지관/입관/횡주관 {} / {} / {} A. {}",
        a.total_supply_fu,
        field(a.simultaneous_flow_lpm),
        field(a.recommended_main_supply_dn_mm),
        a.total_drain_dfu,
        field(a.drain_branch_dn_mm),
        field(a.recommended_drain_stack_dn_mm),
        field(a.building_drain_dn_mm),
        a.basis_note
    );
    for (m, v, src, edition, u) in crate::hvacload::carbon_factors() {
        let _ = writeln!(s, "- 내재탄소 {m} {v} {u} ({src}, {edition})");
    }
    s
}

/// KEC notices written out under the report's KEC line (4C W6b, N1); the rest counted.
pub const KEC_NOTICE_LINES: usize = 12;

/// 4C W6b (N1): the KEC notices other than the placement reviews (counted on the KEC
/// line) as they are, each text once, under the KEC line: the first
/// [`KEC_NOTICE_LINES`], then how many more. Empty without such notices, so such a
/// report is unchanged.
pub(crate) fn kec_notice_lines(kec: &crate::kecpanel::KecProjectReport) -> String {
    let mut seen = std::collections::BTreeSet::new();
    let others: Vec<&String> = kec.notices.iter().filter(|n| !n.contains(crate::kecpanel::REVIEW_PLACEMENT)).filter(|n| seen.insert(n.as_str())).collect();
    let mut md = String::new();
    for n in others.iter().take(KEC_NOTICE_LINES) {
        md.push_str(&format!("  - KEC 알림: {n}\n"));
    }
    if others.len() > KEC_NOTICE_LINES {
        md.push_str(&format!("  - KEC 알림 {}건 더 (MCP `evaluate_kec_panel`의 notices에 모두 있음)\n", others.len() - KEC_NOTICE_LINES));
    }
    md
}

/// Bullet lines of the engineering summary in the verification report. Each line
/// says which values are estimates or assumptions; none of them is a pass verdict.
fn engineering_summary_md(
    hvac: &crate::hvacload::HvacLoadSummary,
    carbon: &crate::hvacload::EmbodiedCarbonReport,
    kec: &crate::kecpanel::KecProjectReport,
    nfpc: &crate::nfpc::ProjectNfpc103Report,
) -> String {
    let mut md = String::new();
    md.push_str(&hvac.markdown());
    md.push_str(&format!(
        "- 내재탄소(설비만, 간이 추정) Embodied Carbon (A1-A3) {:.1} kgCO2e ({:.2} tCO2e) ({})\n",
        carbon.total_co2e_kg, carbon.total_tco2e, carbon.basis_note
    ));
    let virtual_tags: Vec<&str> = kec
        .panels
        .iter()
        .filter(|p| p.virtual_panel)
        .map(|p| p.panel_tag.as_str())
        .collect();
    let virtual_note = if virtual_tags.is_empty() {
        String::new()
    } else {
        format!(", 모델에 없는 가상 분전반 {}개 ({})", virtual_tags.len(), virtual_tags.join(", "))
    };
    // 4C W3: every model panel is scheduled; loads by tray trace, ZONE= or nearest panel
    let branches = || kec.panels.iter().flat_map(|p| &p.branches);
    let traced = branches().filter(|b| b.length_basis == crate::kecpanel::LENGTH_TRAY_TRACED).count();
    let estimated = branches().filter(|b| b.length_basis == crate::kecpanel::LENGTH_MANHATTAN).count();
    let mut allocation = format!(", 회로 {}개: 전력 트레이 추적 {traced}, |dx|+|dy| 추정 {estimated}, 가정 콘센트는 분전반마다 1회로", branches().count());
    let placement = kec.notices.iter().filter(|n| n.contains(crate::kecpanel::REVIEW_PLACEMENT)).count();
    if placement > 0 {
        allocation.push_str(&format!(", 알림 {placement}건({})", crate::kecpanel::REVIEW_PLACEMENT));
    }
    if kec.notices.len() > placement {
        allocation.push_str(&format!(", 다른 알림 {}건", kec.notices.len() - placement));
    }
    md.push_str(&format!(
        "- KEC Panelboards: {}면{}, 수전 {}, 인입 {}, 가정값 기준 위반 {}건, 상태 {}{} (부하는 태그가 없으면 유형별 고정값, 회로 길이는 트레이 추적 또는 추정값, 주위 {:.0}도·공사방법 E 가정, 차단용량 kA는 프레임 기본값, 역률/수용률/전압/상은 태그가 없으면 유형별 가정값 - 모델 값 아님{})\n",
        kec.panels.len(),
        virtual_note,
        kec.supply_mode.key(),
        crate::kecpanel::incomer_summary(kec),
        kec.violation_count,
        kec.kec_status.name(),
        if kec.confirm_items.is_empty() { String::new() } else { format!(", 확인 항목: {}", kec.confirm_items.join(" / ")) },
        kec.panels.first().map_or(40.0, |p| p.main_breaker.ambient_c),
        allocation
    ));
    md.push_str(&kec_notice_lines(kec));
    md.push_str(&format!("- NFPC 103 Sprinkler: {}\n", nfpc.summary_line()));
    md.push_str(&format!(
        "- TAB 기록표 (tab-balancing-sheet.csv): {} - 측정값과 편차는 비어 있고 판정은 '미측정'\n",
        crate::hvacload::TAB_FORM_NOTE
    ));
    md
}

/// Bundle all files in a `DeliveryPackage` into a single Stored ZIP archive, its entries
/// stamped with the time it is made (stage 5 O11: the bytes differ from run to run, as the
/// IFC and BCF inside already do). An error only for what a plain ZIP cannot hold.
pub fn build_delivery_zip(pkg: &DeliveryPackage) -> Result<Vec<u8>, String> {
    let entries: Vec<(&str, &[u8])> = pkg
        .files
        .iter()
        .map(|(k, v)| (k.as_str(), v.as_slice()))
        .collect();
    ziputil::build_stored_zip(&entries, crate::platform::unix_time_secs().map(ziputil::ZipTime::from_unix))
}

#[cfg(not(target_arch = "wasm32"))]
#[path = "delivery_file.rs"]
mod delivery_file;
#[cfg(not(target_arch = "wasm32"))]
use delivery_file::{Held, Stamp};

/// 3.1 (files-0, files-3): the write log `.planbom-write.json` in the output folder. It
/// names, for each file, where the new bytes wait and where the old file is set aside,
/// and is held open (no sharing on Windows, a lock elsewhere) for the whole write, so a
/// second run sees that the folder is being written and changes nothing. A log left by a
/// run that stopped is played back first: the old files go back to their places.
pub const WRITE_LOG: &str = ".planbom-write.json";

#[cfg(not(target_arch = "wasm32"))]
#[derive(serde::Serialize, serde::Deserialize, Clone, Debug, Default)]
struct WriteLog {
    #[serde(default)]
    version: u8,
    /// every new file is in place; only the set-aside old files are left to delete
    #[serde(default)]
    done: bool,
    #[serde(default)]
    files: Vec<WriteEntry>,
}

/// Paths relative to the output folder.
#[cfg(not(target_arch = "wasm32"))]
#[derive(serde::Serialize, serde::Deserialize, Clone, Debug, Default)]
struct WriteEntry {
    #[serde(default)]
    before: Option<Stamp>,
    #[serde(skip)]
    staged: Option<Stamp>,
    #[serde(default)]
    name: String,
    #[serde(default)]
    tmp: String,
    /// None: there was no file of this name before this write
    #[serde(default)]
    old: Option<String>,
    #[serde(default)]
    size: Option<u64>,
    #[serde(default)]
    crc: Option<u32>,
}

/// What a write did besides the files: old files put back from a stopped run, leftovers
/// of earlier versions found (not touched), old files that could not be deleted.
#[cfg(not(target_arch = "wasm32"))]
#[derive(Debug, Default)]
pub struct Written {
    pub files: Vec<std::path::PathBuf>,
    pub notes: Vec<String>,
}

// 0.6: in tests, stop the write after this many steps as if the program had been killed
// (nothing is cleaned up, the log is left).
#[cfg(all(test, not(target_arch = "wasm32")))]
thread_local! {
    static ON_SCAN: std::cell::RefCell<Option<Box<dyn FnMut(&str, &str)>>> = const { std::cell::RefCell::new(None) };
    static AFTER_CHECK: std::cell::RefCell<Option<Box<dyn FnOnce()>>> = const { std::cell::RefCell::new(None) };
    static BEFORE_RECOVERY_MOVE: std::cell::RefCell<Option<Box<dyn FnOnce()>>> = const { std::cell::RefCell::new(None) };
    static BEFORE_INSTALL: std::cell::RefCell<Option<Box<dyn FnOnce()>>> = const { std::cell::RefCell::new(None) };
    static STOP_AFTER_VACATE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static FAIL_WRITE_AT: std::cell::Cell<Option<usize>> = const { std::cell::Cell::new(None) };
    static STOP_RECOVERY_AT: std::cell::RefCell<Option<String>> = const { std::cell::RefCell::new(None) };
    pub static STOP_WRITE_AT:  std::cell::Cell<Option<usize>> = const { std::cell::Cell::new(None) };
}

#[cfg(all(test, not(target_arch = "wasm32")))]
fn scan_event(phase: &str, name: &str) {
    ON_SCAN.with(|hook| {
        if let Some(f) = hook.borrow_mut().as_mut() { f(phase, name); }
    });
}

#[cfg(not(target_arch = "wasm32"))]
struct Steps(usize);

#[cfg(not(target_arch = "wasm32"))]
impl Steps {
    /// Err when a test stops the write here.
    fn next(&mut self) -> Result<(), String> {
        self.0 += 1;
        #[cfg(test)]
        if STOP_WRITE_AT.with(|s| s.get()) == Some(self.0) {
            return Err(format!("시험: 쓰기 {}단계에서 멈춤", self.0));
        }
        Ok(())
    }
}

/// Open the log for this write only. `Ok(None)` when another run holds it.
#[cfg(not(target_arch = "wasm32"))]
fn hold_log(p: &std::path::Path) -> std::io::Result<Option<(std::fs::File, bool)>> {
    let mut o = std::fs::OpenOptions::new();
    o.read(true).write(true).create(true).truncate(false);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        o.access_mode(0xc001_0000).share_mode(0).custom_flags(0x0020_0000);
    }
    let (opened, fresh) = match o.create_new(true).open(p) {
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => (o.create_new(false).create(false).open(p), false),
        r => (r, true),
    };
    match opened {
        // 32: ERROR_SHARING_VIOLATION
        #[cfg(windows)]
        Err(e) if matches!(e.raw_os_error(), Some(32 | 303)) => Ok(None),
        Err(e) => Err(e),
        Ok(f) => {
            #[cfg(not(windows))]
            match f.try_lock() {
                Ok(()) => {}
                Err(std::fs::TryLockError::WouldBlock) => return Ok(None),
                Err(std::fs::TryLockError::Error(e)) => return Err(e),
            }
            Ok(Some((f, fresh)))
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn put_log(f: &mut std::fs::File, log: &WriteLog) -> std::io::Result<()> {
    use std::io::{Seek, Write};
    let bytes = serde_json::to_vec_pretty(log).map_err(std::io::Error::other)?;
    f.set_len(0)?;
    #[cfg(test)]
    scan_event("journal-empty", WRITE_LOG);
    f.seek(std::io::SeekFrom::Start(0))?;
    #[cfg(test)]
    let bytes = {
        let (prefix, suffix) = bytes.split_at(bytes.len()/2);
        f.write_all(prefix)?;
        scan_event("journal-partial", WRITE_LOG);
        suffix
    };
    f.write_all(&bytes)?;
    f.sync_all()?;
    #[cfg(test)]
    scan_event("journal-sync", WRITE_LOG);
    Ok(())
}

/// The initial log is durable before any file moves. The final marker is
/// appended so an interrupted write can never truncate the recovery data.
#[cfg(not(target_arch = "wasm32"))]
const DONE_MARK: &str = "\nPLANBOM-DONE\n";

#[cfg(not(target_arch = "wasm32"))]
const FILE_MARK: &str = "\nPLANBOM-FILE ";

#[cfg(not(target_arch = "wasm32"))]
fn record_staged(file: &mut std::fs::File, name: &str, stamp: &Stamp) -> std::io::Result<()> {
    use std::io::Write;
    let value = serde_json::to_string(&(name, stamp)).map_err(std::io::Error::other)?;
    writeln!(file, "{FILE_MARK}{value}")?;
    file.sync_all()
}

#[cfg(not(target_arch = "wasm32"))]
fn side_name(name: &str, path: &str, tag: &str) -> bool {
    path.strip_prefix(&format!("{name}.planbom-{tag}")).is_some_and(|n| n.bytes().all(|b| b.is_ascii_digit()))
}

#[cfg(not(target_arch = "wasm32"))]
fn read_write_log(dir: &std::path::Path, f: &mut std::fs::File, fresh: bool) -> Result<Option<WriteLog>, String> {
    use std::io::Read;
    let mut bytes = Vec::new();
    let error = |why: String| {
        let mut names = Vec::new();
        for name in DELIVERY_FILE_NAMES {
            let full = dir.join(name);
            let Some(parent) = full.parent() else { continue };
            if let Ok(files) = std::fs::read_dir(parent) {
                for file in files.flatten() {
                    let file = file.path();
                    let Some(rel) = file.strip_prefix(dir).ok().and_then(|p|p.to_str()) else { continue };
                    let rel = rel.replace('\\', "/");
                    if side_name(name,&rel,"old") || side_name(name,&rel,"tmp") { names.push(rel); }
                }
            }
        }
        names.sort();
        format!("멈춘 실행이 남긴 쓰기 기록 {WRITE_LOG}을 읽지 못함 ({why}). 남은 옛 파일과 임시 파일 {}개({}). 쓰기 기록과 파일을 보존했습니다. 다른 폴더에 원본과 임시 파일을 먼저 복사하고, 옛 파일을 확인한 뒤 이 기록을 지우고 다시 실행하세요. 같은 폴더는 덮어쓰므로 다른 --out을 사용하세요", names.len(),names.join(", "))
    };
    f.read_to_end(&mut bytes).map_err(|e|error(e.to_string()))?;
    if bytes.is_empty() {
        // A newly created log and a stop before its first write have no entries.
        if !fresh { return Err(error("빈 기록".into())); }
        return Ok(None);
    }
    let raw = std::str::from_utf8(&bytes).map_err(|e| error(e.to_string()))?;
    if let Some((_, changed)) = raw.rsplit_once(START_CONFLICT) {
        return Err(format!("저장 시작 중 변경된 파일 확인 필요 ({}). {RECOVERY_HELP} 복구 중 만든 {START_FILE}도 함께 확인하세요.", changed.trim()));
    }
    let complete = raw.strip_suffix(DONE_MARK);
    let mut records = complete.unwrap_or(raw).split(FILE_MARK);
    let mut log: WriteLog = serde_json::from_str(records.next().unwrap_or_default()).map_err(|e|error(e.to_string()))?;
    if log.version > 1 || (log.version == 1 && log.done) { return Err(error("알 수 없는 기록 형식".into())); }
    log.done |= complete.is_some();
    if log.files.is_empty() { return Err(error("파일 목록 없음".into())); }
    for (index, record) in records.enumerate() {
        let Some(e) = log.files.get_mut(index) else { return Err(error("임시 파일 기록 초과".into())); };
        let (name, stamp): (String, Stamp) = serde_json::from_str(record).map_err(|e|error(e.to_string()))?;
        if log.version != 1 || !record.ends_with('\n') || name != e.tmp || Some(stamp.size) != e.size || Some(stamp.crc) != e.crc {
            return Err(error("임시 파일 기록 불일치".into()));
        }
        e.staged = Some(stamp);
    }
    let mut seen = std::collections::HashSet::new();
    for e in &log.files {
        if log.version == 1 && (e.old.is_some() != e.before.is_some() || e.size.is_none() || e.crc.is_none()
            || (log.done && e.staged.is_none())) {
            return Err(error("원본 또는 새 파일 기록 불일치".into()));
        }
        if !DELIVERY_FILE_NAMES.contains(&e.name.as_str()) || !seen.insert(&e.name)
            || !side_name(&e.name,&e.tmp,"tmp") || e.old.as_ref().is_some_and(|o|!side_name(&e.name,o,"old")) {
            return Err(format!("{WRITE_LOG}에 잘못된 납품 파일 이름이 있음 ({}, {}, {:?}). 아무 파일도 바꾸지 않음",e.name,e.tmp,e.old));
        }
    }
    Ok(Some(log))
}

/// A checked set stays open until all operations have finished. A name by
/// itself, even one reserved in this journal, is never proof of ownership.
#[cfg(not(target_arch = "wasm32"))]
struct Checked {
    live: Option<Held>,
    backup: Option<Held>,
    waiting: Option<Held>,
}

#[cfg(not(target_arch = "wasm32"))]
fn conflict(e: &WriteEntry, why: impl std::fmt::Display) -> String {
    format!("{} (옛 파일 {}, 임시 파일 {}): {why}", e.name, e.old.as_deref().unwrap_or("없음"), e.tmp)
}

#[cfg(not(target_arch = "wasm32"))]
fn check_set(dir: &std::path::Path, log: &WriteLog, publishing: bool) -> Result<Vec<Checked>, Vec<String>> {
    let mut checked = Vec::new();
    let mut stuck = Vec::new();
    for e in &log.files {
        let check = || -> std::io::Result<Checked> {
            let live = Held::open(dir, &e.name)?;
            let backup = match &e.old {
                Some(n) => Held::open(dir, n)?,
                None => None,
            };
            let waiting = Held::open(dir, &e.tmp)?;
            let is_new = |f: &Held| {
                if log.version == 0 {
                    e.size == Some(f.stamp.size) && e.crc == Some(f.stamp.crc)
                } else {
                    e.staged.as_ref() == Some(&f.stamp)
                }
            };
            let original = live.as_ref().map(|f| &f.stamp) == e.before.as_ref();
            let valid = if publishing {
                original && backup.is_none() && waiting.as_ref().is_some_and(is_new)
            } else if log.done {
                waiting.is_none() && live.as_ref().is_some_and(is_new)
            } else if backup.is_some() || e.old.is_none() {
                // There is either a staged file or an installed file, never both.
                live.as_ref().is_none_or(|f| waiting.is_none() && is_new(f))
            } else {
                // Before backup or already restored. Legacy records cannot
                // distinguish this state from a subsequent user edit.
                log.version == 1 && original
            };
            if !valid || waiting.as_ref().is_some_and(|f| !is_new(f))
                || backup.as_ref().is_some_and(|f| log.version != 0 && Some(&f.stamp) != e.before.as_ref()) {
                return Err(std::io::Error::other("파일이 변경되었거나 원본을 확인할 수 없음"));
            }
            Ok(Checked { live, backup, waiting })
        };
        match check() {
            Ok(set) => checked.push(set),
            Err(err) => stuck.push(conflict(e, err)),
        }
    }
    if stuck.is_empty() { Ok(checked) } else { Err(stuck) }
}

#[cfg(not(target_arch = "wasm32"))]
type Restored = std::collections::HashMap<String, Option<Stamp>>;

#[cfg(not(target_arch = "wasm32"))]
fn play_back(dir: &std::path::Path, log: &WriteLog, notes: &mut Vec<String>) -> Result<(usize, Restored), Vec<String>> {
    // First reject broken paths as a set. Names can still change before we
    // acquire the handles, or a previously absent name can appear at any time.
    for e in &log.files {
        for n in [&e.name, &e.tmp].into_iter().chain(&e.old) {
            delivery_file::check_path(dir, n).map_err(|err| vec![conflict(e, err)])?;
        }
    }
    #[cfg(test)]
    AFTER_CHECK.with(|s| { if let Some(edit) = s.take() { edit(); } });
    let mut checked = check_set(dir, log, false)?;
    #[cfg(test)]
    BEFORE_RECOVERY_MOVE.with(|s| { if let Some(edit) = s.take() { edit(); } });
    let mut back = 0;
    let mut expected = Restored::new();
    for (e, set) in log.files.iter().zip(&mut checked) {
        let mut restore = || -> std::io::Result<()> {
            if log.version == 0 {
                // A legacy log has no file numbers or fingerprint of its backup.
                // Never sacrifice the only copy during automatic recovery/reissue.
                for f in [&mut set.backup, &mut set.waiting, &mut set.live].into_iter().flatten() {
                    let kept = f.keep_copy()?;
                    notes.push(format!("구버전 기록의 파일 사본을 보존함 ({})", kept.display()));
                }
            }
            if log.done {
                if let Some(old) = set.backup.take() {
                    old.discard()?;
                    back += 1;
                }
            } else {
                if set.backup.is_some() || e.old.is_none() {
                    if let Some(mut installed) = set.live.take() {
                        // Vacate the destination without deleting the installed
                        // file. A crash here is the same as a stop before install.
                        installed.move_to(dir, &e.tmp)?;
                        set.waiting = Some(installed);
                        #[cfg(test)]
                        if STOP_AFTER_VACATE.with(|s| s.get()) {
                            return Err(std::io::Error::other("시험: 복원 직전 중단"));
                        }
                    }
                    if let Some(mut old) = set.backup.take() {
                        old.move_to(dir, &e.name)?;
                        set.live = Some(old);
                        back += 1;
                    }
                }
                if let Some(tmp) = set.waiting.take() { tmp.discard()?; }
            }
            Ok(())
        };
        restore().map_err(|err| vec![conflict(e, err)])?;
        expected.insert(e.name.clone(), set.live.as_ref().map(|f| f.stamp.clone()));
        #[cfg(test)]
        if STOP_RECOVERY_AT.with(|s| s.borrow().as_deref() == Some(e.name.as_str())) {
            return Err(vec![conflict(e, "시험 복구 중단")]);
        }
    }
    Ok((back, expected))
}

#[cfg(not(target_arch = "wasm32"))]
const RECOVERY_HELP: &str = "충돌한 파일과 쓰기 기록을 보존했습니다. 폴더를 따로 복사하고 원본·옛 파일·임시 파일을 비교해 필요한 파일을 복구한 뒤, .planbom-write.json을 폴더 밖으로 옮기고 다른 --out으로 저장하세요.";

#[cfg(not(target_arch = "wasm32"))]
const START_CONFLICT: &str = "\nPLANBOM-START-CONFLICT ";

#[cfg(not(target_arch = "wasm32"))]
fn start_conflict(file: &mut std::fs::File, names: &str) -> String {
    use std::io::{Seek, Write};
    let result = file.seek(std::io::SeekFrom::End(0))
        .and_then(|_| writeln!(file, "{START_CONFLICT}{names}"))
        .and_then(|_| file.sync_all());
    let error = result.err().map(|e| format!(" (충돌 표시 기록 실패: {e})")).unwrap_or_default();
    format!("저장 시작 중 변경을 감지하여 중단함 ({names}){error}. {RECOVERY_HELP} 복구 중 만든 {START_FILE}도 함께 확인하세요.")
}

#[cfg(not(target_arch = "wasm32"))]
type Opening = std::collections::BTreeMap<String, delivery_file::Initial>;

#[cfg(not(target_arch = "wasm32"))]
fn changed_names(dir: &std::path::Path, opening: &Opening) -> Vec<String> {
    opening.iter().filter(|(n, initial)| delivery_file::Initial::observe(dir, n) != **initial)
        .map(|(n, _)| n.clone()).collect()
}

// The name itself is the fail-closed record. Never re-open or delete a marker
// left by another invocation, even if its payload is empty or looks complete.
// Only the owner of this create-new handle may hand off to the other journals.
#[cfg(not(target_arch = "wasm32"))]
const BEGIN_FILE: &str = ".planbom-write.begin";

#[cfg(not(target_arch = "wasm32"))]
fn begin_save(dir: &std::path::Path, names: &[String]) -> Result<std::fs::File, String> {
    use std::{fs::OpenOptions, io::Write};
    let failed = |e| format!("저장 시작 기록 {BEGIN_FILE} 확인 필요 ({e}). 최초 상태를 확인할 수 없는 대상 ({}). {RECOVERY_HELP} {BEGIN_FILE}과 {START_FILE}도 함께 확인하세요.", names.join(", "));
    delivery_file::check_path(dir, BEGIN_FILE).map_err(failed)?;
    let mut open = OpenOptions::new();
    open.create_new(true).write(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        open.access_mode(0x4001_0000).share_mode(0).custom_flags(0x0020_0000);
    }
    let mut begin = open.open(dir.join(BEGIN_FILE)).map_err(failed)?;
    #[cfg(test)]
    scan_event("begin-empty", BEGIN_FILE);
    begin.write_all(b"PLANBOM-").map_err(failed)?;
    #[cfg(test)]
    scan_event("begin-partial", BEGIN_FILE);
    begin.write_all(b"BEGIN 1
").and_then(|_| begin.sync_all()).map_err(failed)?;
    #[cfg(test)]
    scan_event("begin-sync", BEGIN_FILE);
    Ok(begin)
}

#[cfg(not(target_arch = "wasm32"))]
fn finish_begin(dir: &std::path::Path, begin: std::fs::File) -> Result<(), String> {
    #[cfg(test)]
    scan_event("begin-cleanup", BEGIN_FILE);
    remove_write_log(begin, &dir.join(BEGIN_FILE))
        .map_err(|e| format!("{BEGIN_FILE} 정리 실패 ({e}). {RECOVERY_HELP}"))?;
    #[cfg(test)]
    scan_event("begin-gone", BEGIN_FILE);
    Ok(())
}


// A previous journal may cover fewer names than this delivery. Protect the
// extra names even if the process dies while reading or replaying that journal.
// Bind the witness to both file identities; never adopt an unrelated sidecar.
#[cfg(not(target_arch = "wasm32"))]
const START_FILE: &str = ".planbom-write.start";

#[cfg(not(target_arch = "wasm32"))]
fn witness(dir: &std::path::Path, log: &std::fs::File, opening: &Opening) -> Result<std::fs::File, String> {
    use std::io::{Read, Write};
    let fail = |e: String| format!("{START_FILE} 확인 실패 ({e}). {}. {RECOVERY_HELP}", opening.keys().cloned().collect::<Vec<_>>().join(", "));
    delivery_file::check_path(dir, START_FILE).map_err(|e| fail(e.to_string()))?;
    #[cfg(test)]
    scan_event("before-witness", START_FILE);
    let (mut file, fresh) = hold_log(&dir.join(START_FILE)).map_err(|e| fail(e.to_string()))?
        .ok_or_else(|| fail("다른 실행에서 사용 중".into()))?;
    let id = |f| handle_id(f).ok_or_else(|| fail("파일 번호 없음".into()));
    let bytes = serde_json::to_vec(&(id(log)?, id(&file)?, opening)).map_err(|e| fail(e.to_string()))?;
    if fresh {
        #[cfg(test)]
        scan_event("witness-empty", START_FILE);
        #[cfg(test)]
        let bytes = {
            let (prefix, suffix) = bytes.split_at(bytes.len()/2);
            file.write_all(prefix).map_err(|e| fail(e.to_string()))?;
            scan_event("witness-partial", START_FILE);
            suffix
        };
        file.write_all(&bytes).and_then(|_| file.sync_all()).map_err(|e| fail(e.to_string()))?;
        #[cfg(test)]
        scan_event("witness-sync", START_FILE);
    } else {
        let mut previous = Vec::new();
        file.read_to_end(&mut previous).map_err(|e| fail(e.to_string()))?;
        if previous != bytes {
            return Err(fail("중단된 복구의 대상이 달라짐. 확인한 뒤 이 파일도 폴더 밖으로 옮기세요".into()));
        }
    }
    Ok(file)
}

#[cfg(not(target_arch = "wasm32"))]
fn close_witness(dir: &std::path::Path, witness: Option<std::fs::File>) -> Result<(), String> {
    if let Some(file) = witness {
        #[cfg(test)]
        scan_event("witness-cleanup", START_FILE);
        remove_write_log(file, &dir.join(START_FILE)).map_err(|e| format!("{START_FILE} 정리 실패 ({e}). {RECOVERY_HELP}"))?;
    }
    Ok(())
}


/// A name next to `rel` that no file has yet: `<rel>.planbom-<tag>`, then with 1, 2, ...
#[cfg(not(target_arch = "wasm32"))]
fn free_name(out_dir: &std::path::Path, rel: &str, tag: &str, taken: &mut std::collections::HashSet<String>) -> String {
    let mut k = 0;
    loop {
        let n = if k == 0 { format!("{rel}.planbom-{tag}") } else { format!("{rel}.planbom-{tag}{k}") };
        if !out_dir.join(&n).exists() && taken.insert(n.clone()) {
            return n;
        }
        k += 1;
    }
}

/// Files earlier versions left (`.planbom-old-PID`, `.planbom-tmp-PID`) next to the files
/// written now. They are not in any log, so they are only counted.
#[cfg(not(target_arch = "wasm32"))]
fn old_version_leftovers(out_dir: &std::path::Path, files: &[(String, Vec<u8>)]) -> Vec<String> {
    let mut dirs: Vec<std::path::PathBuf> = files.iter().filter_map(|(rel, _)| out_dir.join(rel).parent().map(|p| p.to_path_buf())).collect();
    dirs.sort();
    dirs.dedup();
    let mut found = Vec::new();
    for d in dirs {
        let Ok(rd) = std::fs::read_dir(&d) else { continue };
        for e in rd.flatten() {
            let n = e.file_name().to_string_lossy().to_string();
            let pid = n.rsplit_once(".planbom-old-").or_else(|| n.rsplit_once(".planbom-tmp-")).map(|(_, p)| p);
            if pid.is_some_and(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit())) {
                found.push(n);
            }
        }
    }
    found.sort();
    found
}

/// Write `files` (paths relative to `out_dir`) all or nothing (mcp-10, cli-2, 3.1): the
/// write log is taken (or, if another run holds it, nothing is done); a log a stopped run
/// left is played back; every file is written under a waiting name; each old file is set
/// aside and the new one put in its place; the log is marked done and only then are the
/// old files deleted. If a step fails, the files already put in are taken out and the old
/// ones put back; any that cannot be are all named, and the log stays so the next run puts
/// them back. Files not in the log are never moved or deleted.
#[cfg(all(test, not(target_arch = "wasm32")))]
fn write_files_all_or_nothing(out_dir: &std::path::Path, files: &[(String, Vec<u8>)]) -> Result<Written, String> {
    let names: Vec<_> = files.iter().map(|(n, _)| n.clone()).collect();
    write_prepared(out_dir, &names, &|_| false, || files.to_vec())
}

#[cfg(not(target_arch = "wasm32"))]
fn write_prepared(out_dir: &std::path::Path, names: &[String], is_input: &dyn Fn(&std::path::Path) -> bool, prepare: impl FnOnce() -> Vec<(String,Vec<u8>)>) -> Result<Written,String> {
    let mut notes = Vec::new();
    match write_logged(out_dir, names, is_input, prepare, &mut notes) {
        Ok(files) => Ok(Written { files, notes }),
        // what was done before the failure (old files put back) is said too
        Err(e) if notes.is_empty() => Err(e),
        Err(e) => Err(format!("{e}. 그 전에: {}", notes.join("; "))),
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn write_logged(out_dir: &std::path::Path, names: &[String], is_input: &dyn Fn(&std::path::Path) -> bool, prepare: impl FnOnce() -> Vec<(String,Vec<u8>)>, notes: &mut Vec<String>) -> Result<Vec<std::path::PathBuf>, String> {
    let n = names.len();
    let fail = |bad: Vec<String>, why: String| format!("파일 {}개를 쓰지 못함 ({}): {why}. 납품 파일 {n}개 모두 이전 그대로 둠", bad.len(), bad.join(", "));
    // cli-11: the folder itself
    if out_dir.exists() && !out_dir.is_dir() {
        return Err(format!("출력 폴더 자리에 파일 {}이 있음: 납품 파일 {n}개를 쓰지 않음. 다른 --out을 주세요", out_dir.display()));
    }
    if let Err(e) = std::fs::create_dir_all(out_dir) {
        return Err(format!("출력 폴더 {}를 만들지 못함 ({e}): 납품 파일 {n}개를 쓰지 않음", out_dir.display()));
    }
    #[cfg(windows)]
    let Some(_owner) = delivery_file::win::claim(out_dir)
        .map_err(|e| format!("출력 폴더를 확보하지 못함 ({e}): 납품 파일 {n}개를 쓰지 않음"))?
    else {
        return Err(format!("다른 실행이 이 폴더에 쓰는 중: 납품 파일 {n}개를 쓰지 않았고 아무것도 바꾸지 않음"));
    };
    // Watch the entire observation and reservation interval. Equal-length
    // edits can restore LastWriteTime within a single ChangeTime tick. Stop
    // the watch only once existing names are held, before our own log creation.
    #[cfg(windows)]
    let watch = delivery_file::win::Watch::start(out_dir).map_err(|e| format!("출력 폴더의 변경 감시 실패: {e}"))?;
    // Arm notifications first, then persist intent before the first lookup.
    // A crash before either journal is trustworthy must leave an obstacle.
    let begin = begin_save(out_dir, names)?;
    let mut opening = Opening::new();
    for name in names {
        #[cfg(test)]
        scan_event("observe", name);
        opening.insert(name.clone(), delivery_file::Initial::observe(out_dir, name));
    }
    #[cfg(test)]
    scan_event("journal", WRITE_LOG);
    let reservations: Vec<_> = names.iter().map(|name| {
        #[cfg(test)]
        scan_event("acquire", name);
        (name, delivery_file::Reserved::open(out_dir, name))
    }).collect();
    #[cfg(windows)]
    let unstable = watch.changed(out_dir, &opening);
    #[cfg(not(windows))]
    let unstable = false;
    let log_path = out_dir.join(WRITE_LOG);
    #[cfg(test)]
    let mut simulated_stop = false;
    let acquired = (|| {
        delivery_file::check_path(out_dir, WRITE_LOG).map_err(|e| e.to_string())?;
        let side = out_dir.join(START_FILE);
        if !log_path.try_exists().map_err(|e| format!("{WRITE_LOG}: {e}"))?
            && side.try_exists().map_err(|e| format!("{START_FILE}: {e}"))? {
            return Err(format!("{START_FILE}에 해당하는 {WRITE_LOG}이 없습니다. {RECOVERY_HELP} 이 파일도 함께 확인하세요."));
        }
        let (mut log_file, fresh) = match hold_log(&log_path) {
            Ok(Some(f)) => f,
            Ok(None) => return Err(format!("다른 실행이 이 폴더에 쓰는 중 ({}이 열려 있음): 납품 파일 {n}개를 쓰지 않았고 아무것도 바꾸지 않음", log_path.display())),
            Err(e) => return Err(format!("쓰기 기록 {}을 열지 못함 ({e}): 납품 파일 {n}개를 쓰지 않음", log_path.display())),
        };
        #[cfg(test)]
        scan_event("journal-held", WRITE_LOG);
        #[cfg(test)]
        if STOP_WRITE_AT.with(|s| s.get()) == Some(0) {
            simulated_stop = true;
            return Err("시험: 쓰기 0단계에서 멈춤".into());
        }
        let left = read_write_log(out_dir, &mut log_file, fresh)?;
        if unstable {
            return Err(start_conflict(&mut log_file, &names.join(", ")));
        }
        if let Some(left) = &left {
            for e in &left.files {
                // These have a stronger, earlier baseline in the interrupted write.
                opening.remove(&e.name);
                for n in [&e.name, &e.tmp].into_iter().chain(&e.old) {
                    if is_input(&out_dir.join(n)) {
                        return Err(format!("{n}는 브리프가 쓰는 입력 파일입니다. {WRITE_LOG}과 파일을 보존했습니다. 다른 --out을 주세요"));
                    }
                }
            }
        }
        // A v3 crash can leave just a short journal and an unclaimed file.
        // Never infer consent from the first lookup on this retry. Legacy
        // backup-only recovery has a separate copy-before-reissue policy.
        let copy_unverified = left.as_ref().is_some_and(|log| log.version == 0
            && log.files.iter().all(|e| e.old.is_some() && e.size.is_none() && e.crc.is_none()));
        let has_side = side.try_exists().map_err(|e| format!("{START_FILE}: {e}. {RECOVERY_HELP}"))?;
        if has_side && (fresh || opening.is_empty()) {
            return Err(format!("{START_FILE}의 소유를 확인할 수 없습니다. {RECOVERY_HELP} 이 파일도 함께 확인하세요."));
        }
        let extra = if !fresh && !opening.is_empty() {
            if is_input(&out_dir.join(START_FILE)) {
                return Err(format!("{START_FILE}는 브리프가 쓰는 입력 파일입니다. 다른 --out을 주세요"));
            }
            if !copy_unverified {
                for (name, initial) in &opening {
                    if !matches!(initial, delivery_file::Initial::Missing | delivery_file::Initial::Directory) {
                        return Err(format!("이전 기록 밖의 {name} 원본을 확인할 수 없습니다. {RECOVERY_HELP} {START_FILE}도 있다면 함께 확인하세요."));
                    }
                }
            }
            Some(witness(out_dir, &log_file, &opening)?)
        } else { None };
        Ok((log_file, left, extra, copy_unverified))
    })();
    // Normal errors leave the previous journal (or a fresh empty one) intact.
    // Successful handoff has a durable main log plus a synced witness for
    // uncovered names. No playback or publication before this boundary.
    #[cfg(test)]
    if simulated_stop { return Err("시험: 쓰기 0단계에서 멈춤".into()); }
    finish_begin(out_dir, begin)?;
    let (mut log_file, left, mut extra, copy_unverified) = acquired?;

    // Drop reservations covered by the interrupted write. Its journal supplies
    // the earlier fingerprint. For the rest, check the reserved object itself.
    let mut reserved = Vec::new();
    let mut locked = Vec::new();
    let mut dirs = Vec::new();
    for (rel, file) in reservations {
        let Some(initial) = opening.get(rel) else { continue };
        let observed = match &file {
            Ok(Some(f)) => f.initial().unwrap_or(delivery_file::Initial::Unavailable),
            Ok(None) => delivery_file::Initial::Missing,
            Err(_) => delivery_file::Initial::observe(out_dir, rel),
        };
        if observed != *initial {
            return Err(start_conflict(&mut log_file, rel));
        }
        match file {
            _ if observed == delivery_file::Initial::Directory => dirs.push(rel.clone()),
            _ if observed == delivery_file::Initial::Unavailable => locked.push(rel.clone()),
            Ok(f) => reserved.push((rel, f)),
            Err(_) => locked.push(rel.clone()),
        }
    }

    let mut before = Restored::new();
    if let Some(left) = left {
        match play_back(out_dir, &left, notes) {
            Ok((count, expected)) => {
                before = expected;
                notes.push(if left.done {
                    format!("앞서 멈춘 실행은 새 파일을 모두 넣은 뒤 멈춤: 남은 옛 파일 {count}개를 지움")
                } else {
                    format!("앞서 멈춘 실행이 남긴 쓰기 기록대로 옛 파일 {count}개를 제자리로 되돌림")
                });
            }
            Err(stuck) => {
                let changed = changed_names(out_dir, &opening);
                if !changed.is_empty() { return Err(start_conflict(&mut log_file, &changed.join(", "))); }
                close_witness(out_dir, extra.take())?;
                return Err(format!("멈춘 실행이 남긴 쓰기 기록대로 되돌리지 못한 파일 {}개({}): 기록을 그대로 두고 납품 파일 {n}개를 쓰지 않음. {RECOVERY_HELP}", stuck.len(), stuck.join(", ")));
            }
        }
    }
    let mut protected = Vec::new();
    for (rel, file) in reserved {
        #[cfg(test)]
        scan_event("read", rel);
        match file.map(delivery_file::Reserved::read).transpose() {
            Ok(file) => {
                before.insert(rel.clone(), file.as_ref().map(|f| f.stamp.clone()));
                if let Some(mut f) = file {
                    if copy_unverified {
                        let path = f.keep_copy().map_err(|e| format!("{rel} 사본 저장 실패 ({e}). {RECOVERY_HELP}"))?;
                        notes.push(format!("구버전 기록 밖의 원본을 별도 사본으로 보존함 ({})", path.display()));
                    }
                    protected.push(f);
                }
            }
            Err(_) => locked.push(rel.clone()),
        }
    }
    let drop_log = |f: std::fs::File| {
        let _ = remove_write_log(f, &log_path);
    };

    let prepared = prepare();
    let files = prepared.as_slice();
    let leftovers = old_version_leftovers(out_dir, files);
    if !leftovers.is_empty() {
        notes.push(format!("전 판이 남긴 임시 파일 {}개({})는 건드리지 않음", leftovers.len(), leftovers.join(", ")));
    }
    let wrong_order = !files.iter().map(|(name, _)| name).eq(names);
    if !dirs.is_empty() || !locked.is_empty() || wrong_order {
        for (name, expected) in &before {
            if !opening.contains_key(name) {
                let actual = Held::open(out_dir, name).map_err(|e| format!("{name}: {e}. {RECOVERY_HELP}"))?;
                if actual.as_ref().map(|f| &f.stamp) != expected.as_ref() {
                    return Err(format!("{name}: 복구 후 파일이 변경됨. {RECOVERY_HELP}"));
                }
                if let Some(file) = actual { protected.push(file); }
            }
        }
        let changed = changed_names(out_dir, &opening);
        if !changed.is_empty() { return Err(start_conflict(&mut log_file, &changed.join(", "))); }
        close_witness(out_dir, extra.take())?;
    }
    if !dirs.is_empty() {
        drop_log(log_file);
        return Err(fail(dirs, "같은 이름의 폴더가 있음".to_string()));
    }
    if !locked.is_empty() {
        drop_log(log_file);
        return Err(fail(locked, "읽기 전용이거나 다른 프로그램이 열고 있음".to_string()));
    }
    if wrong_order {
        drop_log(log_file);
        return Err("납품 파일 목록이 바뀌어 저장을 중단함".into());
    }
    let mut taken = std::collections::HashSet::new();
    let mut log = WriteLog {
        version: 1,
        done: false,
        files: files.iter().map(|(rel, bytes)| {
            let original = before.remove(rel).flatten();
            WriteEntry {
                old: original.as_ref().map(|_| free_name(out_dir, rel, "old", &mut taken)),
                before: original,
                staged: None,
                size: Some(bytes.len() as u64),
                crc: Some(crate::ziputil::crc32_ieee(bytes)),
                name: rel.clone(),
                tmp: free_name(out_dir, rel, "tmp", &mut taken),
            }
        }).collect(),
    };
    let p = |r: &str| out_dir.join(r);
    let mut steps = Steps(0);
    let mut stage = |name: &str, op: &mut dyn FnMut() -> std::io::Result<()>| -> Result<(), String> {
        #[cfg(test)]
        let result = if FAIL_WRITE_AT.with(|s| s.get()) == Some(steps.0+1) {
            Err(std::io::Error::other("시험 쓰기 실패"))
        } else { op() };
        #[cfg(not(test))]
        let result = op();
        result.map_err(|err| format!("파일 {name}을 바꾸지 못함: {err}"))?;
        steps.next()
    };
    let mut committed = false;
    let result = (|| -> Result<(),String> {
        let recorded = stage(WRITE_LOG, &mut || put_log(&mut log_file, &log));
        drop(protected);
        recorded?;
        close_witness(out_dir, extra.take())?;
        #[cfg(test)]
        scan_event("witness-gone", START_FILE);
        for ((rel, bytes), e) in files.iter().zip(&mut log.files) {
            stage(rel, &mut || {
                let stamp = Held::stage(out_dir, &e.tmp, bytes)?;
                record_staged(&mut log_file, &e.tmp, &stamp)?;
                e.staged = Some(stamp);
                Ok(())
            })?;
        }
        let mut checked = check_set(out_dir, &log, true).map_err(|v| v.join(", "))?;
        for (e, set) in log.files.iter().zip(&mut checked) {
            if let Some(old) = &e.old {
                stage(&e.name, &mut || {
                    let mut original = set.live.take().expect("checked original");
                    original.move_to(out_dir, old)?;
                    set.backup = Some(original);
                    Ok(())
                })?;
            }
            #[cfg(test)]
            BEFORE_INSTALL.with(|s| { if let Some(edit) = s.take() { edit(); } });
            stage(&e.name, &mut || {
                let mut waiting = set.waiting.take().expect("checked temporary file");
                waiting.move_to(out_dir, &e.name)?;
                set.live = Some(waiting);
                Ok(())
            })?;
        }
        stage(WRITE_LOG, &mut || {
            use std::io::Write;
            log_file.write_all(DONE_MARK.as_bytes())?;
            log_file.sync_all()
        })?;
        committed = true;
        for (e, set) in log.files.iter().zip(&mut checked) {
            if let Some(old) = &e.old {
                stage(old, &mut || set.backup.take().expect("moved backup").discard())?;
            }
        }
        Ok(())
    })();
    if let Err(err) = result {
        #[cfg(test)]
        if err.starts_with("시험: 쓰기") { return Err(err); }
        if committed {
            notes.push(format!("{err}. 남은 옛 파일은 다음 실행에서 지움"));
            return Ok(log.files.iter().map(|e| p(&e.name)).collect());
        }
        if let Err(stuck) = play_back(out_dir, &log, notes) {
            return Err(format!("{err}. 되돌리지 못한 파일 {}개({}), 쓰기 기록 {}을 남김. {RECOVERY_HELP}", stuck.len(),stuck.join(", "),log_path.display()));
        }
        drop_log(log_file);
        return Err(format!("{err}. 납품 파일 {n}개 모두 이전 그대로 둠"));
    }
    #[cfg(test)]
    scan_event("done-cleanup", WRITE_LOG);
    if let Err(e) = remove_write_log(log_file,&log_path) {
        notes.push(format!("쓰기 기록 {}을 지우지 못함 ({e})",log_path.display()));
    }
    Ok(log.files.iter().map(|e|p(&e.name)).collect())
}

#[cfg(not(target_arch = "wasm32"))]
fn remove_write_log(file: std::fs::File, path: &std::path::Path) -> std::io::Result<()> {
    #[cfg(windows)]
    {
        let _ = path;
        delivery_file::win::delete(&mut { file })
    }
    #[cfg(not(windows))]
    {
        if file_id(path) != handle_id(&file) { return Err(std::io::Error::other("기록 파일이 바뀜")); }
        std::fs::remove_file(path)
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
#[path = "delivery_tests.rs"]
mod delivery_tests;

/// 3.2 (files-4): the file itself, as (volume, file number), so two paths to one file are
/// found the same even when their text differs (`\\localhost\c$\...` and `C:\...`, a link).
#[cfg(not(target_arch = "wasm32"))]
pub fn file_id(p: &std::path::Path) -> Option<(u64, u64)> {
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        const FILE_READ_ATTRIBUTES: u32 = 0x80;
        // a folder opens only with backup semantics
        const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
        let f = std::fs::OpenOptions::new().access_mode(FILE_READ_ATTRIBUTES).share_mode(7).custom_flags(FILE_FLAG_BACKUP_SEMANTICS).open(p).ok()?;
        handle_id(&f)
    }
    #[cfg(not(windows))]
    std::fs::File::open(p).ok().and_then(|f| handle_id(&f))
}

#[cfg(not(target_arch = "wasm32"))]
fn handle_id(f: &std::fs::File) -> Option<(u64, u64)> {
    #[cfg(windows)]
    {
        use std::os::windows::io::AsRawHandle;
        #[repr(C)]
        #[derive(Default)]
        struct Info {
            attributes: u32,
            created: [u32; 2],
            accessed: [u32; 2],
            written: [u32; 2],
            volume: u32,
            size_high: u32,
            size_low: u32,
            links: u32,
            index_high: u32,
            index_low: u32,
        }
        #[link(name = "kernel32")]
        extern "system" {
            fn GetFileInformationByHandle(h: *mut std::ffi::c_void, info: *mut Info) -> i32;
        }
        let mut info = Info::default();
        // SAFETY: a handle this function owns and a struct of the documented layout
        let ok = unsafe { GetFileInformationByHandle(f.as_raw_handle(), &mut info) };
        (ok != 0).then(|| (info.volume as u64, ((info.index_high as u64) << 32) | info.index_low as u64))
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        f.metadata().ok().map(|m| (m.dev(), m.ino()))
    }
    #[cfg(not(any(windows, unix)))]
    {
        let _ = f;
        None
    }
}

/// cli-13: CLI output that does not stop the run (or change the exit code) when the
/// reader has closed the pipe.
#[cfg(not(target_arch = "wasm32"))]
macro_rules! say {
    ($($t:tt)*) => {{
        use std::io::Write;
        let _ = writeln!(std::io::stdout(), $($t)*);
    }};
}
#[cfg(not(target_arch = "wasm32"))]
macro_rules! tell {
    ($($t:tt)*) => {{
        use std::io::Write;
        let _ = writeln!(std::io::stderr(), $($t)*);
    }};
}

/// `--auto-bim` usage text (stderr).
pub const AUTO_BIM_USAGE: &str = "사용법: bom_like_plan --auto-bim <브리프 파일(JSON 또는 문장, UTF-8)> [--out <출력 폴더>] [--live-cli=claude|codex]
종료 코드: 0 합격, 1 입력 오류(출력 폴더를 만들지 않음) 또는 납품 파일을 쓰지 못함(이전 파일은 모두 그대로 둠), 2 미달, 3 조건부/미완/평가 안 됨.
지금 모델은 가정값으로 계산한 항목(급기량, 배관 수리, 트레이, KEC, 예산, NFPC, 헤드 포용)이 늘 있어 정상 실행의 판정은 조건부이고 종료 코드는 3입니다.
같은 이름의 납품 파일은 새 결과로 덮어쓰고, 이번에 만들지 않은 이전 파일은 그대로 둡니다.";

/// The brief file's bytes; JSON given where the path goes is told to be saved first.
#[cfg(not(target_arch = "wasm32"))]
fn read_brief_file(brief_path: &str) -> Result<Vec<u8>, String> {
    std::fs::read(brief_path).map_err(|e| {
        if brief_path.trim_start().starts_with('{') {
            "--auto-bim에는 브리프 파일의 경로를 줍니다. JSON은 파일로 저장해 경로를 주세요".to_string()
        } else {
            format!("브리프 파일 {brief_path}을 읽지 못함: {e}")
        }
    })
}

#[cfg(not(target_arch = "wasm32"))]
pub fn run_headless_auto_bim_cli_opts(brief_path: &str, out_dir: &str, live_cli: bool) -> Result<i32, String> {
    run_named_cli(brief_path,out_dir,live_cli.then_some(""))
}
#[cfg(not(target_arch = "wasm32"))]
pub fn run_named_cli(brief_path:&str,out_dir:&str,provider:Option<&str>)->Result<i32,String>{
    let out = std::path::Path::new(out_dir);
    let input_error = |problems: &[String]| {
        let before: Vec<&str> = DELIVERY_FILE_NAMES.iter().copied().filter(|n| out.join(n).exists()).collect();
        if [WRITE_LOG, BEGIN_FILE, START_FILE].iter().any(|n| out.join(n).exists()) {
            tell!("[autobim] 멈춘 실행의 기록이 있어 결과가 섞여 있을 수 있음");
        }
        tell!("[autobim] 입력 오류 {}건 (출력 폴더를 만들지 않음):", problems.len());
        for p in problems {
            tell!("  - {p}");
        }
        // brief-22: the delivery files of an earlier run are still there
        if !before.is_empty() {
            tell!("[autobim] 주의: 출력 폴더에 이전 실행의 납품 파일 {}개가 그대로 있습니다 ({}). 이번 실행의 결과가 아닙니다.", before.len(), before.join(", "));
        }
        Ok(1)
    };
    let bytes = match read_brief_file(brief_path) {
        Ok(b) => b,
        Err(e) => return input_error(&[e]),
    };
    let base_dir = std::path::Path::new(brief_path).parent();
    let mut rb = match crate::brief::parse_brief_bytes(&bytes) {
        Ok(r) => r,
        Err(e) => {
            // brief-10: the files it names are checked too, so all problems come at once
            let mut p = e.problems;
            p.extend(crate::brief::reference_file_problems(&bytes, base_dir));
            return input_error(&p);
        }
    };
    // brief-13: the CLI has no open model to add to
    if rb.base == Some(crate::brief::BriefBase::Current) {
        return input_error(&["base \"current\": CLI에는 열린 모델이 없어 쓸 수 없음. \"new\"를 쓰거나 base를 지우세요".to_string()]);
    }
    if let Err(e) = crate::brief::finish_references(&mut rb, base_dir, None) {
        return input_error(&e.problems);
    }
    if !rb.unparsed.is_empty() {
        tell!("[autobim] 쓰지 않은 문구: {}", rb.unparsed.join(", "));
    }
    for n in &rb.notes {
        tell!("[autobim] 메모: {n}");
    }
    if let Some(l) = crate::brief::ifc_unread_line(rb.ifc_unreadable) {
        tell!("[autobim] 주의: {l}");
    }
    let mut cfg=AutoBimConfig::default();
    if let Some(provider)=provider{
        let settings=crate::start::parse_settings(&crate::platform::load_settings().unwrap_or_default());
        let mut found=None;
        for kind in CliKind::ALL{
            let st=aicli::detect_cli(kind,&settings.cli[kind.index()]);
            tell!("[{}] {} {}",kind.id(),st.version.as_deref().unwrap_or("-"),st.message);
            if kind.id()==provider&&st.ok==Some(true)&&(kind!=CliKind::Agy||aicli::AGY_VERIFIED){
                found=Some(ReadyCli{kind,path:st.detected_path.unwrap(),version:st.version.unwrap()});
            }
        }
        let Some(ready)=found else{tell!("--live-cli=claude 또는 --live-cli=codex 와 사용 가능한 프로그램이 필요합니다.");return Ok(1);};
        cfg.offline_mode=false;cfg.headless=true;cfg.available_clis.push(ready);
    }
    let res = run_autonomous_bim_loop(&Project::blank(), &rb, &cfg, None);
    let mut files = if res.built { build_run_package(&res).files } else { failed_run_files(&res) };
    // docs-3, brief-22: say which earlier files are overwritten and which are left
    let names: Vec<String> = files.iter().map(|f| f.0.clone()).chain(res.built.then(|| "delivery-package.zip".to_string())).collect();
    // cli-3: an input of this brief is never overwritten by its own results
    let inputs: Vec<std::path::PathBuf> = std::iter::once(std::path::PathBuf::from(brief_path))
        .chain([&rb.brief.underlay_path, &rb.brief.ref_ifc_path, &rb.brief.raster_png_path].into_iter().flatten().map(|p| {
            let p = std::path::Path::new(p);
            match base_dir {
                Some(d) if p.is_relative() => d.join(p),
                _ => p.to_path_buf(),
            }
        }))
        .collect();
    // Distinct hard-link names survive replacement independently. Aliases of
    // the same parent directory and filename still denote the same entry.
    let same = |o: &std::path::Path| {
        let parent = o.parent().and_then(file_id);
        inputs.iter().any(|i| {
            let same_path = o.canonicalize().ok().is_some_and(|path| i.canonicalize().ok().as_ref() == Some(&path));
            let same_parent = parent.is_some() && i.parent().and_then(file_id) == parent;
            let same_name = match (o.file_name(),i.file_name()) {
                (Some(a),Some(b)) if cfg!(windows) => a.eq_ignore_ascii_case(b),
                (Some(a),Some(b)) => a==b,
                _ => false,
            };
            same_path || (same_parent && same_name)
        })
    };
    let clash: Vec<String> = names.iter().map(String::as_str).chain([WRITE_LOG, BEGIN_FILE, START_FILE]).filter(|n| same(&out.join(n))).map(str::to_owned).collect();
    if !clash.is_empty() {
        return input_error(&clash.iter().map(|n| format!("출력 폴더의 {n}는 브리프가 쓰는 입력 파일입니다. 다른 --out을 주세요")).collect::<Vec<_>>());
    }
    let mut prev_note = None;
    let written = write_prepared(out, &names, &same, || {
        let before: Vec<&str> = DELIVERY_FILE_NAMES.iter().copied().filter(|n| out.join(n).is_file()).collect();
        let over: Vec<&str> = before.iter().copied().filter(|n| names.iter().any(|w| w == n)).collect();
        let left: Vec<&str> = before.iter().copied().filter(|n| !names.iter().any(|w| w == n)).collect();
        prev_note = (!before.is_empty()).then(|| {
            let mut s = format!("출력 폴더의 이전 납품 파일: 덮어쓴 파일 {}개, 이번에 만들지 않은 이전 파일 {}개", over.len(), left.len());
            if !left.is_empty() {
                s.push_str(&format!(" ({}; 이전 실행의 결과이며 지우지 않음)", left.join(", ")));
            }
            s
        });
        if let Some(n) = &prev_note {
            if let Some((_, md)) = files.iter_mut().find(|(k, _)| k == "bim-verification-report.md") {
                md.extend_from_slice(format!("\n## 이전 실행 파일\n\n{n}\n").as_bytes());
            }
        }

        if res.built {
            let pkg = DeliveryPackage {files,scorecard:res.scorecard.clone()};
            match build_delivery_zip(&pkg) {
                Ok(zip) => {
                    files = pkg.files;
                    files.push(("delivery-package.zip".into(),zip));
                }
                Err(e) => {
                    files = pkg.files;
                    if let Some((_, md)) = files.iter_mut().find(|(k, _)| k == "bim-verification-report.md") {
                        md.extend_from_slice(format!("\n## 납품 ZIP\n\n만들지 못함: {e}\n").as_bytes());
                    }
                }
            }
        }
        files
    });
    say!("[autobim] {}", res.summary);
    if res.built {
        say!("[autobim] {}", res.scorecard.headline());
        for r in &res.scorecard.verdict_reasons {
            say!("[autobim]   - {r}");
        }
    } else {
        say!("[autobim] 생성 실패: 보고서와 기록만 씀, 점수 -");
    }
    match written {
        Ok(w) => {
            for n in &w.notes {
                tell!("[autobim] 주의: {n}");
            }
            let w = w.files;
            if let Some(n) = &prev_note {
                tell!("[autobim] 주의: {n}");
            }
            say!("[autobim] {} files written to {}", w.len(), out_dir);
            Ok(if res.built { res.scorecard.verdict.exit_code() } else { 2 })
        }
        Err(e) => {
            // mcp-10: the verdict above, and which files are not this run's
            tell!("[autobim] 납품 파일 저장 실패: {e}");
            Ok(1)
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
pub fn run_headless_auto_bim_cli(brief_path: &str, out_dir: &str) -> Result<i32, String> {
    run_headless_auto_bim_cli_opts(brief_path, out_dir, false)
}

// ---------------------------------------------------------------------------
// 5. In-App 'BIM Autonomous Design Studio' egui UI (Phase 5)
// ---------------------------------------------------------------------------

pub enum AutoBimUiAction {
    None,
    /// Apply the result as one undo step. `keep_file`: the run started from the open
    /// model (`base=current`), so saving still writes to its file; `start` is the open
    /// project as that run started (the app refuses the result if it changed since,
    /// studio-2, studio-5).
    ApplyProject { project: Project, summary: String, keep_file: bool, start: Option<Box<Project>>, record: std::sync::Arc<RunRecord> },
    /// `name`: the file name (from the result's project name, studio-16).
    SavePackageZip { package: DeliveryPackage, name: String },
    Close,
}

/// What a run started from: the open model (`base=current`, with that project as it
/// was) or a new one. Kept with its result (studio-5).
#[derive(Clone)]
struct RunStart {
    on_current: bool,
    start: Option<Box<Project>>,
}

/// The parts of a result the window shows, worked out once when the run ends
/// (studio-12).
pub struct ResultExtras {
    pub pdf_pages: usize,
    pub spool_rows: usize,
    pub sched_4d: kestimate::Schedule4DReport,
}

impl ResultExtras {
    fn of(res: &AutoBimResult) -> Self {
        Self {
            // the delivery package's sheets, counted from the sheet list without drawing them (5B-2 V10)
            pdf_pages: pdfplot::plan_sheets(&res.project, &pdfplot::PdfPlotExtOptions::default()).len(),
            spool_rows: fabspool::export_spool_schedule_csv(&res.project).lines().count().saturating_sub(1),
            sched_4d: kestimate::build_project_4d_schedule(&res.project),
        }
    }
}

pub struct AutoBimUi {
    pub open: bool,
    /// The brief the next run uses; every value is edited here.
    pub rb: ResolvedBrief,
    /// Sentence for `문장 해석` (read only when that button is pressed).
    pub brief_text: String,
    /// Problems from the last `문장 해석`.
    pub parse_problems: Vec<String>,
    /// Problems with the files the brief names, from the last run attempt (studio-1).
    pub ref_problems: Vec<String>,
    pub offline_mode: bool,
    pub max_repair_iters: usize,
    pub providers:Vec<ReadyCli>,
    pub selected:Option<CliKind>,
    pub approval:Option<aicli::Consent>,
    pub cli_messages:[String;3],
    pub running: bool,
    pub stage: AutoBimStage,
    pub status_msg: String,
    pub result: Option<AutoBimResult>,
    pub extras: Option<ResultExtras>,
    pub cancel: Option<CliCancelHandle>,
    /// Start of the running run, then of the result shown.
    run_start: Option<RunStart>,
    result_start: Option<RunStart>,
    /// The brief on screen when the running run started, and that of the result shown:
    /// what "지금 값이 결과와 다릅니다" compares with, before the reference IFC added its
    /// boxes and before the preset budget was worked out (2c 4.5, appstate-7).
    run_screen: Option<ResolvedBrief>,
    result_screen: Option<ResolvedBrief>,
    /// 2c 4.5 (appstate-8), 3.4 (files-1): an integer field left with a fraction, a
    /// negative number or no number keeps its value; the CLI's message is shown as a hint
    /// only (runs are stopped by the values, not by this). Cleared by a valid entry in
    /// that field, a preset or reading the sentence.
    pub field_problems: std::collections::BTreeMap<&'static str, String>,
    /// Problems of `rb.brief` (recomputed when it changes).
    checked: Option<(BimProgramBrief, Vec<String>)>,
    #[cfg(not(target_arch = "wasm32"))]
    rx: Option<crate::platform::Job<AutoBimResult>>,
    /// web: the run waits one frame so its status is drawn first (studio-18)
    #[cfg(target_arch = "wasm32")]
    pending: Option<(Project, ResolvedBrief, AutoBimConfig, CliCancelHandle)>,
}

impl Default for AutoBimUi {
    fn default() -> Self {
        let mut rb = ResolvedBrief::from_preset(BriefPreset::OfficeStandard);
        rb.base = Some(crate::brief::BriefBase::New);
        Self {
            open: false,
            brief_text: rb.brief.natural_text.clone(),
            rb,
            parse_problems: Vec::new(),
            ref_problems: Vec::new(),
            offline_mode: true,
            max_repair_iters: 2,
            providers:vec![],selected:None,approval:None,cli_messages:Default::default(),
            running: false,
            stage: AutoBimStage::Idle,
            status_msg: t("값을 확인하고 실행을 누르세요.", "Check the values and click Run.").to_string(),
            result: None,
            extras: None,
            cancel: None,
            run_start: None,
            result_start: None,
            run_screen: None,
            result_screen: None,
            field_problems: Default::default(),
            checked: None,
            #[cfg(not(target_arch = "wasm32"))]
            rx: None,
            #[cfg(target_arch = "wasm32")]
            pending: None,
        }
    }
}

impl AutoBimUi {
    /// 2c 4.1, 4.5: the values on screen differ from those the shown result was made
    /// from (the brief as it was on screen, and its start model).
    pub(crate) fn result_differs(&self) -> bool {
        let Some(res) = &self.result else { return false };
        let base = |b: Option<crate::brief::BriefBase>| b.unwrap_or(crate::brief::BriefBase::New);
        let made_base = self.result_start.as_ref().map_or(base(res.brief.base), |s| if s.on_current { crate::brief::BriefBase::Current } else { crate::brief::BriefBase::New });
        let made = self.result_screen.as_ref().map_or(&res.brief.brief, |r| &r.brief);
        *made != self.rb.brief || made_base != base(self.rb.base)
    }

    /// Take a finished run: a cancelled one keeps the result shown before (studio-14).
    fn take_result(&mut self, res: AutoBimResult) {
        self.running = false;
        self.cancel = None;
        self.stage = res.stage;
        if matches!(res.stage, AutoBimStage::Cancelled) {
            self.run_start = None;
            self.run_screen = None;
            self.status_msg = t("취소됨: 앞 결과는 그대로 둠", "Cancelled: the previous result is kept").to_string();
            return;
        }
        self.status_msg = res.summary.clone();
        self.extras = res.built.then(|| ResultExtras::of(&res));
        self.result_start = self.run_start.take();
        self.result_screen = self.run_screen.take();
        self.result = Some(res);
    }

    pub fn poll(&mut self) {
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(rx) = &mut self.rx {
            match rx.poll() {
                Some(Some(res)) => {
                    self.rx = None;
                    self.take_result(res);
                }
                // studio-14: the worker ended without a result
                Some(None) => {
                    self.rx = None;
                    self.running = false;
                    self.cancel = None;
                    self.run_start = None;
                    self.stage = AutoBimStage::Failed;
                    self.status_msg = t("실행이 중단됨: 결과를 받지 못했습니다. 다시 실행해 주세요.", "The run stopped without a result. Run it again.").to_string();
                }
                None => {}
            }
        }
        #[cfg(target_arch = "wasm32")]
        if let Some((base, rb, cfg, cancel)) = self.pending.take() {
            let res = run_autonomous_bim_loop(&base, &rb, &cfg, Some(&cancel));
            self.take_result(res);
        }
    }

    /// Problems of the brief as edited (range checks, then the layout).
    pub fn problems(&mut self) -> &[String] {
        let stale = match &self.checked {
            Some((b, _)) => *b != self.rb.brief,
            None => true,
        };
        if stale {
            let p = self.rb.problems();
            self.checked = Some((self.rb.brief.clone(), p));
            self.ref_problems.clear();
        }
        match &self.checked {
            Some((_, p)) => p,
            None => &[],
        }
    }

    /// A preset button: the whole brief, keeping the start model; hints of fields put
    /// back are about the values before (3.4).
    pub(crate) fn apply_preset(&mut self, preset: BriefPreset) {
        let base = self.rb.base;
        self.rb = ResolvedBrief::from_preset(preset);
        self.rb.base = base;
        self.brief_text = self.rb.brief.natural_text.clone();
        self.parse_problems.clear();
        self.field_problems.clear();
    }

    /// `문장 해석`: read the sentence into the brief; on problems the brief is kept.
    pub(crate) fn parse_sentence(&mut self) {
        // 3.4: hints of fields put back are about the values before
        self.field_problems.clear();
        match crate::brief::parse_brief_text(&self.brief_text) {
            Ok(mut rb) => {
                if rb.base.is_none() {
                    rb.base = self.rb.base;
                }
                self.rb = rb;
                self.parse_problems.clear();
                self.status_msg = if self.rb.unparsed.is_empty() {
                    t("문장을 해석해 값에 넣었습니다.", "The sentence was read into the values.").to_string()
                } else {
                    format!("{} {}", t("문장을 해석했습니다. 쓰지 않은 문구:", "The sentence was read. Not used:"), self.rb.unparsed.join(", "))
                };
            }
            Err(e) => {
                self.parse_problems = e.problems;
                self.status_msg = t("문장에 문제가 있어 값을 바꾸지 않았습니다.", "The sentence has problems; values unchanged.").to_string();
            }
        }
    }

    /// Run the brief as edited. The files it names are read first, from the folder of
    /// the open project (studio-1); a problem with them stops the run.
    pub(crate) fn start_run(&mut self, ctx: &egui::Context, current_proj: &Project, file: Option<&std::path::Path>) {
        // 2c 4.4: the preset budget from the preset's values and the values now
        let mut rb = crate::brief::with_preset_budget(&self.rb);
        if let Err(e) = crate::brief::finish_references(&mut rb, file.and_then(|f| f.parent()), Some(current_proj)) {
            self.ref_problems = e.problems;
            self.status_msg = t("브리프가 가리키는 파일에 문제가 있어 실행하지 않았습니다.", "The files the brief names have problems; not run.").to_string();
            return;
        }
        self.ref_problems.clear();
        let on_current = rb.base == Some(crate::brief::BriefBase::Current);
        let base = if on_current { current_proj.clone() } else { Project::blank() };
        let cfg = AutoBimConfig {
            offline_mode: self.offline_mode,
            max_repair_iters: self.max_repair_iters,
            available_clis:self.providers.iter().filter(|c|Some(c.kind)==self.selected&&c.can_edit()).cloned().collect(),
            approval:self.approval.take(),headless:false,
            check_cfg: BimCheckConfig::default(),
        };
        let cancel = CliCancelHandle::new();
        self.running = true;
        self.run_start = Some(RunStart { on_current, start: Some(Box::new(current_proj.clone())) });
        self.run_screen = Some(self.rb.clone());
        self.stage = AutoBimStage::IngestInputs;
        self.status_msg = t("자율 BIM 루프 실행 중...", "Running autonomous BIM loop...").to_string();
        self.cancel = Some(cancel.clone());

        #[cfg(not(target_arch = "wasm32"))]
        {
            let ctx_clone = ctx.clone();
            self.rx = Some(crate::platform::Job::new(move || {
                let res = run_autonomous_bim_loop(&base, &rb, &cfg, Some(&cancel));
                ctx_clone.request_repaint();
                res
            }));
        }
        #[cfg(target_arch = "wasm32")]
        {
            self.pending = Some((base, rb, cfg, cancel));
            ctx.request_repaint();
        }
    }
}

/// A list the brief carries (obstacles, tie-ins, boxes): how many, and `지우기`.
fn list_row(ui: &mut egui::Ui, label: &str, n: usize, touched: &mut bool) -> bool {
    ui.label(label);
    let mut clear = false;
    ui.horizontal(|ui| {
        ui.label(format!("{n}{}", t("개", "")));
        if ui.add_enabled(n > 0, egui::Button::new(t("지우기", "Clear"))).clicked() {
            clear = true;
            *touched = true;
        }
    });
    clear
}

/// A path the brief carries: the text and `지우기`.
fn path_row(ui: &mut egui::Ui, label: &str, v: &mut Option<String>) -> bool {
    ui.label(label);
    let mut changed = false;
    ui.horizontal(|ui| {
        let mut s = v.clone().unwrap_or_default();
        if ui.add(egui::TextEdit::singleline(&mut s).desired_width(260.0)).changed() {
            *v = (!s.trim().is_empty()).then_some(s);
            changed = true;
        }
        if ui.add_enabled(v.is_some(), egui::Button::new(t("지우기", "Clear"))).clicked() {
            *v = None;
            changed = true;
        }
    });
    changed
}

/// The brief's values as edit fields; a changed field counts as given directly. Values
/// are not clamped: one out of range shows the checks' message and stops the run
/// (studio-9).
fn brief_fields(ui: &mut egui::Ui, rb: &mut ResolvedBrief, field_problems: &mut std::collections::BTreeMap<&'static str, String>) {
    let b = &mut rb.brief;
    let mut touched: Vec<&'static str> = Vec::new();
    egui::Grid::new("autobim_brief_grid").num_columns(4).striped(true).show(ui, |ui| {
        macro_rules! num {
            ($key:literal, $label:expr, $v:expr, $speed:expr) => {
                ui.label($label);
                if ui.add(egui::DragValue::new(&mut $v).speed($speed)).changed() {
                    touched.push($key);
                }
            };
        }
        // 2c 4.5, 3.4 (files-1): integer fields. The text typed is kept aside while the
        // field has focus and the value does not change; on leaving it a whole number >= 0
        // is put in, anything else (or Esc) puts the value back, with the CLI's message as
        // a hint.
        macro_rules! int {
            ($key:literal, $label:expr, $v:expr) => {
                ui.label($label);
                let id = egui::Id::new(("autobim_int", $key));
                let mut text = ui.data(|d| d.get_temp::<String>(id)).unwrap_or_else(|| $v.to_string());
                let r = ui.add(egui::TextEdit::singleline(&mut text).id(id).desired_width(56.0));
                if r.gained_focus() {
                    if let Some(mut state) = egui::TextEdit::load_state(ui.ctx(), id) {
                        state.cursor.set_char_range(Some(egui::text::CCursorRange::two(
                            egui::text::CCursor::new(0), egui::text::CCursor::new(text.chars().count()),
                        )));
                        state.store(ui.ctx(), id);
                    }
                }
                if r.lost_focus() {
                    ui.data_mut(|d| d.remove::<String>(id));
                    if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                        field_problems.remove($key);
                    } else if let Some(m) = crate::brief::int_field_problem($key, &text) {
                        field_problems.insert($key, m);
                    } else {
                        field_problems.remove($key);
                        let n = text.trim().parse::<f64>().map_or($v, |n| n as usize);
                        if n != $v {
                            $v = n;
                            touched.push($key);
                        }
                    }
                } else if r.has_focus() {
                    ui.data_mut(|d| d.insert_temp(id, text));
                }
            };
        }
        ui.label(t("이름", "Name"));
        if ui.text_edit_singleline(&mut b.project_name).changed() {
            touched.push("project_name");
        }
        num!("target_score", t("목표 점수", "Target score"), b.target_score, 0.5);
        ui.end_row();
        num!("width_mm", t("폭 mm", "Width mm"), b.width_mm, 100.0);
        num!("depth_mm", t("깊이 mm", "Depth mm"), b.depth_mm, 100.0);
        ui.end_row();
        int!("rooms_x", t("실 가로 수", "Rooms X"), b.rooms_x);
        int!("rooms_y", t("실 세로 수", "Rooms Y"), b.rooms_y);
        ui.end_row();
        num!("floor_height_mm", t("층고 mm", "Floor height mm"), b.floor_height_mm, 10.0);
        num!("corridor_mm", t("복도 폭 mm", "Corridor mm"), b.corridor_mm, 10.0);
        ui.end_row();
        int!("level", t("시작 층 (0=L1)", "First level (0=L1)"), b.level);
        int!("levels", t("층수", "Levels"), b.levels);
        ui.end_row();
        num!("terminal_spacing_mm", t("디퓨저 간격 mm", "Diffuser spacing mm"), b.terminal_spacing_mm, 10.0);
        num!("cmh_per_terminal", t("디퓨저 풍량 CMH", "Diffuser CMH"), b.cmh_per_terminal, 5.0);
        ui.end_row();
        ui.label(t("실 용도", "Room usage"));
        let before = b.room_usage;
        egui::ComboBox::from_id_salt("autobim_usage")
            .selected_text(format!("{:?}", b.room_usage).to_lowercase())
            .show_ui(ui, |ui| {
                use crate::floorplan::RoomUsage;
                for u in [RoomUsage::Office, RoomUsage::Cleanroom, RoomUsage::Datacenter, RoomUsage::Ward] {
                    ui.selectable_value(&mut b.room_usage, u, format!("{u:?}").to_lowercase());
                }
            });
        if b.room_usage != before {
            touched.push("room_usage");
        }
        ui.label(t("예산 원", "Budget KRW"));
        ui.horizontal(|ui| {
            let mut has = b.budget_krw.is_some();
            if ui.checkbox(&mut has, "").changed() {
                b.budget_krw = if has { Some(100_000_000.0) } else { None };
                touched.push("budget_krw");
            }
            if let Some(v) = &mut b.budget_krw {
                if ui.add(egui::DragValue::new(v).speed(100_000.0)).changed() {
                    touched.push("budget_krw");
                }
            } else {
                ui.label(RichText::new(t("없음 (예산 비교 안 함)", "none (not compared)")).color(theme::TEXT_DIM));
            }
        });
        ui.end_row();
        ui.label(t("소화 공급 압력 MPa", "Fire supply MPa"));
        ui.horizontal(|ui| {
            let mut has = b.fire_supply_mpa.is_some();
            if ui.checkbox(&mut has, "").changed() {
                b.fire_supply_mpa = if has { Some(0.5) } else { None };
                touched.push("fire_supply_mpa");
            }
            if let Some(v) = &mut b.fire_supply_mpa {
                if ui.add(egui::DragValue::new(v).speed(0.01)).changed() {
                    touched.push("fire_supply_mpa");
                }
            } else {
                ui.label(RichText::new(t("없음 (기본값으로 가정)", "none (default assumed)")).color(theme::TEXT_DIM));
            }
        });
        ui.label(t("포함", "Include"));
        ui.horizontal_wrapped(|ui| {
            for (key, label, v) in [
                ("include_duct", t("덕트", "Duct"), &mut b.include_duct),
                ("include_pipe", t("배관", "Pipe"), &mut b.include_pipe),
                ("include_tray", t("트레이", "Tray"), &mut b.include_tray),
                ("include_sleeves", t("슬리브", "Sleeves"), &mut b.include_sleeves),
            ] {
                let option = ui.checkbox(v, label);
                #[cfg(test)]
                ui.ctx().data_mut(|d| d.insert_temp(egui::Id::new(("test_include", key)), option.rect));
                if option.changed() {
                    touched.push(key);
                }
            }
        });
        ui.end_row();
        // studio-13: what JSON brought in is shown and can be removed
        let mut t1 = false;
        if list_row(ui, t("평면 장애물", "Plan obstacles"), b.external_obstacles.len(), &mut t1) {
            b.external_obstacles.clear();
            touched.push("external_obstacles");
        }
        if list_row(ui, t("참조 상자", "Reference boxes"), b.ref_obstacles.len(), &mut t1) {
            b.ref_obstacles.clear();
            b.ref_slabs.clear();
            touched.push("ref_obstacles");
        }
        ui.end_row();
        if list_row(ui, t("연결점 (tie-in)", "Tie-ins"), b.tie_ins.len(), &mut t1) {
            b.tie_ins.clear();
            touched.push("tie_ins");
        }
        ui.label("");
        ui.label("");
        ui.end_row();
        if path_row(ui, t("참조 IFC 경로", "Reference IFC path"), &mut b.ref_ifc_path) {
            touched.push("ref_ifc_path");
        }
        if path_row(ui, t("밑그림 경로", "Underlay path"), &mut b.underlay_path) {
            touched.push("underlay_path");
        }
        ui.end_row();
    });
    crate::engineering::controls(ui,rb);
    for k in touched {
        rb.explicit.insert(k.to_string());
    }
    // 2c 4.4 (appstate-5): the preset budget is not dropped per keystroke; the run and the
    // screen work it out from the preset's values and the values now
    // (crate::brief::with_preset_budget), the same rule as the CLI and MCP (studio-8)
}

/// A file name from a project name: characters a file name cannot hold become `_`.
pub fn file_safe(name: &str) -> String {
    let s: String = name.trim().chars().map(|c| if c.is_control() || "\\/:*?\"<>| ".contains(c) { '_' } else { c }).collect();
    if s.is_empty() { "project".to_string() } else { s }
}

pub fn show_window(
    ctx: &egui::Context,
    current_proj: &Project,
    file: Option<&std::path::Path>,
    ui_state: &mut AutoBimUi,
) -> AutoBimUiAction {
    ui_state.poll();
    if !ui_state.open {
        return AutoBimUiAction::None;
    }

    let mut action = AutoBimUiAction::None;
    let mut open = ui_state.open;
    let red = Color32::from_rgb(0xC0, 0x30, 0x30);
    let screen = ctx.screen_rect();

    // studio-4: never wider or taller than the screen; the content scrolls inside
    egui::Window::new(t("BIM 자율 설계 스튜디오", "Autonomous BIM Studio"))
        .open(&mut open)
        .default_width(720.0_f32.min(screen.width() - 40.0))
        .default_height(620.0_f32.min(screen.height() - 60.0))
        .max_width((screen.width() - 24.0).max(200.0))
        .max_height((screen.height() - 40.0).max(200.0))
        .constrain(true)
        .resizable(true)
        .show(ctx, |ui| {
            egui::ScrollArea::vertical().id_salt("autobim_all").auto_shrink([false, true]).show(ui, |ui| {
            ui.set_max_width((screen.width() - 60.0).max(160.0));
            // Preset bar: a preset fills the whole brief.
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new(t("프리셋:", "Preset:")).strong());
                for preset in BriefPreset::ALL {
                    if ui.selectable_label(ui_state.rb.preset == Some(preset), preset.label()).clicked() {
                        ui_state.apply_preset(preset);
                    }
                }
            });

            ui.add_space(4.0);
            ui.label(t("문장이나 JSON (문장 해석을 눌러야 값에 들어갑니다):", "Sentence or JSON (press Read sentence to use it):"));
            ui.add(egui::TextEdit::multiline(&mut ui_state.brief_text).desired_rows(2).desired_width(f32::INFINITY));
            ui.horizontal_wrapped(|ui| {
                if ui.button(t("문장 해석", "Read sentence")).clicked() {
                    ui_state.parse_sentence();
                }
                if !ui_state.rb.unparsed.is_empty() {
                    ui.label(RichText::new(format!("{} {}", t("쓰지 않은 문구:", "Not used:"), ui_state.rb.unparsed.join(", "))).color(Color32::from_rgb(0xC8, 0x7A, 0x00)));
                }
            });
            for p in &ui_state.parse_problems {
                ui.add(egui::Label::new(RichText::new(format!("{} {p}", t("문장 문제:", "Sentence problem:"))).color(red)).wrap());
            }

            ui.add_space(4.0);
            brief_fields(ui, &mut ui_state.rb, &mut ui_state.field_problems);
            let hint_height = ui.spacing().interact_size.y * 2.5;
            egui::ScrollArea::vertical().id_salt("brief_notes").auto_shrink([false,false]).max_height(hint_height).show(ui, |ui| {
                for m in ui_state.field_problems.values() {
                    ui.add(egui::Label::new(RichText::new(format!("{} {m} ({})", t("칸 안내:", "Field:"), t("원래 값으로 되돌림", "the value was put back"))).color(theme::TEXT_DIM)).wrap());
                }
                if !ui_state.rb.explicit.contains("budget_krw") {
                    if let Some(n) = crate::brief::with_preset_budget(&ui_state.rb).notes.iter().find(|n| n.contains("예산") && n.contains("쓰지 않음")) {
                        ui.add(egui::Label::new(RichText::new(n).color(theme::TEXT_DIM)).wrap());
                    }
                }
                for n in &ui_state.rb.notes {
                    ui.add(egui::Label::new(RichText::new(format!("{} {n}", t("메모:", "Note:"))).color(theme::TEXT_DIM)).wrap());
                }
            });

            ui.add_space(4.0);
            ui.push_id("start_model", |ui| ui.horizontal_wrapped(|ui| {
                use crate::brief::BriefBase;
                ui.label(RichText::new(t("시작 모델:", "Start from:")).strong());
                let mut base = ui_state.rb.base.unwrap_or(BriefBase::New);
                ui.radio_value(&mut base, BriefBase::New, t("새 모델 (new)", "New model (new)"));
                ui.radio_value(&mut base, BriefBase::Current, t("현재 모델 (current)", "Current model (current)"));
                if ui_state.rb.base != Some(base) {
                    ui_state.rb.base = Some(base);
                    ui_state.rb.explicit.insert("base".to_string());
                }
                if base == BriefBase::New {
                    ui.label(RichText::new(t("적용하면 현재 모델 전체가 바뀝니다. 실행 취소할 수 있습니다.", "Applying replaces the whole current model. You can undo it.")).color(theme::TEXT_DIM));
                } else {
                    ui.label(RichText::new(t("있는 층은 그대로 두고 대상 층에만 만듭니다. 층고가 다르면 만들지 않습니다.", "Existing levels are kept; only the target levels are built. A different storey height is refused.")).color(theme::TEXT_DIM));
                }
            }));

            ui.add_space(4.0);
            ui.push_id("offline", |ui| ui.horizontal_wrapped(|ui| {
                ui.checkbox(&mut ui_state.offline_mode, t("오프라인 규칙 모드", "Offline Rule Mode"));
                for kind in CliKind::ALL{
                    let enabled=ui_state.providers.iter().any(|c|c.kind==kind&&c.can_edit());
                    ui.add_enabled_ui(enabled,|ui|{ui.selectable_value(&mut ui_state.selected,Some(kind),format!("{} {}",kind.id(),ui_state.cli_messages[kind.index()]));});
                }
                if !ui_state.offline_mode{ui.add(egui::DragValue::new(&mut ui_state.max_repair_iters).range(1..=5).suffix("회"));}
            }));

            let problems = ui_state.problems().to_vec();
            egui::ScrollArea::vertical().id_salt("brief_problems").auto_shrink([false,false]).max_height(hint_height).show(ui, |ui| {
                for p in problems.iter().chain(&ui_state.ref_problems) {
                    ui.add(egui::Label::new(RichText::new(format!("{} {p}", t("입력 문제:", "Input problem:"))).color(red)).wrap());
                }
            });

            ui.add_space(6.0);
            ui.push_id("design_run", |ui| ui.horizontal_wrapped(|ui| {
                if !ui_state.running {
                    // A click can commit the edit that clears the last problem.
                    // Keep the hit target alive and check the committed value on release.
                    let label = RichText::new(t("자율 설계 실행", "Run Autonomous Design"));
                    let ready=ui_state.offline_mode||ui_state.providers.iter().any(|c|Some(c.kind)==ui_state.selected&&c.can_edit());
                    if !ready{ui.label("AI 사용을 켜고 확인한 수정 프로그램을 선택하세요.");}
                    let run = ui.add_enabled(ready,egui::Button::new(if problems.is_empty(){label}else{label.weak()}));
                    #[cfg(test)]
                    ctx.data_mut(|d| d.insert_temp(egui::Id::new("test_run_button"), run.rect));
                    if run.clicked() && problems.is_empty() {
                        ui_state.start_run(ctx, current_proj, file);
                    }
                } else if ui.button(t("취소", "Cancel")).clicked() {
                    if let Some(c) = &ui_state.cancel {
                        c.cancel();
                    }
                    ui_state.status_msg = t("취소 요청됨...", "Cancelling...").to_string();
                }
                ui.add(egui::Label::new(RichText::new(format!("{}: {}", ui_state.stage.label(), ui_state.status_msg)).color(theme::TEXT_DIM)).wrap());
            }));

            ui.separator();

            if let Some(res) = &ui_state.result {
                let card = &res.scorecard;
                let badge_col = match card.verdict {
                    crate::bimcheck::Verdict::Pass => Color32::from_rgb(0x1E, 0x8C, 0x3C),
                    crate::bimcheck::Verdict::Fail => red,
                    _ => Color32::from_rgb(0xC8, 0x7A, 0x00),
                };
                // studio-15: what the result was made from, and whether the values moved on
                let made = &res.brief.brief;
                // 2c 4.1 (appstate-4): the start model of the result, not of the radio buttons
                let on_current = ui_state.result_start.as_ref().map_or(res.brief.base == Some(crate::brief::BriefBase::Current), |s| s.on_current);
                ui.label(RichText::new(format!(
                    "{} {} | {:.0} x {:.0} m | {} {} | {}",
                    t("만든 브리프:", "Made from:"),
                    made.project_name,
                    made.width_mm / 1000.0,
                    made.depth_mm / 1000.0,
                    made.levels,
                    t("층", "levels"),
                    if on_current { t("현재 모델", "current model") } else { t("새 모델", "new model") }
                )));
                if ui_state.result_differs() {
                    ui.label(RichText::new(t("지금 값이 결과와 다릅니다: 지금 값으로 다시 실행해야 합니다.", "The values differ from the result: run again to use them.")).color(Color32::from_rgb(0xC8, 0x7A, 0x00)));
                }
                if res.built {
                    ui.add(egui::Label::new(RichText::new(card.ui_headline()).strong().color(badge_col)).wrap());
                } else {
                    ui.label(RichText::new(t("생성 실패: 모델을 만들지 못했습니다 (점수 -)", "Build failed: no model (score -)")).strong().color(badge_col));
                }
                for r in &card.verdict_reasons {
                    ui.add(egui::Label::new(RichText::new(format!("- {r}")).color(theme::TEXT_DIM)).wrap());
                }
                if let Some(reason) = crate::coverage::warning(card) {
                    ui.add(egui::Label::new(RichText::new(reason).color(Color32::from_rgb(0xC8, 0x7A, 0x00))).wrap());
                }
                let busy = ui_state.running;
                ui.push_id("apply_export", |ui| ui.horizontal_wrapped(|ui| {
                    // studio-5: not while another run is going
                    if ui.add_enabled(res.built && !busy, egui::Button::new(t("모델에 적용 (실행 취소 가능)", "Apply to Model (undoable)"))).clicked() {
                        let start = ui_state.result_start.clone();
                        action = AutoBimUiAction::ApplyProject {
                            project: res.project.clone(),
                            summary: res.summary.clone(),
                            keep_file: start.as_ref().is_some_and(|s| s.on_current),
                            start: start.and_then(|s| s.start),
                            record: std::sync::Arc::new(RunRecord::of(res, res.brief.sentence.clone(), &BimCheckConfig::default())),
                        };
                    }
                    if ui.add_enabled(res.built && !busy, egui::Button::new(t("납품 패키지 내보내기", "Export Delivery Package"))).clicked() {
                        action = AutoBimUiAction::SavePackageZip { package: build_run_package(res), name: format!("{}_delivery.zip", file_safe(&res.brief.brief.project_name)) };
                    }
                    // 2c 4.1: what applying does follows the result's start model
                    if res.built {
                        let hint = if on_current {
                            t("현재 모델에서 만든 결과: 있는 층은 그대로 두고 대상 층에만 넣습니다.", "Made on the current model: existing levels are kept; only the target levels change.")
                        } else {
                            t("새 모델로 만든 결과: 적용하면 현재 모델 전체가 바뀝니다. 실행 취소할 수 있습니다.", "Made as a new model: applying replaces the whole current model. You can undo it.")
                        };
                        ui.label(RichText::new(hint).color(theme::TEXT_DIM));
                    }
                    if busy {
                        ui.label(RichText::new(t("실행 중에는 적용과 내보내기를 할 수 없습니다.", "Apply and export are off while a run is going.")).color(theme::TEXT_DIM));
                    }
                }));

                if let Some(x) = &ui_state.extras {
                    ui.add_space(4.0);
                    ui.add(egui::Label::new(
                        RichText::new(format!(
                            "{} {} | {} {} | {} {}",
                            t("PDF 시트:", "PDF sheets:"),
                            x.pdf_pages,
                            t("스풀/피팅/FD/내진 항목:", "Spool/fitting/FD/seismic rows:"),
                            x.spool_rows,
                            t("Trace 이벤트:", "Trace events:"),
                            res.trace_events.len()
                        ))
                        .color(theme::TEXT_DIM),
                    ).wrap());
                }

                ui.add_space(4.0);
                // score items: name, basis, score/weight, reason (cut to the room left;
                // the whole reason on hover, studio-4)
                let reason_w = (ui.available_width() - 360.0).max(120.0);
                egui::ScrollArea::vertical().id_salt("autobim_check_scroll").max_height(220.0).show(ui, |ui| {
                    egui::Grid::new("autobim_check_grid").striped(true).show(ui, |ui| {
                        ui.strong(t("항목", "Item"));
                        ui.strong(t("근거", "Basis"));
                        ui.strong(t("점수/배점", "Score/Weight"));
                        ui.strong(t("이유", "Reason"));
                        ui.end_row();
                        for c in &card.checks {
                            ui.label(format!("{} {}", c.code, crate::bimcheck::check_title_ui(&c.code, &c.title)));
                            ui.label(c.basis.ui_label());
                            ui.label(format!("{:.1}/{:.0}", c.score, c.weight));
                            ui.add_sized([reason_w, 18.0], egui::Label::new(&c.reason).truncate()).on_hover_text(&c.reason);
                            ui.end_row();
                        }
                    });
                });

                if let Some(x) = &ui_state.extras {
                    let sched_4d = &x.sched_4d;
                    ui.add_space(6.0);
                    ui.strong(t("4D 공정", "4D Schedule"));
                    for s in &sched_4d.basis{ui.label(s);}
                    ui.add(egui::Label::new(
                        RichText::new(format!(
                            "{} {:.1}{} / {} {:.1} / {} {} / {} {}",
                            t("총 기간:", "Total:"),
                            sched_4d.total_duration_days,
                            t("일", " days"),
                            t("투입 인일:", "Person-days:"),
                            sched_4d.total_person_days,
                            t("최대 인원:", "Peak crew:"),
                            sched_4d.peak_crew_size,
                            t("선발주 스풀:", "Spools ordered early:"),
                            sched_4d.total_spools
                        ))
                        .color(theme::TEXT_DIM),
                    ).wrap());
                    egui::ScrollArea::vertical()
                        .id_salt("autobim_4d_scroll")
                        .max_height(120.0)
                        .show(ui, |ui| {
                            egui::Grid::new("autobim_4d_grid")
                                .striped(true)
                                .show(ui, |ui| {
                                    ui.strong(t("공정명", "Task"));
                                    ui.strong(t("공종", "Trade"));
                                    ui.strong(t("기간(일)", "Days"));
                                    ui.strong(t("인원", "Crew"));
                                    ui.end_row();
                                    for task in sched_4d.tasks.iter().take(12) {
                                        ui.label(&task.task_id);
                                        ui.label(&task.trade_label);
                                        ui.label(format!("{:.1}", task.duration_days));
                                        ui.label(format!("{}", task.crew_size));
                                        ui.end_row();
                                    }
                                });
                        });
                }

                ui.add_space(6.0);
                ui.strong(t("반복 회차 로그", "Iteration Log"));
                egui::ScrollArea::vertical()
                    .id_salt("autobim_iter_scroll")
                    .max_height(150.0)
                    .show(ui, |ui| {
                        for it in &res.iterations {
                            let status = it.status();
                            ui.add(egui::Label::new(format!(
                                "#{} [{}] {:.1} -> {:.1} ({}) {}",
                                it.index,
                                it.stage.label(),
                                it.score_before,
                                it.score_after,
                                status,
                                it.summary
                            )).wrap());
                        }
                    });
            }
            });
        });

    ui_state.open = open;
    if !open && matches!(action, AutoBimUiAction::None) {
        return AutoBimUiAction::Close;
    }
    action
}

// ---------------------------------------------------------------------------
// 6. Unit Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bimcheck::evaluate_bim_gates;

    #[test]
    fn four_deterministic_macros_generate_elements() {
        let mut proj = Project::blank();
        let m1 = macro_zone_floor(&mut proj, 0, 16_000.0, 10_000.0, 2, 2, 2_000.0).unwrap();
        assert!(m1.contains("zone_floor"));
        let m2 = macro_auto_terminals(&mut proj, 0, 4_000.0, 500.0).unwrap();
        assert!(m2.contains("auto_terminals"));
        let m3 = macro_auto_mep_system(&mut proj, 0, true, true, true).unwrap();
        assert!(m3.contains("auto_mep_system"));
        let m4 = macro_auto_sleeves(&mut proj, Some(0)).unwrap();
        assert!(m4.contains("auto_sleeves"));
        assert!(proj.elements.len() > 20);
    }

    /// What a run built: supply diffusers and their CMH, AHUs, heads, and count / metres
    /// of ducts, fire pipes and trays.
    #[derive(Debug, PartialEq)]
    struct Qty {
        diffusers: usize,
        cmh: f32,
        ahus: usize,
        heads: usize,
        ducts: (usize, f32),
        fire: (usize, f32),
        trays: (usize, f32),
    }

    fn qty(p: &Project) -> Qty {
        let mut q = Qty { diffusers: 0, cmh: 0.0, ahus: 0, heads: 0, ducts: (0, 0.0), fire: (0, 0.0), trays: (0, 0.0) };
        // riser stubs are counted apart: the work-order table is the routed runs only
        for e in p.elements.iter().filter(|e| !e.note.starts_with("RISER ")) {
            match &e.kind {
                Kind::Terminal { flow, sys: DuctSys::Supply, .. } => {
                    q.diffusers += 1;
                    q.cmh += flow;
                }
                Kind::Equip { et: EquipType::Ahu, .. } => q.ahus += 1,
                Kind::Sprinkler { .. } => q.heads += 1,
                Kind::Duct { a, b, .. } => {
                    q.ducts.0 += 1;
                    q.ducts.1 += a.dist(*b) * 0.001;
                }
                Kind::Pipe { a, b, sys: PipeSys::Fire, .. } => {
                    q.fire.0 += 1;
                    q.fire.1 += a.dist(*b) * 0.001;
                }
                Kind::Tray { a, b, .. } => {
                    q.trays.0 += 1;
                    q.trays.1 += a.dist(*b) * 0.001;
                }
                _ => {}
            }
        }
        q
    }

    pub(super) fn offline() -> AutoBimConfig {
        AutoBimConfig { offline_mode: true, ..AutoBimConfig::default() }
    }

    /// A brief as the CLI would resolve it (no preset recorded, all values as given).
    pub(super) fn rb(b: &BimProgramBrief) -> ResolvedBrief {
        ResolvedBrief { brief: b.clone(), ..ResolvedBrief::default() }
    }

    fn assert_qty(name: &str, got: &Qty, want: (usize, f32, usize, usize, (usize, f32), (usize, f32), (usize, f32))) {
        let ok = got.diffusers == want.0
            && (got.cmh - want.1).abs() < 0.5
            && got.ahus == want.2
            && got.heads == want.3
            && got.ducts.0 == want.4 .0
            && (got.ducts.1 - want.4 .1).abs() < 0.01
            && got.fire.0 == want.5 .0
            && (got.fire.1 - want.5 .1).abs() < 0.01
            && got.trays.0 == want.6 .0
            && (got.trays.1 - want.6 .1).abs() < 0.01;
        assert!(ok, "{name}: got {got:?}, want {want:?}");
    }

    /// A8: the default office builds the work-order quantities with no pipeline issues.
    /// The score is not the measure (the old scorer gives near-full marks either way).
    /// deliverables-8: names with commas and quotes keep every CSV row at its header's
    /// column count (each blank-line block has one header; `[..]` lines are titles).
    #[test]
    fn csv_files_keep_their_columns_with_commas_in_names() {
        fn fields(line: &str) -> usize {
            let (mut n, mut q) = (1, false);
            for c in line.chars() {
                match c {
                    '"' => q = !q,
                    ',' if !q => n += 1,
                    _ => {}
                }
            }
            n
        }
        let brief = BimProgramBrief::from_preset(BriefPreset::OfficeStandard);
        let mut res = run_autonomous_bim_loop(&Project::blank(), &rb(&brief), &offline(), None);
        res.project.levels[0].name = "1층, \"동관\"".to_string();
        let mut renamed = (0, 0);
        for e in res.project.elements.iter_mut() {
            match &mut e.kind {
                Kind::Panel { name, .. } => {
                    *name = format!("{name}, 비상");
                    renamed.0 += 1;
                }
                Kind::Room { name, .. } => {
                    *name = format!("{name}, 대");
                    renamed.1 += 1;
                }
                _ => {}
            }
        }
        assert!(renamed.0 > 0 && renamed.1 > 0, "{renamed:?}");
        let pkg = build_run_package(&res);
        let mut seen = 0;
        for (name, bytes) in pkg.files.iter().filter(|(k, _)| k.ends_with(".csv")) {
            let text = std::str::from_utf8(bytes).expect("utf8").trim_start_matches('\u{feff}');
            for block in text.split("\n\n") {
                let rows: Vec<&str> = block.lines().filter(|l| !l.trim().is_empty() && !l.starts_with('[')).collect();
                let Some(head) = rows.first() else { continue };
                let want = fields(head);
                for r in &rows {
                    assert_eq!(fields(r), want, "{name}: {r}");
                }
                seen += rows.len();
            }
            if name == "panel-schedule.csv" {
                assert!(text.contains("\"1층, \"\"동관\"\"\""), "{name}: level name not quoted");
            }
            if name == "tab-balancing-sheet.csv" {
                assert!(text.contains(", 대\""), "{name}: room name not quoted");
            }
        }
        assert!(seen > 50, "{seen}");
    }

    #[test]
    fn offline_autonomous_loop_and_rollback_guard() {
        let base = Project::blank();
        let brief = BimProgramBrief::from_preset(BriefPreset::OfficeStandard);
        let cfg = offline();
        let res = run_autonomous_bim_loop(&base, &rb(&brief), &cfg, None);
        assert_eq!(res.stage, AutoBimStage::Completed);
        assert!(res.issues.is_empty(), "{:?}", res.issues);
        // stage 2 B: a normal run rests partly on assumed values, so it is conditional
        // (exit code 3), never a plain pass
        assert_eq!(res.scorecard.verdict, Verdict::Conditional, "{:?}", res.scorecard.verdict_reasons);
        assert!(!res.passed);
        assert_eq!(res.scorecard.verdict.exit_code(), 3);
        assert!(!res.iterations.is_empty());
        assert!(!res.trace_events.is_empty());
        assert_eq!(res.project.levels.len(), 1);
        assert_eq!(res.project.levels[0].height, brief.floor_height_mm);
        // stage 2B fix 0 (1.4 revised): over the AHU only its own vertical links are kept
        // clear and over the panel only water stays off the outline, so the fire branches
        // run north-south over the AHU again and the part B values come back (fix 2 with
        // the whole outline kept clear: ducts 28 / 102.98, fire 168.57, trays 40 / 75.56 m)
        assert_qty("office", &qty(&res.project), (28, 15_400.0, 1, 66, (33, 95.10), (71, 154.43), (42, 95.18)));

        for gate in [crate::bimcheck::BimGateId::DuctAirflow, crate::bimcheck::BimGateId::TrayAndSleeves] {
            let g = res.scorecard.gates.iter().find(|g| g.gate == gate).expect("gate");
            assert!(g.defects.is_empty(), "{gate:?} defects: {:?}", g.defects);
        }

        let guard=repair::GuardBase::new(&Project::blank(),&res.project,&res.scorecard,(0..1).into());
        assert!(guard.preview(&res.project,0,&["INVALID_CMD foo=bar".into()]).is_err());
        // ...and a script that deletes every supply diffuser (the quality score drops)
        let del: String = res
            .project
            .elements
            .iter()
            .filter(|e| matches!(e.kind, Kind::Terminal { sys: DuctSys::Supply, .. }))
            .map(|e| format!("DELETE id={}\n", e.id))
            .collect();
        assert_eq!(del.lines().count(), 28);
        assert!(guard.preview(&res.project,0,&del.lines().map(str::to_string).collect::<Vec<_>>()).is_err());
        assert_eq!(guard.draft.elements.len(),res.project.elements.len());
    }

    /// checks-13: a draft with problems stays in the model, so the log must not say ROLLBACK.
    #[test]
    fn draft_with_problems_is_not_called_a_rollback() {
        let mut brief = BimProgramBrief::from_preset(BriefPreset::OfficeStandard);
        brief.width_mm = 3_000.0;
        brief.depth_mm = 3_000.0;
        brief.rooms_x = 1;
        brief.rooms_y = 1;
        let res = run_autonomous_bim_loop(&Project::blank(), &rb(&brief), &offline(), None);
        assert!(res.issues.iter().any(|i| i.critical), "{:?}", res.issues);
        let it = res.iterations.iter().find(|i| !i.accepted).expect("draft with problems");
        assert!(!it.rolled_back);
        assert_eq!(it.status(), "문제 있음");
        assert!(res.trace_events.iter().all(|e| !e.rolled_back));
        let mut put_back = it.clone();
        put_back.rolled_back = true;
        assert_eq!(put_back.status(), "ROLLBACK");
        let mut ok = it.clone();
        ok.accepted = true;
        assert_eq!(ok.status(), "OK");
    }

    /// tests-3 (M16, M47), 1.2: a ceiling too low fails the run because the model shows
    /// it (`CEILING_LOW` found again from the fixtures' height), and a plan that cannot be
    /// made ends as Failed.
    #[test]
    fn critical_issues_and_failed_plans_do_not_pass() {
        let mut low = BimProgramBrief::from_preset(BriefPreset::OfficeStandard);
        low.floor_height_mm = 3_000.0;
        let res = run_autonomous_bim_loop(&Project::blank(), &rb(&low), &offline(), None);
        assert_eq!(res.stage, AutoBimStage::Completed);
        assert!(res.issues.iter().any(|i| i.critical && i.message.contains("CEILING_LOW")), "{:?}", res.issues);
        assert_eq!(res.scorecard.verdict, Verdict::Fail, "{:?}", res.scorecard.verdict_reasons);
        assert!(res.scorecard.defects.iter().any(|d| d.code == "CEILING_LOW" && d.severity == DefectSeverity::Critical), "{:?}", res.scorecard.verdict_reasons);
        assert!(!res.scorecard.defects.iter().any(|d| d.code == "PIPELINE_STEP_FAILED"));
        assert!(!res.passed, "{}", res.summary);
        assert!(res.summary.contains("미달"), "{}", res.summary);

        let mut thin = BimProgramBrief::from_preset(BriefPreset::OfficeStandard);
        thin.rooms_y = 6;
        let res = run_autonomous_bim_loop(&Project::blank(), &rb(&thin), &offline(), None);
        assert_eq!(res.stage, AutoBimStage::Failed);
        assert!(!res.passed);
        assert!(res.summary.contains("생성 실패") && res.summary.contains("[plan_level]"), "{}", res.summary);
        assert!(res.project.elements.is_empty(), "a failed plan leaves the project alone");
        assert!(!res.built);
    }

    /// tests-3 (M49b, X90, X91): a box over the whole ceiling cannot be routed around; the
    /// router reports the blocked runs, the run fails, and gate 3 sees the box clashes.
    #[test]
    fn a_box_over_the_ceiling_is_reported_as_blocked() {
        let mut brief = BimProgramBrief::from_preset(BriefPreset::OfficeStandard);
        brief.ref_obstacles = vec![([-2000.0, -2000.0, 2400.0], [brief.width_mm + 2000.0, brief.depth_mm + 2000.0, 3900.0])];
        let res = run_autonomous_bim_loop(&Project::blank(), &rb(&brief), &offline(), None);
        for stage in ["fire", "ducts", "trays"] {
            assert!(res.issues.iter().any(|i| i.stage == stage && i.critical && i.message.starts_with("막힘")), "{stage}: {:?}", res.issues);
        }
        assert!(!res.passed);
        let g3 = res.scorecard.gates.iter().find(|g| g.gate == crate::bimcheck::BimGateId::ClashClearance).expect("gate 3");
        assert!(g3.defects.iter().any(|d| d.code == "REF_CLASH"), "{:?}", g3.defects);
    }

    /// tests-3 (X62): a tie-in whose outside point sits inside a box is a critical issue.
    #[test]
    fn a_blocked_tie_in_is_a_critical_issue() {
        let mut brief = BimProgramBrief::from_preset(BriefPreset::OfficeStandard);
        brief.tie_ins = vec![autoroute::TieInPoint { name: "EX-P".into(), kind: autoroute::TieInKind::Pipe, level: 0, x_mm: -1500.0, y_mm: 8000.0, elev_mm: 3000.0, size_mm: 100.0 }];
        brief.ref_obstacles = vec![([-3000.0, 6500.0, 0.0], [-500.0, 9500.0, 4000.0])];
        let res = run_autonomous_bim_loop(&Project::blank(), &rb(&brief), &offline(), None);
        let it = res.issues.iter().find(|i| i.stage == "tie_in").unwrap_or_else(|| panic!("{:?}", res.issues));
        assert!(it.critical && it.message.contains("EX-P") && it.message.contains("장애물 통과 1구간"), "{}", it.line(&Project::blank()));
        assert!(!res.passed);
    }

    /// tests-3 (M49), tests-4 (M10b): heads with no fire source are all unreached, and an
    /// unreached target is a critical issue.
    #[test]
    fn unreached_targets_are_critical() {
        let mut p = Project::blank();
        for x in [1000.0, 4000.0, 7000.0] {
            p.add(0, Kind::Sprinkler { p: p2(x, 2000.0), z: 2700.0 });
        }
        let r = autoroute::route_level_fire(&mut p, 0, 3000.0, &[]);
        assert_eq!(r.unreached.len(), 3, "{}", r.tail());
        assert!(r.created.is_empty());
        let (mut issues, mut assume) = (Vec::new(), Vec::new());
        route_issues("fire", 0, "L1", &r, &mut issues, &mut assume);
        assert!(issues.iter().any(|i| i.critical && i.message == "미도달 3개"), "{issues:?}");
        assert!(issues.iter().all(|i| i.critical), "{issues:?}");
    }

    /// tests-4 (M17a, M17b): the include flags leave whole systems out.
    #[test]
    fn include_flags_leave_systems_out() {
        let count = |p: &Project, f: &dyn Fn(&Kind) -> bool| p.elements.iter().filter(|e| f(&e.kind)).count();
        let mut no_duct = BimProgramBrief::from_preset(BriefPreset::OfficeStandard);
        no_duct.include_duct = false;
        let p = run_autonomous_bim_loop(&Project::blank(), &rb(&no_duct), &offline(), None).project;
        assert_eq!(count(&p, &|k| matches!(k, Kind::Duct { .. } | Kind::Terminal { .. } | Kind::Equip { et: EquipType::Ahu, .. })), 0);
        assert_eq!(count(&p, &|k| matches!(k, Kind::Pipe { sys: PipeSys::HwSupply | PipeSys::HwReturn | PipeSys::Sanitary, .. })), 0);
        assert!(count(&p, &|k| matches!(k, Kind::Sprinkler { .. })) > 0 && count(&p, &|k| matches!(k, Kind::Tray { .. })) > 0);
        let mut no_pipe = BimProgramBrief::from_preset(BriefPreset::OfficeStandard);
        no_pipe.include_pipe = false;
        let p = run_autonomous_bim_loop(&Project::blank(), &rb(&no_pipe), &offline(), None).project;
        assert_eq!(count(&p, &|k| matches!(k, Kind::Sprinkler { .. } | Kind::Pipe { .. })), 0);
        assert!(count(&p, &|k| matches!(k, Kind::Duct { .. })) > 0 && count(&p, &|k| matches!(k, Kind::Terminal { .. })) > 0);
    }

    #[test]
    fn exclusions_remove_all_pipes_but_keep_the_air_and_power_sources() {
        for j in [r#"{"include_pipe":false}"#, "오피스 배관 제외", r#"{"include_pipe":false,"levels":3,"include_tray":false}"#] {
            let input = crate::brief::parse_brief_text(j).unwrap();
            let r = run_autonomous_bim_loop(&Project::blank(), &input, &offline(), None);
            assert!(r.built && !input.brief.include_pipe);
            let p = &r.project;
            assert!(!p.elements.iter().any(|e| matches!(e.kind, Kind::Pipe { .. } | Kind::Sprinkler { .. })));
            for l in 0..input.brief.levels {
                let has = |kind: fn(&Kind) -> bool| p.elements.iter().any(|e| e.level == l && kind(&e.kind));
                assert!(has(|k| matches!(k, Kind::Equip { et: EquipType::Ahu, .. })));
                assert!(has(|k| matches!(k, Kind::Terminal { .. })) && has(|k| matches!(k, Kind::Duct { .. })));
                assert!(has(|k| matches!(k, Kind::Light { .. })) && has(|k| matches!(k, Kind::Panel { .. })));
                assert_eq!(has(|k| matches!(k, Kind::Tray { .. })), input.brief.include_tray);
            }
            assert_eq!(r.scorecard.check("BRIEF_MATCH").unwrap().ratio, 1.);
            for key in ["PIPE_HYD", "NFPC", "COVERAGE"] {
                assert_eq!(r.scorecard.check(key).unwrap().basis, crate::bimcheck::CheckBasis::NotApplicable, "{j} {key}");
            }
        }
        // Mutate only the saved model, bypassing the planner and its route predicates.
        let (p, _) = chain(&[r#"{"include_pipe":false,"levels":2}"#]);
        for sys in PipeSys::ALL {
            let mut q = p.clone();
            q.add(1, Kind::Pipe { a: p2(0., 0.), b: p2(500., 0.), z: 2500., dia: 50., sys });
            let card = score_with_table(&q, &BimCheckConfig::default());
            assert!(card.check("BRIEF_MATCH").unwrap().ratio < 1., "{sys:?}");
            if matches!(sys, PipeSys::HwSupply | PipeSys::HwReturn) {
                assert_ne!(card.check("PIPE_HYD").unwrap().basis, crate::bimcheck::CheckBasis::NotApplicable);
            }
        }
        let mut q = crate::planscript::preview_script(&p, 0, "SPRINKLER pos=(1000,1000)").proj;
        assert!(score_with_table(&q, &BimCheckConfig::default()).check("BRIEF_MATCH").unwrap().ratio < 1.);
        macro_auto_mep_system(&mut q, 0, false, false, false).unwrap();
        assert!(!q.elements.iter().any(|e| matches!(e.kind, Kind::Pipe { .. })));
        let err = crate::brief::parse_brief_bytes(br#"{"include_pipe":false,"tie_ins":[{"name":"P1","kind":"pipe","level":0,"x_mm":0,"y_mm":2000,"elev_mm":2800,"size_mm":50}]}"#);
        assert!(err.is_err());
    }

    #[test]
    fn exclusions_price_only_enabled_storeys_in_draft_and_saved_budgets() {
        use crate::kestimate::{compute_korean_estimate as estimate, EstimateConfig};
        let cfg = EstimateConfig::default();
        let no_sleeve = EstimateConfig { include_sleeves: false, ..Default::default() };
        let (base, _) = chain(&["{}"]);
        let expected = estimate(&base, &no_sleeve).summary;
        // 4B: priced topology, bare fire piping, fire braces and rated penetrations.
        // Keep all previous boundaries and probe the revised total to the won.
        // 07a changes these totals by +59,931: the tray corner drop over a light is billed
        // as elbow + tee; the duct node inside the AHU keeps one fitting.
        // 123,311,541 -> 123,371,472 and 128,631,826 -> 128,691,757.
        // 07c changes them by +119,861 more: a 200x400 diffuser branch of the 800x400 main and a
        // tray piece that folded into their mains are billed again.
        assert_eq!(expected.grand_total, 123_491_333.);
        assert_eq!(estimate(&base, &cfg).summary.grand_total, 128_811_618.);
        for budget in [123_311_540, 123_311_541, 123_311_542, 123_371_471, 123_371_472, 123_371_473, 123_491_332, 123_491_333, 123_491_334, 122_780_119, 122_780_120, 122_780_121, 123_490_930, 123_490_931, 123_490_932, 124_282_936, 124_282_937, 124_282_938, 127_000_000, 133_600_159, 133_600_160, 133_600_161] {
            let j = format!(r#"{{"include_sleeves":false,"budget_krw":{budget}}}"#);
            let brief = crate::brief::parse_brief_bytes(j.as_bytes()).unwrap();
            let run = run_autonomous_bim_loop(&Project::blank(), &brief, &offline(), None);
            let mut p: Project = serde_json::from_str(&serde_json::to_string(&run.project).unwrap()).unwrap();
            let bill = estimate(&p, &cfg);
            assert_eq!(bill.summary, expected);
            assert_eq!(bill.sleeve_count, 0);
            assert!(!bill.lines.iter().any(|x| matches!(x.code.as_str(), "M-SL-001" | "F-FS-001")));
            let check = |c: &BimScorecard| {
                let b = c.check("BUDGET").unwrap();
                assert!(b.reason.contains("123491333원"), "{}", b.reason);
                assert_eq!(c.defects.iter().any(|d| d.code == "BUDGET_EXCEEDED"), (budget as f64) < expected.grand_total);
            };
            check(&run.scorecard);
            check(&score_with_table(&p, &BimCheckConfig::default()));
            p.run_table = Default::default();
            check(&evaluate_gates(&GateInput { brief: Some(&brief), ..GateInput::plain(&p, &BimCheckConfig::default()) }));
        }
        for steps in [
            [r#"{"include_sleeves":false,"budget_krw":127000000}"#, r#"{"level":1,"budget_krw":190000000}"#],
            [r#"{"budget_krw":190000000}"#, r#"{"level":1,"include_sleeves":false,"budget_krw":127000000}"#],
        ] {
            let (p, record) = chain(&steps);
            let excluded = usize::from(!steps[0].contains("include_sleeves"));
            let bill = estimate(&p, &cfg);
            let mut one = p.clone();
            one.elements.retain(|e| e.level != excluded);
            one.run_table = Default::default();
            let expected = estimate(&one, &cfg).sleeve_count;
            assert!(expected > 0);
            assert_eq!(bill.sleeve_count, expected);
            assert_eq!(estimate(&p, &no_sleeve).sleeve_count, 0);
            let mut off = p.clone();
            off.elements.retain(|e| e.level == excluded);
            let local = crate::kestimate::estimate_with_risers(&off, &no_sleeve, &p).summary.grand_total;
            let reason = &record.scorecard.check("BUDGET").unwrap().reason;
            assert!(reason.contains(&format!("{local:.0}원")) && reason.contains(&format!("{:.0}원", bill.summary.grand_total)), "{reason}");
        }
    }

    #[test]
    fn exclusions_refresh_only_unedited_markers_across_save_and_undo() {
        let cc = eframe::CreationContext::_new_kittest(egui::Context::default());
        let mut app = crate::app::App::new(&cc, Some("x.png".into()), None, None);
        let mut p = Project::blank();
        let wall = p.add(0, Kind::Wall { a: p2(0., 6800.), b: p2(24000., 6800.), t: 150., h: 3900., wt: crate::model::WallType::Int200 });
        let svc = p.add(0, Kind::Pipe { a: p2(500., 6200.), b: p2(500., 8000.), dia: 100., z: 2950., sys: PipeSys::Fire });
        macro_auto_sleeves(&mut p, None).unwrap();
        let mid = p.elements.iter().find(|e| mepeng::managed_bwo(e)).unwrap().id;
        if let Kind::Pipe { dia, .. } = &mut p.get_mut(svc).unwrap().kind {
            *dia = 150.;
        }
        let original = serde_json::to_value(p.get(mid).unwrap()).unwrap();
        app.proj = serde_json::from_str(&serde_json::to_string(&p).unwrap()).unwrap();
        let start = app.proj.clone();
        let m = macro_auto_sleeves(&mut app.proj, None).unwrap();
        assert!(!m.warn && m.contains("크기를 고친 마커 1개"));
        app.push_undo_from(&start);
        let updated = serde_json::to_value(app.proj.get(mid).unwrap()).unwrap();
        assert_eq!(updated["kind"]["Text"]["s"], "BWO-P DN250");
        app.undo();
        assert_eq!(serde_json::to_value(app.proj.get(mid).unwrap()).unwrap(), original);
        app.redo();
        assert_eq!(serde_json::to_value(app.proj.get(mid).unwrap()).unwrap(), updated);
        for edit in ["legacy", "suffix", "size", "move", "mark", "font"] {
            let mut q = p.clone();
            let e = q.get_mut(mid).unwrap();
            let Kind::Text { s, p: at, size } = &mut e.kind else { panic!() };
            match edit {
                "legacy" => { e.note = format!("BWO wall=#{wall} svc=#{svc}"); s.push_str(" USER"); }
                "suffix" => s.push_str(" USER"),
                "size" => *s = "BWO-P DN300".into(),
                "move" => at.x += 5.,
                "mark" => e.mark = "S-17".into(),
                _ => *size = 3.5,
            }
            let wanted = serde_json::to_value(&*e).unwrap();
            let out = macro_auto_sleeves(&mut q, None).unwrap();
            assert!(out.warn && out.contains("필요 'BWO-P DN250'"), "{edit} {out}");
            assert_eq!(q.elements.len(), 3);
            assert_eq!(serde_json::to_value(q.get(mid).unwrap()).unwrap(), wanted);
            q.remove(&[svc].into_iter().collect());
            let out = macro_auto_sleeves(&mut q, None).unwrap();
            assert!(out.warn && out.contains("설비가 없어진 표식"), "{edit}");
            let c = evaluate_bim_gates(&q, &BimCheckConfig::default());
            assert!(c.defects.iter().any(|d| d.code == "BWO_ORPHAN_MARKER" && d.suggested_planscript.is_none()));
            q.remove(&[wall].into_iter().collect());
            q.levels[0].height = 3900.;
            for include in [true, false] {
                let b = crate::brief::parse_brief_bytes(format!(r#"{{"base":"current","floor_height_mm":3900,"include_sleeves":{include}}}"#).as_bytes()).unwrap();
                let run = run_autonomous_bim_loop(&q, &b, &offline(), None);
                assert!(run.built, "{:?}", run.issues);
                assert_eq!(run.scorecard.check("BRIEF_MATCH").unwrap().ratio, 1.);
                assert_eq!(serde_json::to_value(run.project.get(mid).unwrap()).unwrap(), wanted);
                if !include {
                    assert!(!run.project.elements.iter().any(mepeng::managed_bwo));
                }
                app.proj = q.clone();
                let rec = RunRecord::of(&run, None, &BimCheckConfig::default());
                app.apply_run_result(run.project, true, Some(&q), std::sync::Arc::new(rec)).unwrap();
                app.undo();
                assert_eq!(app.proj.elements.len(), 1);
                assert_eq!(serde_json::to_value(app.proj.get(mid).unwrap()).unwrap(), wanted);
                app.redo();
                assert!(app.proj.elements.len() > 1);
                assert_eq!(serde_json::to_value(app.proj.get(mid).unwrap()).unwrap(), wanted);
            }
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn exclusions_studio_clicks_reach_the_offline_model_and_estimate() {
        use egui::{Event, PointerButton, Pos2};
        for (pipe, sleeves) in [(true, true), (false, true), (true, false), (false, false)] {
            let mut ui = AutoBimUi::default();
            ui.open = true;
            let ctx = egui::Context::default();
            let screen = egui::Rect::from_min_size(Pos2::ZERO, egui::vec2(1600., 1100.));
            let frame = |ui: &mut AutoBimUi, events| {
                let _ = ctx.run(egui::RawInput { screen_rect: Some(screen), events, ..Default::default() }, |ctx| {
                    let _ = show_window(ctx, &Project::blank(), None, ui);
                });
            };
            let click = |ui: &mut AutoBimUi, id| {
                let pos = ctx.data(|d| d.get_temp::<egui::Rect>(id)).unwrap().center();
                frame(ui, vec![Event::PointerMoved(pos)]);
                for pressed in [true, false] {
                    frame(ui, vec![Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Default::default() }]);
                }
            };
            for _ in 0..4 { frame(&mut ui, vec![]); }
            for (k, want) in [("include_pipe", pipe), ("include_sleeves", sleeves)] {
                if !want {
                    click(&mut ui, egui::Id::new(("test_include", k)));
                    assert!(ui.rb.explicit.contains(k));
                }
            }
            assert_eq!((ui.rb.brief.include_pipe, ui.rb.brief.include_sleeves), (pipe, sleeves));
            click(&mut ui, egui::Id::new("test_run_button"));
            let start = std::time::Instant::now();
            while ui.running && start.elapsed().as_secs() < 30 {
                ui.poll();
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            let r = ui.result.as_ref().expect("offline studio job");
            assert!(ui.offline_mode && r.built && !ui.result_differs());
            let floor = r.project.run_table.row(0).unwrap();
            assert_eq!((floor.include_pipe, floor.include_sleeves), (pipe, sleeves));
            assert_eq!(r.project.elements.iter().any(|e| matches!(e.kind, Kind::Pipe { .. })), pipe);
            assert_eq!(r.project.elements.iter().any(mepeng::managed_bwo), sleeves);
            assert_eq!(kestimate::compute_korean_estimate(&r.project, &Default::default()).sleeve_count > 0, sleeves);
        }
    }

    /// tests-4 (X60, M08, M12a): every storey of the 3-level office gets the same trays,
    /// panel and pipes, and the fire riser is sized for the heads above it.
    #[test]
    fn every_storey_gets_its_own_services() {
        let mut brief = BimProgramBrief::from_preset(BriefPreset::OfficeStandard);
        brief.levels = 3;
        brief.floor_height_mm = 3_300.0;
        let p = run_autonomous_bim_loop(&Project::blank(), &rb(&brief), &offline(), None).project;
        let per_level = |lvl: usize| {
            let mut c = std::collections::BTreeMap::<String, usize>::new();
            for e in p.elements.iter().filter(|e| e.level == lvl && !e.note.starts_with("RISER ")) {
                let k = match &e.kind {
                    Kind::Tray { .. } => "tray".to_string(),
                    Kind::Panel { .. } => "panel".to_string(),
                    Kind::Pipe { sys, .. } => format!("pipe {sys:?}"),
                    Kind::Duct { .. } => "duct".to_string(),
                    _ => continue,
                };
                *c.entry(k).or_default() += 1;
            }
            c
        };
        let l0 = per_level(0);
        // 35 pieces, as in part B (41 in fix 2 while fire kept off the whole AHU outline)
        assert_eq!(l0.get("tray"), Some(&42), "{l0:?}");
        assert_eq!(l0.get("panel"), Some(&1), "{l0:?}");
        for k in ["pipe HwSupply", "pipe HwReturn", "pipe Sanitary", "pipe Fire", "duct"] {
            assert!(l0.get(k).copied().unwrap_or(0) > 0, "{k}: {l0:?}");
        }
        // the storeys under another route round the riser columns going up (1.4), so L2 is
        // L1. Since stage 2B fix 0 (1.4 revised) the top storey has the same pieces too:
        // with the space over the AHU free outside its links, the supply main no longer
        // has to take the corridor (fix 2: 3 more duct pieces and 1 tray fewer on top,
        // L1 25 ducts and 41 trays)
        assert_eq!(per_level(1), l0, "level 1");
        assert_eq!(per_level(2), l0, "level 2");
        assert_eq!((l0["duct"], l0["tray"]), (33, 42), "{l0:?}");
        // 66 heads a storey: 198, 132 and 66 heads from the riser up (NFPC 103 table in nfpc.rs)
        for (lvl, dn) in [(0usize, 150.0f32), (1, 125.0), (2, 100.0)] {
            let stub = p.elements.iter().find(|e| e.level == lvl && e.note.starts_with("RISER ") && e.note.contains(" FP ")).expect("fire stub");
            let Kind::Pipe { dia, .. } = stub.kind else { panic!() };
            assert_eq!(dia, dn, "level {lvl}: {}", stub.note);
        }
        // every routed fire pipe is sized by the heads it carries, NFPC 103 table 2.5.3
        // written out here (tests-9): up to 2 heads DN25, 3 DN32, 5 DN40, 10 DN50, 20 DN65,
        // 40 DN80, 80 DN100, 120 DN125, more DN150
        let table = |n: usize| match n {
            0..=2 => 25.0,
            3 => 32.0,
            4..=5 => 40.0,
            6..=10 => 50.0,
            11..=30 => 65.0,
            31..=60 => 80.0,
            61..=100 => 100.0,
            101..=160 => 125.0,
            _ => 150.0,
        };
        for e in p.elements.iter().filter(|e| matches!(e.kind, Kind::Pipe { sys: PipeSys::Fire, .. }) && !e.note.starts_with("RISER ")) {
            let Kind::Pipe { dia, .. } = e.kind else { continue };
            let heads = crate::mepeng::note_val(&e.note, "HEADS").expect("HEADS tag") as usize;
            assert_eq!(dia, table(heads), "{}", e.note);
        }
    }

    /// tests-9: the fixture and sizing invariants on the built model of every preset, the
    /// 80x50 m 8x2 floor and the 3-storey office: no diffuser, head or light overlaps
    /// (gaps as in floorplan.rs: head 395, diffuser 600, light 650 mm, less half the size
    /// difference for 300 lights; lights may not overlap each other), every room that is
    /// not a mechanical room gets its supply air, the fire pipes leaving each fire riser
    /// carry all the storey's heads, and the trays leaving the panels carry the cable
    /// area of all the storey's lights and AHUs (within the per-10-lights rounding).
    #[test]
    fn built_models_keep_the_fixture_and_sizing_invariants() {
        let mut briefs: Vec<(String, BimProgramBrief)> = [BriefPreset::OfficeStandard, BriefPreset::PlantCleanroom, BriefPreset::RemodelUnderlay, BriefPreset::DataCenterN1, BriefPreset::HospitalClean]
            .into_iter()
            .map(|p| (format!("{p:?}"), BimProgramBrief::from_preset(p)))
            .collect();
        let mut big = BimProgramBrief::from_preset(BriefPreset::OfficeStandard);
        (big.width_mm, big.depth_mm, big.rooms_x, big.rooms_y) = (80_000.0, 50_000.0, 8, 2);
        briefs.push(("80x50".into(), big));
        let mut three = BimProgramBrief::from_preset(BriefPreset::OfficeStandard);
        (three.levels, three.floor_height_mm) = (3, 3_300.0);
        briefs.push(("3F".into(), three));
        let near = |a: P2, b: P2| a.dist(b) < 1.0;
        for (name, brief) in &briefs {
            let res = run_autonomous_bim_loop(&Project::blank(), &rb(brief), &offline(), None);
            assert!(res.issues.iter().all(|i| !i.critical), "{name}: {:?}", res.issues);
            let plan = floorplan::plan_level(&level_spec_for(brief)).expect("plan");
            let p = &res.project;
            for lvl in 0..p.levels.len() {
                let on = |f: &dyn Fn(&crate::model::Element) -> bool| p.elements.iter().filter(|e| e.level == lvl && f(e)).collect::<Vec<_>>();
                let pt = |e: &crate::model::Element| match e.kind {
                    Kind::Terminal { p, .. } | Kind::Sprinkler { p, .. } | Kind::Light { p, .. } => p,
                    _ => unreachable!(),
                };
                let diff = on(&|e| matches!(e.kind, Kind::Terminal { sys: DuctSys::Supply, .. }));
                let heads = on(&|e| matches!(e.kind, Kind::Sprinkler { .. }));
                let lights = on(&|e| matches!(e.kind, Kind::Light { .. }));
                let apart = |a: P2, b: P2, gap: f32| (a.x - b.x).abs() >= gap || (a.y - b.y).abs() >= gap;
                for (i, f) in diff.iter().enumerate() {
                    assert!(heads.iter().all(|h| apart(pt(f), pt(h), 395.0)), "{name} L{lvl}: diffuser #{} on a head", f.id);
                    assert!(diff[i + 1..].iter().all(|o| apart(pt(f), pt(o), 600.0)), "{name} L{lvl}: diffuser #{} on a diffuser", f.id);
                }
                for (i, l) in lights.iter().enumerate() {
                    let Kind::Light { w, d, .. } = l.kind else { unreachable!() };
                    let less = (600.0 - w.max(d)) * 0.5;
                    assert!(heads.iter().all(|h| apart(pt(l), pt(h), 395.0 - less)), "{name} L{lvl}: light #{} on a head", l.id);
                    assert!(diff.iter().all(|f| apart(pt(l), pt(f), 650.0 - less)), "{name} L{lvl}: light #{} on a diffuser", l.id);
                    for o in &lights[i + 1..] {
                        let Kind::Light { w: w2, d: d2, .. } = o.kind else { unreachable!() };
                        let (a, b) = (pt(l), pt(o));
                        assert!((a.x - b.x).abs() >= (w + w2) * 0.5 || (a.y - b.y).abs() >= (d + d2) * 0.5, "{name} L{lvl}: lights #{} and #{} overlap", l.id, o.id);
                    }
                }
                for r in plan.rooms.iter().filter(|r| !r.mech) {
                    let air: f32 = diff
                        .iter()
                        .filter(|f| (r.a.x..=r.b.x).contains(&pt(f).x) && (r.a.y..=r.b.y).contains(&pt(f).y))
                        .map(|f| match f.kind { Kind::Terminal { flow, .. } => flow, _ => 0.0 })
                        .sum();
                    assert!(air + 0.01 >= r.required_cmh, "{name} L{lvl} {}: {air} < {}", r.name, r.required_cmh);
                }
                // fire: the pieces at each fire riser stub carry every head of the storey
                let stubs = on(&|e| e.note.starts_with("RISER ") && matches!(e.kind, Kind::Pipe { sys: PipeSys::Fire, .. }));
                let ends: Vec<P2> = stubs.iter().flat_map(|e| match e.kind { Kind::Pipe { a, b, .. } => vec![a, b], _ => vec![] }).collect();
                let from_risers: f32 = on(&|e| !e.note.starts_with("RISER ") && matches!(e.kind, Kind::Pipe { sys: PipeSys::Fire, .. }))
                    .iter()
                    .filter(|e| matches!(e.kind, Kind::Pipe { a, b, .. } if ends.iter().any(|q| near(*q, a) || near(*q, b))))
                    .map(|e| crate::mepeng::note_val(&e.note, "HEADS").expect("HEADS tag"))
                    .sum();
                assert_eq!(from_risers as usize, heads.len(), "{name} L{lvl}: HEADS at the risers");
                // trays: the pieces at the panels carry the cable area of all the loads
                let trays = on(&|e| matches!(e.kind, Kind::Tray { .. }));
                if trays.is_empty() {
                    continue;
                }
                let panels: Vec<P2> = on(&|e| matches!(e.kind, Kind::Panel { .. })).iter().map(|e| match e.kind { Kind::Panel { p, .. } => p, _ => unreachable!() }).collect();
                let roots: Vec<f32> = trays
                    .iter()
                    .filter(|e| matches!(e.kind, Kind::Tray { a, b, .. } if panels.iter().any(|q| near(*q, a) || near(*q, b))))
                    .map(|e| crate::mepeng::note_val(&e.note, "A").expect("A tag"))
                    .collect();
                let ahus = on(&|e| matches!(e.kind, Kind::Equip { et: EquipType::Ahu, .. })).len();
                // tests-9: by hand, a 130 mm2 circuit per 10 lights and 170 mm2 per AHU
                // (21 lights and 1 AHU: 3 x 130 + 170 = 560 mm2)
                let total = 130.0 * lights.len().div_ceil(10) as f32 + 170.0 * ahus as f32;
                assert_eq!(autoroute::tray_cable_area_mm2(21, 1), 560.0);
                let sum: f32 = roots.iter().sum();
                assert!(sum + 0.5 >= total && sum <= total + 130.0 * roots.len() as f32 + 0.5, "{name} L{lvl}: A at the panels {sum} for {total} ({} pieces)", roots.len());
            }
        }
    }

    /// tests-4 (M13b, M13c, M13d): stacking on a project in use: a storey that already
    /// holds elements or has another height is refused, new storeys go on top.
    #[test]
    fn prepare_levels_stacks_on_a_project_in_use() {
        let mut p = Project::blank();
        p.levels[0].height = 3_300.0;
        p.levels[1].elev = 3_300.0;
        p.add(0, Kind::Wall { a: p2(0.0, 0.0), b: p2(5_000.0, 0.0), t: 200.0, h: 3_000.0, wt: crate::model::WallType::Int200 });
        let e = prepare_levels(&mut p.clone(), 0, 1, 3_300.0, false).expect_err("L1 holds a wall");
        // 2c 2.4: the storey, what is there and what to do
        assert!(e.contains(&format!("{}에 요소가 이미 있음: 벽 1개. 그 요소를 지우거나 브리프의 level을 빈 층으로 바꾸세요", p.levels[0].name)), "{e}");
        let e = prepare_levels(&mut p.clone(), 1, 1, 3_300.0, false).expect_err("L2 is 4000 high");
        assert!(e.contains(&format!("{} 층고 4000 mm가 요청한 3300 mm와 다름", p.levels[1].name)), "{e}");
        let mut q = p.clone();
        prepare_levels(&mut q, 2, 2, 4_000.0, false).expect("two new storeys");
        let elev: Vec<f32> = q.levels.iter().map(|l| l.elev).collect();
        assert_eq!(elev, vec![0.0, 3_300.0, 7_300.0, 11_300.0]);
        assert!(q.levels[2..].iter().all(|l| l.height == 4_000.0));
    }

    /// A8: every preset builds the work-order quantities with no pipeline issues.
    #[test]
    fn presets_build_the_work_order_quantities() {
        let want = [
            // Supply counts from ceil cells and loads. Routed sections exclude stubs.
            (BriefPreset::PlantCleanroom,(70,63_000.,4,106,(90,181.22),(135,283.81),(139,197.05))),
            (BriefPreset::RemodelUnderlay,(28,12_600.,1,39,(35,71.15),(43,88.96),(0,0.))),
            (BriefPreset::DataCenterN1,(81,52_650.,3,92,(85,185.10),(97,221.71),(171,199.87))),
            (BriefPreset::HospitalClean,(40,22_000.,2,69,(48,109.77),(78,161.63),(76,116.10))),
        ];
        for (preset, q) in want {
            let brief = BimProgramBrief::from_preset(preset);
            let res = run_autonomous_bim_loop(&Project::blank(), &rb(&brief), &offline(), None);
            assert!(res.issues.is_empty(), "{preset:?}: {:?}", res.issues);
            assert_qty(&format!("{preset:?}"), &qty(&res.project), q);
            check_routes(&format!("{preset:?}"), &res.project);
        }
    }

    /// Route invariants on a built model: each duct carries what is downstream of it and
    /// is no smaller than its branches; parallel ducts on a level keep their spacing.
    fn check_routes(name: &str, p: &Project) {
        let ducts: Vec<(&crate::model::Element, P2, P2, f32, f32, f32)> = p
            .elements
            .iter()
            .filter_map(|e| match &e.kind {
                Kind::Duct { a, b, w, h, z, .. } => Some((e, *a, *b, *w, *h, *z)),
                _ => None,
            })
            .collect();
        for &(e, _a, b, w, h, z) in &ducts {
            let Some(q) = crate::mepeng::note_val(&e.note, "Q") else { continue };
            let kids: Vec<_> = ducts.iter().filter(|d| d.0.level == e.level && (d.5 - z).abs() < 1.0 && d.1.dist(b) < 1.0).collect();
            let at_end: f32 = p
                .elements
                .iter()
                .filter(|t| t.level == e.level)
                .filter_map(|t| match &t.kind {
                    Kind::Terminal { p: tp, flow, .. } if tp.dist(b) < 1.0 => Some(*flow),
                    _ => None,
                })
                .sum();
            let kid_q: f32 = kids.iter().filter_map(|d| crate::mepeng::note_val(&d.0.note, "Q")).sum();
            assert!((kid_q + at_end - q).abs() < 1.5, "{name}: duct #{} Q {q} vs downstream {kid_q} + {at_end}", e.id);
            for d in &kids {
                assert!(d.3 * d.4 <= w * h + 1.0, "{name}: duct #{} {}x{} grows from #{} {w}x{h}", d.0.id, d.3, d.4, e.id);
            }
        }
        for (i, x) in ducts.iter().enumerate() {
            for y in &ducts[i + 1..] {
                if x.0.level != y.0.level || (x.5 - y.5).abs() > 1.0 {
                    continue;
                }
                let hx = (x.1.y - x.2.y).abs() < 1.0;
                let hy = (y.1.y - y.2.y).abs() < 1.0;
                if hx != hy {
                    continue;
                }
                let (c1, l1, u1, c2, l2, u2) = if hx {
                    (x.1.y, x.1.x.min(x.2.x), x.1.x.max(x.2.x), y.1.y, y.1.x.min(y.2.x), y.1.x.max(y.2.x))
                } else {
                    (x.1.x, x.1.y.min(x.2.y), x.1.y.max(x.2.y), y.1.x, y.1.y.min(y.2.y), y.1.y.max(y.2.y))
                };
                let gap = (c1 - c2).abs();
                let overlap = u1.min(u2) - l1.max(l2);
                if gap < 1.0 || overlap <= 1.0 {
                    continue;
                }
                let need = (x.3 + y.3) * 0.5 + 50.0;
                assert!(gap + 0.5 >= need, "{name}: ducts #{} and #{} {gap} apart, need {need}", x.0.id, y.0.id);
            }
        }
    }

    /// A7: three storeys of 3,300 stack at 0 / 3300 / 6600; the chilled-water riser is
    /// sized for its level and those above (388.5 -> DN80, 259.0 -> DN80, 129.5 -> DN65);
    /// the low ceiling is a warning, not a failure.
    #[test]
    fn three_storeys_stack_and_size_the_risers() {
        // through the resolver, as the CLI reads it: changing the levels drops the
        // office budget (it was for one storey), so there is no budget comparison
        let r = crate::brief::parse_brief_text(r#"{"levels":3,"floor_height_mm":3300}"#).expect("brief");
        assert_eq!(r.brief.budget_krw, None);
        let res = run_autonomous_bim_loop(&Project::blank(), &r, &offline(), None);
        let elev: Vec<f32> = res.project.levels.iter().map(|l| l.elev).collect();
        assert_eq!(elev, vec![0.0, 3_300.0, 6_600.0]);
        assert!(res.project.levels.iter().all(|l| l.height == 3_300.0));
        assert!(res.issues.iter().all(|i| !i.critical), "{:?}", res.issues);
        assert!(res.issues.iter().any(|i| i.message.contains("2200")), "{:?}", res.issues);
        assert_eq!(res.scorecard.verdict, Verdict::Conditional, "{:?}", res.scorecard.verdict_reasons);
        for (lvl, (q, dn)) in [(397.4f32, 80.0f32), (265.0, 65.0), (132.5, 50.0)].into_iter().enumerate() {
            let stub = res
                .project
                .elements
                .iter()
                .find(|e| e.level == lvl && e.note.starts_with("RISER ") && e.note.contains(" HW-S "))
                .unwrap_or_else(|| panic!("no chilled-water supply stub on level {lvl}"));
            let Kind::Pipe { dia, .. } = stub.kind else { panic!("stub is not a pipe") };
            assert_eq!(dia, dn, "level {lvl}: {}", stub.note);
            let got = crate::mepeng::note_val(&stub.note, "Q").expect("Q tag");
            // the work order rounds the level's 129.47 LPM to 129.5, so 3 x 129.47 = 388.4 here
            assert!((got - q).abs() < 0.15, "level {lvl}: {}", stub.note);
        }
        // upper levels carry a slab-opening note, small text
        let slab: Vec<&crate::model::Element> = res.project.elements.iter().filter(|e| matches!(&e.kind, Kind::Text { s, .. } if s.starts_with("BWO-SLAB"))).collect();
        assert_eq!(slab.len(), 2);
        assert!(slab.iter().all(|e| matches!(e.kind, Kind::Text { size, .. } if size == 2.5)));
        check_routes("3F", &res.project);
    }

    /// A8: an 80x50 m office floor: 8 zones, 675 heads, 3 fire mains
    /// (4,000 m2 is two fire zones of at most 3,000 m2, so two fire risers).
    #[test]
    fn big_floor_builds_eight_zones() {
        let mut brief = BimProgramBrief::from_preset(BriefPreset::OfficeStandard);
        brief.width_mm = 80_000.0;
        brief.depth_mm = 50_000.0;
        brief.rooms_x = 8;
        brief.rooms_y = 2;
        for fixed in [false, true] {
            if fixed {
                brief.engineering.0.insert("room_limits".into(), serde_json::json!({"mech_width_mm":6000.}));
            }
            let res = run_autonomous_bim_loop(&Project::blank(), &rb(&brief), &offline(), None);
            assert!(res.issues.is_empty(), "{:?}", res.issues);
            let q = qty(&res.project);
            if fixed {
                // Same geometry as the original 6 m plant rooms, including every route.
                assert_eq!((q.diffusers, q.ahus, q.heads), (212, 8, 675), "{q:?}");
            } else {
                // Four bays keep the full 6 m occupied width and its second column.
                assert_eq!((q.diffusers, q.ahus, q.heads), (236, 8, 675), "{q:?}");
                let mut counts = [0; 8];
                for e in &res.project.elements {
                    if let Kind::Terminal { p, .. } = e.kind {
                        counts[(p.x / 10_000.) as usize] += 1;
                    }
                }
                counts.sort();
                assert_eq!(counts, [27, 27, 27, 27, 32, 32, 32, 32]);
            }
            let fire_stubs = res.project.elements.iter().filter(|e| e.note.starts_with("RISER ") && e.note.contains(" FP ")).count();
            assert_eq!(fire_stubs, 2);
            let said = res.iterations.iter().map(|i| i.summary.as_str()).collect::<Vec<_>>().join(" | ");
            assert!(said.contains("소화배관") && said.contains("(간선 3개)"), "{said}");
            check_routes("80x50", &res.project);
        }
    }

    /// A7: the shaft macro makes only riser stubs and a small note; no fake equipment.
    #[test]
    fn multi_story_shaft_makes_only_stubs() {
        let mut proj = Project::blank();
        let msg = macro_multi_story_shaft(&mut proj, 3, 1_000.0, 1_000.0).expect("shaft");
        assert!(!msg.is_empty());
        let count = |f: &dyn Fn(&Kind) -> bool| proj.elements.iter().filter(|e| f(&e.kind)).count();
        assert_eq!(count(&|k| matches!(k, Kind::Equip { .. })), 0);
        assert_eq!(count(&|k| matches!(k, Kind::Panel { .. })), 0);
        assert_eq!(count(&|k| matches!(k, Kind::Terminal { .. })), 0);
        let texts: Vec<f32> = proj.elements.iter().filter_map(|e| match &e.kind {
            Kind::Text { size, .. } => Some(*size),
            _ => None,
        }).collect();
        assert!(!texts.is_empty() && texts.iter().all(|s| *s == 2.5), "{texts:?}");
        let stubs = proj.elements.iter().filter(|e| e.note.starts_with("RISER ")).count();
        assert!(stubs > 0);
        assert!(proj.elements.iter().filter(|e| matches!(e.kind, Kind::Duct { .. } | Kind::Pipe { .. } | Kind::Tray { .. })).all(|e| e.note.starts_with("RISER ")));
    }

    /// A7: sleeves are not doubled by a second run; deleting a pipe removes only its marker
    /// and handwritten BWO text stays.
    #[test]
    fn sleeves_rerun_and_stale_markers() {
        let brief = BimProgramBrief::from_preset(BriefPreset::OfficeStandard);
        let res = run_autonomous_bim_loop(&Project::blank(), &rb(&brief), &offline(), None);
        let mut proj = res.project;
        let hand = proj.add(0, Kind::Text { p: p2(500.0, 500.0), s: "BWO 손으로 쓴 메모".into(), size: 2.5 });
        let markers = |p: &Project| p.elements.iter().filter(|e| matches!(e.kind, Kind::Text { .. }) && crate::mepeng::bwo_marker_ids(&e.note).is_some()).count();
        let n0 = markers(&proj);
        assert!(n0 > 0);
        macro_auto_sleeves(&mut proj, Some(0)).expect("sleeves");
        assert_eq!(markers(&proj), n0);
        // a pipe that passes a wall
        let svc = proj
            .elements
            .iter()
            .filter(|e| matches!(e.kind, Kind::Pipe { .. }))
            .find(|e| proj.elements.iter().any(|m| crate::mepeng::bwo_marker_ids(&m.note).is_some_and(|(_, s)| s.contains(&e.id))))
            .map(|e| e.id)
            .expect("a pipe with a sleeve marker");
        let of_svc = |p: &Project| p.elements.iter().filter(|m| crate::mepeng::bwo_marker_ids(&m.note).is_some_and(|(_, s)| s.contains(&svc))).count();
        let gone = of_svc(&proj);
        proj.elements.retain(|e| e.id != svc);
        macro_auto_sleeves(&mut proj, Some(0)).expect("sleeves");
        assert_eq!(of_svc(&proj), 0);
        assert_eq!(markers(&proj), n0 - gone);
        assert!(proj.get(hand).is_some(), "handwritten BWO text was removed");
    }

    /// Stage 2 fix (manual-12): sleeve markers are told apart by wall and service: two
    /// pipes 100 mm apart keep two markers after one marker is moved 400 mm; two pipes
    /// 40 mm apart share one marker naming both; every penetration stays covered and a
    /// deleted marker shows as BWO_MISSING_SLEEVE even with another marker 100 mm away.
    #[test]
    fn sleeve_markers_follow_wall_and_service() {
        let mut proj = Project::blank();
        let wall = proj.add(0, Kind::Wall { a: p2(5000.0, 0.0), b: p2(5000.0, 6000.0), t: 200.0, h: 3000.0, wt: crate::model::WallType::Int200 });
        let p1 = proj.add(0, Kind::Pipe { a: p2(3000.0, 3000.0), b: p2(7000.0, 3000.0), dia: 50.0, z: 2600.0, sys: PipeSys::ColdWater });
        let p2_ = proj.add(0, Kind::Pipe { a: p2(3000.0, 3100.0), b: p2(7000.0, 3100.0), dia: 50.0, z: 2600.0, sys: PipeSys::ColdWater });
        let marks = |p: &Project| -> Vec<(u64, P2, Vec<u64>)> {
            p.elements
                .iter()
                .filter_map(|e| match &e.kind {
                    Kind::Text { p, .. } => crate::mepeng::bwo_marker_ids(&e.note).map(|(w, s)| {
                        assert_eq!(w, wall);
                        (e.id, *p, s)
                    }),
                    _ => None,
                })
                .collect()
        };
        macro_auto_sleeves(&mut proj, None).expect("sleeves");
        let m = marks(&proj);
        assert_eq!(m.len(), 2, "{m:?}");
        // move the first pipe's marker 400 mm along the wall
        let (mid, at, _) = m.iter().find(|x| x.2 == vec![p1]).cloned().expect("p1 marker");
        if let Some(Kind::Text { p, .. }) = proj.get_mut(mid).map(|e| &mut e.kind) {
            *p = p2(at.x, at.y - 400.0);
        }
        let msg = macro_auto_sleeves(&mut proj, None).expect("sleeves");
        assert!(msg.contains("신규 슬리브 마커 0개") && msg.contains("지운 옛 마커 0개"), "{msg}");
        let m = marks(&proj);
        assert_eq!(m.len(), 2, "{m:?}");
        assert!(m.iter().any(|x| x.0 == mid && x.2 == vec![p1]) && m.iter().any(|x| x.2 == vec![p2_]), "{m:?}");
        let card = evaluate_bim_gates(&proj, &BimCheckConfig::default());
        assert!(!card.defects.iter().any(|d| d.code == "BWO_MISSING_SLEEVE"), "{:?}", card.defects);
        // delete the second marker: the moved one 100 mm .. 500 mm away does not cover it
        let other = m.iter().find(|x| x.2 == vec![p2_]).map(|x| x.0).expect("p2 marker");
        proj.remove(&[other].into_iter().collect());
        let card = evaluate_bim_gates(&proj, &BimCheckConfig::default());
        assert_eq!(card.defects.iter().filter(|d| d.code == "BWO_MISSING_SLEEVE").count(), 1, "{:?}", card.defects);
        macro_auto_sleeves(&mut proj, None).expect("sleeves");
        assert_eq!(marks(&proj).len(), 2);
        // a third pipe 40 mm from the second shares its marker, once
        let p3 = proj.add(0, Kind::Pipe { a: p2(3000.0, 3140.0), b: p2(7000.0, 3140.0), dia: 50.0, z: 2600.0, sys: PipeSys::ColdWater });
        let msg = macro_auto_sleeves(&mut proj, None).expect("sleeves");
        assert!(msg.contains("신규 슬리브 마커 0개") && msg.contains("합친 개구부 1개"), "{msg}");
        let m = marks(&proj);
        assert_eq!(m.len(), 2, "{m:?}");
        assert!(m.iter().any(|x| x.2 == vec![p2_, p3]), "{m:?}");
        let msg = macro_auto_sleeves(&mut proj, None).expect("sleeves");
        assert!(msg.contains("신규 슬리브 마커 0개") && msg.contains("합친 개구부 0개"), "{msg}");
        let card = evaluate_bim_gates(&proj, &BimCheckConfig::default());
        assert!(!card.defects.iter().any(|d| d.code == "BWO_MISSING_SLEEVE"), "{:?}", card.defects);
    }

    /// Stage 2 fix (router-7): the default office with tie-ins outside the building on
    /// every side passes; the tie-ins go through the outside wall with a sleeve each.
    #[test]
    fn outside_tie_ins_pass_through_the_wall() {
        let mut brief = BimProgramBrief::from_preset(BriefPreset::OfficeStandard);
        let t = |name: &str, kind, x, y, z| autoroute::TieInPoint { name: name.into(), kind, level: 0, x_mm: x, y_mm: y, elev_mm: z, size_mm: 100.0 };
        // stage 2B fix 1.2 (brief-17): a tie-in more than 150 mm off the height of the
        // service it joins is a brief mismatch: the duct asked at 2800 mm joins at 3300
        brief.tie_ins = vec![t("EX-D", autoroute::TieInKind::Duct, 27_000.0, 8000.0, 2800.0)];
        let res = run_autonomous_bim_loop(&Project::blank(), &rb(&brief), &offline(), None);
        let mism: Vec<&str> = res.scorecard.defects.iter().filter(|d| d.code == "BRIEF_MISMATCH").map(|d| d.message.as_str()).collect();
        assert!(mism.len() == 1 && mism[0].contains("높이 차 500 mm"), "{mism:?}");
        assert!(res.notes.iter().any(|a| a.contains("TIE_IN EX-D") && a.contains("높이 차 500 mm")), "{:?}", res.notes);
        // at the heights of the services (duct 3300, tray 3650) they match
        brief.tie_ins = vec![
            t("EX-P", autoroute::TieInKind::Pipe, -1500.0, 8000.0, 2800.0),
            t("EX-D", autoroute::TieInKind::Duct, 27_000.0, 8000.0, 3300.0),
            t("EX-T", autoroute::TieInKind::Tray, 12_000.0, -3000.0, 3650.0),
        ];
        let res = run_autonomous_bim_loop(&Project::blank(), &rb(&brief), &offline(), None);
        assert!(res.issues.is_empty(), "{:?}", res.issues);
        assert!(res.scorecard.verdict == Verdict::Conditional, "{} {:?}", res.summary, res.scorecard.defects.iter().map(|d| (d.code.clone(), d.message.clone())).collect::<Vec<_>>());
        // No IFC loss. The unsized drain remains informational.
        assert_eq!(res.scorecard.check("IFC_RT").unwrap().score, 5.);
        assert_eq!(res.scorecard.defects.iter().map(|d| (d.code.as_str(),d.severity)).collect::<Vec<_>>(),
            [("RISER_NOT_SIZED",crate::bimcheck::DefectSeverity::Info)]);
        // 4 riser stubs and the 3 tie-in connection points leave the model; nothing is open
        let c = crate::mepnet::connectivity(&res.project);
        assert_eq!(c.outside, 4 + 3, "{c:?}");
        assert!(c.open_ends.is_empty() && c.isolated.is_empty(), "{:?} {:?}", c.open_ends, c.isolated);
        for name in ["EX-P", "EX-D", "EX-T"] {
            let ids: Vec<u64> = res.project.elements.iter().filter(|e| e.note.starts_with(&format!("TIE_IN:{name} "))).map(|e| e.id).collect();
            assert!(!ids.is_empty(), "{name}");
            let sleeve = res.project.elements.iter().any(|e| crate::mepeng::bwo_marker_ids(&e.note).is_some_and(|(_, s)| s.iter().any(|x| ids.contains(x))));
            assert!(sleeve, "{name}: no sleeve marker");
        }
    }

    /// Stage 2 fix (router-9): the duct height used for the ceiling is the tallest duct
    /// of any airflow a zone carries, so these floors pass with no duct taller than Hd.
    #[test]
    fn duct_height_covers_every_airflow_of_the_zone() {
        // 2 x 2 rooms; 10 x 14 m with a 2,000 mm corridor (the review cases)
        for (w, d, q, corr) in [(15_000.0, 11_000.0, 300.0, 2_400.0), (15_000.0, 12_000.0, 300.0, 2_400.0), (16_000.0, 11_000.0, 300.0, 2_400.0), (16_000.0, 12_000.0, 300.0, 2_400.0), (10_000.0, 14_000.0, 700.0, 2_000.0)] {
            let mut brief = BimProgramBrief::from_preset(BriefPreset::OfficeStandard);
            brief.rooms_x = 2;
            brief.rooms_y = 2;
            brief.corridor_mm = corr;
            brief.width_mm = w;
            brief.depth_mm = d;
            brief.cmh_per_terminal = q;
            let res = run_autonomous_bim_loop(&Project::blank(), &rb(&brief), &offline(), None);
            let name = format!("{w}x{d} {q} CMH");
            assert!(res.scorecard.verdict == Verdict::Conditional, "{name}: {}", res.summary);
            assert!(!res.issues.iter().any(|i| i.critical || i.message.contains("덕트 높이")), "{name}: {:?}", res.issues);
        }
    }

    /// Stage 2 fix (section 3): five broken models are caught by the connectivity gate
    /// (level by level); the seven built models have nothing open, isolated or unserved on
    /// any level.
    #[test]
    fn broken_models_are_caught_by_connectivity() {
        let built = |preset: BriefPreset| run_autonomous_bim_loop(&Project::blank(), &rb(&BimProgramBrief::from_preset(preset)), &offline(), None).project;
        let office = built(BriefPreset::OfficeStandard);
        let codes = |p: &Project| -> Vec<(String, String)> {
            let card = evaluate_bim_gates(p, &BimCheckConfig::default());
            card.defects.iter().filter(|d| d.code.starts_with("MEP_") || d.code == "TRAY_NO_PANEL" || d.code == "VERTICAL_LINK_BLOCKED").map(|d| (d.code.clone(), d.message.clone())).collect()
        };
        assert!(codes(&office).is_empty(), "{:?}", codes(&office));
        let get = |p: &Project, f: &dyn Fn(&crate::model::Element) -> bool| p.elements.iter().filter(|e| f(e)).map(|e| e.id).collect::<Vec<u64>>();
        let q = |e: &crate::model::Element| crate::mepeng::note_val(&e.note, "Q").unwrap_or(0.0);
        let mut cases: Vec<(&str, Project)> = Vec::new();
        // 1. the duct to one diffuser 1 m short
        let mut p = office.clone();
        let term: Vec<P2> = p.elements.iter().filter_map(|e| match e.kind { Kind::Terminal { p, .. } => Some(p), _ => None }).collect();
        let end = p.elements.iter_mut().find(|e| matches!(e.kind, Kind::Duct { a, b, .. } if a.dist(b) > 1500.0 && term.iter().any(|t| t.dist(b) < 1.0))).expect("end duct");
        if let Kind::Duct { a, b, .. } = &mut end.kind {
            let l = a.dist(*b);
            *b = p2(b.x + (a.x - b.x) * 1000.0 / l, b.y + (a.y - b.y) * 1000.0 / l);
        }
        cases.push(("end duct 1 m short", p));
        // 2. the main duct out of the AHU deleted
        let mut p = office.clone();
        let main = get(&p, &|e| matches!(e.kind, Kind::Duct { .. })).into_iter().max_by(|x, y| q(p.get(*x).unwrap()).total_cmp(&q(p.get(*y).unwrap()))).expect("main");
        p.remove(&[main].into_iter().collect());
        cases.push(("main duct deleted", p));
        // 3. the chilled-water return main deleted (the piece from the riser stub)
        let mut p = office.clone();
        let stub = p.elements.iter().find(|e| e.note.starts_with("RISER ") && matches!(e.kind, Kind::Pipe { sys: PipeSys::HwReturn, .. })).map(|e| match e.kind { Kind::Pipe { a, b, .. } => crate::mepnet::riser_start(e, a, b).expect("identified riser end"), _ => unreachable!() }).expect("return stub");
        let first = get(&p, &|e| !e.note.starts_with("RISER ") && matches!(e.kind, Kind::Pipe { a, sys: PipeSys::HwReturn, .. } if a.dist(stub) < 1.0));
        assert!(!first.is_empty());
        p.remove(&first.into_iter().collect());
        cases.push(("return main deleted", p));
        // 4. one fire branch (a piece and everything past it) lowered 1,000 mm
        let mut p = office.clone();
        let heads_of = |e: &crate::model::Element| crate::mepeng::note_val(&e.note, "HEADS").unwrap_or(0.0);
        let branch = p.elements.iter().filter(|e| matches!(e.kind, Kind::Pipe { sys: PipeSys::Fire, .. }) && !e.note.starts_with("RISER ") && heads_of(e) >= 2.0 && heads_of(e) <= 8.0).map(|e| e.id).next().expect("branch");
        let mut down = vec![branch];
        let mut k = 0;
        while k < down.len() {
            let Some(Kind::Pipe { b, .. }) = p.get(down[k]).map(|e| e.kind.clone()) else { break };
            for e in &p.elements {
                if let Kind::Pipe { a, sys: PipeSys::Fire, .. } = e.kind {
                    if a.dist(b) < 1.0 && !down.contains(&e.id) {
                        down.push(e.id);
                    }
                }
            }
            k += 1;
        }
        for e in p.elements.iter_mut().filter(|e| down.contains(&e.id)) {
            if let Kind::Pipe { z, .. } = &mut e.kind {
                *z -= 1000.0;
            }
        }
        cases.push(("fire branch 1000 mm lower", p));
        // 5. the first tray from the panel deleted
        let mut p = office.clone();
        let panel = p.elements.iter().find_map(|e| match e.kind { Kind::Panel { p, .. } => Some(p), _ => None }).expect("panel");
        let first = get(&p, &|e| matches!(e.kind, Kind::Tray { a, .. } if a.dist(panel) < 650.0));
        assert!(!first.is_empty());
        p.remove(&first.into_iter().collect());
        cases.push(("first tray deleted", p));
        // stage 2 B: each break lowers the quality score, and the cause is in CONN
        let office_rb = rb(&BimProgramBrief::from_preset(BriefPreset::OfficeStandard));
        let check = check_cfg_for(&office_rb, &BimCheckConfig::default());
        let score = |p: &Project| evaluate_gates(&GateInput { proj: p, cfg: &check, obstacles: &[], table: None, levels: Some((0..1).into()), brief: Some(&office_rb), issues: &[] });
        let whole = score(&office);
        for (name, p) in &cases {
            let card = score(p);
            let conn = card.check("CONN").unwrap();
            eprintln!("BROKEN {name}: quality {:.1} -> {:.1}, CONN {:.3} ({})", whole.total_score, card.total_score, conn.ratio, conn.reason);
            assert!(card.total_score < whole.total_score, "{name}: {} !< {}", card.total_score, whole.total_score);
            assert!(conn.ratio < 1.0 && card.defects.iter().any(|d| d.check == "CONN"), "{name}: {}", conn.reason);
            // 0.1: an unserved fixture or a tray off the panel is critical, so the verdict is 미달
            assert_eq!(card.verdict, Verdict::Fail, "{name}: {:?}", card.verdict);
        }
        for (name, p) in &cases {
            let c = codes(p);
            assert!(c.iter().any(|(code, m)| code == "MEP_UNSERVED" && m.starts_with("1F ")), "{name}: {c:?}");
            let net = crate::mepnet::connectivity(p);
            assert!(!net.unserved.is_empty() && net.unserved.iter().all(|u| u.0 == 0), "{name}: {:?}", net.unserved);
        }
        // the seven built models: nothing open, isolated or unserved on any level
        let mut models: Vec<(String, Project)> = [BriefPreset::OfficeStandard, BriefPreset::PlantCleanroom, BriefPreset::RemodelUnderlay, BriefPreset::DataCenterN1, BriefPreset::HospitalClean]
            .into_iter()
            .map(|b| (format!("{b:?}"), built(b)))
            .collect();
        let mut big = BimProgramBrief::from_preset(BriefPreset::OfficeStandard);
        big.width_mm = 80_000.0;
        big.depth_mm = 50_000.0;
        big.rooms_x = 8;
        big.rooms_y = 2;
        models.push(("80x50".into(), run_autonomous_bim_loop(&Project::blank(), &rb(&big), &offline(), None).project));
        let mut three = BimProgramBrief::from_preset(BriefPreset::OfficeStandard);
        three.levels = 3;
        three.floor_height_mm = 3_300.0;
        models.push(("3F".into(), run_autonomous_bim_loop(&Project::blank(), &rb(&three), &offline(), None).project));
        for (name, p) in &models {
            let net = crate::mepnet::connectivity(p);
            assert!(net.open_ends.is_empty() && net.isolated.is_empty() && net.unserved.is_empty() && net.tray_no_panel.is_empty(), "{name}: {net:?}");
            assert!(codes(p).is_empty(), "{name}: {:?}", codes(p));
            let levels: std::collections::BTreeSet<usize> = p.elements.iter().map(|e| e.level).collect();
            assert_eq!(levels.len(), if name == "3F" { 3 } else { 1 }, "{name}");
        }
    }

    /// Stage 2 fix (outputs-4, checks-6, manual-11, 13): gates 5 and 6, HYDRONICS and
    /// TRAYCHECK say what the check used; an edited Q tag that no longer matches the
    /// AHU's CHW is reported.
    #[test]
    fn gate_summaries_count_tags_assumptions_and_exclusions() {
        let res = run_autonomous_bim_loop(&Project::blank(), &rb(&BimProgramBrief::from_preset(BriefPreset::OfficeStandard)), &offline(), None);
        let p = &res.project;
        let fire = p.elements.iter().filter(|e| matches!(e.kind, Kind::Pipe { sys: PipeSys::Fire, .. })).count();
        let other = p.elements.iter().filter(|e| matches!(e.kind, Kind::Pipe { sys, .. } if !matches!(sys,PipeSys::Fire|PipeSys::Sanitary))).count();
        let untagged = p.elements.iter().filter(|e| matches!(e.kind, Kind::Pipe { sys, .. } if !matches!(sys,PipeSys::Fire|PipeSys::Sanitary)) && crate::mepeng::note_val(&e.note, "Q").is_none()).count();
        let trays = p.elements.iter().filter(|e| matches!(e.kind, Kind::Tray { .. })).count();
        let card = evaluate_bim_gates(p, &BimCheckConfig::default());
        let g = |id: crate::bimcheck::BimGateId| card.gates.iter().find(|x| x.gate == id).map(|x| x.summary.clone()).unwrap_or_default();
        let g5 = g(crate::bimcheck::BimGateId::HydronicPiping);
        let want5 = format!("Q 태그 {}건, 유량 없음 {untagged}건 제외, 소화배관 {fire}건 제외", other - untagged);
        assert!(g5.contains(&want5) && g5.contains("배수관 3건 압력 계산 제외"), "{g5} / {want5}");
        let g6 = g(crate::bimcheck::BimGateId::TrayAndSleeves);
        let want6 = format!("A 태그 {trays}건, 12000 mm2 가정 0건, 분전반 미연결 0건");
        assert!(g6.contains(&want6), "{g6} / {want6}");
        let prev = crate::planscript::preview_script(p, 0, "HYDRONICS\nTRAYCHECK");
        assert!(prev.outcomes[0].message.contains(&want5), "{:?}", prev.outcomes[0]);
        assert!(prev.outcomes[1].message.contains(&want6), "{:?}", prev.outcomes[1]);
        assert!(!card.defects.iter().any(|d| d.code == "AHU_CHW_MISMATCH"));
        // the pipe into the AHU edited to another flow
        let mut q = p.clone();
        let ahu = q.elements.iter().find_map(|e| match e.kind { Kind::Equip { p, w, d, et: EquipType::Ahu, .. } => Some((p, w, d)), _ => None }).expect("ahu");
        let pipe = q.elements.iter_mut().find(|e| matches!(e.kind, Kind::Pipe { a, b, sys: PipeSys::HwSupply, .. } if [a, b].iter().any(|x| (x.x - ahu.0.x).abs() <= ahu.1 * 0.5 + 150.0 && (x.y - ahu.0.y).abs() <= ahu.2 * 0.5 + 150.0)) && !e.note.starts_with("RISER ")).expect("pipe into the AHU");
        pipe.note = "AUTOROUTE Q=200LPM".into();
        let card = evaluate_bim_gates(&q, &BimCheckConfig::default());
        let d = card.defects.iter().find(|d| d.code == "AHU_CHW_MISMATCH").expect("mismatch");
        assert!(d.message.contains("Q 200.0 LPM") && d.message.contains("CHW 135.5 LPM"), "{}", d.message);
        // an untagged tray is assumed and counted
        let mut t = p.clone();
        if let Some(e) = t.elements.iter_mut().find(|e| matches!(e.kind, Kind::Tray { .. })) {
            e.note = String::new();
        }
        let card = evaluate_bim_gates(&t, &BimCheckConfig::default());
        let g6 = card.gates.iter().find(|x| x.gate == crate::bimcheck::BimGateId::TrayAndSleeves).map(|x| x.summary.clone()).unwrap_or_default();
        assert!(g6.contains(&format!("A 태그 {}건, 12000 mm2 가정 1건", trays - 1)), "{g6}");
    }

    /// Stage 2 fix (outputs-9, checks-12, deliverables-16): the pipeline's assumptions
    /// and exclusions are in the result and in the report's own section, the vertical
    /// links with their total. Office under the 2.3 rules: 20 diffusers + 66 heads + 21
    /// lights + the AHU's 4 free run ends (supply duct, chilled supply, chilled return,
    /// tray; the condensate is 0) + the panel's tray = 112 links. Lengths: heads 66 x 150
    /// (fire pipe = ceiling + 150) = 9.9 m, lights 21 x 800 (tray bottom 3700 - light
    /// 2900) = 16.8 m, AHU 1.5 + 1.0 + 1.0 + 2.0 m, panel 1.8 m (two trays leave it from
    /// one point: one drop), diffusers 7.75 m (ducts at z 3300 down to the face at 2800:
    /// 17 under 200 mm high branches 0.4 m, 1 under a 300 mm duct 0.35 m, 2 under the
    /// 400 mm main 0.3 m) on the fix 2 layout gave 41.75 = 41.8 m; stage 2B fix 0 (1.4
    /// revised) brings back the part B layout, where the diffusers come to 7.325 m:
    /// 41.325 = 41.3 m.
    #[test]
    fn report_has_the_assumptions_and_exclusions() {
        let res = run_autonomous_bim_loop(&Project::blank(), &rb(&BimProgramBrief::from_preset(BriefPreset::OfficeStandard)), &offline(), None);
        let links = crate::mepnet::vertical_links(&res.project);
        let (n, m) = crate::mepnet::links_total(&links);
        assert_eq!((n, format!("{m:.1}")), (28 + 66 + 29 + 4 + 1, "50.9".to_string()));
        assert!(res.notes.iter().any(|s| s == "수직 연결 128곳, 합계 50.9 m, 모델 요소 아님 (이번 실행 층만, 견적에는 수평 구간과 같은 단가, 할증, 손실률로 포함)"), "{:?}", res.notes);
        assert!(res.notes.iter().any(|s| s.contains("리턴 공기는 천장 속 리턴으로 가정")), "{:?}", res.notes);
        let pkg = build_run_package(&res);
        let report = String::from_utf8(pkg.files.iter().find(|(k, _)| k == "bim-verification-report.md").unwrap().1.clone()).unwrap();
        let sec = &report[report.find("## 가정과 제외").expect("section")..];
        for n in &res.notes {
            assert!(sec.contains(&format!("- {n}\n")), "{n}");
        }
    }

    /// Stage 2B fix 0: two plain offices of the 300-model sweep. #58 (27x21 m, 5x2, H4300):
    /// the fire pipes, made before the supply duct, keep clear of its predicted drop into
    /// the AHU. #158 (63x14 m, 8x2, H3800): the tray reaches its AHU entry with a 75 mm
    /// piece; that piece's end is the drop, not the tray junction over the duct.
    #[test]
    fn plain_offices_keep_their_ahu_drops_clear() {
        for (w, d, rx, h) in [(27_000.0, 21_000.0, 5, 4_300.0), (63_000.0, 14_000.0, 8, 3_800.0)] {
            let mut b = BimProgramBrief::from_preset(BriefPreset::OfficeStandard);
            (b.width_mm, b.depth_mm, b.rooms_x, b.rooms_y, b.floor_height_mm, b.budget_krw) = (w, d, rx, 2, h, None);
            let res = run_autonomous_bim_loop(&Project::blank(), &rb(&b), &offline(), None);
            let blocked: Vec<&str> = res.scorecard.defects.iter().filter(|x| x.code == "VERTICAL_LINK_BLOCKED").map(|x| x.message.as_str()).collect();
            assert!(blocked.is_empty(), "{w}x{d}: {blocked:?}");
            assert!(res.issues.iter().all(|i| !i.critical), "{w}x{d}: {:?}", res.issues);
        }
    }

    /// 7.5 (tests-8, tests-12): the broken office models of scoring-1, 3, 4, 8, 9, 11 and
    /// 15 each score lower than the built one, with their own defect and the item below 1;
    /// tests-8 1) to 8).
    #[test]
    fn broken_models_score_lower_and_say_why() {
        let office_rb = rb(&BimProgramBrief::from_preset(BriefPreset::OfficeStandard));
        let res = run_autonomous_bim_loop(&Project::blank(), &office_rb, &offline(), None);
        let office = res.project.clone();
        let check = check_cfg_for(&office_rb, &BimCheckConfig::default());
        let score_with = |p: &Project, r: &ResolvedBrief| evaluate_gates(&GateInput { proj: p, cfg: &check, obstacles: &[], table: None, levels: Some((0..1).into()), brief: Some(r), issues: &[] });
        let score = |p: &Project| score_with(p, &office_rb);
        let whole = score(&office);
        assert_eq!(whole.verdict, Verdict::Conditional, "{:?}", whole.verdict_reasons);
        let edit = |f: &dyn Fn(&mut Project)| {
            let mut p = office.clone();
            f(&mut p);
            p
        };
        // (name, model, defect code, item that must be below 1)
        let mut cases: Vec<(&str, Project, &str, &str)> = Vec::new();
        // scoring-1: every head in one corner
        cases.push(("헤드를 한 구석에", edit(&|p| for e in &mut p.elements { if let Kind::Sprinkler { p: hp, .. } = &mut e.kind { *hp = crate::model::p2(300.0, 300.0); } }), "ARCH_DUPLICATE", "COVERAGE"));
        // scoring-4: inner walls and their doors gone; a door off its wall; low walls
        cases.push(("내부 벽과 문 삭제", edit(&|p| {
            let xs: Vec<f32> = p.elements.iter().filter_map(|e| e.ends()).flat_map(|(a, b)| [a.x, b.x]).collect();
            let (x0, x1) = (xs.iter().copied().fold(f32::INFINITY, f32::min), xs.iter().copied().fold(f32::NEG_INFINITY, f32::max));
            let inner: std::collections::BTreeSet<u64> = p.elements.iter().filter(|e| matches!(&e.kind, Kind::Wall { a, b, .. } if (a.x - b.x).abs() < 1.0 && a.x > x0 + 1.0 && a.x < x1 - 1.0)).map(|e| e.id).collect();
            let doors: std::collections::BTreeSet<u64> = p.elements.iter().filter(|e| matches!(&e.kind, Kind::Door { host, .. } | Kind::Window { host, .. } if inner.contains(host))).map(|e| e.id).collect();
            p.remove(&inner.union(&doors).copied().collect());
        }), "ARCH_ROOM_OPEN", "ARCH_GEOM"));
        cases.push(("문을 벽 밖에", edit(&|p| for e in &mut p.elements { if let Kind::Door { d, .. } = &mut e.kind { *d += 100_000.0; } }), "ARCH_OPENING_OFF_WALL", "ARCH_GEOM"));
        cases.push(("벽 높이 100 mm", edit(&|p| for e in &mut p.elements { if let Kind::Wall { h, .. } = &mut e.kind { *h = 100.0; } }), "ARCH_WALL_HEIGHT", "ARCH_GEOM"));
        // scoring-8: lights, heads, the panel and columns twice
        cases.push(("조명, 헤드, 분전반 복제", edit(&|p| {
            let twins: Vec<crate::model::Element> = p.elements.iter().filter(|e| matches!(e.kind, Kind::Light { .. } | Kind::Sprinkler { .. } | Kind::Panel { .. } | Kind::Column { .. })).cloned().collect();
            for mut t in twins {
                t.id = p.new_id();
                p.elements.push(t);
            }
        }), "ARCH_DUPLICATE", "ARCH_GEOM"));
        // scoring-9: markers 50 m away; ducts wider than their sleeves
        cases.push(("슬리브 표식 50 m 이동", edit(&|p| for e in &mut p.elements { if let Kind::Text { p: tp, s, .. } = &mut e.kind { if s.contains("BWO") { tp.y += 50_000.0; } } }), "BWO_STALE_SLEEVE", "BWO"));
        cases.push(("덕트 폭 1.2배", edit(&|p| for e in &mut p.elements { if let Kind::Duct { w, .. } = &mut e.kind { *w *= 1.2; } }), "BWO_STALE_SLEEVE", "BWO"));
        // scoring-15: ceiling fixtures on the floor
        cases.push(("기구를 바닥에", edit(&|p| for e in &mut p.elements { match &mut e.kind { Kind::Terminal { z, .. } | Kind::Sprinkler { z, .. } | Kind::Light { z, .. } => *z = 0.0, _ => {} } }), "ARCH_FIXTURE_OUTSIDE", "ARCH_GEOM"));
        let mut table = Vec::new();
        for (name, p, code, item) in &cases {
            let card = score(p);
            let c = card.check(item).unwrap();
            let all = format!("{} | {}", card.verdict_reasons.join(" | "), card.defects.iter().map(|d| d.message.as_str()).collect::<Vec<_>>().join(" | "));
            table.push(format!("{name}: {:.2} -> {:.2} {:?}, {item} {:.2}", whole.total_score, card.total_score, card.verdict, c.ratio));
            assert!(card.total_score < whole.total_score, "{name}: {} !< {}", card.total_score, whole.total_score);
            assert!(c.ratio < 1.0, "{name}: {item} {}", c.reason);
            assert!(card.defects.iter().any(|d| d.code == *code), "{name}: {code} 없음: {all}");
            assert!(card.verdict_reasons.iter().any(|r| r.contains(item)), "{name}: 이유에 {item} 없음: {:?}", card.verdict_reasons);
        }
        eprintln!("{}", table.join("\n"));
        // scoring-1: an assumed item below half stays 조건부 but leads the reasons
        let card = score(&cases[0].1);
        assert!(card.verdict_reasons[0].starts_with("확인 필요 1건") && card.verdict_reasons[1].starts_with("COVERAGE -") && card.verdict_reasons[1].contains("점 (0."), "{:?}", card.verdict_reasons);
        // a model item below half is 미달
        let card = score(&edit(&|p| for e in &mut p.elements { if let Kind::Text { p: tp, s, .. } = &mut e.kind { if s.contains("BWO") { tp.y += 50_000.0; } } }));
        assert_eq!(card.verdict, Verdict::Fail);
        assert!(card.verdict_reasons.iter().any(|r| r.starts_with("모델 값 항목 비율 0.5 미만: BWO -4.00점 (0.00)")), "{:?}", card.verdict_reasons);
        // scoring-11: another building than the brief is critical and 미달
        let mut wide = office_rb.clone();
        wide.brief.width_mm = 30_000.0;
        let card = score_with(&office, &wide);
        assert_eq!(card.verdict, Verdict::Fail);
        let bm = card.check("BRIEF_MATCH").unwrap();
        assert!((bm.ratio - 8.0 / 10.0).abs() < 1e-4, "{}", bm.reason);
        assert!(card.defects.iter().any(|d| d.code == "BRIEF_MISMATCH" && d.severity == DefectSeverity::Critical && d.message.contains("외곽")), "{:?}", card.defects);
        // scoring-3: a 3-storey model with the services of 2F and 3F deleted
        let mut three = BimProgramBrief::from_preset(BriefPreset::OfficeStandard);
        three.levels = 3;
        three.budget_krw = None;
        let three_rb = rb(&three);
        let r3 = run_autonomous_bim_loop(&Project::blank(), &three_rb, &offline(), None);
        let mut gone = r3.project.clone();
        let svc = gone.elements.iter().filter(|e| e.level >= 1 && (matches!(e.kind, Kind::Duct { .. } | Kind::Pipe { .. } | Kind::Tray { .. }) || e.note.starts_with("BWO"))).map(|e| e.id).collect();
        gone.remove(&svc);
        let s3 = |p: &Project| evaluate_gates(&GateInput { proj: p, cfg: &check_cfg_for(&three_rb, &BimCheckConfig::default()), obstacles: &[], table: None, levels: Some((0..3).into()), brief: Some(&three_rb), issues: &[] });
        let (before, after) = (s3(&r3.project), s3(&gone));
        assert!(after.total_score < before.total_score && after.verdict == Verdict::Fail, "{} -> {} {:?}", before.total_score, after.total_score, after.verdict);
        let msg = after.defects.iter().find(|d| d.code == "BRIEF_MISMATCH").map(|d| d.message.clone()).unwrap_or_default();
        assert!(msg.contains("2F 덕트 없음") && msg.contains("3F 트레이 없음"), "{msg}");
        // 1.1 (replaces tests-8 2)): the whole building is scored; breaking 3F outside
        // the storeys of the run lowers the score and the reasons say which storey
        let mut broken3 = r3.project.clone();
        let top: std::collections::BTreeSet<u64> = broken3.elements.iter().filter(|e| e.level == 2 && matches!(e.kind, Kind::Duct { .. })).map(|e| e.id).collect();
        broken3.remove(&top);
        let two = |p: &Project| evaluate_gates(&GateInput { proj: p, cfg: &BimCheckConfig::default(), obstacles: &[], table: None, levels: Some((0..2).into()), brief: None, issues: &[] });
        let (whole3, broke) = (two(&r3.project), two(&broken3));
        assert!(broke.total_score < whole3.total_score && broke.verdict == Verdict::Fail, "{} -> {} {:?}", whole3.total_score, broke.total_score, broke.verdict_reasons);
        assert!(broke.verdict_reasons[0].starts_with("대상 밖 3F: 심각 "), "{:?}", broke.verdict_reasons);
        // tests-8 1) and 7) (#107): office with a 120,000,000 budget is 미달 on the
        // budget defect even with a high score; BUDGET about 0.304
        let mut tight = office_rb.clone();
        tight.brief.budget_krw = Some(120_000_000.0);
        let cfg = check_cfg_for(&tight, &BimCheckConfig::default());
        let card = evaluate_gates(&GateInput { proj: &office, cfg: &cfg, obstacles: &[], table: None, levels: Some((0..1).into()), brief: Some(&tight), issues: &[] });
        assert!(card.total_score > 90.0 && card.verdict == Verdict::Fail, "{} {:?}", card.total_score, card.verdict);
        assert!(card.verdict_reasons.iter().any(|r| r.starts_with("심각 결함 1건 (BUDGET_EXCEEDED)")), "{:?}", card.verdict_reasons);
        let b = card.check("BUDGET").unwrap();
        let est = crate::kestimate::compute_korean_estimate(&office, &crate::kestimate::EstimateConfig::default()).summary.grand_total;
        let want = 1.0 - (est - 120e6) / 120e6 * 100.0 / 10.0;
        assert!((b.ratio as f64 - want.clamp(0.0, 0.999)).abs() < 1e-3, "BUDGET {} vs {want}", b.ratio);
        // tests-8 5), 8): supply ratio, grade bounds, default limits, weights item by item
        assert_eq!(crate::bimcheck::air_supply_ratio(&[(2000.0, 1000.0), (0.0, 1000.0)]), 0.5);
        let d = BimCheckConfig::default();
        // 4C W6: no tray voltage-drop limit any more (was tray_max_vdrop_pct 5.0)
        assert_eq!((d.duct_max_velocity_ms, d.pipe_max_velocity_ms, d.tray_max_fill_pct), (8.0, 1.8, 60.0));
        let w: Vec<(&str, f32)> = crate::bimcheck::CHECKS.iter().map(|c| (c.0, c.3)).collect();
        assert_eq!(w, [("ARCH_GEOM", 6.0), ("BRIEF_MATCH", 6.0), ("CONN", 12.0), ("CLASH", 16.0), ("DUCT_VEL", 8.0), ("AIR_SUPPLY", 8.0), ("PIPE_HYD", 8.0), ("TRAY", 4.0), ("BWO", 4.0), ("KEC", 6.0), ("IFC_RT", 5.0), ("BUDGET", 5.0), ("NFPC", 6.0), ("COVERAGE", 6.0)]);
    }

    /// 6.1 (tests-6, scoring-8, -9): every defect code made on its own on a built model,
    /// with its severity and its item below 1; the 11 brief conditions each made to
    /// differ; the grade bounds. A code of `bimcheck.rs` missing from the table fails.
    #[test]
    fn defect_code_table() {
        use crate::bimcheck::{BimDefect, IssueKind, PipelineIssue};
        use serde_json::json;
        use crate::model::p2;
        use crate::model::{WallType, P2};
        use DefectSeverity::{Critical as C, Warning as W};
        let one_rb = rb(&BimProgramBrief::from_preset(BriefPreset::OfficeStandard));
        let one = run_autonomous_bim_loop(&Project::blank(), &one_rb, &offline(), None).project;
        let two_rb = crate::brief::brief_from_value(&json!({"preset": "office", "levels": 2})).unwrap();
        let two = run_autonomous_bim_loop(&Project::blank(), &two_rb, &offline(), None).project;
        struct Case {
            name: &'static str,
            p: Project,
            rb: ResolvedBrief,
            obstacles: Vec<([f32; 3], [f32; 3])>,
            cfg: Option<BimCheckConfig>,
            issues: Vec<PipelineIssue>,
            code: &'static str,
            sev: DefectSeverity,
            item: &'static str,
        }
        let score = |c: &Case| {
            let cfg = c.cfg.clone().unwrap_or_else(|| check_cfg_for(&c.rb, &BimCheckConfig::default()));
            let lv: crate::model::Storeys = (c.rb.brief.level..c.rb.brief.level + c.rb.brief.levels).into();
            evaluate_gates(&GateInput { proj: &c.p, cfg: &cfg, obstacles: &c.obstacles, table: None, levels: Some(lv), brief: Some(&c.rb), issues: &c.issues })
        };
        let edit = |base: &Project, f: &dyn Fn(&mut Project)| {
            let mut p = base.clone();
            f(&mut p);
            p
        };
        let case = |name, p, code, sev, item| Case { name, p, rb: one_rb.clone(), obstacles: vec![], cfg: None, issues: vec![], code, sev, item };
        let first = |p: &Project, f: &dyn Fn(&Kind) -> bool| p.elements.iter().find(|e| e.level == 0 && f(&e.kind)).cloned().unwrap();
        let mut cases: Vec<Case> = Vec::new();
        // gate 2
        cases.push(case("분전반 삭제", edit(&one, &|p| p.remove(&p.elements.iter().filter(|e| matches!(e.kind, Kind::Panel { .. })).map(|e| e.id).collect())), "TRAY_NO_PANEL", C, "CONN"));
        cases.push(case("AHU 삭제", edit(&one, &|p| p.remove(&p.elements.iter().filter(|e| matches!(e.kind, Kind::Equip { .. })).map(|e| e.id).collect())), "MEP_UNSERVED", C, "CONN"));
        let d0 = first(&one, &|k| matches!(k, Kind::Duct { .. }));
        cases.push(case("떨어진 덕트 한 토막", edit(&one, &|p| {
            let Kind::Duct { w, h, z, sys, .. } = d0.kind.clone() else { unreachable!() };
            p.add(0, Kind::Duct { a: p2(1500.0, 18_000.0), b: p2(2500.0, 18_000.0), w, h, z, sys });
        }), "MEP_ISOLATED_RUN", W, "CONN"));
        // 2e 2.5: the riser codes from an edit too
        let fire_stub = |p: &Project, l: usize| p.elements.iter().find(|e| e.level == l && e.note.starts_with("RISER ") && matches!(e.kind, Kind::Pipe { sys: PipeSys::Fire, .. })).map(|e| e.id).unwrap();
        let mut c = case("1층 소화 입상을 DN50으로", edit(&two, &|p| {
            let id = fire_stub(p, 0);
            if let Some(Kind::Pipe { dia, .. }) = p.get_mut(id).map(|e| &mut e.kind) {
                *dia = 50.0;
            }
        }), "RISER_UNDERSIZED", C, "CONN");
        c.rb = two_rb.clone();
        cases.push(c);
        let mut c = case("1층 소화 입상 스텁 삭제", edit(&two, &|p| p.remove(&std::collections::BTreeSet::from([fire_stub(p, 0)]))), "RISER_NOT_CONTINUED", C, "CONN");
        c.rb = two_rb.clone();
        cases.push(c);
        let mut c = case("헤드를 모두 삭제", edit(&two, &|p| p.remove(&p.elements.iter().filter(|e| matches!(e.kind, Kind::Sprinkler { .. })).map(|e| e.id).collect())), "RISER_NOT_SIZED", W, "CONN");
        c.rb = two_rb.clone();
        cases.push(c);
        cases.push(case("공급원 없는 덕트 입상", crate::planscript::preview_script(&one, 0, "RISER at=(33000,8200) kind=duct").proj, "MEP_NO_SOURCE", C, "CONN"));
        // gate 3
        let (da, db, dz) = match d0.kind { Kind::Duct { a, b, z, .. } => (a, b, z), _ => unreachable!() };
        let mid = p2((da.x + db.x) * 0.5, (da.y + db.y) * 0.5);
        let along_x = (da.x - db.x).abs() > (da.y - db.y).abs();
        let cross = |c: P2, half: f32| if along_x { (p2(c.x, c.y - half), p2(c.x, c.y + half)) } else { (p2(c.x - half, c.y), p2(c.x + half, c.y)) };
        cases.push(case("덕트를 가로지르는 배관", edit(&one, &|p| {
            let (a, b) = cross(mid, 600.0);
            p.add(0, Kind::Pipe { a, b, dia: 100.0, z: dz, sys: PipeSys::ColdWater });
        }), "CLASH_HARD_3D", C, "CLASH"));
        cases.push(case("층고를 넘는 덕트", edit(&one, &|p| for e in &mut p.elements { if e.id == d0.id { if let Kind::Duct { z, .. } = &mut e.kind { *z = 5000.0; } } }), "RUN_OVER_STOREY", C, "CLASH"));
        cases.push(case("같은 계통 덕트를 반쯤 겹쳐", edit(&one, &|p| {
            let mut t = d0.clone();
            t.id = p.new_id();
            if let Kind::Duct { z, h, .. } = &mut t.kind { *z += *h * 0.6; }
            p.elements.push(t);
        }), "MEP_STACKED_RUN", W, "CLASH"));
        let links = crate::mepnet::vertical_links(&one);
        let term = links.iter().find(|l| l.level == 0 && l.fixture.is_some_and(|id|matches!(one.get(id).unwrap().kind,Kind::Terminal{..})) && matches!(l.class, crate::mepnet::RunClass::Duct(_))).unwrap().clone();
        let mut c = case("디퓨저 입하 자리에 상자", one.clone(), "VERTICAL_LINK_BLOCKED", C, "CLASH");
        c.obstacles = vec![([term.p.x - 50.0, term.p.y - 50.0, term.z_bot + 1.0], [term.p.x + 50.0, term.p.y + 50.0, term.z_top - 1.0])];
        cases.push(c);
        cases.push(case("디퓨저 목 위로 같은 계통 덕트", edit(&one, &|p| {
            let crate::mepnet::RunClass::Duct(sys) = term.class else { unreachable!() };
            let (a, b) = cross(p2(term.p.x+80.,term.p.y+80.), 150.0);
            p.add(0, Kind::Duct { a, b, w: 100.0, h: 50.0, z: (term.z_bot + term.z_top) * 0.5, sys });
        }), "VERTICAL_LINK_SHADOWED", W, "CLASH"));
        let mut c = case("천장 높이 참조 상자", one.clone(), "REF_CLASH", C, "CLASH");
        c.obstacles = vec![([mid.x - 100.0, mid.y - 100.0, dz - 10.0], [mid.x + 100.0, mid.y + 100.0, dz + 10.0])];
        cases.push(c);
        let mut c = case("경로 찾기가 막혔다고 한 덕트", one.clone(), "ROUTE_CLEARANCE", W, "CLASH");
        c.issues = vec![PipelineIssue { source:crate::bimcheck::IssueSource::Model,height_limit:None,stage: "route".into(), level: Some(0), message: "막힘".into(), critical: true, kind: IssueKind::Blocked, ids: vec![d0.id], cell: None }];
        cases.push(c);
        let riser = crate::mepnet::riser_columns(&two).into_iter().find(|r| r.0 == 0 && !matches!(r.2, crate::mepnet::RunClass::Tray(_))).unwrap();
        let mut c = case("입상을 가로지르는 트레이", edit(&two, &|p| {
            let q = &riser.3 .0;
            let cen = p2((q[0].x + q[2].x) * 0.5, (q[0].y + q[2].y) * 0.5);
            let (a, b) = (p2(cen.x - 400.0, cen.y), p2(cen.x + 400.0, cen.y));
            p.add(0, Kind::Tray { a, b, w: 100.0, h: 50.0, z: (riser.4 .0 + riser.4 .1.min(3500.0)) * 0.5, sys: crate::model::TraySys::Power });
        }), "RISER_BLOCKED", C, "CLASH");
        c.rb = two_rb.clone();
        cases.push(c);
        // gates 4 to 8
        for (code, severity) in [("DUCT_CAPACITY_SHORT", W), ("DUCT_FLOW_UNDETERMINED", DefectSeverity::Info)] {
            let mut c = case("다중 공급 입상", crate::props2m_tests::stack(), code, severity, "DUCT_VEL");
            c.rb.brief.levels = c.p.levels.len();
            cases.push(c);
        }
        cases.push(case("덕트 150x150", edit(&one, &|p| for e in &mut p.elements { if let Kind::Duct { w, h, .. } = &mut e.kind { (*w, *h) = (150.0, 150.0); } }), "DUCT_OVER_LIMIT", W, "DUCT_VEL"));
        cases.push(case("디퓨저 삭제", edit(&one, &|p| p.remove(&p.elements.iter().filter(|e| matches!(e.kind, Kind::Terminal { .. })).map(|e| e.id).collect())), "DUCT_NO_AIR", W, "DUCT_VEL"));
        cases.push(case("디퓨저 풍량 0.3배", edit(&one, &|p| for e in &mut p.elements { if let Kind::Terminal { flow, .. } = &mut e.kind { *flow *= 0.3; } }), "AIR_SUPPLY_SHORT", W, "AIR_SUPPLY"));
        cases.push(case("냉온수 배관 지름 15", edit(&one, &|p| for e in &mut p.elements { if let Kind::Pipe { dia, sys, .. } = &mut e.kind { if !matches!(sys, PipeSys::Fire) { *dia = 15.0; } } }), "PIPE_HYDRONIC_OVER", W, "PIPE_HYD"));
        cases.push(case("AHU 메모 CHW=999", edit(&one, &|p| for e in &mut p.elements { if e.note.contains("CHW=") { e.note = "가정 위치 CHW=999.0LPM".into(); } }), "AHU_CHW_MISMATCH", W, "PIPE_HYD"));
        // heavy loads (4C W3b, review 11): more AHUs on the storey. 40 more pass because the
        // breaker table now goes up to 800AT (not because of parallel feeders); the boundary
        // is the table's top: 100 AHUs in all (99 more) pass, 101 (100 more) put the panel
        // main past 800 A (800.41 A)
        let ahu = first(&one, &|k| matches!(k, Kind::Equip { .. }));
        let more = |n: usize| edit(&one, &|p| for _ in 0..n { let mut t = ahu.clone(); t.id = p.new_id(); p.elements.push(t); });
        cases.push(case("트레이 10x10", edit(&one, &|p| for e in &mut p.elements { if let Kind::Tray { w, h, .. } = &mut e.kind { (*w, *h) = (10.0, 10.0); } }), "TRAY_OVERFILL", C, "TRAY"));
        // 4C W6: "전압강하 한도 0.01%" (TRAY_VDROP_OVER, TRAY) is gone: the voltage drop is
        // scored by KEC alone (KEC_PANEL_NG, the AHU cases below and
        // bimcheck::tray_drop_is_the_kec_circuit_scored_by_kec)
        cases.push(case("슬리브 표식 삭제", edit(&one, &|p| p.remove(&p.elements.iter().filter(|e| e.note.starts_with("BWO")).map(|e| e.id).collect())), "BWO_MISSING_SLEEVE", W, "BWO"));
        cases.push(case("관통 없는 곳의 슬리브 표식", edit(&one, &|p| {
            let mut t = p.elements.iter().find(|e| e.note.starts_with("BWO")).unwrap().clone();
            t.id = p.new_id();
            let at = t.note.find("wall=#").unwrap() + 6;
            let end = at + t.note[at..].find(|c: char| !c.is_ascii_digit()).unwrap_or(t.note.len() - at);
            t.note.replace_range(at..end, "999999");
            p.elements.push(t);
        }), "BWO_ORPHAN_MARKER", W, "BWO"));
        cases.push(case("덕트 폭 1.2배", edit(&one, &|p| for e in &mut p.elements { if let Kind::Duct { w, .. } = &mut e.kind { *w *= 1.2; } }), "BWO_STALE_SLEEVE", W, "BWO"));
        let mut c = case("2층 분전반 삭제", edit(&two, &|p| p.remove(&p.elements.iter().filter(|e| e.level == 1 && matches!(e.kind, Kind::Panel { .. })).map(|e| e.id).collect())), "KEC_NO_PANEL", W, "KEC");
        c.rb = two_rb.clone();
        cases.push(c);
        cases.push(case("AHU 101대 (100대 더)", more(100), "KEC_PANEL_NG", W, "KEC"));
        // 4C W4: the incomer (800AT or less) below the transformer fault level, an incomer
        // above 800AT (an item to confirm, not scored) and a run-record value out of range
        let with_eng = |base: &Project, kv: serde_json::Value| edit(base, &|p| for r in &mut p.run_table.rows { for (k, v) in kv.as_object().unwrap() { r.engineering.0.insert(k.clone(), v.clone()); } });
        cases.push(case("변압기 500 kVA 5%", with_eng(&one, json!({ "transformer_kva": 500, "transformer_z_pct": 5 })), "KEC_INCOMER_NG", W, "KEC"));
        // two panels of 350 kW AHUs: each panel main 630AT, the incomer about 1,000 A
        cases.push(case("AHU 350 kW 두 분전반", edit(&one, &|p| {
            for e in &mut p.elements { if matches!(e.kind, Kind::Equip { .. }) { e.note = "KW=350".into(); } }
            let copies: Vec<crate::model::Element> = p.elements.iter().filter(|e| e.level == 0 && matches!(e.kind, Kind::Panel { .. } | Kind::Equip { .. })).cloned().collect();
            for mut t in copies { t.id = p.new_id(); match &mut t.kind { Kind::Panel { p: q, .. } | Kind::Equip { p: q, .. } => q.x += 100_000.0, _ => {} } p.elements.push(t); }
        }), "KEC_SUPPLY_CONFIRM", DefectSeverity::Info, "KEC"));
        cases.push(case("조명 수용률 1.5", with_eng(&one, json!({ "demand_factors": { "lighting": 1.5 } })), "KEC_INPUT_ERROR", W, "KEC"));
        let mut c = case("예산 1원", one.clone(), "BUDGET_EXCEEDED", C, "BUDGET");
        c.rb.brief.budget_krw = Some(1.0);
        cases.push(c);
        let mut c = case("급수압 0.1 MPa", one.clone(), "NFPC_PRESSURE_LOW", C, "NFPC");
        c.rb.brief.fire_supply_mpa = Some(0.1);
        cases.push(c);
        cases.push(case("헤드 절반 삭제", edit(&one, &|p| {
            let heads: Vec<u64> = p.elements.iter().filter(|e| matches!(e.kind, Kind::Sprinkler { .. })).map(|e| e.id).step_by(2).collect();
            p.remove(&heads.into_iter().collect());
        }), "SPRINKLER_COVERAGE_GAP", W, "COVERAGE"));
        // gate 1
        let w0 = first(&one, &|k| matches!(k, Kind::Wall { .. }));
        cases.push(case("길이 0인 벽", edit(&one, &|p| { p.add(0, Kind::Wall { a: p2(500.0, 500.0), b: p2(500.0, 500.0), t: 100.0, h: 3000.0, wt: WallType::Part100 }); }), "ARCH_ZERO_WALL", C, "ARCH_GEOM"));
        cases.push(case("없는 벽에 문", edit(&one, &|p| { p.add(0, Kind::Door { host: 999_999, d: 0.0, w: 900.0, h: 2100.0, flip: false }); }), "ARCH_ORPHAN_OPENING", C, "ARCH_GEOM"));
        cases.push(case("문 삭제", edit(&one, &|p| p.remove(&p.elements.iter().filter(|e| matches!(e.kind, Kind::Door { .. })).map(|e| e.id).collect())), "ARCH_ROOM_NO_DOOR", W, "ARCH_GEOM"));
        cases.push(case("벽 복제", edit(&one, &|p| { let mut t = w0.clone(); t.id = p.new_id(); p.elements.push(t); }), "ARCH_DUP_WALL", W, "ARCH_GEOM"));
        cases.push(case("문 높이 5000", edit(&one, &|p| for e in &mut p.elements { if let Kind::Door { h, .. } = &mut e.kind { *h = 5000.0; } }), "ARCH_OPENING_HEIGHT", W, "ARCH_GEOM"));
        cases.push(case("층고와 다른 기둥", edit(&one, &|p| { p.add(0, Kind::Column { p: p2(6000.0, 8000.0), w: 400.0, d: 400.0, h: 1000.0 }); }), "ARCH_COLUMN", W, "ARCH_GEOM"));
        cases.push(case("방 복제", edit(&one, &|p| { let mut t = first(p, &|k| matches!(k, Kind::Room { .. })); t.id = p.new_id(); p.elements.push(t); }), "ARCH_DUPLICATE", W, "ARCH_GEOM"));
        cases.push(case("천장 2000", edit(&one, &|p| for e in &mut p.elements { match &mut e.kind { Kind::Terminal { z, .. } | Kind::Sprinkler { z, .. } | Kind::Light { z, .. } => *z = 2000.0, _ => {} } }), "CEILING_LOW", C, "ARCH_GEOM"));
        // the codes already made by broken_models_score_lower_and_say_why
        cases.push(case("내부 벽과 문 삭제", edit(&one, &|p| {
            let xs: Vec<f32> = p.elements.iter().filter_map(|e| e.ends()).flat_map(|(a, b)| [a.x, b.x]).collect();
            let (x0, x1) = (xs.iter().copied().fold(f32::INFINITY, f32::min), xs.iter().copied().fold(f32::NEG_INFINITY, f32::max));
            let inner: std::collections::BTreeSet<u64> = p.elements.iter().filter(|e| matches!(&e.kind, Kind::Wall { a, b, .. } if (a.x - b.x).abs() < 1.0 && a.x > x0 + 1.0 && a.x < x1 - 1.0)).map(|e| e.id).collect();
            let doors: std::collections::BTreeSet<u64> = p.elements.iter().filter(|e| matches!(&e.kind, Kind::Door { host, .. } | Kind::Window { host, .. } if inner.contains(host))).map(|e| e.id).collect();
            p.remove(&inner.union(&doors).copied().collect());
        }), "ARCH_ROOM_OPEN", W, "ARCH_GEOM"));
        cases.push(case("문을 벽 밖에", edit(&one, &|p| for e in &mut p.elements { if let Kind::Door { d, .. } = &mut e.kind { *d += 100_000.0; } }), "ARCH_OPENING_OFF_WALL", W, "ARCH_GEOM"));
        cases.push(case("벽 높이 100", edit(&one, &|p| for e in &mut p.elements { if let Kind::Wall { h, .. } = &mut e.kind { *h = 100.0; } }), "ARCH_WALL_HEIGHT", W, "ARCH_GEOM"));
        cases.push(case("디퓨저를 건물 밖에", edit(&one, &|p| for e in &mut p.elements { if let Kind::Terminal { p: tp, .. } = &mut e.kind { tp.x += 100_000.0; } }), "ARCH_FIXTURE_OUTSIDE", W, "ARCH_GEOM"));
        cases.push(case("분전반 높이 9000", edit(&one, &|p| for e in &mut p.elements { if let Kind::Panel { h, .. } = &mut e.kind { *h = 9000.0; } }), "ARCH_FIXTURE_OUTSIDE", W, "ARCH_GEOM"));
        cases.push(case("기구를 바닥에", edit(&one, &|p| for e in &mut p.elements { match &mut e.kind { Kind::Terminal { z, .. } | Kind::Sprinkler { z, .. } | Kind::Light { z, .. } => *z = 0.0, _ => {} } }), "ARCH_FIXTURE_OUTSIDE", W, "ARCH_GEOM"));
        let base = score(&case("그대로", one.clone(), "", W, ""));
        let mut table = Vec::new();
        let mut made: std::collections::BTreeSet<&str> = std::collections::BTreeSet::new();
        let mut bad = Vec::new();
        for c in &cases {
            let card = score(c);
            let it = card.check(c.item).unwrap();
            let got: Vec<&BimDefect> = card.defects.iter().filter(|d| d.code == c.code).collect();
            table.push(format!("{} | {} | {:?} | {} {:.3} | {:.2} -> {:.2} {:?}", c.name, c.code, got.first().map(|d| d.severity), c.item, it.ratio, base.total_score, card.total_score, card.verdict));
            let others: std::collections::BTreeSet<&str> = card.defects.iter().map(|d| d.code.as_str()).collect();
            // reported only, not scored (1.2 and the shadowed neck)
            let scored = !matches!(c.code, "VERTICAL_LINK_SHADOWED" | "ROUTE_CLEARANCE" | "KEC_SUPPLY_CONFIRM");
            if got.is_empty() || !got.iter().any(|d| d.severity == c.sev) || (scored && !(it.ratio < 1.0)) || got.iter().any(|d| d.check != c.item) {
                bad.push(format!("{}: {} {:?} 기대, {} {:.3}, 나온 코드 {:?}", c.name, c.code, c.sev, c.item, it.ratio, others));
            }
            made.insert(c.code);
        }
        eprintln!("{}", table.join("\n"));
        assert!(bad.is_empty(), "{}", bad.join("\n"));
        // the other side of the AHU boundary: 100 AHUs in all (99 more) pass KEC
        let main_a = |p: &Project| crate::kecpanel::evaluate_kec_project(p, None).panels.iter().map(|x| x.main_breaker.design_current_a).fold(0.0_f32, f32::max);
        let (a100, a101) = (main_a(&more(99)), main_a(&more(100)));
        eprintln!("AHU 100 / 101 in all: panel main {a100:.2} / {a101:.2} A");
        let k100 = score(&case("", more(99), "", W, ""));
        assert!(k100.defects.iter().all(|d| d.code != "KEC_PANEL_NG") && k100.check("KEC").unwrap().ratio == 1.0, "100 AHUs: {:?}", k100.check("KEC").map(|i| &i.reason));
        assert!(a100 <= 800.0 && (a101 - 800.41).abs() < 0.01, "{a100} {a101}");
        // trays cut off from their panel fail on TRAY too
        let tray = score(cases.iter().find(|c| c.name == "분전반 삭제").unwrap()).check("TRAY").unwrap().ratio;
        assert!(tray < 1.0, "TRAY {tray}");
        // a window is not a door: doors turned into windows leave as many rooms without
        // a door as doors deleted
        let no_door = |p: &Project| score(&case("", p.clone(), "", W, "")).defects.iter().filter(|d| d.code == "ARCH_ROOM_NO_DOOR").count();
        let gone = no_door(&cases.iter().find(|c| c.name == "문 삭제").unwrap().p);
        let windows = no_door(&edit(&one, &|p| for e in &mut p.elements { if let Kind::Door { host, d, w, h, .. } = e.kind.clone() { e.kind = Kind::Window { host, d, w, h: h.min(1500.0), sill: 900.0 }; } }));
        assert!(gone > 0 && windows == gone, "{windows} != {gone}");
        // a run whose storeys are all empty: BRIEF_MATCH 0
        let up = crate::brief::brief_from_value(&json!({"preset": "office", "level": 1})).unwrap();
        let mut two_levels = one.clone();
        let mut l2 = two_levels.levels[0].clone();
        l2.elev += l2.height;
        two_levels.levels.push(l2);
        let card = score(&Case { name: "", p: two_levels, rb: up, obstacles: vec![], cfg: None, issues: vec![], code: "", sev: W, item: "" });
        let bm = card.check("BRIEF_MATCH").unwrap();
        assert!(bm.ratio == 0.0 && bm.reason.contains("대상 층에 요소 없음"), "{} {}", bm.ratio, bm.reason);
        // the 11 brief conditions, each made to differ on its own
        let brief = |v: serde_json::Value| crate::brief::brief_from_value(&v).unwrap();
        let mut tie = one_rb.clone();
        tie.brief.tie_ins = vec![crate::autoroute::TieInPoint { name: "T1".into(), kind: crate::autoroute::TieInKind::Duct, level: 0, x_mm: -2000.0, y_mm: 8000.0, elev_mm: 3000.0, size_mm: 400.0 }];
        let mut shifted = two.clone();
        shifted.levels[1].elev += 500.0;
        let mut usage = one_rb.clone();
        usage.brief.room_usage = brief(json!({"preset": "ward"})).brief.room_usage;
        let conds: Vec<(&str, Project, ResolvedBrief, DefectSeverity)> = vec![
            ("층수", one.clone(), two_rb.clone(), C),
            ("층고", one.clone(), brief(json!({"preset": "office", "floor_height_mm": 4500})), C),
            ("층 높이 순서와 간격", shifted, two_rb.clone(), C),
            ("외곽", one.clone(), brief(json!({"preset": "office", "width_mm": 30000})), C),
            ("실 수", one.clone(), brief(json!({"preset": "office", "rooms_x": 4})), C),
            ("용도", one.clone(), usage, C),
            ("실 면적", edit(&one, &|p| p.remove(&p.elements.iter().filter(|e| matches!(e.kind, Kind::Room { .. })).map(|e| e.id).step_by(2).collect())), one_rb.clone(), C),
            ("개당 풍량", one.clone(), brief(json!({"preset": "office", "cmh_per_terminal": 700})), W),
            ("포함 계통", edit(&one, &|p| p.remove(&p.elements.iter().filter(|e| matches!(e.kind, Kind::Pipe { sys: PipeSys::Fire, .. })).map(|e| e.id).collect())), one_rb.clone(), C),
            ("남는 층", edit(&one, &|p| {
                let mut up = p.levels[0].clone();
                up.elev += up.height;
                p.levels.push(up);
                p.add(1, Kind::Column { p: p2(1000.0, 1000.0), w: 400.0, d: 400.0, h: p.levels[1].height });
            }), one_rb.clone(), C),
            ("tie-in", one.clone(), tie, C),
        ];
        let mut bad = Vec::new();
        for (name, p, r, sev) in &conds {
            let card = score(&Case { name: "", p: p.clone(), rb: r.clone(), obstacles: vec![], cfg: None, issues: vec![], code: "", sev: *sev, item: "" });
            let bm = card.check("BRIEF_MATCH").unwrap();
            let tag = format!("`{name}`");
            let hit = card.defects.iter().find(|d| d.code == "BRIEF_MISMATCH" && d.message.contains(&tag));
            eprintln!("{name} | {:?} | BRIEF_MATCH {:.3} | {:?}", hit.map(|d| d.severity), bm.ratio, card.verdict);
            if hit.map(|d| d.severity) != Some(*sev) || !(bm.ratio < 1.0) {
                bad.push(format!("{name}: {:?} {:.3} {:?}", hit.map(|d| &d.message), bm.ratio, card.defects.iter().filter(|d| d.code == "BRIEF_MISMATCH").map(|d| d.message.as_str()).collect::<Vec<_>>()));
            }
        }
        assert!(bad.is_empty(), "{}", bad.join("\n"));
        made.insert("BRIEF_MISMATCH");
        // grade bounds
        for (s, g) in [(95.0, "A"), (94.9, "B"), (85.0, "B"), (84.9, "C"), (75.0, "C"), (74.9, "D"), (60.0, "D"), (59.9, "F")] {
            assert_eq!(crate::bimcheck::grade_for(s), g, "{s}");
        }
        // the numbers of tests-6: DUCT_VEL below half, 2F diffusers gone gives AIR_SUPPLY
        // 0.5, a supply of 1.2 MPa gives NFPC 1
        assert!(score(&cases.iter().find(|c| c.code == "DUCT_OVER_LIMIT").unwrap()).check("DUCT_VEL").unwrap().ratio < 0.5);
        let mut c = case("2층 디퓨저 삭제", edit(&two, &|p| p.remove(&p.elements.iter().filter(|e| e.level == 1 && matches!(e.kind, Kind::Terminal { .. })).map(|e| e.id).collect())), "", W, "");
        c.rb = two_rb.clone();
        let air = score(&c).check("AIR_SUPPLY").unwrap().clone();
        assert!((air.ratio - 0.5).abs() < 1e-3, "{} {}", air.ratio, air.reason);
        let mut c = case("급수압 1.2 MPa", one.clone(), "", W, "");
        c.rb.brief.fire_supply_mpa = Some(1.2);
        assert_eq!(score(&c).check("NFPC").unwrap().ratio, 1.0);
        // every code bimcheck.rs makes is in the table, but six made elsewhere or not by
        // an edit: LEVEL_REACH (a warning since 2c 1.1: walls_rising_from_below_are_critical_only_on_a_real_clash,
        // small_rises_near_the_slab_are_one_warning, current_model_keeps_storeys_and_sees_what_reaches_up),
        // ARCH_DOORWAY (example_drawings_have_no_architecture_faults), MEP_OPEN_END and
        // IFC_ROUNDTRIP_* (the model's own export)
        // REF_SLAB_AT_FLOOR (Info): reference_slabs_let_risers_through (2d 4.2)
        let elsewhere = ["REF_SLAB_AT_FLOOR", "LEVEL_REACH", "ARCH_DOORWAY", "MEP_OPEN_END", "IFC_ROUNDTRIP_ERR", "IFC_ROUNDTRIP_MISMATCH"];
        let src = include_str!("bimcheck.rs");
        let mut codes: std::collections::BTreeSet<String> = std::collections::BTreeSet::new();
        let pieces: Vec<&str> = src.split(", DefectSeverity::").collect();
        for w in pieces.iter().take(pieces.len() - 1) {
            let t = w.trim_end();
            if let Some(code) = t.strip_suffix('"').and_then(|t| t.rsplit_once('"')).map(|(_, c)| c) {
                if code.chars().all(|ch| ch.is_ascii_uppercase() || ch.is_ascii_digit() || ch == '_') && code.contains('_') {
                    codes.insert(code.to_string());
                }
            }
        }
        assert!(codes.len() >= 40, "{codes:?}");
        let missing: Vec<&String> = codes.iter().filter(|c| !made.contains(c.as_str()) && !elsewhere.contains(&c.as_str())).collect();
        assert!(missing.is_empty(), "표에 없는 결함 코드: {missing:?}");
    }

    /// 5.3, 5.6, 5.7: left-out systems and sleeves are 해당 없음, nothing to price or no
    /// duct length is not evaluated, and the wording (budget of one level, the panels
    /// calculated, a failed gate says why, the full defect count, no -0.0, numbers that
    /// differ shown apart).
    #[test]
    fn scoring_exclusions_and_wording() {
        use crate::bimcheck::CheckBasis;
        use crate::model::p2;
        // sleeves left out: 해당 없음 with the crossings not marked, also in the reasons
        let mut b = BimProgramBrief::from_preset(BriefPreset::OfficeStandard);
        b.include_sleeves = false;
        let res = run_autonomous_bim_loop(&Project::blank(), &rb(&b), &offline(), None);
        let bwo = res.scorecard.check("BWO").unwrap();
        assert_eq!(bwo.basis, CheckBasis::NotApplicable);
        assert!(bwo.reason.starts_with("벽 관통 ") && bwo.reason.ends_with("곳 표식 없음 (브리프에서 뺌)") && !bwo.reason.starts_with("벽 관통 0곳"), "{}", bwo.reason);
        assert!(res.scorecard.verdict_reasons.contains(&bwo.reason), "{:?}", res.scorecard.verdict_reasons);
        // ducts, pipes and trays all left out: CLASH and BWO too
        let mut none = BimProgramBrief::from_preset(BriefPreset::OfficeStandard);
        none.include_duct = false;
        none.include_pipe = false;
        none.include_tray = false;
        let card = run_autonomous_bim_loop(&Project::blank(), &rb(&none), &offline(), None).scorecard;
        for code in ["CONN", "CLASH", "BWO", "DUCT_VEL", "AIR_SUPPLY", "TRAY", "NFPC", "COVERAGE"] {
            assert_eq!(card.check(code).unwrap().basis, CheckBasis::NotApplicable, "{code}");
        }
        // a spacing given and a wider one built; reference shapes not read
        let mut given = crate::brief::parse_brief_text(r#"{"preset":"office","terminal_spacing_mm":5000}"#).unwrap();
        given.ifc_unreadable = 2;
        let res=run_autonomous_bim_loop(&Project::blank(), &given, &offline(), None);
        let card=&res.scorecard;
        assert!(!card.verdict_reasons.iter().any(|s|s.starts_with("디퓨저 실제 최대 간격 ")));
        let mut changed=res.project.clone();
        let mut keep=true;
        changed.elements.retain(|e|if matches!(e.kind,Kind::Terminal{sys:DuctSys::Supply,..}) {std::mem::take(&mut keep)} else {true});
        let edited=score_with_table(&changed,&BimCheckConfig::default());
        assert_eq!(card.verdict_reasons[0], "참조 IFC에서 못 읽은 요소 2개: 간섭 확인 안 함");
        assert!(edited.verdict_reasons.iter().any(|r| r.starts_with("디퓨저 실제 최대 간격 ") && r.contains("> 준 값 5000 mm")), "{:?}", card.verdict_reasons);
        let plain = run_autonomous_bim_loop(&Project::blank(), &rb(&BimProgramBrief::from_preset(BriefPreset::OfficeStandard)), &offline(), None).scorecard;
        assert!(!plain.verdict_reasons.iter().any(|r| r.starts_with("디퓨저 실제") || r.starts_with("참조 IFC")), "{:?}", plain.verdict_reasons);
        // nothing to price; no duct length to judge
        let mut cfg = BimCheckConfig::default();
        cfg.target_budget_krw = Some(1e8);
        let empty = evaluate_bim_gates(&Project::blank(), &cfg);
        assert_eq!(empty.check("BUDGET").unwrap().basis, CheckBasis::NotEvaluated, "{}", empty.check("BUDGET").unwrap().reason);
        let mut p = Project::blank();
        let d = p.add(0, Kind::Duct { a: p2(0.0, 0.0), b: p2(5000.0, 0.0), w: 400.0, h: 300.0, z: 2800.0, sys: crate::model::DuctSys::Supply });
        p.elements.iter_mut().find(|e| e.id == d).unwrap().note = "TIE_IN:EX ".to_string();
        let c = evaluate_bim_gates(&p, &BimCheckConfig::default());
        let dv = c.check("DUCT_VEL").unwrap();
        assert!(dv.basis == CheckBasis::NotEvaluated && dv.reason.starts_with("평가할 덕트 길이 0"), "{:?} {}", dv.basis, dv.reason);
        // a room with no diffuser: 0.0 CMH, never -0.0 (scoring-10: a duct on the storey)
        let mut p = Project::blank();
        p.add(0, Kind::Room { a: p2(0.0, 0.0), b: p2(6000.0, 6000.0), name: "사무실 1".into(), num: "101".into() });
        p.add(0, Kind::Duct { a: p2(0.0, 1000.0), b: p2(5000.0, 1000.0), w: 400.0, h: 300.0, z: 2800.0, sys: crate::model::DuctSys::Supply });
        let c = evaluate_bim_gates(&p, &BimCheckConfig::default());
        let short = c.defects.iter().find(|d| d.code == "AIR_SUPPLY_SHORT").expect("short");
        assert!(short.message.contains("디퓨저 풍량 0.0 CMH") && !short.message.contains("-0.0"), "{}", short.message);
        // numbers apart: never `98.4 < 목표 98.4`
        assert_eq!(crate::bimcheck::fmt_apart(98.44, 98.36), ("98.44".to_string(), "98.36".to_string()));
        assert_eq!(crate::bimcheck::fmt_apart(97.0, 90.0), ("97.0".to_string(), "90.0".to_string()));
        let one = crate::bimcheck::CheckScore { code: "CLASH".into(), title: String::new(), gate: crate::bimcheck::BimGateId::ClashClearance, weight: 100.0, basis: CheckBasis::Model, ratio: 0.9844, score: 98.44, reason: "x".into() };
        let (v, why) = crate::bimcheck::verdict_for(&[one], &[], Some(98.45));
        assert_eq!(v, Verdict::Fail);
        assert!(why.iter().any(|r| r == "품질 점수 98.44 < 목표 98.45"), "{why:?}");
        // one level added: target level and the building
        let mut three = BimProgramBrief::from_preset(BriefPreset::OfficeStandard);
        three.levels = 3;
        three.budget_krw = Some(2e8);
        let r3 = run_autonomous_bim_loop(&Project::blank(), &rb(&three), &offline(), None);
        let rb3 = rb(&three);
        let cfg3 = check_cfg_for(&rb3, &BimCheckConfig::default());
        let top = evaluate_gates(&GateInput { proj: &r3.project, cfg: &cfg3, obstacles: &[], table: None, levels: Some((2..3).into()), brief: None, issues: &[] });
        let br = &top.check("BUDGET").unwrap().reason;
        assert!(br.starts_with("대상 층 3F 공사비 ") && br.contains("건물 전체 공사비 "), "{br}");
        // panels: more in the model than calculated
        let mut two = res.project.clone();
        let pan = two.elements.iter().find(|e| matches!(e.kind, Kind::Panel { .. })).cloned().unwrap();
        let mut twin = pan.clone();
        twin.id = two.new_id();
        if let Kind::Panel { p, .. } = &mut twin.kind {
            p.x += 2000.0;
        }
        two.elements.push(twin);
        let k = evaluate_bim_gates(&two, &BimCheckConfig::default());
        // W3: every model panel is calculated (was "모델 분전반 2면 중 층별 1면만 계산")
        let kr = &k.check("KEC").unwrap().reason;
        assert!(kr.contains("합격한 분전반 2 / (모델 분전반 + 분전반 없는 부하 층) 2") && kr.contains("가정 콘센트는 분전반마다 1회로") && !kr.contains("1면만"), "{kr}");
        // a failed gate says why; the full defect count stays when the list is cut
        assert!(k.gates.iter().filter(|g| !g.passed).all(|g| g.summary.starts_with("불합격 (")), "{:?}", k.gates.iter().map(|g| &g.summary).collect::<Vec<_>>());
        let mut many = res.project.clone();
        let lights: Vec<crate::model::Element> = many.elements.iter().filter(|e| matches!(e.kind, Kind::Light { .. } | Kind::Sprinkler { .. })).cloned().collect();
        assert!(lights.len() > 50);
        for mut t in lights {
            t.id = many.new_id();
            many.elements.push(t);
        }
        let m = evaluate_bim_gates(&many, &BimCheckConfig::default());
        assert!(m.defect_total > m.defects.len(), "{} {}", m.defect_total, m.defects.len());
        assert!(m.check("ARCH_GEOM").unwrap().reason.contains(&format!("결함 {}건", m.defects.iter().filter(|d| d.check == "ARCH_GEOM").count() + m.defect_total + m.info_count() - m.defects.len())));
    }

    /// 7.6 (tests-10, mcp-10, brief-22, docs-3): exit codes, no folder on an input error,
    /// JSON given where the file goes, all-or-nothing writes and the earlier-files note.
    #[test]
    fn cli_exit_codes_and_all_or_nothing_writes() {
        let dir = std::env::temp_dir().join(format!("planbom-cli-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let run = |name: &str, brief: &str, out: &str| {
            let f = dir.join(name);
            std::fs::write(&f, brief).unwrap();
            run_headless_auto_bim_cli_opts(&f.to_string_lossy(), &dir.join(out).to_string_lossy(), false).expect("cli")
        };
        // 1: a bad key, and no folder
        assert_eq!(run("bad.json", r#"{"widht_mm":30000}"#, "o_bad"), 1);
        assert!(!dir.join("o_bad").exists());
        // 1: the JSON itself as the path
        assert_eq!(run_headless_auto_bim_cli_opts(r#"{"preset":"office"}"#, &dir.join("o_js").to_string_lossy(), false).unwrap(), 1);
        assert!(!dir.join("o_js").exists());
        assert!(read_brief_file(r#" {"preset":"office"}"#).unwrap_err().contains("JSON은 파일로 저장해 경로를 주세요"));
        assert!(read_brief_file("no-such.json").unwrap_err().starts_with("브리프 파일 no-such.json을 읽지 못함"));
        // 3: the default office (conditional); 2: a storey too low for the ducts
        assert_eq!(run("ok.json", "{}", "o"), 3);
        assert_eq!(run("low.json", r#"{"floor_height_mm":3000}"#, "o_low"), 2);
        let out = dir.join("o");
        let report = || std::fs::read_to_string(out.join("bim-verification-report.md")).unwrap();
        assert!(!report().contains("이전 실행 파일"));
        // again into the same folder: all 27 (16 files, 10 COBie sheets, the ZIP) overwritten, none left
        assert_eq!(run("ok.json", "{}", "o"), 3);
        assert!(report().contains("덮어쓴 파일 27개, 이번에 만들지 않은 이전 파일 0개"), "{}", report());
        // a read-only file: nothing is written, the old files stay, exit 1
        let pdf = out.join("drawings.pdf");
        let old_trace = std::fs::read(out.join("agent-trace.jsonl")).unwrap();
        let mut perm = std::fs::metadata(&pdf).unwrap().permissions();
        perm.set_readonly(true);
        std::fs::set_permissions(&pdf, perm.clone()).unwrap();
        assert_eq!(run("budget.json", r#"{"budget_krw":100000000}"#, "o"), 1);
        assert_eq!(std::fs::read(out.join("agent-trace.jsonl")).unwrap(), old_trace, "the old files are left as they were");
        assert!(!report().contains("미달"), "no new report was written");
        assert!(std::fs::read_dir(&out).unwrap().all(|e| !e.unwrap().file_name().to_string_lossy().contains(".planbom-tmp-")), "no temporary file left");
        #[allow(clippy::permissions_set_readonly_false)]
        perm.set_readonly(false);
        std::fs::set_permissions(&pdf, perm).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// cli-2, cli-8, cli-11, cli-12: files are replaced all or nothing. A file held open
    /// with read and write sharing (but not delete) can be written, not renamed, so it is
    /// found before anything changes; a folder where the output folder or a file goes is
    /// named; unlogged temporary files of earlier versions are left in place.
    #[test]
    fn files_are_replaced_all_or_nothing() {
        let dir = std::env::temp_dir().join(format!("planbom-aon-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let new: Vec<(String, Vec<u8>)> = ["a", "b", "c"].iter().map(|n| (n.to_string(), b"new".to_vec())).collect();
        let old = || {
            for n in ["a", "b", "c"] {
                std::fs::write(dir.join(n), b"old").unwrap();
            }
        };
        let read = |n: &str| String::from_utf8(std::fs::read(dir.join(n)).unwrap()).unwrap();
        let count = || std::fs::read_dir(&dir).unwrap().count();
        old();
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            for (held, share) in [("b", 3), ("b", 1), ("a", 3), ("c", 3)] {
                let f = std::fs::OpenOptions::new().read(true).share_mode(share).open(dir.join(held)).unwrap();
                let e = write_files_all_or_nothing(&dir, &new).unwrap_err();
                drop(f);
                assert!(e.contains(&format!("({held})")) && e.contains("납품 파일 3개 모두 이전 그대로 둠"), "{e}");
                assert!(!e.contains("섞여"), "{e}");
                assert_eq!((read("a"), read("b"), read("c")), ("old".into(), "old".into(), "old".into()), "held {held} share {share}");
                assert_eq!(count(), 3, "no temporary file left");
            }
        }
        // a folder where a file goes
        std::fs::remove_file(dir.join("c")).unwrap();
        std::fs::create_dir(dir.join("c")).unwrap();
        let e = write_files_all_or_nothing(&dir, &new).unwrap_err();
        assert!(e.contains("(c)") && e.contains("같은 이름의 폴더가 있음"), "{e}");
        assert_eq!((read("a"), read("b")), ("old".into(), "old".into()));
        assert_eq!(count(), 3);
        std::fs::remove_dir(dir.join("c")).unwrap();
        old();
        // a file where the output folder goes: nothing is written next to it
        let e = write_files_all_or_nothing(&dir.join("a"), &new).unwrap_err();
        assert!(e.starts_with("출력 폴더 자리에 파일") && e.contains("납품 파일 3개를 쓰지 않음"), "{e}");
        assert_eq!(count(), 3);
        // 3.1: what earlier versions left is not in a log, so it is only named, never removed
        std::fs::write(dir.join("a.planbom-tmp-4294967290"), b"x").unwrap();
        std::fs::write(dir.join("b.planbom-old-4294967291"), b"x").unwrap();
        // all are replaced, nothing set aside is left
        let w = write_files_all_or_nothing(&dir, &new).unwrap();
        assert_eq!(w.files.len(), 3);
        assert_eq!(w.notes, vec!["전 판이 남긴 임시 파일 2개(a.planbom-tmp-4294967290, b.planbom-old-4294967291)는 건드리지 않음".to_string()]);
        assert_eq!((read("a"), read("b"), read("c")), ("new".into(), "new".into(), "new".into()));
        assert_eq!(count(), 5);
        assert_eq!(read("b.planbom-old-4294967291"), "x");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// 0.6, 3.1 (files-0, files-3): a write stopped after any one step, then the next run.
    /// The next run first puts the old files back (or, once every new file was in, deletes
    /// the old ones), says how many, and then the folder holds all old or all new files;
    /// files not in the log are never touched. A held log means another run is writing:
    /// nothing changes. Two runs at once never mix their files.
    #[test]
    fn stopped_user_files_are_preserved() {
        let d = std::env::temp_dir().join(format!("planbom-stopped-{}",std::process::id()));
        let names=["model.ifc","model.planbom","issues.bcfzip"];
        let files=names.iter().map(|n|(n.to_string(),b"new".to_vec())).collect::<Vec<_>>();
        let mut bad=Vec::new();
        for k in 1..=12 {
            for action in 0..4 {
                let dir=d.join(format!("{k}-{action}"));
                std::fs::create_dir_all(&dir).unwrap();
                for n in &names[..2] {std::fs::write(dir.join(n),"old").unwrap();}
                STOP_WRITE_AT.with(|s|s.set(Some(k)));
                assert!(write_files_all_or_nothing(&dir,&files).is_err());
                STOP_WRITE_AT.with(|s|s.set(None));
                let target=dir.join(if action==1 {names[2]} else {names[0]});
                std::fs::write(&target,b"usr").unwrap();
                let mut perm=target.metadata().unwrap().permissions();
                if action==2 {
                    perm.set_readonly(true);
                    std::fs::set_permissions(&target,perm).unwrap();
                }
                #[cfg(windows)]
                let held=if action==3 {
                    use std::os::windows::fs::OpenOptionsExt;
                    Some(std::fs::OpenOptions::new().read(true).share_mode(0).open(&target).unwrap())
                } else {None};
                // Force a stop after recovery alone.
                std::fs::create_dir(dir.join("views")).unwrap();
                let mut next=files.clone();
                next.push(("views".into(),vec![]));
                let err=write_files_all_or_nothing(&dir,&next).unwrap_err();
                #[cfg(windows)]
                drop(held);
                if std::fs::read(&target).unwrap_or_default()!=b"usr" {bad.push((k,action,err));}
                if action==2 && target.exists() {
                    let mut perm=target.metadata().unwrap().permissions();
                    perm.set_readonly(false);
                    std::fs::set_permissions(&target,perm).unwrap();
                }
            }
        }
        std::fs::remove_dir_all(d).unwrap();
        assert!(bad.is_empty(),"{bad:?}");
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn write_log_rejects_foreign_names() {
        let d=std::env::temp_dir().join(format!("planbom-foreign-{}",std::process::id()));
        let dir=d.join("out");
        std::fs::create_dir_all(&dir).unwrap();
        let outside=d.join("outside.txt");
        for (name,tmp,old) in [("../outside.txt","x.tmp",None),(outside.to_str().unwrap(),"x.tmp",None),("model.ifc","../outside.txt",None),("model.ifc","model.ifc.planbom-tmp",Some("../outside.txt")),("../other/model.planbom","x.tmp",Some("model.ifc")),("mine.txt","mine.txt.planbom-tmp",None)] {
            std::fs::write(&outside,"safe").unwrap();
            std::fs::write(dir.join("mine.txt"),"safe").unwrap();
            let log=serde_json::json!({"done":old.is_some(),"files":[{"name":name,"tmp":tmp,"old":old}]}).to_string();
            std::fs::write(dir.join(WRITE_LOG),&log).unwrap();
            assert!(write_files_all_or_nothing(&dir,&[("model.ifc".into(),vec![1])]).is_err(),"{log}");
            assert_eq!(std::fs::read_to_string(dir.join(WRITE_LOG)).unwrap(),log);
            assert_eq!(std::fs::read_to_string(&outside).unwrap(),"safe");
            assert_eq!(std::fs::read_to_string(dir.join("mine.txt")).unwrap(),"safe");
        }
        std::fs::remove_dir_all(d).unwrap();
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_write_stopped_at_any_step_is_put_back() {
        let dir = std::env::temp_dir().join(format!("planbom-s2f-stop-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let files = |tag: &str, names: &[&str]| -> Vec<(String, Vec<u8>)> { names.iter().map(|n| (n.to_string(), tag.as_bytes().to_vec())).collect() };
        let foreign = [("model.ifc.planbom-tmp", "mine"), ("issues.bcfzip.planbom-old-77", "mine"), ("note.txt", "mine")];
        let reset = || {
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            for n in ["model.ifc", "model.planbom"] {
                std::fs::write(dir.join(n), b"old").unwrap();
            }
            for (n, b) in foreign {
                std::fs::write(dir.join(n), b).unwrap();
            }
        };
        let state = || -> Vec<(String, String)> {
            let mut v: Vec<(String, String)> = std::fs::read_dir(&dir).unwrap().flatten().filter(|e| e.path().is_file()).map(|e| (e.file_name().to_string_lossy().to_string(), std::fs::read_to_string(e.path()).unwrap())).collect();
            v.sort();
            v
        };
        let with = |own: &[(&str, &str)]| -> Vec<(String, String)> {
            let mut v: Vec<(String, String)> = own.iter().chain(foreign.iter()).map(|(a, b)| (a.to_string(), b.to_string())).collect();
            v.sort();
            v
        };
        let all_old = with(&[("model.ifc", "old"), ("model.planbom", "old")]);
        let all_new = with(&[("model.ifc", "new"), ("model.planbom", "new"), ("issues.bcfzip", "new")]);
        let stop = |k: Option<usize>| STOP_WRITE_AT.with(|s| s.set(k));
        // the steps: log, 3 waiting files, a aside and in, b aside and in, c in, done, 2 deletes
        let mut rows = Vec::new();
        for k in 1..=13 {
            reset();
            stop(Some(k));
            let first = write_files_all_or_nothing(&dir, &files("new", &["model.ifc", "model.planbom", "issues.bcfzip"]));
            stop(None);
            if k == 13 {
                assert!(first.is_ok(), "12 steps in all: {first:?}");
                assert_eq!(state(), all_new);
                break;
            }
            let leftover = "전 판이 남긴 임시 파일 1개(issues.bcfzip.planbom-old-77)는 건드리지 않음";
            assert_eq!(first.unwrap_err(), format!("시험: 쓰기 {k}단계에서 멈춤. 그 전에: {leftover}"));
            assert!(dir.join(WRITE_LOG).exists(), "step {k}: the log is left");
            // the next run cannot write (a folder where d goes): after the play-back only
            std::fs::create_dir(dir.join("d")).unwrap();
            let e = write_files_all_or_nothing(&dir, &files("next", &["model.ifc", "model.planbom", "issues.bcfzip", "d"])).unwrap_err();
            std::fs::remove_dir(dir.join("d")).unwrap();
            let (want, said) = match k {
                1..=4 => (&all_old, "옛 파일 0개를 제자리로 되돌림".to_string()),
                5..=6 => (&all_old, "옛 파일 1개를 제자리로 되돌림".to_string()),
                7..=9 => (&all_old, "옛 파일 2개를 제자리로 되돌림".to_string()),
                _ => (&all_new, format!("남은 옛 파일 {}개를 지움", 12 - k)),
            };
            assert_eq!(&state(), want, "step {k}: {e}");
            assert!(e.contains("(d): 같은 이름의 폴더가 있음") && e.contains(&said), "step {k}: {e}");
            assert!(!dir.join(WRITE_LOG).exists());
            // and a run that can: all new
            let w = write_files_all_or_nothing(&dir, &files("next", &["model.ifc", "model.planbom", "issues.bcfzip"])).unwrap();
            assert_eq!(w.notes, vec![leftover.to_string()]);
            assert_eq!(state(), with(&[("model.ifc", "next"), ("model.planbom", "next"), ("issues.bcfzip", "next")]), "step {k}");
            rows.push(format!("{k}: {}", if want == &all_old { "old" } else { "new" }));
        }
        assert_eq!(rows.len(), 12);
        let batch = files("new", &["model.ifc","model.planbom","issues.bcfzip"]);
        for k in 1..=12 {
            reset();
            FAIL_WRITE_AT.with(|s|s.set(Some(k)));
            let result = write_files_all_or_nothing(&dir,&batch);
            FAIL_WRITE_AT.with(|s|s.set(None));
            if k <= 10 {
                assert!(result.is_err(),"{k}");
                assert_eq!(state(),all_old,"{k}");
            } else {
                assert!(result.unwrap().notes.iter().any(|s|s.contains("옛 파일")));
                assert!(dir.join(WRITE_LOG).exists());
                write_files_all_or_nothing(&dir,&batch).unwrap();
                assert_eq!(state(),all_new);
            }
        }
        for (name,_) in &batch {
            reset();
            stop(Some(9));
            assert!(write_files_all_or_nothing(&dir,&batch).is_err());
            stop(None);
            STOP_RECOVERY_AT.with(|s|*s.borrow_mut()=Some(name.clone()));
            assert!(write_files_all_or_nothing(&dir,&batch).is_err());
            STOP_RECOVERY_AT.with(|s|*s.borrow_mut()=None);
            std::fs::create_dir(dir.join("d")).unwrap();
            assert!(write_files_all_or_nothing(&dir,&files("next",&["d"])).is_err());
            assert_eq!(state(),all_old);
        }
        for content in ["","{"] {
            reset();
            std::fs::write(dir.join(WRITE_LOG),content).unwrap();
            let err = write_files_all_or_nothing(&dir,&batch).unwrap_err();
            assert!(err.contains("model.ifc.planbom-tmp") && err.contains("옛 파일을 확인한 뒤 이 기록을 지우고 다시 실행하세요"),"{err}");
        }
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            reset();
            stop(Some(6));
            assert!(write_files_all_or_nothing(&dir,&batch).is_err());
            stop(None);
            let old=dir.join("model.ifc.planbom-old");
            let held=std::fs::OpenOptions::new().read(true).share_mode(0).open(&old).unwrap();
            let err=write_files_all_or_nothing(&dir,&batch).unwrap_err();
            assert!(err.contains("되돌리지 못한 파일 1개(model.ifc") && err.contains("model.ifc.planbom-old"),"{err}");
            assert!(dir.join(WRITE_LOG).exists() && old.exists());
            drop(held);
            write_files_all_or_nothing(&dir,&batch).unwrap();
            assert_eq!(state(),all_new);
        }
        // a log another run holds: nothing changes
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            reset();
            let held = std::fs::OpenOptions::new().read(true).write(true).create(true).truncate(false).share_mode(0).open(dir.join(WRITE_LOG)).unwrap();
            let e = write_files_all_or_nothing(&dir, &files("new", &["model.ifc", "model.planbom", "issues.bcfzip"])).unwrap_err();
            drop(held);
            assert!(e.starts_with("다른 실행이 이 폴더에 쓰는 중"), "{e}");
            let mut want = all_old.clone();
            want.push((WRITE_LOG.to_string(), String::new()));
            want.sort();
            assert_eq!(state(), want);
        }
        // two runs at once: one writes, the other is refused or writes after it; never mixed
        for _ in 0..20 {
            reset();
            let (d1, d2) = (dir.clone(), dir.clone());
            let t1 = std::thread::spawn(move || write_files_all_or_nothing(&d1, &[("model.ifc".to_string(), b"one".to_vec()), ("model.planbom".to_string(), b"one".to_vec())]));
            let t2 = std::thread::spawn(move || write_files_all_or_nothing(&d2, &[("model.ifc".to_string(), b"two".to_vec()), ("model.planbom".to_string(), b"two".to_vec())]));
            for r in [t1.join().unwrap(), t2.join().unwrap()] {
                if let Err(e) = r {
                    assert!(e.starts_with("다른 실행이 이 폴더에 쓰는 중"), "{e}");
                }
            }
            let st = state();
            let a = &st.iter().find(|(n, _)| n == "model.ifc").unwrap().1;
            let b = &st.iter().find(|(n, _)| n == "model.planbom").unwrap().1;
            assert_eq!(a, b, "{st:?}");
            assert!(a == "one" || a == "two");
            assert_eq!(st.len(), 5, "{st:?}");
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// cli-7: the checked assertions on stacking, reaching elements, cancelling and the
    /// studio (numbers as the review gave them).
    #[test]
    fn stacking_reach_cancel_and_studio_values() {
        // push_level stacks on the highest storey, views Mech, Arch, Coord
        let mut p = storeys(&[("A", 10_000.0, 4_000.0), ("B", 0.0, 4_000.0)]);
        let views = p.views.len();
        let i = p.push_level("C".into(), 4_000.0);
        assert_eq!(p.levels[i].elev, 14_000.0);
        let disc: Vec<_> = p.views[views..].iter().map(|v| v.disc).collect();
        assert_eq!(disc, vec![crate::model::Discipline::Mech, crate::model::Discipline::Arch, crate::model::Discipline::Coord]);
        // ensure_level keeps the height asked for
        let mut p = Project::blank();
        ensure_level(&mut p, 3, 3_300.0);
        assert_eq!(p.levels[2].height, 3_300.0);
        assert_eq!(p.levels[3].elev, 11_300.0);
        // prepare_levels checks every target storey
        let mut p = storeys(&[("L1", 0.0, 4_000.0), ("L2", 4_000.0, 4_000.0), ("L3", 8_000.0, 4_500.0)]);
        let e = prepare_levels(&mut p, 1, 2, 4_000.0, false).unwrap_err();
        assert!(e.contains("L3 층고 4500"), "{e}");
        // a column of 2층 rising into 3층; a pipe of 4층 hanging into 3층
        let mut p = storeys(&[("1층", 0.0, 4_000.0), ("2층", 4_000.0, 4_000.0), ("3층", 8_000.0, 4_000.0), ("4층", 12_000.0, 4_000.0)]);
        let col = p.add(1, Kind::Column { p: p2(5_000.0, 5_000.0), w: 400.0, d: 400.0, h: 4_500.0 });
        let r = reaching_elements(&p, &(2..3).into());
        assert_eq!(r.len(), 1);
        assert_eq!((r[0].id, r[0].z), (col, (4_000.0, 8_500.0)));
        let mut p = storeys(&[("1층", 0.0, 4_000.0), ("2층", 4_000.0, 4_000.0), ("3층", 8_000.0, 4_000.0), ("4층", 12_000.0, 4_000.0)]);
        p.add(3, Kind::Pipe { a: p2(1_000.0, 1_000.0), b: p2(9_000.0, 1_000.0), dia: 100.0, z: -500.0, sys: crate::model::PipeSys::ColdWater });
        assert_eq!(reaching_elements(&p, &(1..3).into()).len(), 1);
        // a tall column far outside the plan is not an element reaching in
        let mut p = two_storeys(3_900.0);
        p.add(0, Kind::Column { p: p2(90_000.0, 90_000.0), w: 400.0, d: 400.0, h: 7_800.0 });
        let res = office_on(&p, 1, 3_900.0);
        assert!(!res.scorecard.defects.iter().any(|d| d.code == "LEVEL_REACH" || d.message.contains("이어져")), "{:?}", res.scorecard.defects.iter().map(|d| &d.message).collect::<Vec<_>>());
        // cancelled between storeys: the outcome says so
        let mut b = BimProgramBrief::from_preset(BriefPreset::OfficeStandard);
        b.levels = 3;
        let calls = std::cell::Cell::new(0);
        let cancelled = || {
            calls.set(calls.get() + 1);
            calls.get() >= 2
        };
        let mut proj = Project::blank();
        let out = run_offline_rule_pipeline(&mut proj, &rb(&b), &BimCheckConfig::default(), &mut Vec::new(), &mut Vec::new(), &cancelled);
        assert!(out.cancelled, "cancelled");
        // the project name goes into a new model
        let mut b = BimProgramBrief::from_preset(BriefPreset::OfficeStandard);
        b.project_name = "가나 사옥".into();
        let res = run_autonomous_bim_loop(&Project::blank(), &rb(&b), &offline(), None);
        assert_eq!(res.project.name, "가나 사옥");
        // verdict labels
        use crate::bimcheck::Verdict as V;
        assert_eq!([V::Pass, V::Conditional, V::Incomplete, V::NotEvaluated, V::Fail].map(|v| v.ui_label()), ["합격", "조건부", "미완", "평가 안 됨", "미달"]);
    }

    /// cli-7 (studio-2, studio-14): a base=new run keeps the model it started from; a
    /// changed brief clears the reference problems; a failed result has no extras; a
    /// 30-storey run cancelled after 60 ms ends as cancelled.
    #[test]
    fn studio_keeps_its_start_and_cancels() {
        let wait = |ui: &mut AutoBimUi| {
            let t0 = std::time::Instant::now();
            while ui.running {
                ui.poll();
                std::thread::sleep(std::time::Duration::from_millis(5));
                assert!(t0.elapsed().as_secs() < 300, "hangs");
            }
        };
        let ctx = egui::Context::default();
        let mut ui = AutoBimUi::default();
        ui.offline_mode = true;
        let mut cur = Project::blank();
        cur.name = "열린 모델".into();
        ui.rb.base = Some(crate::brief::BriefBase::New);
        ui.start_run(&ctx, &cur, None);
        wait(&mut ui);
        assert_eq!(ui.result_start.as_ref().and_then(|s| s.start.as_ref()).map(|p| p.name.as_str()), Some("열린 모델"));
        // a missing file, then the width changed: the problem is gone
        ui.rb.brief.underlay_path = Some("no-such-file-planbom.dxf".into());
        ui.start_run(&ctx, &cur, None);
        assert!(!ui.ref_problems.is_empty());
        ui.rb.brief.underlay_path = None;
        ui.rb.brief.width_mm += 100.0;
        let _ = ui.problems();
        assert!(ui.ref_problems.is_empty(), "{:?}", ui.ref_problems);
        // a failed result drops the extras of the one before
        assert!(ui.extras.is_some());
        let mut failed = ui.result.clone().unwrap();
        failed.built = false;
        ui.running = true;
        ui.take_result(failed);
        assert!(ui.extras.is_none());
        // 30 storeys, cancelled after 60 ms
        ui.rb.brief.levels = 30;
        ui.start_run(&ctx, &cur, None);
        std::thread::sleep(std::time::Duration::from_millis(60));
        ui.cancel.as_ref().expect("running").cancel();
        wait(&mut ui);
        assert_eq!(ui.stage, AutoBimStage::Cancelled);
        assert!(ui.run_screen.is_none());
        assert!(ui.status_msg.starts_with("취소됨: "), "{}", ui.status_msg);
        // the run itself: cancelled, and its reason says so
        let mut b = BimProgramBrief::from_preset(BriefPreset::OfficeStandard);
        b.levels = 30;
        let c = crate::aicli::CliCancelHandle::new();
        let c2 = c.clone();
        let stop = std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(60));
            c2.cancel();
        });
        let res = run_autonomous_bim_loop(&Project::blank(), &rb(&b), &offline(), Some(&c));
        stop.join().unwrap();
        assert_eq!(res.stage, AutoBimStage::Cancelled);
        assert!(res.scorecard.verdict_reasons[0].starts_with("취소됨: "), "{:?}", res.scorecard.verdict_reasons);
    }

    /// cli-8: file names, the preset budget and which keys drop it.
    #[test]
    fn file_names_and_preset_budget() {
        assert_eq!(file_safe(" A/B:C*?\"<>|\n "), "A_B_C______");
        assert_eq!(file_safe("   "), "project");
        let budget = |j: &str| crate::brief::parse_brief_bytes(j.as_bytes()).unwrap().brief.budget_krw;
        assert!(budget(r#"{"preset":"office"}"#).is_some());
        for j in [
            r#"{"preset":"office","width_mm":24100}"#,
            r#"{"preset":"office","include_pipe":false}"#,
            r#"{"preset":"office","include_tray":false}"#,
            r#"{"preset":"office","include_sleeves":false}"#,
            r#"{"preset":"office","ref_obstacles":[[[0, 0, 2500], [1000, 1000, 3000]]]}"#,
            r#"{"preset":"office","ref_ifc_path":"x.ifc"}"#,
        ] {
            assert_eq!(budget(j), None, "{j}");
        }
        assert!(budget(r#"{"preset":"office","underlay_path":"x.dxf"}"#).is_some());
    }

    /// 2c 4.1, 4.4, 4.5: the studio compares with the brief it ran (before the reference
    /// IFC added boxes) and with the result's start model; the preset budget is worked
    /// out from the values now, as the CLI does; integer fields refuse what the CLI refuses.
    #[test]
    fn studio_compares_with_what_it_ran() {
        let cli = |j: &str| crate::brief::parse_brief_bytes(j.as_bytes()).unwrap();
        let budget_notes = |r: &ResolvedBrief| r.notes.iter().filter(|n| n.contains("예산")).cloned().collect::<Vec<_>>();
        // typed one character at a time: 3, 36, 360, 3600, 36000
        let mut typed = cli(r#"{"preset":"office"}"#);
        for w in [3.0, 36.0, 360.0, 3_600.0, 36_000.0] {
            typed.brief.width_mm = w;
            typed.explicit.insert("width_mm".into());
        }
        let ran = crate::brief::with_preset_budget(&typed);
        let want = cli(r#"{"preset":"office","width_mm":36000}"#);
        assert_eq!(ran.brief, want.brief);
        assert_eq!(budget_notes(&ran), budget_notes(&want));
        assert!(budget_notes(&ran)[0].contains("width_mm 24000 -> 36000"), "{:?}", ran.notes);
        // and back to 24000: the preset budget again, no note
        typed.brief.width_mm = 24_000.0;
        let ran = crate::brief::with_preset_budget(&typed);
        let want = cli(r#"{"preset":"office","width_mm":24000}"#);
        assert_eq!(ran.brief, want.brief);
        assert_eq!(ran.brief.budget_krw, Some(250_000_000.0));
        assert!(budget_notes(&ran).is_empty(), "{:?}", ran.notes);
        // a budget given directly stays
        let mut given = cli(r#"{"preset":"office","budget_krw":1e8}"#);
        given.brief.width_mm = 36_000.0;
        assert_eq!(crate::brief::with_preset_budget(&given).brief.budget_krw, Some(1e8));
        // integer fields: the CLI's message, the value kept
        for (k, v) in [("rooms_x", "2.5"), ("levels", "2.6"), ("rooms_x", "-3")] {
            let m = crate::brief::int_field_problem(k, v).expect("refused");
            let e = crate::brief::parse_brief_bytes(format!(r#"{{"preset":"office","{k}":{v}}}"#).as_bytes()).unwrap_err();
            assert!(e.problems.contains(&m), "{m} / {:?}", e.problems);
        }
        assert_eq!(crate::brief::int_field_problem("rooms_x", "3"), None);
        // the studio: a reference IFC run with nothing changed is not "different"
        let wait = |ui: &mut AutoBimUi| {
            let t0 = std::time::Instant::now();
            while ui.running {
                ui.poll();
                std::thread::sleep(std::time::Duration::from_millis(5));
                assert!(t0.elapsed().as_secs() < 300, "hangs");
            }
        };
        let dir = std::env::temp_dir().join(format!("planbom-2d-ifc-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let made = run_autonomous_bim_loop(&Project::blank(), &rb(&BimProgramBrief::from_preset(BriefPreset::OfficeStandard)), &offline(), None);
        let ifc = build_run_package(&made).files.into_iter().find(|f| f.0 == "model.ifc").unwrap().1;
        std::fs::write(dir.join("ref.ifc"), ifc).unwrap();
        let ctx = egui::Context::default();
        let mut ui = AutoBimUi::default();
        ui.offline_mode = true;
        ui.rb.brief.ref_ifc_path = Some(dir.join("ref.ifc").to_string_lossy().to_string());
        ui.start_run(&ctx, &Project::blank(), None);
        wait(&mut ui);
        std::fs::remove_dir_all(&dir).unwrap();
        assert!(ui.result.as_ref().is_some_and(|r| r.brief.ifc_boxes > 0), "the IFC added boxes");
        assert!(!ui.result_differs(), "nothing changed");
        ui.rb.brief.width_mm += 100.0;
        assert!(ui.result_differs(), "the width changed");
        ui.rb.brief.width_mm -= 100.0;
        // the start model: a new-model result, then the radio set to current
        ui.rb.base = Some(crate::brief::BriefBase::Current);
        assert!(ui.result_differs(), "the start model changed");
        assert!(ui.result_start.as_ref().is_some_and(|s| !s.on_current));
    }

    /// 2c answer: AHU and panel names use the storey's number as the rooms do, and are
    /// never the same twice.
    #[test]
    fn equipment_is_named_by_storey_number() {
        let mut p = storeys(&[("지하1층", -3_900.0, 3_900.0), ("1층", 0.0, 3_900.0), ("2층", 3_900.0, 3_900.0)]);
        assert_eq!(storey_equip_name(&p, 0, "AHU"), ("AHU-LB101".to_string(), "AHU-B101".to_string()));
        assert_eq!(storey_equip_name(&p, 2, "EP").0, "EP-L201");
        p.add(2, Kind::Panel { p: p2(0.0, 0.0), w: 250.0, d: 600.0, h: 1800.0, rot: 0.0, name: "EP-L201".into() });
        assert_eq!(storey_equip_name(&p, 2, "EP").0, "EP-L202", "a second storey numbered 2");
        // a three-storey office: one name per storey, all different
        let mut b = BimProgramBrief::from_preset(BriefPreset::OfficeStandard);
        b.levels = 3;
        let res = run_autonomous_bim_loop(&Project::blank(), &rb(&b), &offline(), None);
        let mut names: Vec<String> = res.project.elements.iter().filter_map(|e| match &e.kind {
            Kind::Equip { name, et: EquipType::Ahu, .. } | Kind::Panel { name, .. } => Some(name.clone()),
            _ => None,
        }).collect();
        let n = names.len();
        names.sort();
        names.dedup();
        assert_eq!(names.len(), n, "{names:?}");
        assert_eq!(names, ["AHU-101", "AHU-201", "AHU-301", "EP-101", "EP-201", "EP-301"]);
        // two storeys both numbered 2 (by name), zone 1 each
        let mut p = storeys(&[("1층", 0.0, 3_900.0), ("2층", 3_900.0, 3_900.0)]);
        assert_eq!(crate::floorplan::equip_name(&p, 1, "AHU", 1), "AHU-201");
        p.add(1, Kind::Equip { p: p2(0.0, 0.0), w: 1.0, d: 1.0, h: 1.0, rot: 0.0, et: EquipType::Ahu, name: "AHU-201".into() });
        p.levels.push(crate::model::Level { name: "2층".into(), elev: 7_800.0, height: 3_900.0 });
        // 2e 1.2: the second storey numbered 2 takes its order (`2-2`), so its names and
        // room numbers are its own
        assert_eq!(crate::floorplan::equip_name(&p, 2, "AHU", 1), "AHU-2-201");
    }

    /// Runs one after another on the model each leaves (`base=current` from the second),
    /// as the MCP tool and the studio chain them; `DEL n` removes what storey n holds.
    fn chain(steps: &[&str]) -> (Project, RunRecord) {
        let mut p = Project::blank();
        let mut rec: Option<RunRecord> = None;
        for s in steps {
            if let Some(n) = s.strip_prefix("DEL ") {
                let l: usize = n.parse().unwrap();
                p.elements.retain(|e| e.level != l);
                continue;
            }
            let mut r = crate::brief::parse_brief_bytes(s.as_bytes()).unwrap();
            if rec.is_some() {
                r.base = Some(crate::brief::BriefBase::Current);
            }
            let res = run_autonomous_bim_loop(&p, &r, &offline(), None);
            assert!(res.built, "{s}: {:?}", res.issues);
            let next = RunRecord::of(&res, None, &BimCheckConfig::default()).finish();
            p = res.project;
            rec = Some(next);
        }
        (p, rec.unwrap())
    }


    #[test]
    fn table_log_issues_follow_only_live_rows() {
        let (mut p,r)=chain(&[r#"{"levels":3,"budget_krw":900000000}"#,"DEL 1",r#"{"level":1}"#]);
        let t=&mut p.run_table;
        assert_eq!(t.building.budgets.len(),1);
        assert_eq!(t.building.budgets[0].levels,[0,1,2]);
        let problem=|l,msg:&str|PipelineIssue::new("probe",l,msg.to_string(),true);
        t.log[0].issues=vec![problem(Some(0),"a"),problem(Some(1),"b"),problem(Some(2),"c"),problem(None,"all")];
        t.log[1].issues=vec![problem(Some(1),"d"),problem(None,"last")];
        let listed=|t:&crate::runtable::RunTable|t.live_issues().into_iter().map(|i|(i.message,i.level)).collect::<Vec<_>>();
        assert_eq!(listed(t),[("a".into(),Some(0)),("c".into(),Some(2)),("all".into(),None),("d".into(),Some(1)),("last".into(),None)]);
        t.log[0].extra=Some(vec![0,2]);
        t.without_level(1);
        assert_eq!(t.log[0].storeys,[0,1]);
        assert_eq!(t.log[0].extra,Some(vec![0,1]));
        assert_eq!(listed(t),[("a".into(),Some(0)),("c".into(),Some(1)),("all".into(),None)]);
        assert_eq!(t.building.budgets[0].levels,[0,1]);
        assert!(r.summary.contains(&r.scorecard.headline()),"{} / {}",r.summary,r.scorecard.headline());
        let (p,r)=chain(&[r#"{"level":1,"budget_krw":200000000}"#,r#"{"level":0}"#,r#"{"level":2}"#]);
        let md=report_text(&package_current(&p,None,Some(&r),""));
        let rows=md.split("층마다 쓴 실행의 값").nth(1).unwrap().split("건물 전체에 쓴 값").next().unwrap();
        let offsets=["1F","2F","3F"].map(|l|rows.find(&format!("| {l} |")).unwrap_or_else(||panic!("{rows}")));
        assert!(offsets.windows(2).all(|v|v[0]<v[1]));
        assert!(md.contains("200000000") && md.contains("프리셋 값"));
        assert_eq!(p.run_table.groups().len(),3);
    }

    #[test]
    fn count_each_blocked_riser_and_fixture() {
        let (_,r)=chain(&[r#"{"levels":3,"ref_obstacles":[[[600,5900,7600],[1700,6700,7750]]]}"#]);
        assert_eq!(crit_on(&r.scorecard,"RISER_BLOCKED",Some(1)),3);
        let j=r#"{"levels":3,"ref_obstacles":[[[600,5900,3700],[1700,6700,3850]]]}"#;
        let (p,r)=chain(&[j,"DEL 1",r#"{"level":1}"#]);
        assert_eq!(p.run_table.building.ref_boxes.len(),1);
        let hits=r.scorecard.defects.iter().filter(|d|d.level==0 && d.code=="RISER_BLOCKED" && d.message.contains("층간 자리")).count();
        assert_eq!(hits,3);
        let (p,_) = chain(&[r#"{"preset":"office","levels":2,"corridor_mm":1200}"#]);
        let mut p=p;
        p.elements.retain(|e| e.level != 0);
        p.remove_level(0);
        assert_eq!(p.run_table.rows.len(),1);
        assert_eq!(p.run_table.row(0).unwrap().empty_cells.len(),5);
        let c=score_with_table(&p,&BimCheckConfig::default());
        assert_eq!(c.defects.iter().find(|d| d.code=="FIXTURE_NO_ROOM").unwrap().measured,"5개");
    }

    #[test]
    fn retained_boxes_and_omitted_systems() {
        let j=r#"{"levels":3,"ref_obstacles":[[[0,7000,2500],[24000,9000,11900]]]}"#;
        let (p,r)=chain(&[j,"DEL 1",r#"{"level":1}"#]);
        assert_eq!(p.run_table.building.ref_boxes.len(),1);
        // The list is capped globally. Isolate each floor before counting.
        for l in 0..3 {
            let mut only=p.clone();
            only.elements.retain(|e|e.level==l);
            let c=r.card_for(&only);
            assert!(c.defects.iter().any(|d|d.level==l&&d.code=="REF_CLASH"),"{l} {:?}",c.check("CLASH"));
        }
        let (p,_)=chain(&[j,"DEL 1",r#"{"level":1,"ref_obstacles":[]}"#]);
        assert!(p.run_table.building.ref_boxes.is_empty());
        let (p,r)=chain(&[r#"{"include_duct":false,"include_tray":false,"include_pipe":false}"#,r#"{"level":1}"#]);
        let q=crate::planscript::preview_script(&p,0,"PIPE from=(31000,0) to=(40000,0) dn=25 sys=hws note=\"Q=500LPM\"\nTRAY from=(32000,1000) to=(40000,1000)\nSPRINKLER pos=(38000,5000)").proj;
        assert_eq!(q.elements.len(),p.elements.len()+3);
        let c=r.card_for(&q);
        assert_eq!(c.check("TRAY").unwrap().ratio,r.scorecard.check("TRAY").unwrap().ratio);
        assert!(c.defects.iter().any(|d|d.code=="PIPE_HYDRONIC_OVER" && d.level==0));
        assert!(!c.defects.iter().any(|d| d.code=="MEP_UNSERVED" && d.level==0));
    }

    #[test]
    fn no_source_and_duct_height_have_a_reason() {
        let (mut p,_)=chain(&["{}"]);
        p.elements.clear();
        p=crate::planscript::preview_script(&p,0,"RISER at=(0,0) kind=DUCT to=0").proj;
        let c=score_with_table(&p,&BimCheckConfig::default());
        assert_eq!(crit_on(&c,"MEP_NO_SOURCE",Some(0)),1,"{:?}",c.defects);
        p.run_table.log[0].issues.push(PipelineIssue::new("ducts",Some(0),"덕트 높이 시험".into(),true).kind(crate::bimcheck::IssueKind::DuctHeight));
        let c=score_with_table(&p,&BimCheckConfig::default());
        assert!(c.verdict_reasons.iter().any(|s|s.contains("덕트 높이")),"{:?}",c.verdict_reasons);
    }

    #[test]
    fn multiple_tie_ins_and_actual_storey_spacing() {
        let two=r#"{"preset":"office","tie_ins":[{"name":"P","kind":"Pipe","level":0,"x_mm":-1500,"y_mm":8000,"elev_mm":2800,"size_mm":100},{"name":"D","kind":"Duct","level":0,"x_mm":27000,"y_mm":8000,"elev_mm":3300,"size_mm":100}]}"#;
        let (both,r)=chain(&[two]);
        let reason=&r.scorecard.check("BRIEF_MATCH").unwrap().reason;
        assert!(reason.contains("12/12"),"{reason}");
        for (name,z) in [("P",2800.0),("D",3300.0)] {
            let tag = format!("TIE_IN:{name} ");
            assert!(both.elements.iter().any(|e|e.note.starts_with(&tag) &&
                matches!(e.kind,Kind::Pipe{z:v,..}|Kind::Duct{z:v,..} if (v-z).abs()<=150.0)));
            let mut q=both.clone();
            q.elements.retain(|e|!e.note.starts_with(&tag));
            let c=score_with_table(&q,&Default::default());
            let item=c.check("BRIEF_MATCH").unwrap();
            assert!((item.ratio-11.0/12.0).abs()<0.0001 && item.reason.contains("11/12") && item.reason.contains(&format!("{name} 없음")),"{}",item.reason);
            assert_eq!(crit_on(&c,"BRIEF_MISMATCH",Some(0)),1);
        }
        let a=r#"{"preset":"office","terminal_spacing_mm":2500}"#;
        let (p,_)=chain(&[a]);
        let (q,_)=chain(&[a,r#"{"level":1,"cmh_per_terminal":900}"#]);
        let first=|p:&Project|crate::bimcheck::max_diffuser_spacing(p,Some(&(0..1).into())).unwrap();
        assert_eq!(first(&p),first(&q));
        assert_eq!(first(&p).0,2500.0);
        let mut p=Project::blank();
        macro_zone_floor(&mut p,0,24000.0,16000.0,4,2,2000.0).unwrap();
        macro_auto_terminals(&mut p,0,3000.0,330.0).unwrap();
        macro_auto_mep_system(&mut p,0,true,true,true).unwrap();
        assert!(p.elements.iter().any(|e|e.mark=="AHU-101"),"{:?}",p.elements.iter().filter_map(|e|if matches!(e.kind,Kind::Equip{..}){Some(&e.mark)}else{None}).collect::<Vec<_>>());
    }

    #[test]
    fn single_system_hand_storeys() {
        use crate::bimcheck::CheckBasis::NotApplicable;
        let (mut p,_) = chain(&[r#"{"include_duct":false,"include_pipe":false,"include_tray":false}"#]);
        p.push_level_at("2F".into(),3900.0,3900.0);
        let score = |p: &Project| score_with_table(p,&BimCheckConfig::default());
        for (cmd, air, hw, fire, tray) in [
            ("PIPE from=(0,0) to=(5000,0) sys=HWS",false,true,false,false),
            ("PIPE from=(0,0) to=(5000,0) sys=HWR",false,true,false,false),
            ("EQUIP pos=(1000,1000) type=pump",false,true,false,false),
            ("EQUIP pos=(1000,1000) type=chiller",false,true,false,false),
            ("EQUIP pos=(1000,1000) type=ahu",true,true,false,false),
            ("DUCT from=(0,0) to=(5000,0)",true,true,false,false),
            ("TERMINAL pos=(1000,1000)",true,true,false,false),
            ("PIPE from=(0,0) to=(5000,0) sys=fire",false,false,true,false),
            ("SPRINKLER pos=(1000,1000)",false,false,true,false),
            ("PIPE from=(0,0) to=(5000,0) sys=cw",false,false,false,false),
            ("TRAY from=(0,0) to=(5000,0)",false,false,false,true),
            ("LIGHT pos=(1000,1000)",false,false,false,true),
            ("PANEL pos=(1000,1000)",false,false,false,false),
        ] {
            let q = crate::planscript::preview_script(&p,1,&format!("ROOM a=(0,0) b=(12000,8000) name=Office\n{cmd}")).proj;
            assert_eq!(q.elements.len(),p.elements.len()+2,"{cmd}");
            let c = score(&q);
            for (key, wanted) in [("AIR_SUPPLY",air),("PIPE_HYD",hw),("COVERAGE",fire),("TRAY",tray)] {
                let item = c.check(key).unwrap();
                assert_eq!(item.basis!=NotApplicable,wanted,"{cmd} {key} {}",item.reason);
            }
        }
        let (mut p,_) = chain(&[r#"{"preset":"office"}"#]);
        p.push_level_at("2F".into(),3900.0,3900.0);
        for (sys,key,want) in [(PipeSys::Fire,"COVERAGE",384./480.),(PipeSys::ColdWater,"COVERAGE",1.0),(PipeSys::ColdWater,"BWO",50./53.)] {
            let mut q = p.clone();
            if key=="BWO" {
                for x in [2000.0,4000.0,6000.0] {
                    q.add(1,Kind::Wall {a:p2(x,0.0),b:p2(x,6000.0),t:200.0,h:3900.0,wt:crate::model::WallType::Int200});
                }
            } else {
                q.add(1,Kind::Room {a:p2(0.0,0.0),b:p2(12000.0,8000.0),name:"Office".into(),num:"201".into()});
            }
            q.add(1,Kind::Pipe {a:p2(1000.0,1000.0),b:p2(8000.0,1000.0),dia:50.0,z:3000.0,sys});
            let c=score(&q);
            assert!((c.check(key).unwrap().ratio-want).abs()<0.001,"{sys:?} {:?}",c.check(key));
        }
    }

    #[test]
    fn merged_budget_pressure_and_promoted_obstacles() {
        for (a,b) in [(0.1,0.9),(0.9,0.1)] {
            let first=format!(r#"{{"budget_krw":50000000,"fire_supply_mpa":{a}}}"#);
            let second=format!(r#"{{"level":1,"budget_krw":9000000000,"fire_supply_mpa":{b}}}"#);
            let (p,r)=chain(&[&first,&second]);
            assert_eq!(r.scorecard.check("BUDGET").unwrap().ratio,0.0);
            assert!(r.scorecard.defects.iter().any(|d|d.code=="NFPC_PRESSURE_LOW"));
            assert!((p.run_table.pressure().unwrap().value.unwrap()-0.1).abs()<0.0001);
        }
        let first=r#"{"target_score":99.5,"ref_obstacles":[[[0,0,2500],[24000,16000,3900]]]}"#;
        let (_,one)=chain(&[first]);
        let (_,two)=chain(&[first,r#"{"level":1,"width_mm":26000,"depth_mm":19500,"rooms_x":5}"#]);
        let r=two.without_level(1).unwrap();
        assert_eq!(r.obstacles,one.obstacles);
        assert_eq!(r.check_cfg.min_pass_score,99.5);
        assert!(r.issues.iter().all(|i|i.level!=Some(1)));
        let hits=|r:&RunRecord|crit_on(&r.card_for(&r.model),"REF_CLASH",None);
        assert!(hits(&one)>0 && hits(&one)==hits(&r));
    }

    #[test]
    fn live_table_uses_surviving_rows_and_actual_heights() {
        let first=r#"{"target_score":99}"#;
        for mut p in [chain(&[first,"DEL 0",r#"{"target_score":50}"#]).0,chain(&[first,r#"{"level":1,"target_score":50}"#]).0] {
            if p.run_table.rows.len()==2 {
                p.elements.retain(|e|e.level!=0);
                p.remove_level(0);
            }
            assert_eq!(p.run_table.building.targets.len(),1);
            assert_eq!(p.run_table.target().unwrap().value,Some(50.0));
        }
        let (p,_) = chain(&[r#"{"floor_height_mm":6000}"#,r#"{"level":1,"floor_height_mm":3900,"external_obstacles":[{"level":1,"cx":5000,"cy":3500,"hw":200,"hd":200}]}"#]);
        let obs=p.run_table.obstacles(&p);
        assert_eq!((obs[0].0[2],obs[0].1[2]),(6000.0,9900.0));
        assert!(!p.run_table.target().unwrap().given && p.run_table.building.pressures.iter().all(|p| !p.given));
        assert_eq!(p.run_table.groups().len(),2);
        assert_eq!(p.run_table.log[0].extra,Some(vec![]));
        assert!(p.run_table.row(1).unwrap().made);
        for row in &p.run_table.rows {
            assert!(!row.risers.is_empty() && row.risers.iter().all(|r|p.get(r.id).unwrap().level==row.level));
        }
        let mut blank=p.clone();
        blank.run_table=Default::default();
        assert!(!p.same_model(&blank) && !crate::app::same_content(&p,&blank));
        assert!(serde_json::to_value(&blank).unwrap().get("run_table").is_none());
        let first=r#"{"preset":"office","corridor_mm":1200}"#;
        for steps in [vec![first],vec![first,r#"{"level":1}"#]] {
            let (p,r) = chain(&steps);
            let opened:Project=serde_json::from_slice(&serde_json::to_vec(&p).unwrap()).unwrap();
            for c in [r.scorecard,score_with_table(&opened,&BimCheckConfig::default())] {
                assert_eq!(crit_on(&c,"FIXTURE_NO_ROOM",Some(0)),1,"{:?}",criticals(&c));
                assert_eq!(c.verdict,Verdict::Fail);
            }
        }
        let t1=r#"{"tie_ins":[{"name":"T1","kind":"Pipe","level":0,"x_mm":-2000,"y_mm":8000,"elev_mm":2950,"size_mm":100}]}"#;
        let t2=r#"{"level":1,"tie_ins":[{"name":"T2","kind":"Pipe","level":1,"x_mm":-2000,"y_mm":8000,"elev_mm":2950,"size_mm":100}]}"#;
        let (mut p,r)=chain(&[t1,t2]);
        p.elements.retain(|e| e.level!=1 || !matches!(e.kind,Kind::Pipe{..}));
        assert!(criticals(&r.card_for(&p)).iter().any(|(_,m)| m.contains("T2")));
    }

    #[test]
    fn reference_replacement_and_placement() {
        let a=r#"{"ref_obstacles":[[[10000,7500,6400],[10400,8500,7700]]]}"#;
        let b=r#"{"level":1,"ref_obstacles":[[[10000,8500,6400],[10400,9500,7700]]]}"#;
        let c=r#"{"level":2,"ref_obstacles":[]}"#;
        let (p,_)=chain(&[a,b]);
        assert_eq!(p.run_table.building.ref_boxes,[([10000.0,8500.0,6400.0],[10400.0,9500.0,7700.0])]);
        assert!(chain(&[a,b,c]).0.run_table.building.ref_boxes.is_empty());
        let (first,_)=chain(&[a]);
        assert!(first.run_table.notes().is_empty());
        let upper=|second:&str| {
            let (q,_)=chain(&[a,second]);
            serde_json::to_value(q.elements.iter().filter(|e|e.level==1).collect::<Vec<_>>()).unwrap()
        };
        let kept=upper(r#"{"level":1}"#);
        assert!(kept==upper(r#"{"level":1,"ref_obstacles":[[[10000,7500,6400],[10400,8500,7700]]]}"#));
        assert!(kept!=upper(r#"{"level":1,"ref_obstacles":[]}"#));
        let (q, rec) = chain(&[a, r#"{"level":1}"#]);
        let reopened: Project = serde_json::from_slice(&serde_json::to_vec(&q).unwrap()).unwrap();
        let note = "앞 실행의 참조 상자 1개를 계속 씀";
        let before = report_text(&package_current(&q, None, Some(&rec), ""));
        let after = report_text(&package_current(&reopened, None, None, ""));
        assert!(before.contains(note));
        assert_eq!(before.matches(note).count(), after.matches(note).count());
        let next=office_on(&first,1,3900.0);
        assert_eq!(next.project.run_table.notes(),["앞 실행의 참조 상자 1개를 계속 씀"]);
        let mut input=rb(&BimProgramBrief::default());
        input.brief.ref_ifc_path=Some("ref.ifc".into());
        input.explicit.insert("ref_ifc_path".into());
        input.ifc_boxes=1;
        input.brief.ref_obstacles=vec![([0.0,0.0,2750.0],[24000.0,16000.0,3200.0])];
        input.brief.ref_coverings=vec![([0.0,0.0,2750.0],[24000.0,16000.0,3200.0])];
        input.brief.ref_slabs=vec![([0.0,0.0,-100.0],[24000.0,16000.0,0.0])];
        let one=run_autonomous_bim_loop(&Project::blank(),&input,&offline(),None);
        let refs=&one.project.run_table.building;
        assert_eq!((refs.ref_boxes.len(),refs.ref_ifc_boxes,refs.ref_coverings.len(),refs.ref_slabs.len(),refs.ref_run),(1,1,1,1,Some(0)));
        let mut checked=one.project.clone();
        checked.elements.clear();
        checked.add(0,Kind::Duct {a:p2(2000.0,3000.0),b:p2(11000.0,3000.0),w:400.0,h:100.0,z:2950.0,sys:DuctSys::Supply});
        let card=score_with_table(&checked,&BimCheckConfig::default());
        for word in ["참조 IFC 천장 #0","참조 IFC 장애물 1"] {
            assert!(card.defects.iter().any(|d|d.message.contains(word)),"{word} {:?}",criticals(&card));
        }
        let second=office_on(&one.project,1,3900.0);
        let b=&second.brief;
        assert_eq!((b.brief.ref_obstacles.len(),b.ifc_boxes,b.brief.ref_coverings.len(),b.brief.ref_slabs.len()),(1,1,1,1));
    }

    #[test]
    fn hand_edits_and_new_clashes_survive_riser_growth() {
        let (p,_)=chain(&["{}"]);
        let e=p.get(104).unwrap();
        let Kind::Pipe {a,..}=e.kind else { panic!() };
        let made=crate::runtable::RiserMade::of(e);
        for (d,same) in [(0.009,true),(0.01,true),(0.011,false)] {
            let mut f=e.clone();
            if let Kind::Pipe {dia,..}=&mut f.kind { *dia+=d; }
            assert_eq!(made.unchanged(&f),same);
            let mut f=e.clone();
            if let Kind::Pipe {a,..}=&mut f.kind { a.x+=d; }
            assert_eq!(made.unchanged(&f),same);
        }
        // The existing column at -40 is penetrated more deeply after growth.
        for (gap,dn) in [(5.0,100.0),(-40.0,100.0)] {
            let mut q=p.clone();
            q.add(0,Kind::Column {p:p2(a.x-100.0,a.y+100.0+gap),w:100.0,d:100.0,h:3900.0});
            let r=office_on(&q,1,3900.0);
            assert!(matches!(r.project.get(104).unwrap().kind,Kind::Pipe {dia,..} if dia==dn),"{gap} {:?}",r.project.get(104));
            {
                let hits=|code:&str|r.scorecard.defects.iter().filter(|d|d.code==code && d.element_ids.contains(&104)).count();
                assert_eq!((hits("RISER_UNDERSIZED"),hits("CLASH_HARD_3D")),(1,usize::from(gap < 0.0)));
            }
            for sys in [PipeSys::HwSupply,PipeSys::HwReturn] {
                assert_eq!(riser_of(&r.project,crate::mepnet::RunClass::Pipe(sys))[0].1,65.0);
            }
        }
        let mut q=p;
        q.get_mut(104).unwrap().note.push_str(" 손");
        for l in 1..=4 {
            q=office_on(&q,l,3900.0).project;
            let e=q.get(104).unwrap();
            assert!(matches!(e.kind,Kind::Pipe{dia:100.0,..}));
            assert!(!q.run_table.row(0).unwrap().risers.iter().find(|r|r.id==104).unwrap().unchanged(e));
            assert_eq!(riser_of(&q,crate::mepnet::RunClass::Pipe(PipeSys::HwSupply))[0].1,[65.,80.,100.,100.][l-1]);
        }
    }

    #[test]
    fn applied_studio_runs_share_the_budget() {
        let cc=eframe::CreationContext::_new_kittest(egui::Context::default());
        let mut app=crate::app::App::new(&cc,Some("x.png".into()),None,None);
        for (i,j) in [r#"{"budget_krw":60000000}"#,r#"{"level":1,"include_pipe":false,"base":"current"}"#].iter().enumerate() {
            let start=app.proj.clone();
            let b=crate::brief::parse_brief_bytes(j.as_bytes()).unwrap();
            let res=run_autonomous_bim_loop(&start,&b,&offline(),None);
            assert!(res.built,"{:?}",res.issues);
            let rec=RunRecord::of(&res,None,&BimCheckConfig::default());
            app.apply_run_result(res.project,i==1,Some(&start),std::sync::Arc::new(rec)).unwrap();
        }
        assert!(app.run_record.unwrap().scorecard.defects.iter().any(|d|d.code=="BUDGET_EXCEEDED"));
    }

    #[test]
    fn manual_storeys_keep_their_faults() {
        let (p, _) = chain(&[r#"{"preset":"office"}"#]);
        let add = |p: &Project, l, s: &str| crate::planscript::preview_script(p, l, s).proj;
        let mut p = p;
        p.push_level_at("2F".into(), 3900.0, 3900.0);
        let mut light = add(&p, 1, "ROOM a=(0,0) b=(12000,8000) name=Office\nPANEL pos=(600,600)");
        for i in 0..10 {
            light.add(1, Kind::Light { p:p2(1000.0+2000.0*(i%5) as f32,2000.0+3000.0*(i/5) as f32), w:600.0,d:600.0,z:2700.0,rot:0.0 });
        }
        let score = |p: &Project| score_with_table(p, &BimCheckConfig::default());
        let plant = "ROOM a=(0,0) b=(12000,8000) name=Plant\nPIPE from=(1000,1000,3000) to=(8000,1000,3000) dn=50 sys=hws note=\"Q=900LPM\"\nPIPE from=(1000,2000,3000) to=(8000,2000,3000) dn=50 sys=hwr note=\"Q=900LPM\"";
        let hydro = |p: &Project| score(p).defects.iter().filter(|d| d.code=="PIPE_HYDRONIC_OVER").count();
        let mut only = add(&Project::blank(),0,plant);
        let one = hydro(&only);
        only.push_level_at("2F".into(),3900.0,3900.0);
        let air = add(&only,1,"DUCT from=(0,0) to=(2000,0)\nTERMINAL pos=(2000,0) flow=300");
        let (mut off,_) = chain(&[r#"{"include_duct":false}"#]);
        off.push_level_at("2F".into(),3900.0,3900.0);
        let cases = [crit_on(&score(&light),"MEP_UNSERVED",Some(1)), hydro(&add(&p,1,plant)), one, hydro(&air), hydro(&add(&off,1,plant))];
        let hand = add(&Project::blank(),0,"LEVEL \"1층\" elev=0 h=4000\nROOM a=(0,0) b=(12000,8000) name=Plant\nEQUIP pos=(1000,1000) type=pump\nPIPE from=(1000,1000,3000) to=(11000,1000,3000) dn=25 sys=hws note=\"Q=300.0LPM\"");
        let rb = crate::brief::parse_brief_bytes(br#"{"preset":"office","level":1,"floor_height_mm":4000,"base":"current"}"#).unwrap();
        let r = run_autonomous_bim_loop(&hand,&rb,&offline(),None);
        assert_eq!(cases,[1,2,2,2,2]);
        let c = score(&r.project);
        assert!(r.built && hydro(&r.project) >= 1 && c.verdict == crate::bimcheck::Verdict::Conditional, "{:?}", c.headline());
        // The pump now survives as IfcPump instead of coming back as an AHU.
        assert_eq!(c.check("IFC_RT").unwrap().ratio, 1.0);
        assert!((c.total_score - 90.96194).abs() < 0.001, "{}", c.total_score);
        assert!(c.check("PIPE_HYD").unwrap().ratio < 0.5);
        // The same manual fault still fails a target above the restored IFC score.
        let strict = crate::brief::parse_brief_bytes(br#"{"preset":"office","level":1,"floor_height_mm":4000,"base":"current","target_score":95}"#).unwrap();
        let r = run_autonomous_bim_loop(&hand,&strict,&offline(),None);
        assert!(r.built && hydro(&r.project) >= 1 && score(&r.project).verdict==crate::bimcheck::Verdict::Fail, "{:?}", score(&r.project).headline());
    }

    fn report_text(pkg: &DeliveryPackage) -> String {
        String::from_utf8(pkg.files.iter().find(|(k,_)| k == "bim-verification-report.md").unwrap().1.clone()).unwrap()
    }

    #[test]
    fn inherited_building_values_have_one_verdict() {
        for (first, want) in [(r#"{"budget_krw":90000000}"#, "90000000"),(r#"{"target_score":99.5}"#,"99.5"),(r#"{"fire_supply_mpa":0.1}"#,"0.1")] {
            let (p,r) = chain(&[first,"DEL 0","{}"]);
            let md = report_text(&package_current(&p,None,Some(&r),""));
            assert!(r.summary.contains(&r.scorecard.headline()) && r.trace.last().unwrap().summary.contains(&r.scorecard.headline()),"{} {}", r.summary,r.scorecard.headline());
            assert!(md.contains("건물 전체에 쓴 값") && md.lines().any(|line|line.starts_with("| ") && line.contains(want)), "{first}");
        }
    }

    #[test]
    fn written_target_wins_in_both_orders() {
        let a = r#"{"level":1,"target_score":70,"width_mm":28000,"depth_mm":20000,"fire_supply_mpa":0.1}"#;
        let b = r#"{"level":0,"width_mm":28000,"depth_mm":20000,"fire_supply_mpa":0.1}"#;
        for steps in [[a,b],[b,a]] {
            let (p,r) = chain(&steps);
            assert_eq!(p.run_table.target().unwrap().value,Some(70.0));
            assert!(!r.scorecard.verdict_reasons.iter().any(|v| v.contains("< 목표")));
            assert_eq!(criticals(&r.scorecard).iter().map(|d| d.0.as_str()).collect::<Vec<_>>(), ["NFPC_PRESSURE_LOW"]);
            assert_eq!(r.scorecard.verdict,crate::bimcheck::Verdict::Fail);
        }
        // Supply a physical obstruction now that the new routing clears the shaft.
        let obstructed=r#"{"level":0,"width_mm":28000,"depth_mm":20000,"fire_supply_mpa":0.1,"ref_obstacles":[[[870,8350,3700],[930,8450,3850]]]}"#;
        let (p,r)=chain(&[obstructed,a]);
        assert_eq!(p.run_table.target().unwrap().value,Some(70.));
        assert_eq!(criticals(&r.scorecard).iter().map(|d|d.0.as_str()).collect::<Vec<_>>(),["RISER_UNDERSIZED","RISER_BLOCKED","NFPC_PRESSURE_LOW"]);
        assert_eq!(r.scorecard.verdict,Verdict::Fail);
    }

    // The last run's measurement notes describe its surviving floors. The
    // persisted record (including the user's brief) remains a historical input.
    fn check_reopened_measurements(edit: &str) {
        let (mut p, record) = chain(&[r#"{"budget_krw":131000000}"#, r#"{"level":1,"budget_krw":131000000}"#]);
        let scope = &record.levels;
        let scoped_links = |p: &Project| crate::mepnet::vertical_links(p).into_iter()
            .filter(|l| scope.contains(&l.level)).collect::<Vec<_>>();
        let initial = scoped_links(&p);
        let initial_line = crate::mepnet::links_summary(&initial);
        let inputs = serde_json::to_vec(&p.run_table).unwrap();
        let issue = match edit {
            "tray" => {
                let id = initial.iter().map(|l| l.run).find(|&id| {
                    if !matches!(p.get(id).unwrap().kind, Kind::Tray { .. }) { return false; }
                    let mut trial = p.clone();
                    trial.remove(&[id].into_iter().collect());
                    scoped_links(&trial).len() < initial.len()
                }).unwrap();
                p.remove(&[id].into_iter().collect());
                let after = scoped_links(&p);
                assert!(after.len() < initial.len());
                assert!(crate::mepnet::links_total(&after).1 < crate::mepnet::links_total(&initial).1);
                crate::mepnet::links_summary(&after)
            }
            "stub" => {
                let id = p.elements.iter().find(|e| scope.contains(&e.level) && e.note.starts_with("RISER ")
                    && matches!(e.kind, Kind::Pipe { sys: crate::model::PipeSys::HwSupply, .. })).unwrap().id;
                p.remove(&[id].into_iter().collect());
                assert_eq!(p.elements.iter().filter(|e| scope.contains(&e.level) && e.note.starts_with("RISER ")).count(), 3);
                "지금 모델의 입상 스텁 3개 (실행 직후: 4개".to_string()
            }
            "spacing" => {
                p.elements.retain(|e| !scope.contains(&e.level) || !matches!(e.kind, Kind::Terminal { .. }));
                assert!(crate::bimcheck::max_diffuser_spacing(&p, Some(scope)).is_none());
                "지금 모델에 디퓨저 간격을 잴 실이 없음".to_string()
            }
            _ => unreachable!(),
        };
        let bytes = serde_json::to_vec(&p).unwrap();
        let opened = crate::model::read_project(&bytes).unwrap();
        let rebuilt = RunRecord::after_clear(&opened).unwrap();
        for r in [Some(&record), None, Some(&rebuilt)] {
            let pkg = package_current(&opened, None, r, "");
            let md = report_text(&pkg);
            let section = md.split_once("## 가정과 제외").unwrap().1;
            assert!(section.contains(&issue), "expected {issue}, got {section}");
            if edit == "tray" { assert!(!section.contains(&initial_line)); }
            assert_eq!(serde_json::to_vec(&opened.run_table).unwrap(), inputs);
            let saved = &pkg.files.iter().find(|(k, _)| k=="model.planbom").unwrap().1;
            let model = crate::model::read_project(saved).unwrap();
            assert_eq!(serde_json::to_vec(&model.run_table).unwrap(), inputs);
        }
    }

    #[test]
    fn reopened_measurements_tray() { check_reopened_measurements("tray"); }

    #[test]
    fn reopened_measurements_stub() { check_reopened_measurements("stub"); }

    #[test]
    fn reopened_measurements_spacing() { check_reopened_measurements("spacing"); }

    #[test]
    fn regenerated_notes_keep_sizing_history_and_free_text() {
        let p = Project::blank();
        let levels = crate::model::Storeys(vec![0]);
        let notes = [
            "입상 스텁 3개의 크기를 지금 모델의 부하(위아래 층 포함)로 정함",
            "검토 메모: 수직 연결 11곳, 실제 최대 간격은 실측 예정",
            "디퓨저 간격 4000 mm는 격자를 정하는 참고값: 실제 최대 간격 6800 mm (2F 사무실 S2)",
        ].map(String::from);
        for edited in [true, false] {
            let now = current_report_notes(&p, &levels, &notes, edited);
            assert_eq!(now[..2], notes[..2]);
            assert_eq!(now[2], "지금 모델에 디퓨저 간격을 잴 실이 없음");
        }
    }

    #[test]
    fn promoted_run_and_reopened_report() {
        let (p,r) = chain(&[r#"{"level":1,"width_mm":26000,"depth_mm":19500,"rooms_x":5,"budget_krw":400000000,"project_name":"first"}"#,r#"{"level":0,"width_mm":21000,"project_name":"second"}"#]);
        let opened: Project = serde_json::from_slice(&serde_json::to_vec(&p).unwrap()).unwrap();
        let before = report_text(&package_current(&p,None,Some(&r),""));
        let after = report_text(&package_current(&opened,None,None,""));
        let section=|s:&str|s.split_once("층마다 쓴 실행의 값").unwrap().1.split_once("건물 전체에 쓴 값").unwrap().0.to_string();
        assert_eq!(section(&before),section(&after));
        assert_eq!(storey_sources(&p),storey_sources(&opened));
        for key in ["층마다 쓴 실행의 값","건물 전체에 쓴 값","실행 때의 심각 문제","실행 1 (","가정과 제외"] {
            let lines = |s: &str| s.lines().filter(|l|l.contains(key)).map(String::from).collect::<Vec<_>>();
            assert!(!lines(&before).is_empty() && lines(&before)==lines(&after),"{key}: {:?} {:?}",lines(&before),lines(&after));
        }
        let r = r.without_level(0).unwrap();
        assert_eq!((r.brief.brief.project_name.as_str(),r.brief.brief.width_mm,r.brief.brief.level,r.brief.brief.levels),("first",26000.0,0,1));
        let md = report_text(&package_current(&r.model,None,Some(&r),""));
        assert!(md.contains("26000") && md.contains("400000000") && md.contains("first"));
    }

    #[test]
    fn deleted_issues_stay_deleted() {
        let first = r#"{"levels":3,"width_mm":26000,"depth_mm":19500,"rooms_x":5,"corridor_mm":1200}"#;
        for (steps,l) in [(vec![first],2),(vec![first,"DEL 1",r#"{"level":1,"width_mm":24000,"depth_mm":16000,"rooms_x":4}"#],1)] {
            let (_,r)=chain(&steps);
            let r=r.without_level(l).unwrap();
            let ids: Vec<_>=r.issues.iter().filter(|i|i.critical).map(|i|i.level).collect();
            assert_eq!(ids,[vec![Some(0);6],vec![Some(1);6]].concat());
            assert_eq!(r.model.run_table.live_issues().iter().filter(|i|i.critical).count(),12);
        }
    }

    #[test]
    fn missing_sections_and_manual_routes_have_local_scores() {
        let (mut p,_) = chain(&[r#"{"levels":3}"#]);
        p.elements.clear();
        let mut gap=crate::planscript::preview_script(&p,0,"RISER at=(0,0) kind=PIPE sys=cw to=2").proj;
        gap.elements.retain(|e|e.level!=1);
        let score=|q:&Project|score_with_table(q,&BimCheckConfig::default());
        let c=score(&gap);
        assert_eq!(crit_on(&c,"RISER_NOT_CONTINUED",Some(1)),1);
        let con=c.check("CONN").unwrap();
        assert!(con.reason.contains("입상 1구간 중 끊김 1개") && con.reason.contains("분모 5개"),"{}",con.reason);
        assert!((con.ratio-crate::mepnet::connectivity(&gap).ratio_with(1,1)).abs()<1e-6);
        for row in &mut p.run_table.rows {
            row.include_tray=false;
            row.include_pipe=false;
        }
        for kind in ["TRAY","PIPE sys=fire"] {
            let mut q=crate::planscript::preview_script(&p,0,&format!("RISER at=(0,0) kind={kind} to=2")).proj;
            q.add(1,Kind::Column{p:p2(0.0,0.0),w:500.0,d:500.0,h:1000.0});
            let c=score(&q);
            assert_eq!(crit_on(&c,"RISER_BLOCKED",Some(1)),0);
            assert!(c.defects.iter().any(|d|d.code=="RISER_BLOCKED" && d.level==1 && d.message.contains("올라갈")));
        }
    }

    #[test]
    fn previous_references_and_large_risers_survive() {
        let (p,r)=chain(&["{}"]);
        let mut changed=p.clone();
        changed.run_table.rows[0].include_duct=false;
        assert!(!r.same_model(&changed) && !crate::app::same_content(&p,&changed));
        let mut large=p.clone();
        if let Kind::Pipe{dia,..}=&mut large.get_mut(104).unwrap().kind {*dia=250.0;}
        let made=crate::runtable::RiserMade::of(large.get(104).unwrap());
        *large.run_table.rows[0].risers.iter_mut().find(|r|r.id==104).unwrap()=made;
        let up=office_on(&large,1,3900.0);
        assert!(up.built && matches!(up.project.get(104).unwrap().kind,Kind::Pipe{dia:250.0,..}));
        let box3=([30000.0,5000.0,3700.0],[31000.0,6000.0,3900.0]);
        for with_floor in [true,false] {
            let mut q=p.clone();
            let b=&mut q.run_table.building;
            b.ref_coverings=vec![([30000.0,5000.0,2500.0],[31000.0,6000.0,2520.0])];
            if with_floor {b.ref_boxes=vec![box3]; b.ref_slabs=vec![box3]; b.ref_ifc_boxes=1;}
            let next=office_on(&q,1,3900.0);
            assert!(next.built);
            let b=&next.brief.brief;
            let n=usize::from(with_floor);
            assert_eq!((next.brief.ifc_boxes,b.ref_obstacles.len(),b.ref_slabs.len(),b.ref_coverings.len()),(n,n,n,1));
            let rb=crate::brief::parse_brief_bytes(br#"{"level":1,"base":"current","ref_obstacles":[]}"#).unwrap();
            let clear=run_autonomous_bim_loop(&q,&rb,&offline(),None);
            assert!(clear.built && clear.brief.brief.ref_obstacles.is_empty() && clear.brief.brief.ref_coverings.is_empty());
        }
    }

    #[test]
    fn floor_fragments_support_pipes_above_the_slab() {
        let (mut q,_)=chain(&[r#"{"levels":2}"#]);
        q.elements.clear();
        q.run_table.building.ref_slabs=vec![([-2000.0,-2000.0,3700.0],[2000.0,2000.0,3900.0])];
        q.run_table.building.ref_boxes=vec![([-1000.0,-1000.0,3700.0],[1000.0,1000.0,3900.0])];
        let id=q.add(1,Kind::Pipe{a:p2(-500.0,0.0),b:p2(500.0,0.0),z:0.0,dia:100.0,sys:PipeSys::ColdWater});
        let c=score_with_table(&q,&BimCheckConfig::default());
        assert!(!c.defects.iter().any(|d|d.code=="REF_CLASH"));
        assert!(c.defects.iter().any(|d|d.code=="REF_SLAB_AT_FLOOR" && d.element_ids.contains(&id)));
    }

    #[test]
    fn rebuilt_riser_heads_match_load() {
        let (p,_)=chain(&[r#"{"levels":3}"#,"DEL 1",r#"{"level":1}"#]);
        let groups=crate::mepnet::riser_groups(&p);
        let g=groups.iter().find(|g|g.class==crate::mepnet::RunClass::Pipe(PipeSys::Fire)).unwrap();
        let stub=g.stubs.iter().find(|s|s.level==1).unwrap();
        let heads=p.elements.iter().filter(|e|e.level>=1 && matches!(e.kind,Kind::Sprinkler{..})).count();
        assert_eq!(stub.carried,heads as f32);
        assert!(p.get(stub.id).unwrap().note.split_whitespace().any(|t|t==format!("HEADS={heads}")));
    }

    #[test]
    fn tall_columns_are_avoided_before_routing() {
        let p=two_storeys(3900.0);
        let base=office_on(&p,1,3900.0);
        let col=Kind::Column{p:p2(1000.0,6833.333),w:200.0,d:200.0,h:7800.0};
        let mut after=base.project.clone();
        let id=after.add(0,col.clone());
        let c=score_with_table(&after,&BimCheckConfig::default());
        assert!(c.defects.iter().any(|d|d.code=="CLASH_HARD_3D" && d.element_ids.contains(&id)));
        let mut before=p.clone();
        before.add(0,col);
        let routed=office_on(&before,1,3900.0);
        assert!(routed.built && routed.scorecard.critical_defects()==0,"{:?}",criticals(&routed.scorecard));
    }

    #[test]
    fn slabs_do_not_block_drops_or_missing_sections() {
        let (mut p,_) = chain(&[r#"{"levels":3}"#]);
        p.elements.clear();
        for (z0,z1,code) in [(2900.0,3100.0,"VERTICAL_LINK_BLOCKED"),(7600.0,7800.0,"RISER_BLOCKED")] {
            let mut q=p.clone();
            if z0==2900.0 {
                q.add(0,Kind::Pipe {a:p2(-1000.0,0.0),b:p2(1000.0,0.0),z:3400.0,dia:50.0,sys:PipeSys::Fire});
                q.add(0,Kind::Sprinkler {p:p2(0.0,0.0),z:2700.0});
            } else {
                q=crate::planscript::preview_script(&q,0,"RISER at=(0,0) kind=PIPE sys=fire to=2").proj;
                q.elements.retain(|e|e.level!=1);
            }
            let slab=([-500.0,-500.0,z0],[500.0,500.0,z1]);
            q.run_table.building.ref_boxes=vec![slab];
            for is_slab in [false,true] {
                if is_slab {q.run_table.building.ref_slabs=vec![slab];}
                let c=score_with_table(&q,&BimCheckConfig::default());
                assert_eq!(c.defects.iter().filter(|d|d.code==code).count(),usize::from(!is_slab),"{code} {is_slab}");
            }
        }
    }


    #[test]
    fn an_added_storey_reserves_existing_room_numbers() {
        let p=storeys(&[("1F",0.0,3900.0),("중층",3900.0,3900.0)]);
        let q=office_on(&p,1,3900.0).project;
        let q=crate::planscript::preview_script(&q,1,"LEVEL \"2F\" elev=7800 h=3900").proj;
        let r=office_on(&q,2,3900.0);
        let nums=|p:&Project|p.elements.iter().filter_map(|e| match &e.kind {Kind::Room{num,..}=>Some(num.clone()),_=>None}).collect::<Vec<_>>();
        let all=nums(&r.project);
        assert_eq!(all.len(),16);
        assert!(all.starts_with(&nums(&q)));
        assert_eq!(all.iter().collect::<std::collections::BTreeSet<_>>().len(),16);
    }

    #[test]
    fn growth_compares_all_obstacles_in_both_orders() {
        let a = ([290.0,6150.0,1000.0],[315.0,6250.0,1100.0]);
        let b = ([364.5,6150.0,1200.0],[430.0,6250.0,1600.0]);
        let c = ([2000.0,700.0,900.0],[2010.0,720.0,910.0]);
        let side = |x| ([x,6150.0,1200.0],[430.0,6250.0,1600.0]);
        let (base,_) = chain(&["{}"]);
        for (boxes,allowed) in [
            (vec![a],true), (vec![b],false), (vec![a,b],false), (vec![b,a],false),
            (vec![a,c,b],false),(vec![c,b,a],false),(vec![c,a],true),
            (vec![a,b,c],false),(vec![c,a,b],false),(vec![b,c,a],false),(vec![b,a,c],false),
            (vec![side(385.0)],true),(vec![side(370.1)],true),
            (vec![side(365.0)],true),(vec![side(364.5)],false),(vec![side(340.0)],false),
        ] {
            for other in [false,true] {
                let mut p=base.clone();
                p.run_table.building.ref_boxes=boxes.clone();
                if other {
                    p.add(0, Kind::Column {p:p2(300.0,6200.0),w:25.0,d:25.0,h:900.0});
                }
                let r=crate::brief::parse_brief_bytes(br#"{"level":1,"base":"current"}"#).unwrap();
                let q=run_autonomous_bim_loop(&p,&r,&offline(),None);
                assert!(q.built);
                let Kind::Pipe{dia,..}=q.project.get(104).unwrap().kind else {panic!()};
                let groups=crate::mepnet::riser_groups(&q.project);
                let gr=groups.iter().find(|g|g.stubs.iter().any(|s|s.id==104)).unwrap();
                let load=gr.stubs.iter().find(|s|s.id==104).unwrap().carried;
                assert_eq!((load,gr.need(load)),(132.0,Some(125.0)));
                assert_eq!(dia,if allowed {125.0}else{100.0},"{boxes:?} other={other}");
                let issue=q.scorecard.defects.iter().filter(|d|d.code=="RISER_UNDERSIZED"&&d.element_ids.contains(&104)).count();
                assert_eq!(issue,usize::from(!allowed));
            }
        }
    }

    #[test]
    fn reference_growth_keeps_required_size_and_clearance() {
        for (z0,z1,kind) in [(2820,2888,"box"),(1200,1600,"vertical"),(3010,3050,"box"),(3010,3050,"ceiling"),(2820,2888,"slab"),(3014,3050,"od"),(3021,3050,"clear"),(0,0,"none")] {
            let (mut p,_) = if kind=="none" {chain(&["{}"])} else if kind=="vertical" {chain(&[r#"{"ref_obstacles":[[[364.5,6150,1200],[430,6250,1600]]]}"#])} else {
                chain(&[&format!(r#"{{"ref_obstacles":[[[410,6150,{z0}],[480,6250,{z1}]]]}}"#)])
            };
            let b=&mut p.run_table.building;
            if kind=="ceiling" {b.ref_coverings=std::mem::take(&mut b.ref_boxes);}
            if kind=="slab" {b.ref_slabs=b.ref_boxes.clone();}
            for count in [0,25] {
                for i in 0..count {
                    let x=35000.0+i as f32*2000.0;
                    p.add(0,Kind::Column {p:p2(x,1000.0),w:500.0,d:500.0,h:3500.0});
                    p.add(0,Kind::Duct {a:p2(x-700.0,1000.0),b:p2(x+700.0,1000.0),w:400.0,h:300.0,z:2500.0,sys:DuctSys::Supply});
                }
                let r=crate::brief::parse_brief_bytes(br#"{"level":1,"base":"current"}"#).unwrap();
                let q=run_autonomous_bim_loop(&p,&r,&offline(),None);
                let allowed=matches!(kind,"none"|"clear");
                let hits=|code:&str| q.scorecard.defects.iter().filter(|d|d.code==code && d.element_ids.contains(&104)).count();
                let Kind::Pipe{dia,..}=q.project.get(104).unwrap().kind else {panic!()};
                assert!(q.built);
                assert_eq!((dia,hits("RISER_UNDERSIZED"),hits("REF_CLASH"),hits("RISER_BLOCKED")),
                    (if allowed {125.0} else {100.0}, usize::from(!allowed),0,0),"{kind} {z0} {count}");
                let groups=crate::mepnet::riser_groups(&q.project);
                let gr=groups.iter().find(|gr|gr.stubs.iter().any(|s|s.id==104)).unwrap();
                let load=gr.stubs.iter().find(|s|s.id==104).unwrap().carried;
                assert_eq!(gr.need(load),Some(125.0));
                if !allowed {assert_eq!(q.scorecard.verdict,Verdict::Fail);}
            }
        }
    }

    #[test]
    fn one_blocked_section_counts_once() {
        let (p,_) = chain(&[r#"{"preset":"office","levels":3}"#]);
        for (sys,x,y) in [("",1500,6400),("fire",30000,6200),("cw",30000,6200),("hws",30000,6200)] {
            let mut q=p.clone();
            if !sys.is_empty() {
                q=crate::planscript::preview_script(&q,0,&format!("RISER at=({x},{y}) kind=PIPE sys={sys} to=2")).proj;
            }
            let (n,open)=if sys.is_empty(){(933,0)}else{(939,3)};
            for blocked in [0,1] {
                if blocked>0 {q.add(1,Kind::Column{p:p2(x as f32,y as f32),w:100.0,d:100.0,h:1500.0});}
                let c=score_with_table(&q,&BimCheckConfig::default());
                assert_eq!(c.defects.iter().filter(|d|d.code=="RISER_BLOCKED").count(),blocked);
                let conn=c.check("CONN").unwrap();
                let expected=1.0-(open+blocked) as f32/(n+blocked) as f32;
                assert!((conn.ratio-expected).abs()<0.000001,"{sys} {} {expected} {}",conn.ratio,conn.reason);
                if blocked>0 {assert!(conn.reason.contains("끊김 1") && conn.reason.contains(&(n+blocked).to_string()),"{}",conn.reason);}
            }
        }
    }

    #[test]
    fn report_keeps_explicit_base_after_reload() {
        for (value,given) in [(r#"{"base":"current","level":1}"#,true),(r#"{"level":1}"#,false)] {
            let (p,r)=chain(&["{}",value]);
            let opened:Project=serde_json::from_slice(&serde_json::to_vec(&p).unwrap()).unwrap();
            let rb=opened.run_table.report_brief().unwrap();
            assert_eq!(rb.explicit.contains("base"),given);
            let line=|s:String|s.lines().find(|l|l.contains("base") && l.contains("current")).unwrap().to_owned();
            assert_eq!(line(report_text(&package_current(&p,None,Some(&r),""))),line(report_text(&package_current(&opened,None,None,""))));
        }
    }

    #[test]
    fn new_riser_clashes_do_not_depend_on_the_list_limit() {
        for count in [0,25] {
            let (p,_) = chain(&["{}"]);
            let mut p=crate::planscript::preview_script(&p,0,"PIPE from=(310,6200,3035) to=(480,6200,3035) dn=50 sys=SAN").proj;
            for i in 0..count {
                let x=35000.0+i as f32*2000.0;
                p.add(0,Kind::Column {p:p2(x,1000.0),w:500.0,d:500.0,h:3500.0});
                p.add(0,Kind::Duct {a:p2(x-700.0,1000.0),b:p2(x+700.0,1000.0),w:400.0,h:300.0,z:2500.0,sys:DuctSys::Supply});
            }
            let r=crate::brief::parse_brief_bytes(br#"{"level":1,"base":"current"}"#).unwrap();
            let q=run_autonomous_bim_loop(&p,&r,&offline(),None);
            assert!(q.built && matches!(q.project.get(104).unwrap().kind, Kind::Pipe {dia:100.0,..}),"{count} {:?}",q.project.get(104));
            assert!(q.scorecard.defects.iter().any(|d| d.code=="RISER_UNDERSIZED" && d.element_ids.contains(&104)));
        }
    }

    #[test]
    fn walls_respect_clash_tolerance() {
        let (_,r)=chain(&[r#"{"width_mm":28000,"rooms_x":4,"floor_height_mm":4500,"room_usage":"datacenter","levels":2}"#]);
        assert!(!r.scorecard.defects.iter().any(|d|d.code=="RUN_IN_WALL"));
    }

    #[test]
    fn joined_walls_and_runs_are_rotation_invariant() {
        for k in 0..4 {
            for angle in 0..=180 {
                for off in [0.0, 9.9, 10.1, 20.0] {
                    let (s,c)=(angle as f32 * 0.5).to_radians().sin_cos();
                    let at=|x,y|p2(x*c-y*s+off,y*c+x*s+off);
                    let mut p=Project::blank();
                    for i in 0..10 {
                        let x=i as f32*400.0;
                        let gap=if i==0 {0.0} else {2.0};
                        if k<2 || i==0 {
                            let t=if k==0 && i%2==1 {150.0} else {200.0};
                            p.add(0,Kind::Wall {a:at(x+if k==1 {gap} else {0.0},0.0),b:at(if k<2 {x+400.0} else {4000.0},0.0),t,h:4500.0,wt:crate::model::WallType::Int200});
                        }
                        if k>=2 || i==0 {
                            let dy=if k==3 {0.1} else {0.0};
                            p.add(0,Kind::Duct {a:at(x+if k==2 {gap} else {0.0},if i%2==0 {0.0} else {dy}),b:at(if k>=2 {x+400.0} else {4000.0},if i%2==0 {dy} else {0.0}),w:400.0,h:300.0,z:3000.0,sys:DuctSys::Supply});
                        }
                    }
                    let found=crate::bimcheck::runs_in_walls(&p,5.0);
                    assert_eq!(found.iter().filter(|v|v.4).count(),if k<2 {1} else {10},"{k} {angle} {off}");
                }
            }
        }
    }

    fn crit_on(c: &BimScorecard, code: &str, level: Option<usize>) -> usize {
        c.defects.iter().filter(|d| d.severity == crate::bimcheck::DefectSeverity::Critical && d.code == code && level.is_none_or(|l| d.level == l)).count()
    }

    /// 2d 1.1 (verdict-1): a system left out by one run is left out on its storeys only:
    /// what is drawn on another storey is scored, and a run that has it does not make
    /// faults on a storey whose run left it out; in either order.
    #[test]
    fn left_out_systems_are_per_storey() {
        // ducts left out on 1F; an unconnected duct and three diffusers drawn on 2F
        let (mut p, rec) = chain(&[r#"{"include_duct":false}"#]);
        let l2 = p.push_level("2F".into(), 4_000.0);
        p.add(l2, Kind::Duct { a: p2(2_000.0, 2_000.0), b: p2(8_000.0, 2_000.0), w: 400.0, h: 300.0, z: 3_000.0, sys: DuctSys::Supply });
        for x in [3_000.0, 5_000.0, 7_000.0] {
            p.add(l2, Kind::Terminal { p: p2(x, 6_000.0), size: 450.0, flow: 300.0, z: 2_700.0, sys: DuctSys::Supply });
        }
        let with = rec.card_for(&p);
        let plain = crate::bimcheck::evaluate_bim_gates(&p, &BimCheckConfig::default());
        assert!(crit_on(&plain, "MEP_UNSERVED", Some(l2)) >= 1, "{:?}", criticals(&plain));
        assert_eq!(crit_on(&with, "MEP_UNSERVED", Some(l2)), crit_on(&plain, "MEP_UNSERVED", Some(l2)), "{:?}", criticals(&with));
        assert!(with.check("AIR_SUPPLY").unwrap().reason.contains("1F은 브리프에서 덕트 제외"), "{}", with.check("AIR_SUPPLY").unwrap().reason);
        // a run without trays and one with them, in both orders: no unserved fault
        for steps in [[r#"{"preset":"remodel"}"#, r#"{"preset":"office","floor_height_mm":3600,"level":1}"#], [r#"{"preset":"office","floor_height_mm":3600}"#, r#"{"preset":"remodel","level":1}"#]] {
            let (_, rec) = chain(&steps);
            assert_eq!(crit_on(&rec.scorecard, "MEP_UNSERVED", None), 0, "{steps:?}: {:?}", criticals(&rec.scorecard));
        }
        // sleeves left out on 1F, a run with them on 2F, in both orders
        for steps in [[r#"{"include_sleeves":false}"#, r#"{"preset":"remodel","include_tray":true,"level":1}"#], [r#"{"preset":"remodel","include_tray":true}"#, r#"{"include_sleeves":false,"level":1}"#]] {
            let (_, rec) = chain(&steps);
            let off = if steps[0].contains("include_sleeves") { 0 } else { 1 };
            assert!(!rec.scorecard.defects.iter().any(|d| d.code == "BWO_MISSING_SLEEVE" && d.level == off), "{steps:?}");
        }
    }

    /// 2d 1.1 (verdict-2): the target, the supply pressure and the unread reference
    /// elements of an earlier run stay, in either order.
    #[test]
    fn earlier_targets_and_pressure_stay() {
        for steps in [[r#"{"target_score":99.5}"#, r#"{"level":1}"#], [r#"{}"#, r#"{"level":1,"target_score":99.5}"#]] {
            let (p, rec) = chain(&steps);
            assert_eq!(p.run_table.target().unwrap().value, Some(99.5));
            assert!(rec.scorecard.total_score >= 99.5 && rec.scorecard.verdict == Verdict::Conditional);
            let s=steps[0].replace('}',r#","ref_obstacles":[[[870,6350,3700],[930,6450,3850]]]}"#).replace("{,","{");
            let (p,rec)=chain(&[&s,steps[1]]);
            assert_eq!(p.run_table.target().unwrap().value,Some(99.5));
            assert!(rec.scorecard.total_score >= 99.5 && rec.scorecard.verdict == Verdict::Fail);
            assert!(rec.scorecard.defects.iter().any(|d| d.code == "RISER_BLOCKED"));
            assert!(!rec.scorecard.verdict_reasons.iter().any(|r| r.contains("< 목표")));
        }
        // A real pressure shortfall still exercises the inherited target failure in either order.
        for steps in [[r#"{"target_score":99.5,"fire_supply_mpa":0.1}"#, r#"{"level":1}"#], [r#"{}"#, r#"{"level":1,"target_score":99.5,"fire_supply_mpa":0.1}"#]] {
            let (_, rec) = chain(&steps);
            let c = &rec.scorecard;
            assert_eq!(c.verdict, Verdict::Fail, "{steps:?}: {:?}", c.verdict_reasons);
            assert!(c.verdict_reasons.iter().any(|r| r.contains("< 목표") && r.contains("목표 99.5")), "{:?}", c.verdict_reasons);
        }
        for steps in [[r#"{"fire_supply_mpa":0.1}"#, r#"{"level":1}"#], [r#"{}"#, r#"{"level":1,"fire_supply_mpa":0.1}"#]] {
            let (_, rec) = chain(&steps);
            let c = &rec.scorecard;
            assert!(c.defects.iter().any(|d| d.code == "NFPC_PRESSURE_LOW"), "{steps:?}: {}", c.check("NFPC").unwrap().reason);
            assert!(c.verdict_reasons.iter().any(|r| r.starts_with("급수압 0.10 MPa (")), "{:?}", c.verdict_reasons);
        }
    }

    /// 2d 1.1 (verdict-3, records-3): one storey of three run again: the budget of the
    /// first run is compared once with the storeys it keeps; its plan obstacle and its
    /// tie-in stay with their storey; a box is counted once.
    #[test]
    fn a_storey_run_again_keeps_the_rest_right() {
        // the budget: 1F and 3F together still over 2억
        let (_, rec) = chain(&[r#"{"levels":3,"budget_krw":200000000}"#, "DEL 1", r#"{"level":1,"budget_krw":null}"#]);
        assert_eq!(crit_on(&rec.scorecard, "BUDGET_EXCEEDED", None), 1, "{}", rec.scorecard.check("BUDGET").unwrap().reason);
        assert!(rec.scorecard.check("BUDGET").unwrap().reason.contains("대상 층 1F, 3F 공사비"), "{}", rec.scorecard.check("BUDGET").unwrap().reason);
        // a plan obstacle on 2F, not given again: no fault left from it
        let (_, base) = chain(&[r#"{"levels":3}"#, "DEL 1", r#"{"level":1}"#]);
        let (_, rec) = chain(&[r#"{"levels":3,"external_obstacles":[{"level":1,"cx":5000,"cy":3500,"hw":200,"hd":200}]}"#, "DEL 1", r#"{"level":1}"#]);
        assert_eq!(criticals(&rec.scorecard), criticals(&base.scorecard));
        // 2f 1.2: the obstacle was 2F's row; the row is replaced, so it goes with it
        assert!(rec.model.run_table.rows.iter().all(|r| r.external_obstacles.is_empty()), "{:?}", rec.model.run_table.rows);
        // a tie-in of 2F: not asked of 1F or 3F
        let (_, rec) = chain(&[r#"{"levels":3,"tie_ins":[{"name":"T1","kind":"Pipe","level":1,"x_mm":-2000,"y_mm":8000,"elev_mm":2950,"size_mm":100}]}"#, "DEL 1", r#"{"level":1}"#]);
        assert!(!criticals(&rec.scorecard).iter().any(|c| c.1.contains("T1 없음")), "{:?}", criticals(&rec.scorecard));
        // the same box carried by two parts of the first run counts once
        let boxed = r#"{"levels":3,"floor_height_mm":4000,"include_pipe":false,"include_sleeves":false,"ref_obstacles":[[[0,7000,2500],[24000,9000,3900]]]}"#;
        let (_, one) = chain(&[boxed]);
        let (_, rec) = chain(&[boxed, "DEL 1", r#"{"level":1,"floor_height_mm":4000,"include_pipe":false,"include_sleeves":false}"#]);
        let refs = |c: &BimScorecard| c.defects.iter().filter(|d| d.code == "REF_CLASH").count();
        assert!(refs(&one.scorecard) > 0);
        assert_eq!(refs(&rec.scorecard), refs(&one.scorecard));
        // and the same box given by two runs, one per storey
        let b2 = r#"{"floor_height_mm":4000,"include_pipe":false,"include_sleeves":false,"ref_obstacles":[[[0,7000,2500],[24000,9000,7900]]]}"#;
        let (_, two) = chain(&[b2, &b2.replace("{\"floor", "{\"level\":1,\"floor")]);
        let (_, at_once) = chain(&[&b2.replace("{\"floor", "{\"levels\":2,\"floor")]);
        assert_eq!(refs(&two.scorecard), refs(&at_once.scorecard));
    }

    /// 2d 1.1: three storeys at once, and the same with 2F removed and made again on the
    /// same values: the same verdict, score, critical count and budget comparison.
    /// 2e 2.1, 2.4: the storey made again counts the loads of the storeys round it, so
    /// the riser sizes of the stack are those of the building made at once.
    #[test]
    fn a_storey_made_again_scores_like_at_once() {
        let (_, once) = chain(&[r#"{"levels":3}"#]);
        let (_, again) = chain(&[r#"{"levels":3}"#, "DEL 1", r#"{"level":1}"#]);
        let key = |c: &BimScorecard| (c.verdict, format!("{:.2}", c.total_score), criticals(c).len());
        assert_eq!(key(&again.scorecard), key(&once.scorecard), "{:?}\n{:?}", criticals(&again.scorecard), criticals(&once.scorecard));
        assert_eq!(again.scorecard.check("BUDGET").map(|c| c.ratio), once.scorecard.check("BUDGET").map(|c| c.ratio));
    }

    /// 2d 1.5 (tests-16): fifty storeys, one run each with a budget: scoring once takes
    /// less than 1.5 s; same-system pieces on top of each other are listed up to 50.
    #[test]
    #[ignore = "slow: makes 50 runs one after another (about 2 minutes); run with --ignored"]
    fn many_runs_score_quickly() {
        let mut steps: Vec<String> = vec![r#"{"budget_krw":250000000}"#.to_string()];
        for l in 1..50 {
            steps.push(format!(r#"{{"level":{l},"budget_krw":250000000}}"#));
        }
        let refs: Vec<&str> = steps.iter().map(String::as_str).collect();
        let (mut p, rec) = chain(&refs);
        assert_eq!(p.levels.len(), 50);
        p.name.push('x');
        let t0 = std::time::Instant::now();
        let card = rec.card_for(&p);
        let took = t0.elapsed().as_secs_f32();
        eprintln!("50 storeys, elapsed {took:.6} s, limit < 1.5 s");
        assert!(took < 1.5, "scoring took {took:.2} s");
        assert_eq!(rec.model.run_table.building.budgets.len(), 50);
        assert!(card.check("BUDGET").is_some());
        // 300 ducts in one place: 50 listed, all counted
        let mut q = Project::blank();
        for _ in 0..300 {
            q.add(0, Kind::Duct { a: p2(0.0, 0.0), b: p2(5_000.0, 0.0), w: 400.0, h: 300.0, z: 3_000.0, sys: DuctSys::Supply });
        }
        let c = crate::bimcheck::evaluate_bim_gates(&q, &BimCheckConfig::default());
        assert_eq!(c.defects.iter().filter(|d| d.code == "MEP_STACKED_RUN").count(), 50);
        assert!(c.defect_total >= 300 * 299 / 2, "{}", c.defect_total);
    }

    /// 2d 2.1 (verdict-0): runs along inside a wall are faults; a square crossing is not;
    /// a thin pipe inside a thick wall is a warning. The review's three briefs.
    #[test]
    fn runs_inside_walls_are_found() {
        let mut p = Project::blank();
        let wall = p.add(0, Kind::Wall { a: p2(0.0, 0.0), b: p2(10_000.0, 0.0), t: 150.0, h: 4_500.0, wt: crate::model::WallType::Int200 });
        let across = p.add(0, Kind::Pipe { a: p2(5_000.0, -2_000.0), b: p2(5_000.0, 2_000.0), dia: 100.0, z: 3_000.0, sys: PipeSys::ColdWater });
        let along = p.add(0, Kind::Duct { a: p2(1_000.0, 50.0), b: p2(4_000.0, 50.0), w: 400.0, h: 300.0, z: 3_000.0, sys: DuctSys::Supply });
        let thick = p.add(0, Kind::Wall { a: p2(0.0, 5_000.0), b: p2(10_000.0, 5_000.0), t: 300.0, h: 4_500.0, wt: crate::model::WallType::Ext300 });
        let thin = p.add(0, Kind::Pipe { a: p2(1_000.0, 5_000.0), b: p2(3_000.0, 5_000.0), dia: 25.0, z: 1_000.0, sys: PipeSys::ColdWater });
        let found = crate::bimcheck::runs_in_walls(&p, 5.0);
        assert!(!found.iter().any(|f| f.0 == across), "{found:?}");
        assert!(found.iter().any(|f| (f.0, f.1, f.4) == (along, wall, true) && (f.3 - 3_000.0).abs() < 1.0), "{found:?}");
        assert!(found.iter().any(|f| (f.0, f.1, f.4) == (thin, thick, false)), "{found:?}");
        // 2e 3 (checks-14): exact counts and verdicts: (critical, warning, verdict)
        let found = |j: &str| {
            let res = run_autonomous_bim_loop(&Project::blank(), &crate::brief::parse_brief_bytes(j.as_bytes()).unwrap(), &offline(), None);
            let n = |sev| res.scorecard.defects.iter().filter(|d| d.code == "RUN_IN_WALL" && d.severity == sev).count();
            (n(crate::bimcheck::DefectSeverity::Critical), n(crate::bimcheck::DefectSeverity::Warning), res.scorecard.verdict)
        };
        // 2f 2.1: 3 pieces over the limit alone, and 2 more joined in line with them
        assert_eq!(found(r#"{"preset":"datacenter","cmh_per_terminal":300}"#), (0, 0, Verdict::Conditional));
        assert_eq!(found(r#"{"preset":"datacenter","cmh_per_terminal":280}"#), (5, 0, Verdict::Fail));
        assert_eq!(found(r#"{"preset":"ward","tie_ins":[{"name":"T1","kind":"Duct","level":0,"x_mm":24000,"y_mm":6800,"elev_mm":3400,"size_mm":200}]}"#), (0,0,Verdict::Conditional));
        assert_eq!(found(r#"{"preset":"ward","terminal_spacing_mm":3500,"tie_ins":[{"name":"T1","kind":"Duct","level":0,"x_mm":24000,"y_mm":0,"elev_mm":3400,"size_mm":400}]}"#), (1, 0, Verdict::Fail));
        // DN100 on the centre line of a 150 mm wall: its outer diameter 114.3 is more than
        // 150 - 50, so critical (2e answer: outer diameters); DN50 (60.5) stays a warning
        assert_eq!(found(r#"{"preset":"office","tie_ins":[{"name":"T1","kind":"Pipe","level":0,"x_mm":24000,"y_mm":6800,"elev_mm":2950,"size_mm":100}]}"#), (1, 0, Verdict::Fail));
        assert_eq!(found(r#"{"preset":"office","tie_ins":[{"name":"T1","kind":"Pipe","level":0,"x_mm":24000,"y_mm":6800,"elev_mm":2950,"size_mm":50}]}"#), (0, 1, Verdict::Fail)); // DN50 fits the wall, but adds a fork downstream of DN25
        // the default office has none
        assert_eq!(found("{}"), (0, 0, Verdict::Conditional));
        // checks-0: runs on a wall face only (depth 0): none, the verdict stays
        assert_eq!(found(r#"{"levels":2,"width_mm":18000,"depth_mm":20000,"rooms_x":5,"cmh_per_terminal":400}"#), (0, 0, Verdict::Conditional));
        assert_eq!(found(r#"{"preset":"cleanroom","corridor_mm":2000,"cmh_per_terminal":200}"#), (0, 0, Verdict::Conditional));
        // 2d 2.1: a tie-in made through an obstacle passes its pieces to be counted again
        let rb = crate::brief::parse_brief_bytes(br#"{"preset":"ward","terminal_spacing_mm":3500,"tie_ins":[{"name":"T1","kind":"Duct","level":0,"x_mm":24000,"y_mm":0,"elev_mm":3400,"size_mm":400}]}"#).unwrap();
        let res = run_autonomous_bim_loop(&Project::blank(), &rb, &offline(), None);
        assert!(res.issues.iter().any(|i| i.stage == "tie_in"), "{:?}", res.issues);
        for i in res.issues.iter().filter(|i| i.stage == "tie_in") {
            assert_eq!(i.kind, crate::bimcheck::IssueKind::Blocked, "{i:?}");
            assert!(!i.ids.is_empty() && i.ids.iter().all(|id| res.project.get(*id).is_some_and(|e| e.mark == "T1")), "{i:?}");
        }
    }

    /// 2d 2.3 (input-0): a reference box across the risers between 1F and 2F: the two
    /// chilled-water risers (900, 6200), (1200, 6200) and the drain riser (1500, 6200),
    /// 3 critical by hand; the same building without the box has none.
    #[test]
    fn reference_boxes_block_risers() {
        let run = |j: &str| run_autonomous_bim_loop(&Project::blank(), &crate::brief::parse_brief_bytes(j.as_bytes()).unwrap(), &offline(), None).scorecard;
        let by_box = |c: &BimScorecard| c.defects.iter().filter(|d| d.code == "RISER_BLOCKED" && d.message.contains("층간 자리를 막습니다")).count();
        let c = run(r#"{"levels":2,"ref_obstacles":[[[600,5900,3700],[1700,6700,3850]]]}"#);
        assert_eq!(by_box(&c), 3, "{:?}", c.defects.iter().filter(|d| d.code == "RISER_BLOCKED").map(|d| &d.message).collect::<Vec<_>>());
        assert_eq!(c.verdict, Verdict::Fail);
        assert_eq!(by_box(&run(r#"{"levels":2}"#)), 0);
    }

    #[test]
    fn pipe_buried_in_reference_slab() {
        let slab = ([-1000.0,-1000.0,3700.0],[30000.0,20000.0,3900.0]);
        let mut rb = crate::brief::parse_brief_bytes(br#"{"levels":2}"#).unwrap();
        rb.brief.ref_obstacles.push(slab);
        rb.brief.ref_slabs.push(slab);
        let r = run_autonomous_bim_loop(&Project::blank(), &rb, &offline(), None);
        for (level,z) in [(0,3800.0),(1,-100.0)] {
            let mut p = r.project.clone();
            let id = p.add(level, crate::model::Kind::Pipe { a: crate::model::p2(24500.0,1000.0), b: crate::model::p2(24500.0,6000.0), dia:100.0,z,sys:crate::model::PipeSys::ColdWater });
            let c = score_with_table(&p, &BimCheckConfig::default());
            assert_eq!(c.defects.iter().filter(|d| d.code=="REF_CLASH" && d.element_ids.contains(&id)).count(),1,"{level} {z}");
        }
    }

    /// 2d 2.3 / 4.2: a slab of the reference IFC between two storeys: risers pass through
    /// it, what stands on the floor above is noted only; the same box as an obstacle
    /// blocks the risers.
    #[test]
    fn reference_slabs_let_risers_through() {
        let slab = ([-1_000.0, -1_000.0, 3_700.0], [30_000.0, 20_000.0, 3_900.0]);
        let run = |as_slab: bool| {
            let mut rb = crate::brief::parse_brief_bytes(br#"{"levels":2}"#).unwrap();
            rb.brief.ref_obstacles.push(slab);
            if as_slab {
                rb.brief.ref_slabs.push(slab);
            }
            run_autonomous_bim_loop(&Project::blank(), &rb, &offline(), None).scorecard
        };
        let blocked = |c: &BimScorecard| c.defects.iter().filter(|d| d.code == "RISER_BLOCKED" && d.message.contains("층간 자리를 막습니다")).count();
        let as_box = run(false);
        assert!(blocked(&as_box) > 0);
        let c = run(true);
        assert_eq!(blocked(&c), 0, "{:?}", c.defects.iter().filter(|d| d.code == "RISER_BLOCKED").map(|d| &d.message).collect::<Vec<_>>());
        assert!(!c.defects.iter().any(|d| d.code == "REF_CLASH" && d.level == 1 && d.severity == crate::bimcheck::DefectSeverity::Critical), "{:?}", c.defects.iter().filter(|d| d.code == "REF_CLASH").map(|d| &d.message).collect::<Vec<_>>());
        assert!(c.defects.iter().any(|d| d.code == "REF_SLAB_AT_FLOOR" && d.message.contains("0 mm 차이")), "{:?}", c.defects.iter().map(|d| &d.code).collect::<Vec<_>>());
        assert_eq!(c.verdict, crate::bimcheck::Verdict::Conditional, "{}", c.headline());
    }

    /// 2d 2.2 (verdict-4, tests-3): diffuser places a run could not fill are counted on
    /// the model: critical while empty, gone once a diffuser is in the cell.
    #[test]
    fn diffuser_places_left_empty_are_counted() {
        for (j, want) in [(r#"{"preset":"cleanroom","corridor_mm":1400}"#, 5usize), (r#"{"preset":"cleanroom","corridor_mm":1400,"width_mm":36000,"rooms_x":5}"#, 7)] {
            let rb = crate::brief::parse_brief_bytes(j.as_bytes()).unwrap();
            let res = run_autonomous_bim_loop(&Project::blank(), &rb, &offline(), None);
            let nr = |c: &BimScorecard| c.defects.iter().filter(|d| d.code == "FIXTURE_NO_ROOM" && d.severity == crate::bimcheck::DefectSeverity::Critical).map(|d| d.measured.trim_end_matches('개').parse::<usize>().unwrap()).sum::<usize>();
            if want == 7 {
                let cells: Vec<_> = res.issues.iter().filter_map(|i| i.cell.as_ref()).collect();
                assert_eq!(cells.len(), 7);
                assert!(cells.iter().all(|c| c.half >= 600.0), "{cells:?}");
                assert!(res.scorecard.defects.iter().any(|d| d.code == "FIXTURE_NO_ROOM" && d.message.contains("12개 중 7개")));
            }
            assert_eq!(nr(&res.scorecard), want, "{j}: {:?}", res.scorecard.defects.iter().filter(|d| d.code == "FIXTURE_NO_ROOM").map(|d| &d.message).collect::<Vec<_>>());
            assert!(res.scorecard.defects.iter().any(|d| d.code == "FIXTURE_NO_ROOM" && d.message.contains("복도 디퓨저") && d.message.contains("개 중")), "{j}");
            assert_eq!(res.scorecard.verdict, Verdict::Fail, "{j}");
            // fill every empty cell with a diffuser: nothing left
            let rec = RunRecord::of(&res, None, &BimCheckConfig::default());
            let mut p = res.project.clone();
            for c in res.issues.iter().filter_map(|i| i.cell.as_ref()) {
                p.add(0, Kind::Terminal { p: p2(c.at[0], c.at[1]), size: 450.0, flow: 300.0, z: 2_700.0, sys: DuctSys::Supply });
            }
            assert_eq!(nr(&rec.card_for(&p)), 0, "{j}");
        }
    }

    /// 2d 2.5 (verdict-6): the gap a clearance warning gives is the real one (runs
    /// widened across their width only): 26 x 19.5 m, rooms_x 5.
    #[test]
    fn clearance_gaps_are_real() {
        let rb = crate::brief::parse_brief_bytes(br#"{"width_mm":26000,"depth_mm":19500,"rooms_x":5,"terminal_spacing_mm":5500}"#).unwrap();
        let res = run_autonomous_bim_loop(&Project::blank(), &rb, &offline(), None);
        let rc: Vec<&crate::bimcheck::BimDefect> = res.scorecard.defects.iter().filter(|d| d.code == "ROUTE_CLEARANCE").collect();
        // the review measured 562.5 mm to the nearest duct drop with the pipe's nominal
        // size; with its outer diameter (DN25, 34 mm) it is 558 mm. Before 2d 2.5: 143 mm
        let gaps: Vec<f32> = rc.iter().filter_map(|d| d.message.split("틈 ").nth(1)?.split(" mm").next()?.parse().ok()).collect();
        assert_eq!(gaps.len(), rc.len(), "{:?}", rc.iter().map(|d| &d.message).collect::<Vec<_>>());
        assert!(gaps.iter().any(|g| (540.0..=580.0).contains(g)), "{gaps:?}");
        assert!(gaps.iter().all(|g| *g > 300.0), "{gaps:?}");
    }

    /// 2d 2.6 (verdict-8, verdict-10, verdict-11): BIMCHECK shows every reason that
    /// decides, `확인 필요` with its items and ratios, storeys by name with their codes.
    #[test]
    fn bimcheck_tells_every_reason() {
        let res = run_autonomous_bim_loop(&Project::blank(), &crate::brief::parse_brief_bytes(b"{}").unwrap(), &offline(), None);
        let mut p = res.project.clone();
        let heads: std::collections::BTreeSet<u64> = p.elements.iter().filter(|e| matches!(e.kind, Kind::Sprinkler { .. })).map(|e| e.id).skip(1).collect();
        p.remove(&heads);
        let out = crate::planscript::preview_script_with(&p, 0, "BIMCHECK", None);
        let msg = out.outcomes.iter().map(|o| o.message.clone()).collect::<Vec<_>>().join(" ");
        assert!(msg.contains("확인 필요 1건 (가정값 항목 비율 0.5 미만: COVERAGE 0."), "{msg}");
        // a clash on B1 below the run's 1F: named B1, with its code
        let mut p = Project::blank();
        p.levels.insert(0, crate::model::Level { name: "B1".into(), elev: -4_000.0, height: 4_000.0 });
        p.levels.truncate(2);
        p.make_default_views();
        let mut rb = crate::brief::parse_brief_bytes(br#"{"level":1,"floor_height_mm":4000}"#).unwrap();
        rb.base = Some(crate::brief::BriefBase::Current);
        let res = run_autonomous_bim_loop(&p, &rb, &offline(), None);
        let rec = RunRecord::of(&res, None, &BimCheckConfig::default());
        let mut q = res.project.clone();
        q.add(0, Kind::Duct { a: p2(1_000.0, 1_000.0), b: p2(5_000.0, 1_000.0), w: 400.0, h: 300.0, z: 3_000.0, sys: DuctSys::Supply });
        q.add(0, Kind::Pipe { a: p2(3_000.0, 0.0), b: p2(3_000.0, 2_000.0), dia: 100.0, z: 3_000.0, sys: crate::model::PipeSys::ColdWater });
        let c = rec.card_for(&q);
        assert!(c.verdict_reasons.iter().any(|r| r.starts_with("대상 밖 B1: 심각 1건 (CLASH_HARD_3D)")), "{:?}", c.verdict_reasons);
        let out = crate::planscript::preview_script_with(&q, 0, "BIMCHECK", Some(&rec));
        let msg = out.outcomes.iter().map(|o| o.message.clone()).collect::<Vec<_>>().join(" ");
        assert!(msg.contains("대상 밖 B1: 심각 1건 (CLASH_HARD_3D)") && msg.contains("심각 결함"), "{msg}");
    }

    /// 2d 1.2: `사용한 입력` says which run each storey's values came from; with a changed
    /// model, the riser stubs and the widest spacing are counted on the model now.
    #[test]
    fn report_tells_each_storeys_run_and_counts_again() {
        let (p, rec) = chain(&[r#"{"levels":2}"#, r#"{"level":2,"include_tray":false}"#]);
        let md = |pkg: &DeliveryPackage| String::from_utf8_lossy(&pkg.files.iter().find(|(k, _)| k == "bim-verification-report.md").unwrap().1).to_string();
        let r = md(&package_current(&p, None, Some(&rec), ""));
        assert!(r.contains("층마다 쓴 실행의 값"), "{r}");
        assert!(r.contains("| 3F | 3F 실행, 마지막 실행 | 기본값 | 3900 | 550 | 덕트, 배관, 슬리브 |"), "{}", r.lines().filter(|l| l.starts_with("| ")).take(6).collect::<Vec<_>>().join("\n"));
        assert!(r.contains("| 1F~2F | 1F~2F 실행 | 기본값 | 3900 | 550 | 덕트, 배관, 트레이, 슬리브 |"), "{r}");
        let mut q = p.clone();
        q.elements.retain(|e| !matches!(e.kind, Kind::Terminal{..}));
        let changed=md(&package_current(&q,None,Some(&rec),""));
        assert!(changed.contains("지금 모델의 입상 스텁 4개") && changed.contains("간격을 잴 실이 없음"));
        assert!(!changed.contains("## 문제 목록") && changed.contains("층마다 쓴 실행의 값"));
        let stub = q.elements.iter().find(|e| e.level == 2 && matches!(e.kind, Kind::Pipe { .. })).map(|e| e.id).unwrap();
        q.remove(&[stub].into_iter().collect());
        let r = md(&package_current(&q, None, Some(&rec), ""));
        assert!(!r.contains("실행 직후 (지금 모델에서 다시 세지 않음)"), "{r}");
        assert!(r.contains("지금 모델의 입상 스텁 ") || !rec.notes.iter().any(|n| n.starts_with("입상 스텁 ")), "{r}");
    }

    /// 2e 1.1 (storeys-2, 5, 10; tests-18): above and below by floor height, floors
    /// within 1 mm neither; a run of n storeys goes up from its storey by height.
    #[test]
    fn storeys_go_by_floor_height() {
        let p = storeys(&[("3F", 7_800.0, 3_900.0), ("1F", 0.0, 3_900.0), ("1F-b", 0.5, 3_900.0), ("2F", 3_900.0, 3_900.0)]);
        // 2g 1.2: below 2F are 1F and 1F-b on one floor, which names cannot tell apart
        assert_eq!((p.level_above(1), p.level_above(2), p.level_below(1), p.level_below(3)), (Some(3), Some(3), None, None));
        assert_eq!(p.next_storey_problem(3, false).as_deref(), Some("2F에서 같은 높이의 층이 여러 개입니다 (1F, 1F-b). 층 번호를 지정하세요"));
        assert_eq!(p.storeys_up(1, 3).0, vec![1, 3, 0]);
        assert_eq!(p.storeys_between(0, 1).0, vec![1, 3, 0]);
        assert_eq!(run_storeys(&p, 3, 3, false).0, vec![3, 0, 4], "one new storey on top");
        // RISER with no `to` goes to the storey above by height; the note names the span
        let pv = crate::planscript::preview_script_with(&p, 1, "RISER at=(1000,1000) kind=PIPE sys=fire", None);
        let notes: Vec<(usize, &str)> = pv.proj.elements.iter().map(|e| (e.level, e.note.as_str())).collect();
        assert_eq!(notes.len(), 2, "{notes:?}");
        assert!(notes.iter().all(|(l, n)| [1, 3].contains(l) && n.starts_with("RISER 1F->2F ")), "{notes:?}");
        // SHAFT: one riser per system over all its storeys
        let pv = crate::planscript::preview_script_with(&p, 1, "SHAFT pos=(3000,1000) levels=4", None);
        let fp: Vec<&str> = pv.proj.elements.iter().filter(|e| e.note.starts_with("RISER ") && e.note.contains("SAN")).map(|e| e.note.as_str()).collect();
        assert!(fp.len() == 4 && fp.iter().all(|n| n.starts_with("RISER 1F->3F ")), "{fp:?}");
        assert!(pv.proj.elements.iter().any(|e| matches!(&e.kind, Kind::Text { s, .. } if s == "BWO-SHAFT-2F") && e.level == 3));
        // a run of 3 storeys from 1F on this list: 1F, 2F, 3F, not the list's next ones
        let mut rb = crate::brief::parse_brief_bytes(br#"{"level":1,"levels":3,"floor_height_mm":3900}"#).unwrap();
        rb.base = Some(crate::brief::BriefBase::Current);
        let res = run_autonomous_bim_loop(&storeys(&[("2F", 3_900.0, 3_900.0), ("1F", 0.0, 3_900.0), ("3F", 7_800.0, 3_900.0)]), &rb, &offline(), None);
        assert_eq!((res.project.levels.len(), res.levels.0.clone()), (3, vec![1, 0, 2]));
        assert!(res.project.elements.iter().any(|e| e.level == 2 && matches!(e.kind, Kind::Room { .. })));
    }

    #[test]
    fn shaft_cutoff_checks_the_whole_last_elevation() {
        for dz in [0., 0.5, 1.] {
            for rev in [false, true] {
                let mut items = [("1F", 0., 3900.), ("2F", 3900., 3900.), ("2F-b", 3900. + dz, 3900.), ("3F", 7800., 3900.)];
                if rev { items.reverse(); }
                let p = storeys(&items);
                for name in ["2F-b", "2F"] {
                    let at = items.iter().position(|x| x.0 == name).unwrap();
                    let mut q = p.clone();
                    macro_multi_story_shaft_in(&mut q, Some(at), 2, 3000., 1000.).unwrap();
                    let bytes = serde_json::to_vec(&q).unwrap();
                    let mut back: Project = serde_json::from_slice(&bytes).unwrap();
                    let links = crate::mepnet::riser_links(&back);
                    assert_eq!(links.len(), 6);
                    for link in links {
                        assert_eq!(back.get(link.upper).unwrap().level, at);
                        assert_eq!(back.level_name(link.lower_level), "1F");
                        assert!(back.get(link.lower).unwrap().note.split_whitespace().any(|s| s == format!("UP={name}")));
                    }
                    assert_eq!(back.elements.len(), 14);
                    macro_multi_story_shaft_in(&mut back, Some(at), 2, 3000., 1000.).unwrap();
                    assert_eq!(serde_json::to_vec(&back).unwrap(), bytes);
                }
                for at in [None, Some(0), Some(3)] {
                    let mut q = p.clone();
                    assert!(macro_multi_story_shaft_in(&mut q, at, 2, 3000., 1000.).unwrap_err().contains("같은 높이"));
                    assert_eq!(serde_json::to_vec(&p).unwrap(), serde_json::to_vec(&q).unwrap());
                }
            }
        }
    }

    #[test]
    fn shaft_same_height_selection_stays_with_its_tower() {
        for rev in [false, true] {
            let mut floors = [("B1", -3900., 3900.), ("A동 1F", 0., 3900.), ("A동 1층", 0.5, 3900.), ("B동 1F", 0., 3900.), ("옥상", 3900., 3900.)];
            if rev { floors.reverse(); }
            let idx = |name: &str| floors.iter().position(|f| f.0 == name).unwrap();
            let p = storeys(&floors);
            assert_eq!(p.storey_columns().len(), 2);
            for name in ["A동 1F", "A동 1층", "B동 1F"] {
                for n in [2, if name == "B동 1F" { 3 } else { 4 }] {
                    let mut q = p.clone();
                    macro_multi_story_shaft_in(&mut q, Some(idx(name)), n, 3000., 1000.).unwrap();
                    let bytes = serde_json::to_vec(&q).unwrap();
                    let mut back: Project = serde_json::from_slice(&bytes).unwrap();
                    let links = crate::mepnet::riser_links(&back);
                    assert_eq!(links.len(), if n == 2 { 6 } else { 12 });
                    for l in links {
                        let pair = (l.lower_level, back.get(l.upper).unwrap().level);
                        assert!(pair == (idx("B1"), idx(name)) || (n > 2 && pair == (idx(name), idx("옥상"))));
                    }
                    macro_multi_story_shaft_in(&mut back, Some(idx(name)), n, 3000., 1000.).unwrap();
                    assert_eq!(bytes, serde_json::to_vec(&back).unwrap());
                }
            }
            for shared in ["B1", "옥상"] {
                let mut q = p.clone();
                assert!(macro_multi_story_shaft_in(&mut q, Some(idx(shared)), 2, 3000., 1000.).is_err());
                assert_eq!(serde_json::to_vec(&q).unwrap(), serde_json::to_vec(&p).unwrap());
            }
        }
    }

    #[test]
    fn shaft_sections_leave_the_tray_clear() {
        let mut p = storeys(&[("1F", 0., 3900.), ("2F", 3900., 3900.), ("3F", 7800., 3900.)]);
        macro_multi_story_shaft_in(&mut p, Some(1), 3, 3000., 1000.).unwrap();
        let links = crate::mepnet::riser_links(&p);
        assert_eq!(links.len(), 12);
        assert_eq!(links.iter().map(|l| l.len_mm).sum::<f32>(), 46800.);
        assert!(crate::mepnet::runs_through_risers(&p, 10.).is_empty());
        assert!(!evaluate_bim_gates(&p, &BimCheckConfig::default()).defects.iter().any(|d| d.code == "RISER_BLOCKED"));
    }

    #[test]
    fn shaft_horizontal_sections_respect_contact_height_and_storey() {
        let levels = [("1F", 0., 3900.), ("2F", 3900., 3900.), ("3F", 7800., 3900.), ("4F", 11700., 3900.)];
        let underside = 2600. - 114.3 / 2.;
        for (floor, x, y, h, blocked) in [
            ("2F", 2900., 1800., 3900., true),
            ("2F", 2900., 1600., 3900., true),
            ("2F", 2800., 1800., 3900., false),
            ("2F", 2810., 1800., 3900., false),
            ("2F", 2811., 1800., 3900., true),
            ("2F", 2900., 1945., 3900., true), // 12.15 mm by OD, only 5 mm by DN
            ("2F", 2900., 1800., underside + 9., false),
            ("2F", 2900., 1800., 2552.85, false),
            ("2F", 2900., 1800., 2552.8506, true),
            ("2F", 2900., 1800., 2552.86, true),
            ("2F", 2900., 1800., underside + 11., true),
            ("4F", 2900., 1800., 3900., false),
            ("1F", 2900., 1800., 6500., true),
        ] {
            for reverse in [false, true] {
                let mut p = storeys(&levels);
                if reverse { p.levels.reverse(); }
                let l = p.levels.iter().position(|a| a.name == floor).unwrap();
                p.add(l, Kind::Column { p: p2(x, y), w: 200., d: 200., h });
                let before = serde_json::to_vec(&p).unwrap();
                let result = macro_multi_story_shaft(&mut p, 3, 3000., 1000.);
                assert_eq!(result.is_err(), blocked, "{floor} {x} {y} {h} {reverse}: {result:?}");
                if let Err(why) = result {
                    assert!(why.contains("간섭") && why.contains("#1"), "{why}");
                    assert!(!why.contains("깊이 10.000mm"), "{why}");
                    if h == 2552.86 { assert!(why.contains("10.010mm") && why.contains("허용 10mm 초과"), "{why}"); }
                    assert_eq!(before, serde_json::to_vec(&p).unwrap());
                } else {
                    let links = crate::mepnet::riser_links(&p);
                    assert_eq!(links.len(), 12);
                    assert_eq!(links.iter().map(|l| l.len_mm).sum::<f32>(), 46800.);
                    assert!(!evaluate_bim_gates(&p, &BimCheckConfig::default()).defects.iter().any(|d| d.code == "CLASH_HARD_3D"));
                }
            }
        }
    }

    #[test]
    fn shaft_checks_real_section_and_obstruction_before_commit() {
        let mut p = storeys(&[("1F", 0., 3900.), ("2F", 3900., 3900.), ("3F", 7800., 3900.)]);
        let sa = p.add(1, Kind::Duct { a: p2(2900., 700.), b: p2(3100., 700.), w: 500., h: 300., z: 3100., sys: DuctSys::Supply });
        p.get_mut(sa).unwrap().note = "RISER 1F->3F SA OUT=3100,700 END=B".into();
        let old = serde_json::to_vec(p.get(sa).unwrap()).unwrap();
        let mut bad = p.clone();
        bad.add(1, Kind::Column { p: p2(3100., 150.), w: 200., d: 200., h: 3900. });
        let before = serde_json::to_vec(&bad).unwrap();
        let why = macro_multi_story_shaft(&mut bad, 3, 3000., 1000.).unwrap_err();
        assert!(why.contains("2F") && why.contains("기둥"), "{why}");
        assert_eq!(before, serde_json::to_vec(&bad).unwrap());
        p.add(1, Kind::Column { p: p2(3500., 150.), w: 200., d: 200., h: 3900. });
        macro_multi_story_shaft(&mut p, 3, 3000., 1000.).unwrap();
        assert_eq!(old, serde_json::to_vec(p.get(sa).unwrap()).unwrap());
        assert_eq!(p.elements.len(), 22);
        let links = crate::mepnet::riser_links(&p);
        assert_eq!(links.len(), 12);
        assert_eq!(links.iter().map(|l| l.len_mm).sum::<f32>(), 46800.);
        let runs: Vec<_> = p.elements.iter().filter_map(crate::mepnet::run_of).collect();
        assert_eq!(runs.iter().map(|r| r.len()).sum::<f32>(), 3600.);
        assert_eq!(runs.iter().filter(|r| r.class == crate::mepnet::RunClass::Tray(crate::model::TraySys::Power) && r.a.y == 150.).count(), 3);
        let bytes = serde_json::to_vec(&p).unwrap();
        macro_multi_story_shaft(&mut p, 3, 3000., 1000.).unwrap();
        assert_eq!(bytes, serde_json::to_vec(&p).unwrap());
    }

    #[test]
    fn office_branches_and_feeders_are_checked_together() {
        for levels in [1, 3] {
            let mut b = BimProgramBrief::from_preset(BriefPreset::OfficeStandard);
            (b.levels, b.width_mm, b.depth_mm, b.rooms_x, b.budget_krw) = (levels, 28000., 20000., 4, None);
            let r = run_autonomous_bim_loop(&Project::blank(), &rb(&b), &offline(), None);
            check_routes("office 28x20", &r.project);
            let rep = crate::kecpanel::evaluate_kec_panels(&r.project, crate::kecpanel::KecSupplyMode::LowVoltage);
            assert_eq!(rep.violation_count, 0);
            // W3: an assumed 2,400 W outlet circuit on each panel (was one per storey):
            // EP-101 0.7 x 1,000 + 0.5 x 2,400 + 0.8 x 5,500 = 6,300 W, EP-102 0.7 x 1,040 +
            // 1,200 + 4,400 = 6,328 W (was 11.428 kW a storey)
            assert!((rep.total_demand_kw - 12.628 * levels as f32).abs() < 0.001, "{}", rep.total_demand_kw);
            assert_eq!(rep.panels.len(), 2 * levels);
            if levels == 3 {
                let mut mixed = r.project.clone();
                mixed.elements.retain(|e| e.level != 1 || !matches!(e.kind, Kind::Tray { .. }));
                let msg = report_text(&package_current(&mixed, None, None, ""));
                let line = msg.lines().find(|l| l.starts_with("- KEC Panelboards")).unwrap();
                // W3: all 6 panels; 2F without trays: its 6 lighting and 2 AHU circuits by
                // |dx|+|dy| (was "5면", lowest id, "연결이 불분명한 층만")
                assert!(line.contains("6면") && line.contains("전력 트레이 추적 16, |dx|+|dy| 추정 8") && !line.contains("최소 ID"), "{line}");
            }
            for p in rep.panels {
                assert!(p.main_breaker.kec_ok);
                // W3: lighting split into circuits (split_lighting), was one "Lighting 25EA"
                let lights: Vec<_> = p.branches.iter().filter(|x| x.category == crate::kecpanel::KecLoadCategory::Lighting).collect();
                assert_eq!(lights.len(), 3);
                assert!(lights.iter().all(|l| l.selection.voltage_drop_pct > p.feeder_drop_pct && l.selection.voltage_drop_pct <= 3.));
            }
            assert!(r.scorecard.total_score >= 95.);
            assert!(!r.scorecard.defects.iter().any(|d| matches!(d.code.as_str(), "VERTICAL_LINK_SHADOWED" | "KEC_PANEL_NG")));
            // No unique allocation: retain one floor schedule and check
            // the larger feeder needed even with a passing 2.5 mm² main.
            let mut combined = r.project.clone();
            combined.elements.retain(|e| !matches!(e.kind, Kind::Panel { .. }) || e.note == "ZONE=1");
            let rep = crate::kecpanel::evaluate_kec_panels(&combined, crate::kecpanel::KecSupplyMode::LowVoltage);
            assert_eq!(rep.panels.len(), levels);
            for p in rep.panels {
                // W3 (W1 sizing): largest phase 2 x 7.865 (AHU) + 6.061 (outlet) = 21.79 A ->
                // 30AT (no 25 in the table), 4 mm2 at 40 C: 42 x Kt 0.91 = 38.22 A (was 25AT, Iz 28)
                assert!((p.main_breaker.design_current_a - 21.790).abs() < 0.005, "{}", p.main_breaker.design_current_a);
                assert_eq!(p.main_breaker.at_a, 30);
                assert_eq!(p.main_breaker.cable_mm2, 4.);
                assert!((p.main_breaker.allowable_iz_a - 38.22).abs() < 1e-3);
                assert!(p.main_breaker.kec_ok && p.branches.iter().all(|b| b.selection.kec_ok));
                // W3: the 51 lights in 6 circuits (was one "Lighting 51EA")
                let lights: Vec<_> = p.branches.iter().filter(|b| b.category == crate::kecpanel::KecLoadCategory::Lighting).collect();
                assert_eq!(lights.iter().map(|b| b.connected_w as usize / 40).collect::<Vec<_>>(), [9, 9, 9, 8, 8, 8]);
                for light in lights {
                    assert!((light.selection.voltage_drop_pct - p.feeder_drop_pct - 35.6 * light.length_m
                        * light.selection.design_current_a / (2200. * light.selection.cable_mm2)).abs() < 1e-4);
                }
            }
        }
    }

    #[test]
    fn shaft_uses_only_the_selected_drawing_at_one_elevation() {
        for offset in [0.0, 0.5, 1.0] {
            let p = storeys(&[("3F", 7800., 3900.), ("1F", 0., 3900.), ("1F-b", offset, 3900.), ("2F", 3900., 3900.)]);
            for at in [1, 2] {
                let mut q = p.clone();
                let result = macro_multi_story_shaft_in(&mut q, Some(at), 4, 3000., 1000.).unwrap();
                assert!(result.warn && result.text.contains("층간 연결 12개 확인") && result.text.contains("스텁만"));
                assert_eq!(q.elements.len(), 28);
                let bytes = serde_json::to_vec(&q).unwrap();
                let mut reopened: Project = serde_json::from_slice(&bytes).unwrap();
                let links = crate::mepnet::riser_links(&reopened);
                assert_eq!(links.len(), 12);
                assert_eq!(links.iter().filter(|l| l.lower_level == at).count(), 6);
                assert_eq!(links.iter().filter(|l| l.lower_level == 3).count(), 6);
                assert!(links.iter().all(|l| l.len_mm >= 3899.));
                macro_multi_story_shaft_in(&mut reopened, Some(at), 4, 3000., 1000.).unwrap();
                assert_eq!(bytes, serde_json::to_vec(&reopened).unwrap());
                assert!(macro_multi_story_shaft_in(&mut reopened, Some(3-at), 4, 3000., 1000.).is_err());
                assert_eq!(bytes, serde_json::to_vec(&reopened).unwrap());
            }
            for at in [None, Some(3)] {
                let mut q = p.clone();
                assert!(macro_multi_story_shaft_in(&mut q, at, 4, 3000., 1000.).unwrap_err().contains("같은 높이"));
                assert_eq!(serde_json::to_vec(&p).unwrap(), serde_json::to_vec(&q).unwrap());
            }
        }
    }

    /// 2e 1.2 (storeys-7): the number of a storey comes from the mark at the end of its
    /// name only; PH, R, M and 옥탑 stay on it; two storeys with one mark are told apart.
    #[test]
    fn storey_numbers_come_from_the_mark_at_the_end() {
        let tag = |names: &[&str], i: usize| {
            let v: Vec<(&str, f32, f32)> = names.iter().enumerate().map(|(k, n)| (*n, k as f32 * 3_900.0, 3_900.0)).collect();
            storeys(&v).storey_tag(i)
        };
        assert_eq!(tag(&["101동 2F"], 0), "2");
        assert_eq!((tag(&["101동 2F", "102동 2F"], 0), tag(&["101동 2F", "102동 2F"], 1)), ("101동-2".to_string(), "102동-2".to_string()));
        assert_eq!((tag(&["5F", "5F"], 0), tag(&["5F", "5F"], 1)), ("5".to_string(), "5-2".to_string()));
        assert_eq!((tag(&["PH1"], 0), tag(&["M2"], 0), tag(&["R1"], 0), tag(&["B1F"], 0), tag(&["지하2층"], 0), tag(&["BF1"], 0), tag(&["P2"], 0), tag(&["Level 3"], 0)), ("PH1".into(), "M2".into(), "R1".into(), "B1".into(), "B2".into(), "B1".into(), "B2".into(), "3".into()));
        // no mark at the end: the place from the bottom
        assert_eq!((tag(&["1F", "2F 기계실"], 1), tag(&["1F", "Zone3"], 1), tag(&["1F", "Area 51"], 1)), ("2".to_string(), "2".to_string(), "2".to_string()));
        let next = |v: &[(&str, f32, f32)]| storeys(v).next_level_name();
        assert_eq!(next(&[("B2", -8_000.0, 4_000.0), ("B1", -4_000.0, 4_000.0)]), "1F");
        assert_eq!(next(&[("BF2", -8_000.0, 4_000.0), ("BF1", -4_000.0, 4_000.0)]), "1F");
        assert_eq!(next(&[("P2", -8_000.0, 4_000.0), ("P1", -4_000.0, 4_000.0)]), "1F");
        assert_eq!(next(&[("BF2", -8_000.0, 4_000.0)]), "BF1");
        assert_eq!(next(&[("101동 1F", 0.0, 3_900.0), ("101동 2F", 3_900.0, 3_900.0)]), "101동 3F");
        assert_eq!(next(&[("101동 B1", -3_900.0, 3_900.0)]), "101동 1F");
        assert_eq!(next(&[("PH1", 0.0, 3_900.0)]), "PH2");
        assert_eq!(next(&[("1F", 0.0, 3_900.0), ("2F 기계실", 3_900.0, 3_900.0)]), "3F");
    }

    /// 2e 1.3 (storeys-6): the share of the new plan over the storey below; nothing said
    /// when the storey below has no walls or rooms.
    #[test]
    fn plan_coverage_is_the_share_of_the_new_plan() {
        let mut p = two_storeys(3_900.0);
        p.add(0, Kind::Room { a: p2(0.0, 0.0), b: p2(10_080.0, 8_000.0), name: "x".into(), num: "101".into() });
        let res = office_on(&p, 1, 3_900.0);
        assert!(res.notes.iter().any(|n| n.starts_with("주의: 새 평면의 21%만 아래 1층 위에 있음 (")), "{:?}", res.notes);
        let mut q = two_storeys(3_900.0);
        q.add(0, Kind::Column { p: p2(50_000.0, 50_000.0), w: 500.0, d: 500.0, h: 3_900.0 });
        assert!(!office_on(&q, 1, 3_900.0).notes.iter().any(|n| n.starts_with("주의: 새 평면")));
    }

    /// The stubs of the first riser of a class, lowest floor first: (level, size, carried).
    fn riser_of(p: &Project, class: crate::mepnet::RunClass) -> Vec<(usize, f32, f32)> {
        crate::mepnet::riser_groups(p).into_iter().find(|g| g.class == class).map_or(vec![], |g| g.stubs.iter().map(|s| (s.level, s.size, s.carried)).collect())
    }

    fn office_at_once(n: usize) -> Project {
        let mut b = BimProgramBrief::from_preset(BriefPreset::OfficeStandard);
        b.levels = n;
        b.floor_height_mm = 3_900.0;
        let res = run_autonomous_bim_loop(&Project::blank(), &rb(&b), &offline(), None);
        assert!(res.built, "{:?}", res.issues);
        res.project
    }

    fn undersized(p: &Project) -> Vec<String> {
        let c = crate::bimcheck::evaluate_bim_gates(p, &BimCheckConfig::default());
        c.defects.iter().filter(|d| d.code == "RISER_UNDERSIZED" && d.severity == crate::bimcheck::DefectSeverity::Critical).map(|d| d.message.clone()).collect()
    }

    /// 2e 2.6 (storeys-0): the loads of the risers are counted on the model: a storey
    /// made again at the top, middle or bottom of 3 and 10 storeys gives the same
    /// carried heads and LPM as the building made at once (395.7 and 1319.0 LPM at 1F),
    /// and no undersized riser; deleted heads are not counted; a storey number pulled
    /// down by a deleted storey does not hide the three undersized 1F risers.
    #[test]
    fn riser_loads_are_counted_on_the_model() {
        use crate::mepnet::RunClass;
        let fire = RunClass::Pipe(PipeSys::Fire);
        let hw = RunClass::Pipe(PipeSys::HwSupply);
        for (n, lpm, heads) in [(3usize, 406.36f32, 198.0f32), (10, 1354.53, 660.0)] {
            let once = office_at_once(n);
            assert!((riser_of(&once, hw)[0].2 - lpm).abs() < 0.1, "{n}: {:?}", riser_of(&once, hw));
            assert_eq!(riser_of(&once, fire)[0].2, heads, "{n}");
            for l in [n - 1, n / 2, 0] {
                let mut p = once.clone();
                p.elements.retain(|e| e.level != l);
                let again = office_on(&p, l, 3_900.0).project;
                let carried = |q: &Project, c| riser_of(q, c).iter().map(|s| format!("{}:{:.1}", s.0, s.2)).collect::<Vec<_>>();
                assert_eq!(carried(&again, hw), carried(&once, hw), "{n} storeys, {l} made again");
                assert_eq!(carried(&again, fire), carried(&once, fire), "{n} storeys, {l} made again");
                assert_eq!(undersized(&again), Vec::<String>::new(), "{n} storeys, {l} made again");
            }
        }
        // 2F and 3F heads deleted, the 1F fire riser DN100: 66 heads, DN100 is right
        let mut p = office_at_once(3);
        p.elements.retain(|e| !(e.level > 0 && matches!(e.kind, Kind::Sprinkler { .. })));
        let id = crate::mepnet::riser_groups(&p).into_iter().find(|g| g.class == fire).unwrap().stubs[0].id;
        if let Some(Kind::Pipe { dia, .. }) = p.get_mut(id).map(|e| &mut e.kind) {
            *dia = 100.0;
        }
        assert_eq!(riser_of(&p, fire)[0].2, 66.0);
        assert!(!undersized(&p).iter().any(|m| m.contains("소화")), "{:?}", undersized(&p));
        // B1 empty, 1F made, B1 deleted, 2F made as level 1: 1F carries 2F (132 heads,
        // 263.8 LPM); 2f 2.2: the three 1F risers the first run made grow with it
        let mut p = office_on(&storeys(&[("B1", -3_900.0, 3_900.0), ("1F", 0.0, 3_900.0), ("2F", 3_900.0, 3_900.0)]), 1, 3_900.0).project;
        p.remove_level(0);
        let r = office_on(&p, 1, 3_900.0);
        assert_eq!(undersized(&r.project), Vec::<String>::new());
        let grown: Vec<&String> = r.notes.iter().filter(|n| n.contains("입상") && n.contains("키움")).collect();
        assert_eq!(grown, ["1F 입상 3개를 키움: 1F 소화 DN100에서 DN125, 1F 냉온수 공급 DN50에서 DN65, 1F 냉온수 환수 DN50에서 DN65"], "{:?}", r.notes);
    }

    /// 2e 2.6 (storeys-1): a riser made by RISER is sized by the load joined to it, and
    /// checked: the fire riser the program asks for under a 2-storey run is DN150 and
    /// not undersized, with dn=100 it is; five storeys of RISER and AUTO_* give four.
    #[test]
    fn risers_made_by_command_are_sized_and_checked() {
        use crate::mepnet::RunClass;
        let fire = RunClass::Pipe(PipeSys::Fire);
        let empty = storeys(&[("1F", 0.0, 3_900.0), ("2F", 3_900.0, 3_900.0), ("3F", 7_800.0, 3_900.0)]);
        let mut b = BimProgramBrief::from_preset(BriefPreset::OfficeStandard);
        b.level = 1;
        b.levels = 2;
        b.floor_height_mm = 3_900.0;
        let mut r = rb(&b);
        r.base = Some(crate::brief::BriefBase::Current);
        let res = run_autonomous_bim_loop(&empty, &r, &offline(), None);
        assert!(res.built, "{:?}", res.issues);
        assert!(res.scorecard.defects.iter().any(|d| d.code == "RISER_NOT_CONTINUED" && d.message.starts_with("1F에 입상 4개를 이어야 함")), "{:?}", res.scorecard.defects.iter().map(|d| &d.message).collect::<Vec<_>>());
        let at = crate::mepnet::riser_groups(&res.project).into_iter().find(|g| g.class == fire).unwrap().at;
        let script = format!("RISER at=({:.0},{:.0}) kind=PIPE sys=fire to=1", at.x, at.y);
        let out = crate::planscript::preview_script(&res.project, 0, &script);
        assert_eq!(riser_of(&out.proj, fire).iter().map(|s| (s.0, s.1, s.2)).collect::<Vec<_>>(), [(0, 125.0, 132.0), (1, 125.0, 132.0), (2, 100.0, 66.0)].iter().map(|s| (s.0, s.1, s.2)).collect::<Vec<_>>());
        assert!(!undersized(&out.proj).iter().any(|m| m.contains("소화")), "{:?}", undersized(&out.proj));
        let small = crate::planscript::preview_script(&res.project, 0, &format!("{script} dn=100"));
        assert_eq!(undersized(&small.proj).iter().filter(|m| m.contains("소화")).count(), 1, "{:?}", undersized(&small.proj));
        // five storeys: RISER to=4, then each storey laid out by AUTO_*
        let five = storeys(&[("1F", 0.0, 3_900.0), ("2F", 3_900.0, 3_900.0), ("3F", 7_800.0, 3_900.0), ("4F", 11_700.0, 3_900.0), ("5F", 15_600.0, 3_900.0)]);
        let mut s = String::from("RISER at=(500,6200) kind=PIPE sys=fire to=4\n");
        for l in 0..5 {
            s += &format!("ZONE_FLOOR level={l}\nAUTO_TERMINALS level={l}\nAUTO_MEP_SYSTEM level={l}\n");
        }
        let p = crate::planscript::preview_script(&five, 0, &s).proj;
        let short: Vec<String> = undersized(&p).into_iter().filter(|m| m.contains("소화")).collect();
        assert_eq!(short.len(), 4, "{short:?} {:?}", riser_of(&p, fire));
    }

    /// 2e 2.6 (storeys-3, tests-4): a tray or duct riser fed from a 1F panel or fan goes
    /// up only: a B1 fire pipe under it blocks nothing; a rooftop pump feeds its fire
    /// riser from the top storey (1F carries its own 66 heads); duct risers drawn by hand
    /// on 2F are not faults of 1F.
    #[test]
    fn risers_run_from_their_source() {
        use crate::mepnet::{Flow, RunClass};
        let base = office_at_once(3);
        for (kind, src, class) in [("TRAY", "PANEL pos=(26100,3000) w=800 d=250 h=1800 name=\"1층 주분전반\"", RunClass::Tray(crate::model::TraySys::Power)), ("DUCT", "EQUIP pos=(26100,3000) type=fan", RunClass::Duct(DuctSys::Supply))] {
            let s = format!("RISER at=(26000,3000) kind={kind} to=2\n{src}\nLEVEL \"B1\" elev=-3900 h=3900\nPIPE from=(24500,3000,2800) to=(28000,3000,2800) dn=100 sys=fire");
            let p = crate::planscript::preview_script(&base, 0, &s).proj;
            let g = crate::mepnet::riser_groups(&p).into_iter().find(|g| g.class == class).unwrap();
            assert_eq!(g.flow, Flow::From(0), "{kind}");
            let c = crate::bimcheck::evaluate_bim_gates(&p, &BimCheckConfig::default());
            assert!(!c.defects.iter().any(|d| d.code == "RISER_BLOCKED"), "{kind}: {:?}", c.defects.iter().filter(|d| d.code.starts_with("RISER")).map(|d| &d.message).collect::<Vec<_>>());
        }
        // a pump on 3F at the fire riser: 1F DN100 (66 heads), 2F and 3F DN150 (132)
        let mut p = base.clone();
        let g = crate::mepnet::riser_groups(&p).into_iter().find(|g| g.class == RunClass::Pipe(PipeSys::Fire)).unwrap();
        for (s, dn) in g.stubs.iter().zip([100.0, 150.0, 150.0]) {
            if let Some(Kind::Pipe { dia, .. }) = p.get_mut(s.id).map(|e| &mut e.kind) {
                *dia = dn;
            }
        }
        let top = g.stubs[2].clone();
        let Some(Kind::Pipe { b, .. }) = p.get(top.id).map(|e| e.kind.clone()) else { panic!() };
        p.add(2, Kind::Equip { p: b, w: 600.0, d: 600.0, h: 800.0, rot: 0.0, et: EquipType::Pump, name: "FP-1".into() });
        let g = crate::mepnet::riser_groups(&p).into_iter().find(|g| g.class == RunClass::Pipe(PipeSys::Fire)).unwrap();
        assert_eq!(g.flow, Flow::From(2));
        assert_eq!(g.stubs.iter().map(|s| s.carried).collect::<Vec<_>>(), [66.0, 132.0, 132.0]);
        assert!(!undersized(&p).iter().any(|m| m.contains("소화")), "{:?}", undersized(&p));
        // tests-4: 1F made, two duct risers drawn on 2F to 3F
        let one = office_on(&storeys(&[("1F", 0.0, 3_900.0), ("2F", 3_900.0, 3_900.0), ("3F", 7_800.0, 3_900.0)]), 0, 3_900.0);
        let rec = RunRecord::of(&one, None, &BimCheckConfig::default());
        let p = crate::planscript::preview_script(&one.project, 1, "RISER at=(5000,8200) to=2 kind=duct\nRISER at=(12000,8000) to=2 kind=duct").proj;
        let card = rec.card_for(&p);
        assert_eq!(criticals(&card), criticals(&one.scorecard), "{:?}", criticals(&card));
        let no_source: Vec<_> = card.defects.iter().filter(|d| d.code == "MEP_NO_SOURCE" && !d.element_ids.is_empty()).map(|d| d.severity).collect();
        assert_eq!(no_source, [crate::bimcheck::DefectSeverity::Warning; 2]);
    }

    /// 2e 2.6 (storeys-4, storeys-11): new risers carry the storeys already there (B1
    /// added under two storeys, 1F or 2F made again: none undersized); after the SETs,
    /// HYDRONICS apply keeps the 1F water risers at DN80.
    #[test]
    fn new_risers_carry_the_storeys_already_there() {
        let two = office_at_once(2);
        let p = crate::planscript::preview_script(&two, 0, "LEVEL \"B1\" elev=-3900 h=3900").proj;
        let b1 = p.levels.len() - 1;
        let p = office_on(&p, b1, 3_900.0).project;
        assert_eq!(undersized(&p), Vec::<String>::new());
        let three = office_at_once(3);
        for l in [0, 1] {
            let mut p = three.clone();
            p.elements.retain(|e| e.level != l);
            assert_eq!(undersized(&office_on(&p, l, 3_900.0).project), Vec::<String>::new(), "{l}");
        }
        // one at a time, the SETs, then HYDRONICS apply
        let mut empty = two_storeys(3_900.0);
        empty.levels.truncate(1);
        empty.make_default_views();
        // 2f 2.2: the risers grew with each storey, so nothing is left to set
        let (p, _) = one_at_a_time(&empty, 3);
        let c = crate::bimcheck::evaluate_bim_gates(&p, &BimCheckConfig::default());
        let sets: Vec<String> = c.defects.iter().filter(|d| d.code == "RISER_UNDERSIZED").filter_map(|d| d.suggested_planscript.clone()).collect();
        assert_eq!(sets.len(), 0, "{sets:?}");
        let p = crate::planscript::preview_script(&p, 0, &(sets.join("\n") + "\nHYDRONICS apply")).proj;
        let hw = riser_of(&p, crate::mepnet::RunClass::Pipe(PipeSys::HwSupply));
        assert_eq!(hw[0].1, 80.0, "{hw:?}");
        assert_eq!(undersized(&p), Vec::<String>::new());
    }

    /// 2e 2.6 (gates-0, cases 1 to 5; case 6 is airflow's): risers are no source by
    /// themselves; the feeder runs on through the riser; one missing stub is not assumed.
    #[test]
    fn risers_are_no_source_by_themselves() {
        let two = || {
            let mut p = two_storeys(4_000.0);
            p.levels[0].name = "1F".into();
            p.levels[1].name = "2F".into();
            p
        };
        let codes = |p: &Project, code: &str| crate::bimcheck::evaluate_bim_gates(p, &BimCheckConfig::default()).defects.iter().filter(|d| d.code == code).count();
        // 1) a panel, a 200 m tray, a tray riser at its end: still fed by the panel over its
        // whole length (4C W6: was "TRAY_VDROP_OVER >= 1" by the old 63 A drop; no load is on
        // the tray, so no KEC circuit passes and nothing is over)
        let p = crate::planscript::preview_script(&two(), 0, "PANEL pos=(0,0)\nTRAY from=(0,0,3300) to=(200000,0,3300)\nRISER at=(200000,0) kind=tray").proj;
        let rep = crate::mepeng::analyze_cable_trays(&p, &crate::mepeng::TrayConfig::default());
        let far = rep.rows.iter().map(|r| r.feeder_len_m).fold(0.0f32, f32::max);
        assert!(far >= 199.9 && rep.rows.iter().all(|r| r.panel_id.is_some() && r.worst_circuit.is_none()), "{far} {:?}", rep.rows);
        assert_eq!((codes(&p, "TRAY_VDROP_OVER"), codes(&p, "KEC_PANEL_NG")), (0, 0));
        // 2) 1F 100 m, the riser, 2F 100 m: the 2F feeder is about 204 m
        let p = crate::planscript::preview_script(&two(), 0, "PANEL pos=(0,0)\nTRAY from=(0,0,3300) to=(100000,0,3300)\nRISER at=(100000,0) kind=tray\nLEVEL \"2F\"\nTRAY from=(100200,0,2000) to=(200200,0,2000)").proj;
        let rep = crate::mepeng::analyze_cable_trays(&p, &crate::mepeng::TrayConfig::default());
        let far = rep.rows.iter().map(|r| r.feeder_len_m).fold(0.0f32, f32::max);
        assert!((203.0..206.0).contains(&far), "{far} {:?}", rep.rows);
        // 3) the same without its panel: every tray unfed
        let mut q = p.clone();
        q.elements.retain(|e| !matches!(e.kind, Kind::Panel { .. }));
        let unfed = crate::mepnet::trays_without_panel(&q);
        assert!(q.elements.iter().filter(|e| matches!(e.kind, Kind::Tray { a, b, .. } if a.dist(b) > 1000.0)).all(|e| unfed.contains(&e.id)), "{unfed:?}");
        assert!(codes(&q, "TRAY_NO_PANEL") >= 1);
        // 4) a duct riser with no AHU on any storey: its diffusers are not reached
        let s = "DUCT p1=(0,0) p2=(10000,0) w=400 h=300 z=2800\nRISER at=(10000,0) kind=duct\nLEVEL \"2F\"\nDUCT p1=(10200,0) p2=(20000,0) w=400 h=300 z=2800\nTERMINAL pos=(15000,0) flow=500\nTERMINAL pos=(20000,0) flow=500";
        let p = crate::planscript::preview_script(&two(), 0, s).proj;
        assert!(!crate::mepnet::connectivity(&p).unserved.is_empty());
        let with = crate::planscript::preview_script(&p, 0, "EQUIP pos=(-1000,0) type=ahu w=2000 d=1000").proj;
        assert!(crate::mepnet::connectivity(&with).unserved.is_empty(), "{:?}", crate::mepnet::connectivity(&with));
        // 5) three storeys made at once, the 2F fire stub deleted: not assumed fed
        let (mut p, rec) = chain(&[r#"{"levels":3,"floor_height_mm":3900}"#]);
        let g = crate::mepnet::riser_groups(&p).into_iter().find(|g| g.class == crate::mepnet::RunClass::Pipe(PipeSys::Fire)).unwrap();
        let id = g.stubs[1].id;
        p.elements.retain(|e| e.id != id);
        let card = rec.card_for(&p);
        assert_eq!(crit_on(&card, "RISER_NOT_CONTINUED", Some(1)), 1, "{:?}", criticals(&card));
    }

    /// 2e 3 (checks-0, 4, 14): the limits of RUN_IN_WALL on hand models: the eight
    /// values of checks-14, runs on a face, crossings at 45, 60 and 75 degrees.
    #[test]
    fn runs_in_walls_keep_their_limits() {
        let wall = |t: f32, h: f32| Kind::Wall { a: p2(0.0, 0.0), b: p2(10_000.0, 0.0), t, h, wt: crate::model::WallType::Int200 };
        let pipe = |x0: f32, x1: f32, y: f32, dn: f32, z: f32| Kind::Pipe { a: p2(x0, y), b: p2(x1, y), dia: dn, z, sys: PipeSys::ColdWater };
        let one = |w: Kind, r: Kind| {
            let mut p = Project::blank();
            p.add(0, w);
            p.add(0, r);
            crate::bimcheck::runs_in_walls(&p, 5.0).iter().map(|f| f.4).collect::<Vec<bool>>()
        };
        // 81: DN100 800 mm in a 200 mm wall (limit 500): one, a warning
        assert_eq!(one(wall(200.0, 4_500.0), pipe(1_000.0, 1_800.0, 0.0, 100.0, 3_000.0)), [false]);
        // 82, 83: 480 mm: none
        assert_eq!(one(wall(200.0, 4_500.0), pipe(1_000.0, 1_480.0, 0.0, 100.0, 3_000.0)), Vec::<bool>::new());
        // 84: DN125 on the centre of a 150 mm wall: thicker than 150 - 50, critical
        assert_eq!(one(wall(150.0, 4_500.0), pipe(1_000.0, 4_000.0, 0.0, 125.0, 3_000.0)), [true]);
        // 86: DN50 90 mm off the centre of a 200 mm wall: out of its face, critical
        assert_eq!(one(wall(200.0, 4_500.0), pipe(1_000.0, 4_000.0, 90.0, 50.0, 3_000.0)), [true]);
        // 88: over a 2000 mm wall: none
        assert_eq!(one(wall(200.0, 2_000.0), pipe(1_000.0, 4_000.0, 0.0, 100.0, 3_000.0)), Vec::<bool>::new());
        // 90: a 300 x 100 tray 3 m in a 300 mm wall: one
        assert_eq!(one(wall(300.0, 4_500.0), Kind::Tray { a: p2(1_000.0, 0.0), b: p2(4_000.0, 0.0), w: 300.0, h: 100.0, z: 3_000.0, sys: crate::model::TraySys::Power }).len(), 1);
        // 89: a 400 x 300 duct 3 m in a wall fails the clash item
        let mut p = Project::blank();
        p.add(0, wall(200.0, 4_500.0));
        p.add(0, Kind::Duct { a: p2(1_000.0, 0.0), b: p2(4_000.0, 0.0), w: 400.0, h: 300.0, z: 3_000.0, sys: DuctSys::Supply });
        let card = crate::bimcheck::evaluate_bim_gates(&p, &BimCheckConfig::default());
        assert!(card.check("CLASH").unwrap().ratio < 0.5, "{:?}", card.check("CLASH"));
        // checks-0: a 150 mm tray on the face of a 150 mm wall (face y = 75): none; 5 mm
        // in: none (the tolerance); 10 mm in: none; deeper: one critical
        let tray = |y: f32| Kind::Tray { a: p2(1_000.0, y), b: p2(6_000.0, y), w: 150.0, h: 100.0, z: 3_000.0, sys: crate::model::TraySys::Power };
        assert_eq!(one(wall(150.0, 4_500.0), tray(150.0)), Vec::<bool>::new());
        assert_eq!(one(wall(150.0, 4_500.0), tray(145.0)), Vec::<bool>::new());
        assert_eq!(one(wall(150.0, 4_500.0), tray(140.0)), Vec::<bool>::new());
        assert_eq!(one(wall(150.0, 4_500.0), tray(139.9)), [true]);
        // a duct bottom 1 mm into the top of a 2700 mm wall: none
        assert_eq!(one(wall(200.0, 2_700.0), Kind::Duct { a: p2(1_000.0, 0.0), b: p2(6_000.0, 0.0), w: 400.0, h: 300.0, z: 2_849.0, sys: DuctSys::Supply }), Vec::<bool>::new());
        // checks-4: crossings at 45, 60 and 75 degrees: none; along: one
        for (deg, w, t) in [(45.0f32, 600.0, 200.0), (60.0, 1_000.0, 150.0), (75.0, 1_300.0, 150.0), (45.0, 300.0, 200.0)] {
            let (s, c) = deg.to_radians().sin_cos();
            let d = Kind::Duct { a: p2(5_000.0 - 3_000.0 * c, -3_000.0 * s), b: p2(5_000.0 + 3_000.0 * c, 3_000.0 * s), w, h: 300.0, z: 3_000.0, sys: DuctSys::Supply };
            assert_eq!(one(wall(t, 4_500.0), d), Vec::<bool>::new(), "{deg} degrees, {w} wide");
        }
        let slant = Kind::Wall { a: p2(0.0, 0.0), b: p2(7_000.0, 7_000.0), t: 200.0, h: 4_500.0, wt: crate::model::WallType::Int200 };
        assert_eq!(one(slant, Kind::Duct { a: p2(0.0, 3_000.0), b: p2(6_000.0, 3_000.0), w: 600.0, h: 300.0, z: 3_000.0, sys: DuctSys::Supply }), Vec::<bool>::new());
        assert_eq!(one(wall(200.0, 4_500.0), Kind::Duct { a: p2(1_000.0, 0.0), b: p2(4_000.0, 0.0), w: 600.0, h: 300.0, z: 3_000.0, sys: DuctSys::Supply }), [true]);
    }

    /// 2e 3 (checks-1): a 1F wall rising 7800 mm holds twelve 2F runs, 36.2 m (2f 2.1: sixteen pieces, 37.6 m): critical
    /// by absolute heights, whichever storey the wall is on.
    #[test]
    fn runs_in_a_wall_from_below_are_found() {
        let mut p = two_storeys(3_900.0);
        p.add(0, Kind::Wall { a: p2(0.0, 8_300.0), b: p2(24_000.0, 8_300.0), t: 200.0, h: 7_800.0, wt: crate::model::WallType::Int200 });
        p.add(0, Kind::Wall { a: p2(0.0, 0.0), b: p2(24_000.0, 0.0), t: 200.0, h: 3_900.0, wt: crate::model::WallType::Int200 });
        let clear = office_on(&p,1,3900.);
        assert!(!clear.scorecard.defects.iter().any(|d|d.code=="RUN_IN_WALL"));
        p.add(0, Kind::Wall { a: p2(0.,8100.), b: p2(24000.,8100.), t:200., h:7800., wt:crate::model::WallType::Int200 });
        let res = office_on(&p, 1, 3_900.0);
        let w: Vec<&crate::bimcheck::BimDefect> = res.scorecard.defects.iter().filter(|d| d.code == "RUN_IN_WALL").collect();
        // 2f 2.1: the twelve, and four short tray pieces joined in line with them (500,
        // 500, 316.7 and 50 mm)
        assert_eq!(w.len(), 13);
        assert!(w.iter().all(|d| d.severity == crate::bimcheck::DefectSeverity::Critical && d.level == 1));
        let len: f32 = w.iter().map(|d| d.measured.trim_start_matches("벽 속 ").trim_end_matches(" mm").parse::<f32>().unwrap()).sum();
        assert!((len - 22_168.0).abs() < 1.0, "{len}");
        assert_eq!(res.scorecard.verdict, Verdict::Fail);
    }

    /// 2e 3.1 (reach-0, reach-6, reach-11): what stands in a new storey from the one
    /// below is a clash with what it overlaps (pieces, fixtures, equipment, columns) and
    /// blocks the risers it is under.
    #[test]
    fn clashes_follow_the_pair_table() {
        let with = |s: &str| {
            let p = crate::planscript::preview_script(&two_storeys(3_900.0), 0, s).proj;
            office_on(&p, 1, 3_900.0).scorecard
        };
        let clashes = |c: &BimScorecard, id: u64| -> Vec<String> {
            let mut v: Vec<String> = c.defects.iter().filter(|d| d.code == "CLASH_HARD_3D" && d.severity == crate::bimcheck::DefectSeverity::Critical && d.element_ids.contains(&id)).map(|d| d.message.split(" 3D").next().unwrap().to_string()).collect();
            v.sort();
            v
        };
        // a pump turned 30 degrees and 7000 high: two pieces and two fixtures
        let c = with("EQUIP pos=(9000,4000) type=pump w=2500 d=1500 h=7000 rot=30");
        assert_eq!(clashes(&c, 1), ["장비 vs 디퓨저", "장비 vs 배관", "장비 vs 배관", "장비 vs 헤드"]);
        assert_eq!(c.verdict, Verdict::Fail);
        // a column through AHU-201, one over EP-201
        assert_eq!(clashes(&with("COLUMN p=(1500,2500) w=400 d=400 h=7000"), 1), ["장비 vs 기둥"]);
        assert_eq!(clashes(&with("COLUMN p=(3750,5100) w=700 d=700 h=6000"), 1), ["분전반 vs 기둥"]);
        // a chiller filling 2F: every 2F piece, fixture, piece of equipment and column in it
        let c = with("EQUIP pos=(12000,8000) type=chiller w=30000 d=20000 h=7800");
        assert_eq!(c.verdict, Verdict::Fail);
        let info = c.defects.iter().find(|d| d.code == "CLASH_HARD_3D" && d.severity == crate::bimcheck::DefectSeverity::Info).expect("more than 20");
        let n: usize = info.measured.trim_end_matches('건').parse().unwrap();
        assert!(n > 200, "{}", info.message);
        // under the 2F fire riser a column, under the water and drain risers a pump
        let blocked = |c: &BimScorecard| c.defects.iter().filter(|d| d.code == "RISER_BLOCKED" && d.severity == crate::bimcheck::DefectSeverity::Critical).map(|d| d.message.clone()).collect::<Vec<_>>();
        let b = blocked(&with("COLUMN p=(300,6200) w=500 d=500 h=3900"));
        assert!(b.len() == 1 && b[0].starts_with("1층 기둥 #1가 2층 소화 입상 #") && b[0].ends_with("이 내려갈 자리를 지납니다."), "{b:?}");
        let b = blocked(&with("EQUIP pos=(1200,6400) type=pump w=1500 d=1500 h=3000"));
        assert!(b.len() == 3 && b.iter().all(|m| m.starts_with("1층 장비 #1가 2층 ")), "{b:?}");
        // a column on the outer half of the 2F outer wall: it reaches the new plan
        let c = with("COLUMN p=(24300,8000) w=500 d=500 h=7800");
        assert!(c.defects.iter().any(|d| d.code == "LEVEL_REACH" && d.message.contains("1층 기둥 1개가 최대 3900 mm 올라옴 (#1)")));
    }

    /// 2e 3.2, 3.3 (reach-1, reach-2): pieces of two systems are never joined; the clash
    /// count does not depend on the record or on what a storey holds.
    #[test]
    fn clashes_do_not_depend_on_the_scope() {
        // a 3F drain hanging into 2F: each 2F body it overlaps by more than 10 mm
        let mut p = storeys(&[("1층", 0.0, 3_900.0), ("2층", 3_900.0, 3_900.0), ("3층", 7_800.0, 3_900.0)]);
        let drain = p.add(2, Kind::Pipe { a: p2(-500.0, 8_000.0), b: p2(24_500.0, 8_000.0), dia: 100.0, z: -900.0, sys: PipeSys::Sanitary });
        let res = office_on(&p, 1, 3_900.0);
        let me = crate::bimcheck::body_of(&res.project, res.project.get(drain).unwrap()).unwrap();
        let (lo, hi) = me.quad.0.iter().fold((p2(f32::MAX, f32::MAX), p2(f32::MIN, f32::MIN)), |(lo, hi), q| (p2(lo.x.min(q.x), lo.y.min(q.y)), p2(hi.x.max(q.x), hi.y.max(q.y))));
        let mut by_hand = 0;
        for e in res.project.elements.iter().filter(|e| e.level == 1) {
            let Some(b) = crate::bimcheck::body_of(&res.project, e) else { continue };
            if b.cat == crate::bimcheck::BodyCat::Wall {
                continue;
            }
            let (blo, bhi) = b.quad.0.iter().fold((p2(f32::MAX, f32::MAX), p2(f32::MIN, f32::MIN)), |(lo, hi), q| (p2(lo.x.min(q.x), lo.y.min(q.y)), p2(hi.x.max(q.x), hi.y.max(q.y))));
            let depth = (hi.x.min(bhi.x) - lo.x.max(blo.x)).min(hi.y.min(bhi.y) - lo.y.max(blo.y)).min(me.z1.min(b.z1) - me.z0.max(b.z0));
            if depth > 10.0 {
                by_hand += 1;
            }
        }
        let card = &res.scorecard;
        let listed = card.defects.iter().filter(|d| d.code == "CLASH_HARD_3D" && d.severity == crate::bimcheck::DefectSeverity::Critical && d.element_ids.contains(&drain)).count();
        let all = card.defects.iter().find(|d| d.code == "CLASH_HARD_3D" && d.severity == crate::bimcheck::DefectSeverity::Info).map_or(listed, |d| d.measured.trim_end_matches('건').parse().unwrap());
        assert!(by_hand > 0);
        assert_eq!(all, by_hand, "listed {listed}");
        assert_eq!(card.verdict, Verdict::Fail);
        // a 1F column, a 2F run, a 2F drain under its floor through the column: one
        // clash with the record and without
        let p = crate::planscript::preview_script(&two_storeys(3_900.0), 0, "COLUMN p=(6000,5000) w=500 d=500 h=3900").proj;
        let res = office_on(&p, 1, 3_900.0);
        let rec = RunRecord::of(&res, None, &BimCheckConfig::default());
        let p = crate::planscript::preview_script(&res.project, 1, "PIPE from=(4000,5000,-200) to=(9000,5000,-200) dn=100 sys=sanitary").proj;
        let n = |c: &BimScorecard| c.defects.iter().filter(|d| d.code == "CLASH_HARD_3D" && d.severity == crate::bimcheck::DefectSeverity::Critical && d.element_ids.contains(&1)).map(|d| d.message.clone()).collect::<Vec<_>>();
        let (a, b) = (n(&rec.card_for(&p)), n(&crate::bimcheck::evaluate_bim_gates(&p, &BimCheckConfig::default())));
        assert_eq!(a.len(), 1, "{a:?}");
        assert!(a[0].starts_with("배관 vs 기둥 3D 간섭") && a[0].ends_with(", 1층 기둥 #1)"), "{a:?}");
        assert_eq!(a, b);
        // four storeys, a run on 4F, its drain under its floor through a 3F column
        let four = storeys(&[("1층", 0.0, 3_900.0), ("2층", 3_900.0, 3_900.0), ("3층", 7_800.0, 3_900.0), ("4층", 11_700.0, 3_900.0)]);
        let p = crate::planscript::preview_script(&four, 2, "COLUMN p=(6000,5000) w=500 d=500 h=3900").proj;
        let col = p.elements.last().unwrap().id;
        let res = office_on(&p, 3, 3_900.0);
        let rec = RunRecord::of(&res, None, &BimCheckConfig::default());
        let p = crate::planscript::preview_script(&res.project, 3, "PIPE from=(4000,5000,-300) to=(9000,5000,-300) dn=100 sys=sanitary").proj;
        let n = |c: &BimScorecard| c.defects.iter().filter(|d| d.code == "CLASH_HARD_3D" && d.severity == crate::bimcheck::DefectSeverity::Critical && d.element_ids.contains(&col)).count();
        assert_eq!((n(&rec.card_for(&p)), n(&crate::bimcheck::evaluate_bim_gates(&p, &BimCheckConfig::default()))), (1, 1));
    }

    /// 2e 3.5 (reach-9): from below an element rises by its top over the target floor;
    /// from above it hangs down by the target top over its bottom.
    #[test]
    fn level_reach_says_which_way_and_how_far() {
        let reach = |p: &Project, l: usize| office_on(p, l, 3_900.0).scorecard.defects.iter().find(|d| d.code == "LEVEL_REACH").map(|d| d.message.clone()).unwrap_or_default();
        let p = crate::planscript::preview_script(&two_storeys(3_900.0), 0, "DUCT from=(12000,-1000) to=(12000,17000) w=600 h=400 z=7200").proj;
        assert!(reach(&p, 1).contains("1층 덕트 1개가 최대 3500 mm 올라옴"), "{}", reach(&p, 1));
        let p = crate::planscript::preview_script(&two_storeys(3_900.0), 0, "PIPE from=(12000,-1000,6950) to=(12000,13000,6950) dn=150").proj;
        let od = crate::mepdim::steel_width(150.0);
        assert!(reach(&p, 1).contains(&format!("1층 배관 1개가 최대 {:.0} mm 올라옴", 6_950.0 + od * 0.5 - 3_900.0)), "{}", reach(&p, 1));
        let three = storeys(&[("1층", 0.0, 3_900.0), ("2층", 3_900.0, 3_900.0), ("3층", 7_800.0, 3_900.0)]);
        let p = crate::planscript::preview_script(&three, 2, "DUCT from=(12000,-1000) to=(12000,17000) w=600 h=2000 z=-4500").proj;
        assert!(reach(&p, 1).contains("3층 덕트 1개가 최대 5500 mm 내려옴"), "{}", reach(&p, 1));
    }

    /// 2f 2.1 (checks-5, checks-17): wall pieces joined on one line, and pieces of one
    /// system joined in a line, are summed before the limit; the warning names the kind.
    /// 2f 1.6 (checks-6): information lines are not counted as faults and are told apart.
    #[test]
    fn pieces_in_a_wall_are_summed() {
        let wall = |x0: f32, x1: f32, t: f32| Kind::Wall { a: p2(x0, 0.0), b: p2(x1, 0.0), t, h: 4_500.0, wt: crate::model::WallType::Int200 };
        let pipe = |x0: f32, x1: f32, dn: f32| Kind::Pipe { a: p2(x0, 0.0), b: p2(x1, 0.0), dia: dn, z: 3_000.0, sys: PipeSys::ColdWater };
        let found = |p: &Project| crate::bimcheck::runs_in_walls(p, 5.0).iter().map(|f| (f.3.round(), f.4)).collect::<Vec<_>>();
        for (gap,n) in [(0.8,2),(30.0,0)] {
            let mut p=Project::blank();
            p.add(0,wall(0.0,2000.0,200.0));
            p.add(0,pipe(0.0,400.0,50.0));
            p.add(0,pipe(400.0+gap,800.0,50.0));
            assert_eq!(found(&p).len(),n);
        }
        for (length,n) in [(495.0,0),(505.0,1)] {
            let mut p=Project::blank();
            p.add(0,wall(0.0,length,200.0));
            p.add(0,pipe(-100.0,1000.0,50.0));
            assert_eq!(found(&p).len(),n);
        }
        let mut segments=Project::blank();
        segments.add(0,wall(0.0,300.0,200.0));
        let longest=segments.add(0,wall(300.0,760.0,150.0));
        segments.add(0,pipe(0.0,760.0,160.0));
        let hits=crate::bimcheck::runs_in_walls(&segments,5.0);
        assert_eq!((hits[0].1,hits[0].3.round(),hits[0].4),(longest,760.0,true));
        // a 200 mm wall drawn as ten 400 mm pieces, a 400 duct 4 m in it: one, critical
        let mut p = Project::blank();
        for k in 0..10 {
            p.add(0, wall(k as f32 * 400.0, k as f32 * 400.0 + 400.0, 200.0));
        }
        p.add(0, Kind::Duct { a: p2(0.0, 0.0), b: p2(4_000.0, 0.0), w: 400.0, h: 300.0, z: 3_000.0, sys: DuctSys::Supply });
        assert_eq!(found(&p), [(4_000.0, true)]);
        // eight 400 mm DN50 pieces (3.2 m) in one wall: each piece, a warning
        let mut p = Project::blank();
        p.add(0, wall(0.0, 10_000.0, 200.0));
        for k in 0..8 {
            p.add(0, pipe(1_000.0 + k as f32 * 400.0, 1_400.0 + k as f32 * 400.0, 50.0));
        }
        assert_eq!(found(&p), [(400.0, false); 8]);
        // DN100 through two 400 mm walls in a row: 800 mm over the limit of 500; one wall
        // alone, 400 mm: none
        let mut p = Project::blank();
        p.add(0, wall(0.0, 400.0, 200.0));
        p.add(0, wall(400.0, 800.0, 200.0));
        p.add(0, pipe(-500.0, 1_300.0, 100.0));
        assert_eq!(found(&p), [(800.0, false)]);
        let mut p = Project::blank();
        p.add(0, wall(0.0, 400.0, 200.0));
        p.add(0, pipe(-500.0, 1_300.0, 100.0));
        assert_eq!(found(&p), []);
        // pieces of two systems are not one line
        let mut p = Project::blank();
        p.add(0, wall(0.0, 10_000.0, 200.0));
        p.add(0, pipe(1_000.0, 1_400.0, 50.0));
        p.add(0, Kind::Pipe { a: p2(1_400.0, 0.0), b: p2(1_800.0, 0.0), dia: 50.0, z: 3_000.0, sys: PipeSys::Fire });
        assert_eq!(found(&p), []);
        // checks-17: a 200 duct in a 300 wall is a thin duct, not a pipe
        let mut p = Project::blank();
        p.add(0, wall(0.0, 10_000.0, 300.0));
        p.add(0, Kind::Duct { a: p2(1_000.0, 0.0), b: p2(4_000.0, 0.0), w: 200.0, h: 150.0, z: 3_000.0, sys: DuctSys::Supply });
        let card = crate::bimcheck::evaluate_bim_gates(&p, &BimCheckConfig::default());
        let m: Vec<&String> = card.defects.iter().filter(|d| d.code == "RUN_IN_WALL").map(|d| &d.message).collect();
        assert!(m.len() == 1 && m[0].ends_with("(벽 안에 드는 가는 덕트)"), "{m:?}");
        // checks-6: ten DN50 pairs meeting at a corner: information lines only
        let mut p = Project::blank();
        for k in 0..10 {
            let y = k as f32 * 2_000.0;
            p.add(0, Kind::Pipe { a: p2(0.0, y), b: p2(1_000.0, y), dia: 50.0, z: 3_000.0, sys: PipeSys::ColdWater });
            p.add(0, Kind::Pipe { a: p2(1_000.0, y), b: p2(1_000.0, y + 500.0), dia: 50.0, z: 3_000.0, sys: PipeSys::ColdWater });
        }
        let card = crate::bimcheck::evaluate_bim_gates(&p, &BimCheckConfig::default());
        assert_eq!((card.defect_total, card.info_count(), card.defects.len()), (0, 21, 21));
        let out = crate::planscript::preview_script_with(&p, 0, "BIMCHECK", None);
        let line = out.outcomes.iter().map(|o| o.message.clone()).collect::<Vec<_>>().join(" ");
        assert!(line.contains("defects=0 (정보 21건)"), "{line}");
        assert_eq!(card_json(&card, true)["info_defects"], 21);
        let md = crate::bimcheck::format_run_report_md("t", &card, &[], None, &Project::blank());
        assert!(md.contains("전체 결함 0건, 정보 21건"), "{md}");
    }

    /// 2f 1.5, 1.6 (records-3, 8, 9, 10, 11, checks-3): the table follows the storeys:
    /// a deleted storey's tie-in and obstacle go with its row and those above move down;
    /// a tie-in is looked for on its storey only; the earlier run's assumptions and the
    /// pressure the gate used are in the report; this run's own trace line is marked; a
    /// reference file's unread shapes are counted once; a storey that left a system out
    /// has no rooms in that system's items.
    #[test]
    fn the_table_follows_the_storeys() {
        let tie = r#""tie_ins":[{"name":"T1","kind":"Pipe","level":2,"x_mm":-2000,"y_mm":8000,"elev_mm":2950,"size_mm":100}],"external_obstacles":[{"level":2,"cx":5000,"cy":3500,"hw":200,"hd":200}]"#;
        let first = format!(r#"{{"preset":"office","levels":3,{tie}}}"#);
        let (p, rec) = chain(&[first.as_str()]);
        // the top storey emptied and deleted: its row goes with T1 and the obstacle
        let mut q = p.clone();
        q.elements.retain(|e| e.level != 2);
        q.remove_level(2);
        let r = rec.without_level(2).unwrap();
        assert!(q.run_table.rows.iter().all(|x| x.tie_ins.is_empty() && x.external_obstacles.is_empty()), "{:?}", q.run_table.rows);
        assert!(q.run_table.obstacles(&q).is_empty());
        let card = r.card_for(&q);
        assert_eq!(crit_on(&card, "BRIEF_MISMATCH", None), 0, "{:?}", criticals(&card));
        // the middle storey deleted: T1 and the obstacle move down to the new 2F
        let mut q = p.clone();
        q.elements.retain(|e| e.level != 1);
        q.remove_level(1);
        let row = q.run_table.row(1).unwrap();
        assert_eq!((row.tie_ins[0].level, row.external_obstacles[0].level), (1, 1));
        // records-8: T1 on 1F and on 2F; the 1F one deleted is missing
        let t = |l: usize| format!(r#""tie_ins":[{{"name":"T1","kind":"Pipe","level":{l},"x_mm":-2000,"y_mm":8000,"elev_mm":2950,"size_mm":100}}]"#);
        let (p, rec) = chain(&[&format!(r#"{{{}}}"#, t(0)), &format!(r#"{{"level":1,{}}}"#, t(1))]);
        assert_eq!(p.elements.iter().filter(|e| e.note.starts_with("TIE_IN:T1 ")).map(|e| e.level).collect::<std::collections::BTreeSet<_>>().len(), 2);
        let mut q = p.clone();
        q.elements.retain(|e| !(e.level == 0 && e.note.starts_with("TIE_IN:T1 ")));
        let card = rec.card_for(&q);
        let missing: Vec<&String> = card.defects.iter().filter(|d| d.code == "BRIEF_MISMATCH" && d.message.contains("T1 없음")).map(|d| &d.message).collect();
        assert_eq!(missing.len(), 1, "{:?}", criticals(&card));
        // records-9, records-10: the 1F run's pressure is the building's in the report;
        // the 1F run's assumptions stay; the 2F run's own line is marked
        let (p, rec) = chain(&[r#"{"fire_supply_mpa":0.1}"#, r#"{"level":1}"#]);
        let pkg = package_current(&p, None, Some(&rec), "");
        let file = |n: &str| String::from_utf8_lossy(&pkg.files.iter().find(|(k, _)| k == n).unwrap().1).to_string();
        let md = file("bim-verification-report.md");
        let eng = &md[md.find("## Wave 7 Engineering Summary").unwrap()..];
        assert!(eng.contains("급수압 0.10 MPa (입력값)") && !eng.contains("0.45 MPa"), "{eng}");
        assert!(md.contains("급수압 0.10 MPa (1F 실행)"), "{md}");
        assert!(md.contains("실행 1 (1F)의 가정:"), "{md}");
        let trace = file("agent-trace.jsonl");
        let sums: Vec<serde_json::Value> = trace.lines().filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok()).filter(|v| v["stage"] == "Summary").collect();
        assert!(sums.iter().any(|v| v["summary"].as_str().unwrap_or("").starts_with("이번 실행만 보면: ")), "{sums:?}");
        assert_eq!(sums.last().unwrap()["summary"].as_str().unwrap(), rec.scorecard.headline());
        // records-11: one file's unread shapes once, however many runs keep it
        let mut a = rb(&BimProgramBrief::default());
        a.brief.ref_ifc_path = Some("ref.ifc".into());
        a.explicit.insert("ref_ifc_path".into());
        a.ifc_unreadable = 1;
        let t1 = crate::runtable::RunTable::default().with_run(&p, &a, &(0..1).into(), &[0], &[], &[], Vec::new());
        let mut b2 = rb(&BimProgramBrief { level: 1, ..BimProgramBrief::default() });
        b2.base = Some(crate::brief::BriefBase::Current);
        let t2 = t1.with_run(&p, &b2, &(1..2).into(), &[], &[], &[], Vec::new());
        let mut a2 = a.clone();
        a2.base = Some(crate::brief::BriefBase::Current);
        let t3 = t2.with_run(&p, &a2, &(1..2).into(), &[], &[], &[], Vec::new());
        assert_eq!((t1.unread_total(), t2.unread_total(), t3.unread_total()), (1, 1, 1));
        // checks-3: two storeys without ducts, pipes and trays, then 3F with them: the
        // rooms of 1F and 2F are not in AIR_SUPPLY or COVERAGE
        let (_, rec) = chain(&[r#"{"preset":"office","levels":2,"budget_krw":null,"include_duct":false,"include_pipe":false,"include_tray":false}"#, r#"{"level":2}"#]);
        let c = &rec.scorecard;
        assert_eq!((c.check("AIR_SUPPLY").unwrap().ratio, c.check("COVERAGE").unwrap().ratio, c.verdict), (1.0, 1.0, Verdict::Conditional), "{:?}", c.verdict_reasons);
    }

    /// 2d 2.4 (verdict-5): 30 hard clashes on a storey outside the run: 20 are listed and
    /// all 30 count, in the storey's line and in the critical count.
    #[test]
    fn cut_lists_still_count_by_storey() {
        let mut p = two_storeys(3_900.0);
        for k in 0..30 {
            let y = 1_000.0 + k as f32 * 600.0;
            p.add(1, Kind::Duct { a: p2(30_000.0, y), b: p2(32_000.0, y), w: 300.0, h: 200.0, z: 3_000.0, sys: DuctSys::Supply });
            p.add(1, Kind::Duct { a: p2(31_000.0, y - 250.0), b: p2(31_000.0, y + 250.0), w: 300.0, h: 200.0, z: 3_000.0, sys: DuctSys::Return });
        }
        let res = office_on(&p, 0, 3_900.0);
        let c = &res.scorecard;
        let listed = c.defects.iter().filter(|d| d.code == "CLASH_HARD_3D" && d.level == 1).count();
        assert!(listed <= 20, "{listed}");
        let line = c.verdict_reasons.iter().find(|r| r.starts_with("대상 밖 2층: 심각 ")).expect("the storey's line");
        let n: usize = line.trim_start_matches("대상 밖 2층: 심각 ").split('건').next().unwrap().parse().unwrap();
        assert!(line.ends_with("(CLASH_HARD_3D)"), "{line}");
        assert!(n >= 30, "{line}");
        assert!(c.critical_defects() >= 30);
    }

    /// 2d 1.1 (undo-4): removing every storey of the last run keeps the earlier run's
    /// record, its budget and its verdict.
    #[test]
    fn removing_the_last_runs_storeys_keeps_the_earlier_run() {
        let (_, one) = chain(&[r#"{"levels":2,"budget_krw":50000000}"#]);
        assert_eq!(one.scorecard.verdict, crate::bimcheck::Verdict::Fail);
        assert_eq!(crit_on(&one.scorecard, "BUDGET_EXCEEDED", None), 1);
        let (_, two) = chain(&[r#"{"levels":2,"budget_krw":50000000}"#, r#"{"level":2}"#]);
        let r = two.without_level(2).expect("the earlier run is the record");
        assert_eq!(r.levels, crate::model::Storeys::from(0..2));
        assert_eq!(r.model.levels.len(), 2);
        assert_eq!(r.scorecard.verdict, crate::bimcheck::Verdict::Fail, "{}", r.scorecard.headline());
        assert_eq!(crit_on(&r.scorecard, "BUDGET_EXCEEDED", None), 1, "{:?}", r.scorecard.verdict_reasons);
        assert!(!r.scorecard.verdict_reasons.iter().any(|x| x.starts_with(NO_BRIEF_LINE)), "{:?}", r.scorecard.verdict_reasons);
        assert!((r.scorecard.total_score - one.scorecard.total_score).abs() < 0.05, "{} vs {}", r.scorecard.total_score, one.scorecard.total_score);
        assert!(r.notes.iter().any(|n| n.contains("을 기록으로 씀")), "{:?}", r.notes);
        // no run left: no record
        assert!(one.without_level(0).and_then(|r| r.without_level(0)).is_none());
    }

    /// 2d 1.1 (tests-1): the record after a storey is removed is scored on the model
    /// without it: a gap left in the middle is a critical at once, and a budget storey
    /// removed no longer fails the run; the same card as after one more edit.
    #[test]
    fn removing_a_storey_scores_the_record_again() {
        let (_, rec) = chain(&[r#"{"levels":3}"#]);
        assert_ne!(rec.scorecard.verdict, crate::bimcheck::Verdict::Fail);
        let r = rec.without_level(1).unwrap();
        assert_eq!(r.scorecard.verdict, crate::bimcheck::Verdict::Fail, "{}", r.scorecard.headline());
        assert!(r.summary.contains("층을 지운 뒤 판정 미달"),"{}",r.summary);
        assert!(r.trace.last().unwrap().summary.starts_with("판정 미달"));
        assert!(criticals(&r.scorecard).iter().any(|c| c.1.contains("1F 바닥 0 + 층고 3900인데 3F 바닥은 7800")), "{:?}", criticals(&r.scorecard));
        let mut edited = r.model.clone();
        edited.add(0, Kind::Text { p: p2(0.0, 0.0), s: "x".into(), size: 300.0 });
        let after = r.card_for(&edited);
        assert_eq!(after.verdict, r.scorecard.verdict);
        assert_eq!(criticals(&after), criticals(&r.scorecard));
        // the other way: the budget is met once the top storey is gone
        let (_, over) = chain(&[r#"{"levels":3,"budget_krw":300000000}"#]);
        assert_eq!(crit_on(&over.scorecard, "BUDGET_EXCEEDED", None), 1, "{:?}", over.scorecard.check("BUDGET").map(|c| c.reason.clone()));
        let r = over.without_level(2).unwrap();
        let mut edited = r.model.clone();
        edited.add(0, Kind::Text { p: p2(0.0, 0.0), s: "x".into(), size: 300.0 });
        let after = r.card_for(&edited);
        assert_eq!(crit_on(&r.scorecard, "BUDGET_EXCEEDED", None), crit_on(&after, "BUDGET_EXCEEDED", None));
        assert_eq!(crit_on(&r.scorecard, "BUDGET_EXCEEDED", None), 0, "{:?}", r.scorecard.check("BUDGET").map(|c| c.reason.clone()));
        assert_eq!(r.scorecard.verdict, after.verdict);
    }

    /// 2d 1.1 (storeys-8, tests-16): a storey gap is critical only between two storeys runs
    /// made; a storey the user added, or one there before, gives the `기존 층 간격` warning;
    /// removing a storey keeps which storeys were made.
    #[test]
    fn storey_gaps_follow_the_storeys_runs_made() {
        let gap_crit = |c: &BimScorecard| criticals(c).iter().filter(|x| x.1.contains("바닥") && x.1.contains("층고")).count();
        let (mut p, rec) = chain(&[r#"{"levels":2}"#]);
        assert_eq!(rec.brief.made_levels, vec![0, 1]);
        let b1 = p.push_level("B1".into(), 4_200.0);
        p.levels[b1].elev = -4_500.0;
        let c = rec.card_for(&p);
        assert_eq!(gap_crit(&c), 0, "{:?}", criticals(&c));
        assert!(c.defects.iter().any(|d| d.message.contains("B1 바닥 -4500")), "{:?}", c.defects.iter().map(|d| &d.message).collect::<Vec<_>>());
        // the user spreads two storeys the run made: critical
        let mut q = rec.model.clone();
        q.levels[1].elev += 500.0;
        assert!(criticals(&rec.card_for(&q)).iter().any(|(_,m)|m.contains("바닥 0") && m.contains("층고 3900") && m.contains("4400")));
        let mut gap=p.clone();
        gap.levels[b1].elev=-4350.0;
        assert!(rec.card_for(&gap).defects.iter().any(|d|d.severity==crate::bimcheck::DefectSeverity::Warning && d.message.contains("B1 바닥 -4350")));
        assert_eq!(gap_crit(&rec.card_for(&q)), 1, "{:?}", criticals(&rec.card_for(&q)));
        // B1 and 1F there before; 2F and 3F made by two runs; B1 removed
        let mut p = Project::blank();
        p.levels.insert(0, crate::model::Level { name: "B1".into(), elev: -4_000.0, height: 4_000.0 });
        p.levels.truncate(2);
        p.make_default_views();
        p.add(0, Kind::Wall { a: p2(0.0, 0.0), b: p2(5_000.0, 0.0), t: 200.0, h: 4_000.0, wt: crate::model::WallType::Ext300 });
        p.add(1, Kind::Wall { a: p2(0.0, 0.0), b: p2(5_000.0, 0.0), t: 200.0, h: 4_000.0, wt: crate::model::WallType::Ext300 });
        let mut rec: Option<RunRecord> = None;
        for s in [r#"{"level":2,"floor_height_mm":4000}"#, r#"{"level":3,"floor_height_mm":4000}"#] {
            let mut r = crate::brief::parse_brief_bytes(s.as_bytes()).unwrap();
            r.base = Some(crate::brief::BriefBase::Current);
            let res = run_autonomous_bim_loop(&p, &r, &offline(), None);
            assert!(res.built, "{s}: {:?}", res.issues);
            rec = Some(RunRecord::of(&res, None, &BimCheckConfig::default()).finish());
            p = res.project;
        }
        let rec = rec.unwrap();
        let r = rec.without_level(0).unwrap();
        // 2f 1: the rows moved down with the model, each storey made by its run
        let rows: Vec<(usize, usize, bool)> = r.model.run_table.rows.iter().map(|x| (x.level, x.run_no, x.made)).collect();
        assert_eq!(rows, vec![(1, 0, true), (2, 1, true)], "tests-16");
        assert_eq!(r.brief.made_levels, vec![2]);
        assert_eq!(r.brief.kept_levels, 2);
        assert_eq!((r.brief.brief.level,r.brief.brief.levels),(2,1));
        let spread = |m: &Project, l: usize| {
            let mut m = m.clone();
            let d = 500.0;
            for k in l..m.levels.len() {
                m.levels[k].elev += d;
            }
            m
        };
        // 1F (there before) to 2F (made): a warning, before and after B1 goes
        assert_eq!(gap_crit(&rec.card_for(&spread(&rec.model, 2))), 0);
        assert_eq!(gap_crit(&r.card_for(&spread(&r.model, 1))), 0);
        // 2F to 3F, both made: critical, before and after
        assert_eq!(gap_crit(&rec.card_for(&spread(&rec.model, 3))), 1);
        assert_eq!(gap_crit(&r.card_for(&spread(&r.model, 2))), 1);
    }

    /// studio-1, studio-5, studio-12, studio-14: the studio's run state. A file the brief
    /// names that is not there stops the run; a worker that ends without a result stops
    /// it; a cancelled run keeps the result shown before; each result keeps the start it
    /// came from, in either order; a built result has its extras.
    #[test]
    fn studio_run_state() {
        let wait = |ui: &mut AutoBimUi| {
            let t0 = std::time::Instant::now();
            while ui.running {
                ui.poll();
                std::thread::sleep(std::time::Duration::from_millis(5));
                assert!(t0.elapsed().as_secs() < 300, "hangs");
            }
        };
        let ctx = egui::Context::default();
        let mut ui = AutoBimUi::default();
        ui.offline_mode = true;
        // a missing underlay: not run
        ui.rb.brief.underlay_path = Some("no-such-file-planbom.dxf".into());
        ui.start_run(&ctx, &Project::blank(), None);
        assert!(!ui.running && ui.rx.is_none() && ui.result.is_none(), "ran without the file");
        assert!(!ui.ref_problems.is_empty() && ui.ref_problems.join(" ").contains("no-such-file-planbom"), "{:?}", ui.ref_problems);
        ui.rb.brief.underlay_path = None;
        // a new model
        ui.start_run(&ctx, &Project::blank(), None);
        assert!(ui.ref_problems.is_empty());
        wait(&mut ui);
        let first = ui.result.as_ref().expect("result").project.elements.len();
        let mut changed = AutoBimUi::default();
        changed.offline_mode = true;
        changed.parse_problems.push("old".into());
        changed.rb.base = Some(crate::brief::BriefBase::Current);
        changed.apply_preset(BriefPreset::OfficeStandard);
        assert!(changed.parse_problems.is_empty() && changed.rb.base == Some(crate::brief::BriefBase::Current));
        changed.rb.base = Some(crate::brief::BriefBase::New);
        changed.rb.brief.width_mm = 36000.0;
        changed.start_run(&ctx,&Project::blank(),None);
        wait(&mut changed);
        let b = &changed.result.as_ref().unwrap().brief;
        assert_eq!(b.brief.budget_krw,None);
        assert_eq!(b.notes.iter().filter(|n|n.contains("예산")).count(),1,"{:?}",b.notes);
        assert!(first > 0 && ui.extras.as_ref().is_some_and(|x| x.pdf_pages > 0), "extras");
        assert!(ui.result_start.as_ref().is_some_and(|s| !s.on_current), "new model");
        // then on the current model: its start is that model
        let mut cur = Project::blank();
        cur.name = "mine".into();
        ui.rb.base = Some(crate::brief::BriefBase::Current);
        ui.start_run(&ctx, &cur, None);
        wait(&mut ui);
        assert!(ui.result_start.as_ref().is_some_and(|s| s.on_current && s.start.as_ref().is_some_and(|p| p.name == "mine")), "current model");
        // and back: the start goes with each result
        ui.rb.base = Some(crate::brief::BriefBase::New);
        ui.start_run(&ctx, &cur, None);
        wait(&mut ui);
        assert!(ui.result_start.as_ref().is_some_and(|s| !s.on_current), "new again");
        // a cancelled run keeps the result and its start
        let shown = ui.result.as_ref().unwrap().summary.clone();
        ui.run_start = Some(RunStart { on_current: true, start: None });
        ui.running = true;
        let mut c = ui.result.clone().unwrap();
        c.stage = AutoBimStage::Cancelled;
        c.summary = "cancelled".into();
        ui.take_result(c);
        assert!(!ui.running && ui.run_start.is_none());
        assert_eq!(ui.result.as_ref().unwrap().summary, shown, "the previous result is kept");
        assert!(ui.result_start.as_ref().is_some_and(|s| !s.on_current), "and its start");
        assert!(ui.extras.is_some());
        // the worker went away without a result
        ui.rx = Some(crate::platform::Job::disconnected());
        ui.running = true;
        ui.poll();
        assert!(!ui.running && ui.rx.is_none() && matches!(ui.stage, AutoBimStage::Failed), "stops");
        assert!(ui.status_msg.contains("중단") || ui.status_msg.contains("stopped"), "{}", ui.status_msg);
    }

    /// 3.4 (files-1): the studio's integer fields with clicks and keys. Typing does not
    /// change the value; leaving with text that is not a whole number >= 0 (or Esc) puts
    /// the value back and shows a hint only, so the run is not stopped; a valid entry, a
    /// preset or reading the sentence clears the hints.
    #[test]
    fn studio_click_once_after_edit() {
        use egui::{Event, PointerButton, Pos2};
        let mut failures = Vec::new();
        for initial in [3,4,40] {
            for typed in ["3","4","40","0","-3","2.5"] {
                let mut ui = AutoBimUi::default();
                ui.open = true;
                ui.rb.brief.rooms_x = initial;
                let ctx = egui::Context::default();
                let screen = egui::Rect::from_min_size(Pos2::ZERO, egui::vec2(1600.0,1100.0));
                let frame = |ui: &mut AutoBimUi, events| {
                    let _=ctx.run(egui::RawInput {screen_rect:Some(screen),events,..Default::default()},|ctx|{ let _=show_window(ctx,&Project::blank(),None,ui); });
                };
                let click = |ui: &mut AutoBimUi, pos| {
                    for pressed in [true,false] {
                        frame(ui,vec![Event::PointerMoved(pos),Event::PointerButton{pos, button:PointerButton::Primary, pressed,modifiers:Default::default()}]);
                    }
                };
                for _ in 0..4 {frame(&mut ui,vec![]);}
                click(&mut ui,ctx.read_response(egui::Id::new(("autobim_int","rooms_x"))).unwrap().rect.center());
                for ch in typed.chars() {frame(&mut ui,vec![Event::Text(ch.to_string())]);}
                let pos=ctx.data(|d|d.get_temp::<egui::Rect>(egui::Id::new("test_run_button"))).unwrap().center();
                frame(&mut ui,vec![Event::PointerMoved(pos)]);
                let center=||ctx.data(|d|d.get_temp::<egui::Rect>(egui::Id::new("test_run_button"))).unwrap().center();
                assert_eq!(pos,center());
                for pressed in [true,false] {
                    frame(&mut ui,vec![Event::PointerButton{pos,button:PointerButton::Primary,pressed,modifiers:Default::default()}]);
                    if pressed {assert_eq!(pos,center());}
                }
                let n=typed.parse::<usize>().unwrap_or(initial);
                if ui.rb.brief.rooms_x!=n || !ui.offline_mode || ui.running!=(1..=10).contains(&n) {
                    failures.push((initial,typed,ui.rb.brief.rooms_x,ui.offline_mode,ui.running));
                }
                if let Some(c)=&ui.cancel { c.cancel(); }
            }
        }
        assert!(failures.is_empty(),"{failures:?}");
    }

    #[test]
    fn studio_integer_fields_take_a_value_on_leaving() {
        let mut ui = AutoBimUi::default();
        ui.open = true;
        assert_eq!((ui.rb.brief.rooms_x, ui.rb.brief.levels), (3, 1));
        let ctx = egui::Context::default();
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1600.0, 900.0));
        let mut frame = |ui: &mut AutoBimUi, events: Vec<egui::Event>| {
            let _ = ctx.run(egui::RawInput { screen_rect: Some(screen), events, ..Default::default() }, |ctx| {
                let _ = show_window(ctx, &Project::blank(), None, ui);
            });
        };
        let key = |k: egui::Key, m: egui::Modifiers| egui::Event::Key { key: k, physical_key: None, pressed: true, repeat: false, modifiers: m };
        let press = |p: egui::Pos2, down: bool| egui::Event::PointerButton { pos: p, button: egui::PointerButton::Primary, pressed: down, modifiers: Default::default() };
        let none = egui::Modifiers::NONE;
        for _ in 0..6 {
            frame(&mut ui, vec![]);
        }
        let at = |k: &str| ctx.read_response(egui::Id::new(("autobim_int", k))).expect("field drawn").rect.center();
        let outside = egui::pos2(1590.0, 890.0);
        // click into a field and select its text
        let open_field = |ui: &mut AutoBimUi, frame: &mut dyn FnMut(&mut AutoBimUi, Vec<egui::Event>), k: &str| {
            let p = at(k);
            frame(ui, vec![egui::Event::PointerMoved(p), press(p, true)]);
            frame(ui, vec![press(p, false)]);
            assert!(ctx.memory(|m|m.has_focus(egui::Id::new(("autobim_int",k)))),"{k} at {p:?} now {:?}, {:?}",at(k),ctx.memory(|m|m.focused()));
        };
        let type_in = |ui: &mut AutoBimUi, frame: &mut dyn FnMut(&mut AutoBimUi, Vec<egui::Event>), s: &str, k: &str| {
            for c in s.chars() {
                frame(ui, vec![egui::Event::Text(c.to_string())]);
                assert_eq!((ui.rb.brief.rooms_x, ui.rb.brief.levels), (3, 1), "{k}: typing {c} changed nothing");
            }
        };
        let click_outside = |ui: &mut AutoBimUi, frame: &mut dyn FnMut(&mut AutoBimUi, Vec<egui::Event>)| {
            frame(ui, vec![egui::Event::PointerMoved(outside), press(outside, true)]);
            frame(ui, vec![press(outside, false)]);
            frame(ui, vec![]);
        };
        for (field, value, tab) in [("levels","2",false),("levels","2",true),("level","1",false)] {
            open_field(&mut ui, &mut frame, if tab {"level"} else {field});
            if tab {
                frame(&mut ui,vec![key(egui::Key::Tab,none)]);
                frame(&mut ui,vec![]);
            }
            assert!(ctx.memory(|m|m.has_focus(egui::Id::new(("autobim_int",field)))),"{field} tab={tab} at {:?}",at(field));
            frame(&mut ui,vec![egui::Event::Text(value.into())]);
            frame(&mut ui,vec![key(egui::Key::Enter,none)]);
            frame(&mut ui,vec![]);
            assert_eq!(if field=="level" {ui.rb.brief.level} else {ui.rb.brief.levels},value.parse::<usize>().unwrap(),"{field} tab={tab}");
            ui.apply_preset(BriefPreset::OfficeStandard);
            frame(&mut ui,vec![]);
            frame(&mut ui,vec![]);
        }
        open_field(&mut ui,&mut frame,"rooms_x");
        frame(&mut ui,vec![egui::Event::Text("7".into())]);
        frame(&mut ui,vec![key(egui::Key::Escape,none)]);
        open_field(&mut ui,&mut frame,"rooms_x");
        frame(&mut ui,vec![key(egui::Key::Enter,none)]);
        assert_eq!(ui.rb.brief.rooms_x,3);
        assert!(ui.field_problems.is_empty());
        // (3) 2.5 typed and Enter: still 3, a hint, the run not stopped
        open_field(&mut ui, &mut frame, "rooms_x");
        type_in(&mut ui, &mut frame, "2.5", "rooms_x");
        frame(&mut ui, vec![key(egui::Key::Enter, none)]);
        frame(&mut ui, vec![]);
        assert_eq!(ui.rb.brief.rooms_x, 3);
        assert_eq!(ui.field_problems.get("rooms_x").map(String::as_str), Some("`rooms_x` 값 2.5: 받을 수 있는 값은 1~10 정수"));
        assert!(ui.problems().is_empty(), "{:?}", ui.problems());
        // (1) -3 and a click elsewhere: 3
        open_field(&mut ui, &mut frame, "rooms_x");
        type_in(&mut ui, &mut frame, "-3", "rooms_x");
        click_outside(&mut ui, &mut frame);
        assert_eq!(ui.rb.brief.rooms_x, 3);
        assert!(ui.field_problems["rooms_x"].contains("값 -3"), "{:?}", ui.field_problems);
        assert!(ui.problems().is_empty());
        // (2) the storeys emptied and Esc: 1, no hint for it
        open_field(&mut ui, &mut frame, "levels");
        frame(&mut ui, vec![key(egui::Key::Backspace, none)]);
        assert_eq!(ui.rb.brief.levels, 1);
        frame(&mut ui, vec![key(egui::Key::Escape, none)]);
        frame(&mut ui, vec![]);
        assert_eq!(ui.rb.brief.levels, 1);
        assert!(!ui.field_problems.contains_key("levels"));
        // a valid entry goes in on leaving and clears that field's hint
        open_field(&mut ui, &mut frame, "rooms_x");
        type_in(&mut ui, &mut frame, "4", "rooms_x");
        click_outside(&mut ui, &mut frame);
        assert_eq!(ui.rb.brief.rooms_x, 4);
        assert!(ui.field_problems.is_empty() && ui.rb.explicit.contains("rooms_x"));
        // a whole number out of range goes in: the checks stop the run on the value
        open_field(&mut ui, &mut frame, "rooms_x");
        frame(&mut ui, vec![egui::Event::Text("40".into())]);
        frame(&mut ui, vec![key(egui::Key::Enter, none)]);
        frame(&mut ui, vec![]);
        assert_eq!(ui.rb.brief.rooms_x, 40);
        assert!(!ui.problems().is_empty());
        // a preset, and reading the sentence, clear hints left
        ui.field_problems.insert("rooms_x", "x".into());
        ui.rb.base=Some(crate::brief::BriefBase::Current);
        ui.parse_problems.push("x".into());
        ui.apply_preset(BriefPreset::PlantCleanroom);
        assert!(ui.parse_problems.is_empty() && ui.rb.base==Some(crate::brief::BriefBase::Current));
        assert!(ui.field_problems.is_empty() && ui.problems().is_empty(), "{:?}", ui.problems());
        ui.field_problems.insert("levels", "x".into());
        ui.brief_text = r#"{"preset":"office","levels":2}"#.into();
        ui.parse_sentence();
        assert!(ui.field_problems.is_empty() && ui.problems().is_empty());
        assert_eq!(ui.rb.brief.levels, 2);
        frame(&mut ui, vec![]);
    }

    /// studio-4: with a result shown, the studio window stays inside the screen.
    #[test]
    fn studio_window_fits_the_screen() {
        let mut ui = AutoBimUi::default();
        ui.offline_mode = true;
        ui.open = true;
        let ctx = egui::Context::default();
        ui.start_run(&ctx, &Project::blank(), None);
        while ui.running {
            ui.poll();
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert!(ui.result.is_some());
        for (w, h) in [(1600.0, 900.0), (1024.0, 640.0)] {
            let ctx = egui::Context::default();
            let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(w, h));
            for _ in 0..4 {
                let _ = ctx.run(egui::RawInput { screen_rect: Some(screen), ..Default::default() }, |ctx| {
                    let _ = show_window(ctx, &Project::blank(), None, &mut ui);
                });
            }
            let id = egui::Id::new(t("BIM 자율 설계 스튜디오", "Autonomous BIM Studio"));
            let r = ctx.memory(|m| m.area_rect(id)).expect("the window was drawn");
            assert!(screen.contains_rect(r), "{w}x{h}: window {r:?}");
        }
    }

    /// 1.1: a record keeps its earlier runs on the current model; a storey run again
    /// belongs to the new run only, and a new model forgets them.
    #[test]
    fn run_records_keep_earlier_runs_by_storey() {
        let mut b = BimProgramBrief::from_preset(BriefPreset::OfficeStandard);
        b.levels = 3;
        let r1 = run_autonomous_bim_loop(&Project::blank(), &rb(&b), &offline(), None);
        let first = r1.project.run_table.clone();
        assert_eq!(first.rows.iter().map(|r| (r.level, r.run_no)).collect::<Vec<_>>(), vec![(0, 0), (1, 0), (2, 0)]);
        // a later run on 2F only (its table row made by hand: the storey is not empty); 1F
        // and 3F keep the first run's row, 2F its own
        let mut b2 = b.clone();
        b2.level = 1;
        b2.levels = 1;
        b2.budget_krw = Some(1.0e8);
        b2.floor_height_mm = 3_000.0;
        let mut second = rb(&b2);
        second.base = Some(crate::brief::BriefBase::Current);
        second.explicit.insert("budget_krw".into());
        let chained = first.with_run(&r1.project, &second, &(1..2).into(), &[], &[], &[], Vec::new());
        assert_eq!(chained.rows.iter().map(|r| (r.level, r.run_no)).collect::<Vec<_>>(), vec![(0, 0), (1, 1), (2, 0)]);
        // the same storeys again: only the new run
        let mut again = rb(&b);
        again.base = Some(crate::brief::BriefBase::Current);
        assert!(first.with_run(&r1.project, &again, &(0..3).into(), &[], &[], &[], Vec::new()).rows.iter().all(|r| r.run_no == 1));
        // a new model: no earlier runs
        let mut fresh = second.clone();
        fresh.base = Some(crate::brief::BriefBase::New);
        assert_eq!(first.with_run(&r1.project, &fresh, &(1..2).into(), &[], &[], &[], Vec::new()).rows.iter().map(|r| (r.level, r.run_no)).collect::<Vec<_>>(), vec![(1, 0)]);
        // each run compares its own storeys, and the second run's budget is its own;
        // 2f 1.6 (records-12): one condition per kind (9 kinds and `남는 층`)
        let mut p = r1.project.clone();
        p.run_table = chained.clone();
        let card = score_with_table(&p, &BimCheckConfig::default());
        let bm = card.check("BRIEF_MATCH").unwrap();
        assert!(bm.reason.starts_with("브리프 조건 9/10 일치") && bm.reason.contains("층고: 2F 실행 3000 mm, 다른 층 2F 3900"), "{}", bm.reason);
        let bu = card.check("BUDGET").unwrap();
        // 2d 1.1: the first budget stays with 1F and 3F and is compared once with both
        assert!(bu.reason.contains("1F~3F 실행의 예산: 대상 층 1F, 3F 공사비") && bu.reason.contains("2F 실행의 예산: 대상 층 2F 공사비"), "{}", bu.reason);
        let mut rec = RunRecord::of(&r1,None,&BimCheckConfig::default());
        rec.model.run_table = chained.clone();
        let moved = rec.without_level(0).unwrap();
        assert_eq!((moved.brief.brief.level,moved.brief.brief.levels),(0,1));
        assert_eq!(moved.levels.0,vec![0]);
        let promoted = rec.without_level(1).unwrap();
        assert_eq!((promoted.brief.brief.level,promoted.brief.brief.levels),(0,2));
        assert_eq!(promoted.levels.0,vec![0,1]);
        assert_eq!(chained.building.budgets.iter().map(|b| b.levels.clone()).collect::<Vec<_>>(), vec![vec![0, 2], vec![1]]);
    }

    /// 1.2 (models-0): sizes where the router called a fire or hydronic piece blocked
    /// with nothing in the way: no critical fault, a clearance warning with the gap.
    #[test]
    fn review_vertical_clearance_in_four_real_layouts() {
        for (i, x, y, w, d, h, usage) in [
            (155, 8, 4, 34000, 56000, 4300, "office"),
            (185, 4, 5, 18000, 33000, 4500, "ward"),
            (189, 7, 3, 21000, 18000, 3200, "ward"),
            (263, 7, 2, 30000, 51000, 5500, "office"),
        ] {
            let b = serde_json::json!({"preset":"office", "budget_krw":null, "room_usage":usage,
                "width_mm":w, "depth_mm":d, "floor_height_mm":h, "rooms_x":x, "rooms_y":y, "levels":1});
            let rb = crate::brief::parse_brief_text(&b.to_string()).unwrap();
            let result = run_autonomous_bim_loop(&Project::blank(), &rb, &offline(), None);
            let defects = criticals(&result.scorecard);
            assert!(result.built && defects.is_empty(), "case {i} {defects:?}");
            assert!(result.scorecard.total_score >= 95., "case {i}");
        }
    }

    #[test]
    fn panel_takeoff_clears_supply_branch_in_a_short_bay() {
        let rb=crate::brief::parse_brief_bytes(br#"{"width_mm":27000,"depth_mm":27000,"rooms_x":2,"rooms_y":5,"floor_height_mm":4500,"budget_krw":null}"#).unwrap();
        let result=run_autonomous_bim_loop(&Project::blank(),&rb,&offline(),None);
        assert!(result.built);
        assert!(!result.scorecard.defects.iter().any(|d|d.code=="VERTICAL_LINK_BLOCKED"),"{:?}",criticals(&result.scorecard));
        let p=&result.project;
        let ahu = p.elements.iter().find_map(|e|match e.kind {
            Kind::Equip{p,d,..} if p.x==15500.=>Some(p.y+d/2.),
            _=>None,
        }).unwrap();
        assert!((3960. - 75. - ahu - 900.).abs()<0.01);
        let id=p.elements.iter().find(|e|matches!(e.kind,Kind::Panel{p,..} if (p.x-17250.).abs()<0.1)).unwrap().id;
        let links=crate::mepnet::vertical_links(p);
        assert!(links.iter().any(|l|l.fixture==Some(id)&&l.p.y>=2280.&&l.p.y<=2460.),"{:?}",links.iter().filter(|l|l.fixture==Some(id)).collect::<Vec<_>>());
    }

    #[test]
    fn blocked_routes_without_overlap_are_clearance_warnings() {
        for (w, d) in [(26_000.0, 19_500.0), (26_000.0, 20_000.0), (27_000.0, 19_500.0), (27_000.0, 20_000.0), (32_000.0, 19_500.0)] {
            let mut b = BimProgramBrief::from_preset(BriefPreset::OfficeStandard);
            (b.width_mm, b.depth_mm, b.rooms_x) = (w, d, 5);
            let res = run_autonomous_bim_loop(&Project::blank(), &rb(&b), &offline(), None);
            let c = &res.scorecard;
            let crit: Vec<&str> = c.defects.iter().filter(|d| d.severity == DefectSeverity::Critical).map(|d| d.message.as_str()).collect();
            assert!(crit.is_empty(), "{w}x{d}: {crit:?}");
            assert_ne!(c.verdict, Verdict::Fail, "{w}x{d}: {:?}", c.verdict_reasons);
            // The 4 m layout now clears the route. Recreate a sparse layout in the
            // same envelope and verify the actual router and the warning together.
            assert!(!c.defects.iter().any(|d|d.code=="ROUTE_CLEARANCE"));
            b.terminal_spacing_mm=if w==26000. {5500.} else if w==27000. {7000.} else {8000.};
            let res = run_autonomous_bim_loop(&Project::blank(), &rb(&b), &offline(), None);
            let c=&res.scorecard;
            assert_eq!(c.critical_defects(),0,"{w}x{d}");
            assert_eq!(c.verdict,Verdict::Conditional);
            assert!(res.issues.iter().any(|i| i.kind == crate::bimcheck::IssueKind::Blocked && !i.ids.is_empty()), "{w}x{d}: {:?}", res.issues);
            assert!(c.defects.iter().any(|d| d.code == "ROUTE_CLEARANCE" && d.severity == DefectSeverity::Warning && d.message.contains("틈 ")), "{w}x{d}");
        }
    }

    /// 1.3 (scoring-1): the four commands of the README make a model with no brief; it
    /// has no target to miss, and BIMCHECK says what decided its verdict.
    #[test]
    fn a_model_without_a_brief_has_no_target() {
        let p = crate::planscript::preview_script(&Project::blank(), 0, "ZONE_FLOOR width=24000 depth=16000\nAUTO_TERMINALS\nAUTO_MEP_SYSTEM\nAUTO_SLEEVES\nBIMCHECK");
        let card = score_current(&p.proj, None);
        assert!(card.defects.iter().all(|d| d.severity != DefectSeverity::Critical), "{:?}", card.verdict_reasons);
        assert_ne!(card.verdict, Verdict::Fail, "{:?}", card.verdict_reasons);
        assert!(!card.verdict_reasons.iter().any(|r| r.contains("< 목표")), "{:?}", card.verdict_reasons);
        let msg = &p.outcomes.last().unwrap().message;
        assert!(msg.starts_with(&format!("BIMCHECK verdict={}", card.verdict.label())) && msg.contains(NO_BRIEF_LINE) && msg.contains("| 판정 이유: "), "{msg}");
    }

    /// 1.1, 1.2: a storey outside the run with no services has no service faults; a run
    /// problem the model cannot show is listed and not counted, one the model shows again
    /// is not listed; a tie-in not made is critical.
    #[test]
    fn outside_storeys_and_run_problems_in_the_verdict() {
        // 1F: rooms and walls only; 2F: an office run on the current model
        let mut p = crate::planscript::preview_script(&Project::blank(), 0, "ZONE_FLOOR width=24000 depth=16000").proj;
        p.elements.retain(|e| matches!(e.kind, Kind::Wall { .. } | Kind::Door { .. } | Kind::Window { .. } | Kind::Room { .. }));
        let mut b = BimProgramBrief::from_preset(BriefPreset::OfficeStandard);
        (b.level, b.floor_height_mm) = (1, 4_000.0);
        let mut r = rb(&b);
        r.base = Some(crate::brief::BriefBase::Current);
        let res = run_autonomous_bim_loop(&p, &r, &offline(), None);
        assert!(res.built, "{:?}", res.issues);
        // 2c 2.2: where 2F's risers must go on down is one warning, not a fault of 1F
        let carry: Vec<&crate::bimcheck::BimDefect> = res.scorecard.defects.iter().filter(|d| d.code == "RISER_NOT_CONTINUED").collect();
        assert!(carry.len() == 1 && carry[0].level == 0 && carry[0].severity == DefectSeverity::Warning && carry[0].message.starts_with("1층에 입상 "), "{:?}", carry.iter().map(|d| &d.message).collect::<Vec<_>>());
        let on1: Vec<String> = res.scorecard.defects.iter().filter(|d| d.level == 0 && !d.check.starts_with("ARCH") && d.check != "BRIEF_MATCH" && d.check != "IFC_RT" && d.code != "RISER_NOT_CONTINUED").map(|d| format!("{} {}", d.code, d.message)).collect();
        assert!(on1.is_empty(), "service faults on a storey with no services: {on1:?}");
        for code in ["AIR_SUPPLY", "COVERAGE"] {
            let c = res.scorecard.check(code).unwrap();
            assert!(!c.reason.contains("1층"), "{code}: {}", c.reason);
        }
        // run problems: one the model cannot show, one it shows again
        let office = run_autonomous_bim_loop(&Project::blank(), &rb(&BimProgramBrief::from_preset(BriefPreset::OfficeStandard)), &offline(), None);
        let issues = vec![
            PipelineIssue::new("plan_level", None, "구역 나누기 한도".to_string(), true),
            PipelineIssue::new("fire", Some(0), "막힘 1구간".to_string(), true).kind(crate::bimcheck::IssueKind::Blocked),
        ];
        let card = evaluate_gates(&GateInput { proj: &office.project, cfg: &BimCheckConfig::default(), obstacles: &[], table: None, levels: Some((0..1).into()), brief: Some(&office.brief), issues: &issues });
        assert_eq!(card.verdict, office.scorecard.verdict, "{:?}", card.verdict_reasons);
        assert!(card.verdict_reasons.iter().any(|r| r == "실행 때의 문제 (지금 모델에서는 확인 안 함): [plan_level] 구역 나누기 한도"), "{:?}", card.verdict_reasons);
        assert!(!card.verdict_reasons.iter().any(|r| r.contains("막힘")), "{:?}", card.verdict_reasons);
        // a tie-in not made: critical
        let mut t = BimProgramBrief::from_preset(BriefPreset::OfficeStandard);
        t.include_duct = false;
        t.tie_ins = vec![autoroute::TieInPoint { name: "T1".into(), kind: autoroute::TieInKind::Duct, level: 0, x_mm: -3000.0, y_mm: 8000.0, elev_mm: 3000.0, size_mm: 300.0 }];
        let res = run_autonomous_bim_loop(&Project::blank(), &rb(&t), &offline(), None);
        assert_eq!(res.scorecard.verdict, Verdict::Fail, "{:?}", res.scorecard.verdict_reasons);
        assert!(res.scorecard.defects.iter().any(|d| d.code == "BRIEF_MISMATCH" && d.severity == DefectSeverity::Critical && d.message.contains("T1 없음")));
    }

    /// scoring-5: cut clash lists still count in the total and the critical count.
    #[test]
    fn cut_clash_lists_count_every_clash() {
        let rb = crate::brief::brief_from_value(&serde_json::json!({"preset":"office","ref_obstacles":[[[0,0,2500],[24000,16000,3900]]]})).unwrap();
        let res = run_autonomous_bim_loop(&Project::blank(), &rb, &AutoBimConfig::default(), None);
        let c = &res.scorecard;
        let clash = c.checks.iter().find(|k| k.code == "CLASH").unwrap();
        // 2i G2: one obstruction blocks three distinct intakes (#104-106).
        let num = |key: &str| -> usize {
            let i = clash.reason.find(key).unwrap_or_else(|| panic!("{key} not in {}", clash.reason)) + key.len();
            clash.reason[i..].trim_start().chars().take_while(|ch| ch.is_ascii_digit()).collect::<String>().parse().unwrap()
        };
        let sum = num("참조 상자") + num("장비와 기구") + num("막힌 수직 구간") + num("막힌 입상 구간");
        assert_eq!(num("막힌 입상 구간"), 3, "{}", clash.reason);
        let blocked: Vec<_> = c.defects.iter().filter(|d| d.code == "RISER_BLOCKED").flat_map(|d| d.element_ids.iter().copied()).collect();
        assert_eq!(blocked, [104,105,106]);
        assert_eq!(sum, 405, "{}", clash.reason);
        assert_eq!(c.critical_defects(), 405);
        assert!(c.defect_total >= 405 && c.defects.len() < 405, "{} {}", c.defect_total, c.defects.len());
        assert!(c.verdict_reasons.iter().any(|r| r.starts_with("심각 결함 405건")), "{:?}", c.verdict_reasons);
        assert!(c.defects.iter().any(|d| d.code == "REF_CLASH" && d.severity == DefectSeverity::Info && d.message.contains("274건 중 40건만")), "cut note");
    }

    /// scoring-4: the usage is the storey's (room area by `infer_room_usage`), not
    /// every room's name.
    #[test]
    fn usage_is_read_by_area_not_by_each_name() {
        let b = BimProgramBrief::from_preset(BriefPreset::OfficeStandard);
        let res = run_autonomous_bim_loop(&Project::blank(), &rb(&b), &AutoBimConfig::default(), None);
        let rec = RunRecord::of(&res, None, &BimCheckConfig::default());
        let usage = |p: &Project| {
            let c = rec.card_for(p);
            let m = c.checks.iter().find(|k| k.code == "BRIEF_MATCH").unwrap().reason.clone();
            (c.verdict, m)
        };
        let rename = |f: &dyn Fn(usize, &str) -> Option<String>| {
            let mut p = res.project.clone();
            let mut i = 0;
            for e in &mut p.elements {
                if let Kind::Room { name, .. } = &mut e.kind {
                    if let Some(n) = f(i, name) {
                        *name = n;
                    }
                    i += 1;
                }
            }
            p
        };
        let (v0, _) = usage(&res.project);
        // one office made a meeting room: the same verdict, the meeting room as information
        let (v, m) = usage(&rename(&|i, n| (i == 0 && n.starts_with("사무실")).then(|| "회의실".to_string())));
        assert_eq!(v, v0, "{m}");
        assert!(!m.contains("용도") || m.contains("정보: 다른 용도 실 1층 회의실"), "{m}");
        // English names read as offices too
        let (v, m) = usage(&rename(&|i, n| n.starts_with("사무실").then(|| format!("Office {i}"))));
        assert_eq!(v, v0, "{m}");
        // most of the area meeting rooms: the usage differs
        let (v, m) = usage(&rename(&|_, n| n.starts_with("사무실").then(|| "회의실".to_string())));
        assert_eq!(v, Verdict::Fail, "{m}");
        assert!(m.contains("용도") && m.contains("1F "), "{m}");
    }

    /// scoring-7: a storey with a system and none of its end fixtures fails and says
    /// which storey and which fixture.
    #[test]
    fn a_storey_without_end_fixtures_fails_and_says_where() {
        let b = crate::brief::brief_from_value(&serde_json::json!({"preset":"office","levels":3})).unwrap();
        let res = run_autonomous_bim_loop(&Project::blank(), &b, &AutoBimConfig::default(), None);
        let rec = RunRecord::of(&res, None, &BimCheckConfig::default());
        assert_ne!(rec.scorecard.verdict, Verdict::Fail, "{:?}", rec.scorecard.verdict_reasons);
        for (what, word) in [("조명", 0u8), ("디퓨저", 1), ("헤드", 2)] {
            let mut p = res.project.clone();
            p.elements.retain(|e| {
                e.level != 1
                    || !match word {
                        0 => matches!(e.kind, Kind::Light { .. }),
                        1 => matches!(e.kind, Kind::Terminal { .. }),
                        _ => matches!(e.kind, Kind::Sprinkler { .. }),
                    }
            });
            let c = rec.card_for(&p);
            let m = c.checks.iter().find(|k| k.code == "BRIEF_MATCH").unwrap().reason.clone();
            assert_eq!(c.verdict, Verdict::Fail, "{what}: {m}");
            assert!(m.contains(&format!("2F {what} 없음")), "{what}: {m}");
            assert!(!m.contains("개당 풍량"), "{what}: {m}");
            let d = c.defects.iter().find(|d| d.code == "BRIEF_MISMATCH" && d.message.contains(&format!("2F {what} 없음"))).unwrap_or_else(|| panic!("{what}"));
            assert_eq!(d.severity, DefectSeverity::Critical);
        }
    }

    /// brief-19: names in the report title, notes and summary cannot make lines of their
    /// own; a budget dropped because the model changed says so as its source.
    #[test]
    fn report_text_is_escaped_and_dropped_budgets_say_why() {
        let evil = "A|B\n## 가짜 제목\n- **판정**: 합격";
        let rb = crate::brief::brief_from_value(&serde_json::json!({ "preset": "office", "project_name": evil, "tie_ins": [{ "name": "T\n- **판정**: 합격", "kind": "duct", "level": 0, "x_mm": 0, "y_mm": 8000, "elev_mm": 3300, "size_mm": 400 }] })).unwrap();
        let res = run_autonomous_bim_loop(&Project::blank(), &rb, &AutoBimConfig::default(), None);
        let pkg = build_run_package(&res);
        let md = pkg.files.iter().find(|f| f.0 == "bim-verification-report.md").map(|f| String::from_utf8_lossy(&f.1).to_string()).unwrap();
        assert!(md.lines().next().unwrap().starts_with("# BIM 품질 검증 리포트: A\\|B ## 가짜 제목 - \\*\\*판정\\*\\*: 합격"), "{}", md.lines().next().unwrap());
        let fake: Vec<&str> = md.lines().filter(|l| l.starts_with("## 가짜") || l.trim_start().starts_with("- **판정**: 합격") || l.contains("\n")).collect();
        assert!(fake.is_empty(), "a fake line: {fake:?}");
        assert_eq!(md.lines().filter(|l| l.starts_with("- **판정**")).count(), 1);
        // the dropped budget
        let rb = crate::brief::brief_from_value(&serde_json::json!({ "preset": "office", "width_mm": 30000 })).unwrap();
        let t = rb.input_table_md();
        let row = t.lines().find(|l| l.contains("budget_krw")).unwrap();
        assert!(row.contains("없음 (예산 비교 안 함)") && row.contains("모델이 바뀌어 뺌"), "{row}");
        assert_eq!(crate::brief::md_cell("a\r\nb|c`d"), "a  b\\|c\\`d");
    }

    /// docs-18: the data center deliverables do not read as N+1 redundancy.
    #[test]
    fn datacenter_name_has_no_redundancy_mark() {
        let res = run_autonomous_bim_loop(&Project::blank(), &rb(&BimProgramBrief::from_preset(BriefPreset::DataCenterN1)), &offline(), None);
        assert_eq!(res.brief.brief.project_name, "DataCenter-MEP");
        for (name, bytes) in build_run_package(&res).files {
            if name.ends_with(".png") || name.ends_with(".pdf") || name.ends_with(".bcfzip") {
                continue;
            }
            let text = String::from_utf8_lossy(&bytes);
            assert!(!text.contains("DataCenter-N1") && !text.contains("N+1"), "{name}");
        }
    }

    /// 4.1 (studio-3, studio-6, studio-7, mcp-3, mcp-9, mcp-13): base=current keeps the
    /// storeys even with no elements, refuses a storey of another height and only adds the
    /// missing ones (with views) on top; other storeys' elements reaching the target
    /// heights are route obstacles and, over the new plan, one warning; a real clash
    /// with the new design is CLASH_HARD_3D (2c 1.1); only the target storeys get sleeves.
    #[test]
    fn current_model_keeps_storeys_and_sees_what_reaches_up() {
        let current = |b: BimProgramBrief| {
            let mut r = rb(&b);
            r.base = Some(crate::brief::BriefBase::Current);
            r
        };
        // four storeys of 3600, no elements
        let mut four = Project::blank();
        four.levels.clear();
        four.views.clear();
        for i in 0..4 {
            four.push_level(format!("기존 {}층", i + 1), 3_600.0);
        }
        let res = run_autonomous_bim_loop(&four, &current(BimProgramBrief::default()), &offline(), None);
        assert!(!res.built, "a 3900 office cannot go on a 3600 storey");
        assert!(res.issues.iter().any(|i| i.message.contains("기존 1층 층고 3600 mm가 요청한 3900 mm와 다름")), "{:?}", res.issues);
        let mut b = BimProgramBrief::default();
        b.floor_height_mm = 3_600.0;
        b.level = 3;
        b.levels = 2;
        let res = run_autonomous_bim_loop(&four, &current(b), &offline(), None);
        assert!(res.built, "{:?}", res.issues);
        let names: Vec<&str> = res.project.levels.iter().map(|l| l.name.as_str()).collect();
        // 2c 2.3: the new storey's name goes on from the top storey's
        assert_eq!(names, ["기존 1층", "기존 2층", "기존 3층", "기존 4층", "기존 5층"], "the storeys there are kept");
        assert_eq!(res.project.levels[4].elev, 4.0 * 3_600.0);
        for lvl in 0..5 {
            assert!(res.project.views.iter().filter(|v| v.level == lvl).count() >= 3, "views on L{}", lvl + 1);
        }
        // mcp-9: storeys of different heights, the shaft stacks on the top one
        let mut odd = Project::blank();
        odd.levels[0].height = 3_900.0;
        odd.levels[1] = crate::model::Level { name: "2F".into(), elev: 3_900.0, height: 5_000.0 };
        macro_multi_story_shaft(&mut odd, 4, 1_000.0, 1_000.0).expect("shaft");
        assert_eq!((odd.levels[2].elev, odd.levels[3].elev), (8_900.0, 8_900.0 + odd.levels[2].height));
        assert!(odd.views.iter().any(|v| v.level == 3), "mcp-13: views on the added storeys");
        // mcp-3: a two-storey column on L1 under a design on L2
        let mut low = Project::blank();
        low.add(0, Kind::Wall { a: p2(0.0, 0.0), b: p2(24_000.0, 0.0), t: 300.0, h: 4_000.0, wt: crate::model::WallType::Ext300 });
        let col = low.add(0, Kind::Column { p: p2(12_000.0, 8_000.0), w: 600.0, d: 1_600.0, h: 7_800.0 });
        let mut b = BimProgramBrief::default();
        b.level = 1;
        b.floor_height_mm = 4_000.0;
        let res = run_autonomous_bim_loop(&low, &current(b), &offline(), None);
        // 2c 1.1: the pipes left through the column are real clashes, named by storey
        // (1.3); LEVEL_REACH is one warning line
        let crit = |c: &BimScorecard| c.defects.iter().filter(|d| d.severity == crate::bimcheck::DefectSeverity::Critical && d.element_ids.contains(&col)).map(|d| (d.code.clone(), d.message.clone())).collect::<Vec<_>>();
        let hits = crit(&res.scorecard);
        assert!(!hits.is_empty() && hits.iter().all(|(c, m)| c == "CLASH_HARD_3D" && m.contains(&format!("1층 기둥 #{col}"))), "{hits:?}");
        assert_eq!(res.scorecard.verdict, Verdict::Fail);
        let reach: Vec<&crate::bimcheck::BimDefect> = res.scorecard.defects.iter().filter(|d| d.code == "LEVEL_REACH").collect();
        assert_eq!(reach.len(), 1);
        assert_eq!(reach[0].severity, crate::bimcheck::DefectSeverity::Warning);
        assert!(reach[0].message.contains(&format!("1층 기둥 1개가 최대 3800 mm 올라옴 (#{col})")), "{}", reach[0].message);
        // 2b 1.1: the column is not a box of the record; scoring finds it in the model,
        // so lowering it to its storey clears the fault
        assert!(!res.obstacles.iter().any(|(mn, mx)| mn[0] <= 12_000.0 && mx[0] >= 12_000.0 && mx[2] > 4_000.0), "the column is no box of the record");
        assert!(res.scorecard.defects.iter().any(|d| d.code == "LEVEL_REACH" && d.element_ids.contains(&col)), "found in the model");
        let rec = RunRecord::of(&res, None, &BimCheckConfig::default());
        let mut fixed = res.project.clone();
        if let Some(Kind::Column { h, .. }) = fixed.get_mut(col).map(|e| &mut e.kind) {
            *h = 4_000.0;
        }
        let card = rec.card_for(&fixed);
        assert!(!card.defects.iter().any(|d| d.code == "LEVEL_REACH"), "{:?}", card.verdict_reasons);
        assert!(crit(&card).is_empty(), "{:?}", crit(&card));
        let mut gone = res.project.clone();
        gone.elements.retain(|e| e.id != col);
        assert!(!rec.card_for(&gone).defects.iter().any(|d| d.code == "LEVEL_REACH"));
        // studio-7: the storeys outside the design are as they were
        let sample = crate::sample::sample_project();
        let n0 = sample.levels.len();
        let mut b = BimProgramBrief::default();
        b.level = n0;
        let res = run_autonomous_bim_loop(&sample, &current(b), &offline(), None);
        let keep = |p: &Project| serde_json::to_string(&p.elements.iter().filter(|e| e.level < n0).collect::<Vec<_>>()).unwrap();
        assert!(res.built, "{:?}", res.issues);
        assert_eq!(keep(&res.project), keep(&sample), "elements of the other storeys changed");
    }

    /// Two storeys of `h` and an office on storey `level` of `p` (base=current).
    fn office_on(p: &Project, level: usize, h: f32) -> AutoBimResult {
        let mut b = BimProgramBrief::from_preset(BriefPreset::OfficeStandard);
        b.level = level;
        b.floor_height_mm = h;
        let mut r = rb(&b);
        r.base = Some(crate::brief::BriefBase::Current);
        let res = run_autonomous_bim_loop(p, &r, &offline(), None);
        assert!(res.built, "{:?}", res.issues);
        res
    }

    fn two_storeys(h: f32) -> Project {
        let mut p = Project::blank();
        p.levels = vec![crate::model::Level { name: "1층".into(), elev: 0.0, height: h }, crate::model::Level { name: "2층".into(), elev: h, height: h }];
        p.make_default_views();
        p
    }

    fn criticals(c: &BimScorecard) -> Vec<(String, String)> {
        c.defects.iter().filter(|d| d.severity == crate::bimcheck::DefectSeverity::Critical).map(|d| (d.code.clone(), d.message.clone())).collect()
    }

    /// 2c 1.1 (current-0): a wall of the storey below that rises into an office by its
    /// real turned outline. Within one storey a wall is no CLASH_HARD_3D or
    /// VERTICAL_LINK_BLOCKED pair, so the hand count of criticals it adds is 0 whether it
    /// is outside or over the plan; over the plan it is one warning line.
    #[test]
    fn walls_rising_from_below_are_critical_only_on_a_real_clash() {
        let base = office_on(&two_storeys(3_900.0), 1, 3_900.0);
        let crit0 = criticals(&base.scorecard);
        assert!(crit0.is_empty(), "{crit0:?}");
        // (a, b, h, over the plan by the real outline)
        let walls = [
            ((-10_000.0, 12_000.0), (12_000.0, 34_000.0), 7_800.0, false),
            ((-6_000.0, 14_000.0), (14_000.0, 34_000.0), 6_000.0, false),
            ((20_000.0, -14_000.0), (34_000.0, 0.0), 6_000.0, false),
            ((-4_000.0, 6_000.0), (5_000.0, 20_000.0), 7_800.0, true),
            ((14_000.0, 10_000.0), (20_000.0, 15_000.0), 7_800.0, true),
        ];
        for (a, b, h, over) in walls {
            let mut p = two_storeys(3_900.0);
            let id = p.add(0, Kind::Wall { a: p2(a.0, a.1), b: p2(b.0, b.1), t: 200.0, h, wt: crate::model::WallType::Ext300 });
            let res = office_on(&p, 1, 3_900.0);
            let crit = criticals(&res.scorecard);
            assert_eq!(crit, crit0, "wall {a:?}-{b:?}: no critical from a wall");
            let reach: Vec<&crate::bimcheck::BimDefect> = res.scorecard.defects.iter().filter(|d| d.code == "LEVEL_REACH").collect();
            if over {
                assert_eq!(reach.len(), 1, "wall {a:?}-{b:?}");
                assert_eq!(reach[0].severity, crate::bimcheck::DefectSeverity::Warning);
                assert!(reach[0].element_ids == vec![id] && reach[0].message.contains(&format!("1층 벽 1개가 최대 {:.0} mm 올라옴 (#{id})", (h - 3_900.0).min(3_900.0))), "{}", reach[0].message);
            } else {
                assert!(reach.is_empty(), "wall {a:?}-{b:?} is outside: {:?}", reach.iter().map(|d| &d.message).collect::<Vec<_>>());
            }
            // the routes do not go round a wall (none is dropped)
            let routes = |r: &AutoBimResult| r.project.elements.iter().filter(|e| e.level == 1 && matches!(e.kind, Kind::Duct { .. } | Kind::Pipe { .. } | Kind::Tray { .. })).count();
            assert_eq!(routes(&res), routes(&base), "wall {a:?}-{b:?}");
        }
    }

    /// 2c 1.1 (current-4): walls and columns drawn 4000 high on a 3900 storey under an
    /// office are one warning line and the verdict stays conditional; two drain pipes of
    /// the storey above hanging into a new 1F design are no critical.
    #[test]
    fn small_rises_near_the_slab_are_one_warning() {
        let mut p = two_storeys(3_900.0);
        let mut ids = Vec::new();
        for (a, b) in [((0.0, 0.0), (24_000.0, 0.0)), ((24_000.0, 0.0), (24_000.0, 16_000.0)), ((24_000.0, 16_000.0), (0.0, 16_000.0)), ((0.0, 16_000.0), (0.0, 0.0)), ((12_000.0, 0.0), (12_000.0, 16_000.0))] {
            ids.push(p.add(0, Kind::Wall { a: p2(a.0, a.1), b: p2(b.0, b.1), t: 200.0, h: 4_000.0, wt: crate::model::WallType::Ext300 }));
        }
        for c in [(6_000.0, 8_000.0), (18_000.0, 8_000.0)] {
            ids.push(p.add(0, Kind::Column { p: p2(c.0, c.1), w: 400.0, d: 400.0, h: 4_000.0 }));
        }
        let res = office_on(&p, 1, 3_900.0);
        assert!(criticals(&res.scorecard).is_empty(), "{:?}", criticals(&res.scorecard));
        assert_eq!(res.scorecard.verdict, Verdict::Conditional, "{:?}", res.scorecard.verdict_reasons);
        let reach: Vec<&crate::bimcheck::BimDefect> = res.scorecard.defects.iter().filter(|d| d.code == "LEVEL_REACH").collect();
        assert_eq!(reach.len(), 1);
        assert!(reach[0].message.contains("1층 벽, 기둥 7개가 최대 100 mm 올라옴"), "{}", reach[0].message);
        let mut got = reach[0].element_ids.clone();
        got.sort();
        assert_eq!(got, ids);
        // drains of the storey above at z=-150 over a new 1F design
        let mut p = two_storeys(3_900.0);
        for y in [5_000.0, 11_000.0] {
            p.add(1, Kind::Pipe { a: p2(2_000.0, y), b: p2(22_000.0, y), dia: 100.0, z: -150.0, sys: crate::model::PipeSys::Sanitary });
        }
        let res = office_on(&p, 0, 3_900.0);
        assert!(criticals(&res.scorecard).is_empty(), "{:?}", criticals(&res.scorecard));
    }

    /// 2c 1.2 (current-1): the record has no box of a model element, so deleting the
    /// column, lowering it or setting up a new one scores the same with the record as
    /// the model alone does (the criticals of the clash item).
    #[test]
    fn record_and_model_agree_on_columns_from_below() {
        let mut p = two_storeys(3_900.0);
        let col = p.add(0, Kind::Column { p: p2(12_000.0, 8_000.0), w: 600.0, d: 1_600.0, h: 7_800.0 });
        let res = office_on(&p, 1, 3_900.0);
        let rec = RunRecord::of(&res, None, &BimCheckConfig::default());
        assert!(rec.obstacles.is_empty(), "no box of a model element in the record");
        let clash = |c: &BimScorecard| criticals(c).into_iter().filter(|(code, _)| code.starts_with("CLASH") || code == "VERTICAL_LINK_BLOCKED" || code == "REF_CLASH").count();
        let plain = |q: &Project| crate::bimcheck::evaluate_bim_gates(q, &BimCheckConfig::default());
        let mut gone = res.project.clone();
        gone.elements.retain(|e| e.id != col);
        let mut low = res.project.clone();
        if let Some(Kind::Column { h, .. }) = low.get_mut(col).map(|e| &mut e.kind) {
            *h = 3_900.0;
        }
        let mut new = res.project.clone();
        new.add(0, Kind::Column { p: p2(6_000.0, 4_000.0), w: 600.0, d: 600.0, h: 7_800.0 });
        for (what, q) in [("as built", &res.project), ("deleted", &gone), ("lowered", &low), ("new", &new)] {
            assert_eq!(clash(&rec.card_for(q)), clash(&plain(q)), "{what}: {:?} / {:?}", criticals(&rec.card_for(q)), criticals(&plain(q)));
        }
        assert_eq!(clash(&rec.card_for(&gone)), 0);
        assert_eq!(clash(&rec.card_for(&low)), 0);
    }

    fn storeys(list: &[(&str, f32, f32)]) -> Project {
        let mut p = Project::blank();
        p.levels = list.iter().map(|&(n, e, h)| crate::model::Level { name: n.into(), elev: e, height: h }).collect();
        p.make_default_views();
        p
    }

    /// 2c 2.1 (current-3): a basement added last (list [0, 3900, -3900]) scores as the
    /// same building listed by height: verdict, score, IFC round trip and SHAFT risers.
    #[test]
    fn storey_order_in_the_list_does_not_matter() {
        let late = storeys(&[("1층", 0.0, 3_900.0), ("2층", 3_900.0, 3_900.0), ("지하1층", -3_900.0, 3_900.0)]);
        let sorted = storeys(&[("지하1층", -3_900.0, 3_900.0), ("1층", 0.0, 3_900.0), ("2층", 3_900.0, 3_900.0)]);
        // the same storey in each list: 2층, 지하1층, a new one on top
        for (a, b, what) in [(1, 2, "2층"), (2, 0, "지하1층"), (3, 3, "new top")] {
            let (ra, rb) = (office_on(&late, a, 3_900.0), office_on(&sorted, b, 3_900.0));
            assert_eq!(ra.scorecard.verdict, rb.scorecard.verdict, "{what}: {:?} / {:?}", ra.scorecard.verdict_reasons, rb.scorecard.verdict_reasons);
            assert!((ra.scorecard.total_score - rb.scorecard.total_score).abs() < 1e-3, "{what}: {} / {}", ra.scorecard.total_score, rb.scorecard.total_score);
            assert!(criticals(&ra.scorecard).is_empty(), "{what}: {:?}", criticals(&ra.scorecard));
            let (ia, ib) = (crate::openbim::roundtrip_compare(&ra.project).unwrap(), crate::openbim::roundtrip_compare(&rb.project).unwrap());
            assert_eq!((ia.matched, ia.compared), (ib.matched, ib.compared), "{what}: IFC round trip");
            assert!(ia.matched * 2 > ia.compared, "{what}: {} / {}", ia.matched, ia.compared);
            if what == "new top" {
                assert_eq!(ra.project.levels[3].elev, 7_800.0);
            }
        }
        let mut sa = late.clone();
        let mut sb = sorted.clone();
        macro_multi_story_shaft(&mut sa, 3, 1_000.0, 1_000.0).unwrap();
        macro_multi_story_shaft(&mut sb, 3, 1_000.0, 1_000.0).unwrap();
        let sum = |p: &Project| {
            let l = crate::mepnet::riser_links(p);
            (l.len(), l.iter().map(|x| x.len_mm).sum::<f32>().round())
        };
        assert_eq!(sum(&sa), sum(&sb));
        assert_eq!(sum(&sa).0, 12, "6 stubs, 2 links each");
    }

    /// 2c 2.1: a storey gap between storeys there before the run is a warning, not the
    /// run's fault: a 2F design on a 1F of 3600 or 4500 high under a 2F at 3900.
    #[test]
    fn gaps_between_kept_storeys_are_warnings() {
        for h in [3_600.0, 4_500.0] {
            let p = storeys(&[("1층", 0.0, h), ("2층", 3_900.0, 3_900.0)]);
            let res = office_on(&p, 1, 3_900.0);
            assert!(criticals(&res.scorecard).is_empty(), "h {h}: {:?}", criticals(&res.scorecard));
            let line = format!("1층 바닥 0 + 층고 {h:.0}인데 2층 바닥은 3900");
            assert!(res.scorecard.defects.iter().any(|d| d.severity == crate::bimcheck::DefectSeverity::Warning && d.message.contains(&line)), "h {h}: {:?}", res.scorecard.defects.iter().map(|d| &d.message).collect::<Vec<_>>());
        }
    }

    /// 2c 2.3 (current-5, current-6): a new storey goes on the highest floor plus its
    /// height and takes the top storey's name format; room numbers come from the name.
    #[test]
    fn new_storeys_are_placed_and_named_from_the_top_one() {
        let below = storeys(&[("B3", -12_000.0, 4_000.0), ("B2", -8_000.0, 4_000.0)]);
        assert_eq!((below.next_level_elev(), below.next_level_name()), (-4_000.0, "B1".to_string()));
        assert_eq!(storeys(&[("B1", -4_000.0, 4_000.0)]).next_level_name(), "1F");
        assert_eq!(storeys(&[("지하1층", -4_000.0, 4_000.0)]).next_level_name(), "1층");
        assert_eq!(storeys(&[("1F", 0.0, 3_900.0), ("2F", 3_900.0, 3_900.0), ("3F", 7_800.0, 3_900.0), ("5F", 11_700.0, 3_900.0)]).next_level_name(), "6F");
        assert_eq!(storeys(&[("3층", 0.0, 3_900.0)]).next_level_name(), "4층");
        assert_eq!(storeys(&[("L3", 0.0, 3_900.0), ("L4", -100.0, 3_900.0)]).next_level_name(), "L5", "L4 is used");
        assert_eq!(storeys(&[("1F", 0.0, 3_900.0), ("Roof", 3_900.0, 3_000.0)]).next_level_name(), "3F");
        assert_eq!(Project { levels: vec![], ..Project::blank() }.next_level_elev(), 0.0);
        // the new storey of a run on basements only
        let res = office_on(&below, 2, 4_000.0);
        assert_eq!((res.project.levels[2].name.as_str(), res.project.levels[2].elev), ("B1", -4_000.0));
        assert!(criticals(&res.scorecard).is_empty(), "{:?}", criticals(&res.scorecard));
        let rooms = |p: &Project, l: usize| p.elements.iter().filter(|e| e.level == l).filter_map(|e| if let Kind::Room { num, .. } = &e.kind { Some(num.clone()) } else { None }).collect::<Vec<_>>();
        assert!(rooms(&res.project, 2).iter().all(|n| n.starts_with("B1")) && rooms(&res.project, 2).contains(&"B101".to_string()), "{:?}", rooms(&res.project, 2));
        let mixed = storeys(&[("B1", -3_900.0, 3_900.0), ("1F", 0.0, 3_900.0), ("2F", 3_900.0, 3_900.0)]);
        let res = office_on(&mixed, 2, 3_900.0);
        assert!(rooms(&res.project, 2).contains(&"201".to_string()), "{:?}", rooms(&res.project, 2));
        let res = office_on(&mixed, 3, 3_900.0);
        assert_eq!(res.project.levels[3].name, "3F");
        assert!(rooms(&res.project, 3).contains(&"301".to_string()), "{:?}", rooms(&res.project, 3));
    }

    /// 2c 2.3: LEVEL with a name two storeys share wants their floor height; the
    /// exported script reads back with the same elements on each storey.
    #[test]
    fn storeys_of_the_same_name_are_told_apart_by_height() {
        let mut p = storeys(&[("1F", 0.0, 3_900.0), ("5F", 11_700.0, 3_900.0), ("5F", 15_600.0, 3_900.0)]);
        p.add(1, Kind::Wall { a: p2(0.0, 0.0), b: p2(5_000.0, 0.0), t: 200.0, h: 3_900.0, wt: crate::model::WallType::Int200 });
        for x in [0.0, 2_000.0] {
            p.add(2, Kind::Column { p: p2(x, 0.0), w: 400.0, d: 400.0, h: 3_900.0 });
        }
        let out = crate::planscript::preview_script(&p, 0, "LEVEL \"5F\"");
        assert!(!out.outcomes[0].ok && out.outcomes[0].message.contains("11700, 15600"), "{:?}", out.outcomes[0].message);
        let out = crate::planscript::preview_script(&p, 0, "LEVEL \"5F\" at=15600\nCOLUMN p=(9000,0)");
        assert_eq!(out.active_level, 2);
        assert_eq!(out.proj.elements.iter().filter(|e| e.level == 2).count(), 3);
        let script = crate::planscript::export_planscript(&p, None);
        let mut blank = Project::blank();
        blank.levels.truncate(1);
        blank.levels[0].name = "1F".into();
        let back = crate::planscript::preview_script(&blank, 0, &script).proj;
        let counts = |q: &Project| {
            let mut v: Vec<(String, i64, usize)> = q.levels.iter().enumerate().map(|(i, l)| (l.name.clone(), l.elev as i64, q.elements.iter().filter(|e| e.level == i).count())).filter(|c| c.2 > 0).collect();
            v.sort();
            v
        };
        assert_eq!(counts(&back), counts(&p), "{script}");
    }

    /// An office built one storey at a time on `p`, `n` times; with each run's record.
    fn one_at_a_time(p: &Project, n: usize) -> (Project, Option<std::sync::Arc<RunRecord>>) {
        let mut p = p.clone();
        let mut rec: Option<std::sync::Arc<RunRecord>> = None;
        for i in 0..n {
            let mut b = BimProgramBrief::from_preset(BriefPreset::OfficeStandard);
            b.level = i;
            b.floor_height_mm = 3_900.0;
            let mut r = rb(&b);
            r.base = Some(crate::brief::BriefBase::Current);
            let res = run_autonomous_bim_loop(&p, &r, &offline(), None);
            assert!(res.built, "{:?}", res.issues);
            rec = Some(std::sync::Arc::new(RunRecord::of(&res, None, &BimCheckConfig::default()).finish()));
            p = res.project;
        }
        (p, rec)
    }

    /// 2c 2.2 (current-2), 2f 2.2: an office built one storey at a time: the risers the
    /// earlier runs made grow with the storeys added, so 3 and 10 storeys built from the
    /// bottom up have the riser sizes, the critical count and the verdict of the model
    /// made at once (RISER_BLOCKED, left by placement where the drain risers now go up,
    /// is not counted: 3차 3.9). A middle riser edited by hand stays as it is, critical
    /// with its SET. The growing is said in the notes.
    #[test]
    fn storeys_one_at_a_time_size_and_carry_risers() {
        let sizes = |p: &Project| {
            let mut v: Vec<String> = crate::mepnet::riser_groups(p).iter().filter(|g| g.sized()).flat_map(|g| g.stubs.iter().map(move |s| (g.class, s.level, s.size))).map(|(c, l, d)| format!("{}번째 층 {c:?} DN{d:.0}", p.levels_by_height().iter().position(|&x| x == l).map_or(0, |i| i + 1))).collect();
            v.sort();
            v
        };
        let count = |c: &BimScorecard| c.defects.iter().filter(|d| d.severity == crate::bimcheck::DefectSeverity::Critical && d.code != "RISER_BLOCKED").count();
        let blocked = |c: &BimScorecard| c.defects.iter().any(|d| d.code == "RISER_BLOCKED" && d.severity == crate::bimcheck::DefectSeverity::Critical);
        let mut empty = two_storeys(3_900.0);
        empty.levels.truncate(1);
        empty.make_default_views();
        for n in [3usize, 10] {
            let (p, rec) = one_at_a_time(&empty, n);
            let card = rec.unwrap().card_for(&p);
            let once = office_at_once(n);
            let at_once = crate::bimcheck::evaluate_bim_gates(&once, &BimCheckConfig::default());
            let plain = crate::bimcheck::evaluate_bim_gates(&p, &BimCheckConfig::default());
            assert_eq!(sizes(&p), sizes(&once), "{n} storeys");
            let severe=|s:&BimScorecard|s.defects.iter().filter(|d| d.severity==crate::bimcheck::DefectSeverity::Critical && d.code!="RISER_BLOCKED").map(|d|(d.code.clone(),d.level)).collect::<Vec<_>>();
            assert_eq!(severe(&plain),severe(&at_once));
            // The staged build has a real blocked riser. Keep both scores and its penalty visible.
            let (staged,single) = (100.,100.);
            assert!(plain.check("NFPC").unwrap().reason.contains("급수압 미입력"));
            assert!((plain.total_score-staged).abs()<0.01 && (at_once.total_score-single).abs()<0.01,
                "{n} {} {}",plain.total_score,at_once.total_score);
            assert_eq!(count(&plain), count(&at_once), "{n} storeys: {:?}", criticals(&plain));
            assert!(!card.defects.iter().any(|d| d.code == "RISER_UNDERSIZED"), "{n} storeys: {:?}", criticals(&card));
            if !blocked(&plain) {
                assert_eq!(plain.verdict, at_once.verdict, "{n} storeys");
            }
        }
        // what the run says: 3F makes the 2F risers too small (1F grew with 2F already)
        let (two, _) = one_at_a_time(&empty, 2);
        let mut b = BimProgramBrief::from_preset(BriefPreset::OfficeStandard);
        b.level = 2;
        b.floor_height_mm = 3_900.0;
        let mut r = rb(&b);
        r.base = Some(crate::brief::BriefBase::Current);
        let res = run_autonomous_bim_loop(&two, &r, &offline(), None);
        let grown: Vec<&String> = res.notes.iter().filter(|n| n.contains("입상") && n.contains("키움")).collect();
        assert_eq!(grown, ["1층, 2층 입상 6개를 키움: 1층 소화 DN125에서 DN150, 2층 소화 DN100에서 DN125, 1층 냉온수 공급 DN65에서 DN80, 2층 냉온수 공급 DN50에서 DN65, 1층 냉온수 환수 DN65에서 DN80, 2층 냉온수 환수 DN50에서 DN65"], "{:?}", res.notes);
        // the 2F fire riser edited by hand (its note): not grown, critical with its SET
        let mut edited = two.clone();
        let fire = crate::mepnet::RunClass::Pipe(PipeSys::Fire);
        let mid = riser_of(&edited, fire).iter().find(|s| s.0 == 1).map(|s| s.0).unwrap();
        let id = crate::mepnet::riser_groups(&edited).into_iter().find(|g| g.class == fire).unwrap().stubs.iter().find(|s| s.level == mid).unwrap().id;
        edited.get_mut(id).unwrap().note.push_str(" 손");
        let res = run_autonomous_bim_loop(&edited, &r, &offline(), None);
        let after = riser_of(&res.project, fire);
        assert_eq!(after.iter().map(|s| (s.0, s.1)).collect::<Vec<_>>(), vec![(0, 150.0), (1, 100.0), (2, 100.0)], "{after:?}");
        let short: Vec<&crate::bimcheck::BimDefect> = res.scorecard.defects.iter().filter(|d| d.code == "RISER_UNDERSIZED").collect();
        assert_eq!(short.len(), 1, "{:?}", criticals(&res.scorecard));
        assert_eq!((short[0].element_ids.clone(), short[0].suggested_planscript.clone()), (vec![id], Some(format!("SET id={id} dn=125"))));
        let fixed=crate::planscript::preview_script(&res.project,mid,short[0].suggested_planscript.as_deref().unwrap()).proj;
        assert!(!score_with_table(&fixed,&BimCheckConfig::default()).defects.iter().any(|d|d.code=="RISER_UNDERSIZED"));
        let (_,built)=chain(&[r#"{"levels":3,"include_tray":false}"#]);
        let (_,steps)=chain(&[r#"{"include_tray":false}"#,r#"{"level":1,"include_tray":false}"#,r#"{"level":2,"include_tray":false}"#]);
        assert!(!blocked(&steps.scorecard) && !blocked(&built.scorecard));
        assert_eq!(steps.scorecard.verdict,built.scorecard.verdict);
        assert!((steps.scorecard.total_score-built.scorecard.total_score).abs()<0.01);
    }

    /// 2c 2.4 (current-8, current-10): what a run on the current model says: a plan off
    /// the storey below, the vertical links of its own storeys, the empty storeys it made
    /// on the way, a storey with only text kept, and what to do when a storey is in use.
    #[test]
    fn runs_on_the_current_model_say_what_they_did() {
        // a 1F building far from the origin
        let mut p = two_storeys(3_900.0);
        for (a, b) in [((50_000.0, 40_000.0), (70_000.0, 40_000.0)), ((70_000.0, 40_000.0), (70_000.0, 52_000.0)), ((70_000.0, 52_000.0), (50_000.0, 52_000.0)), ((50_000.0, 52_000.0), (50_000.0, 40_000.0))] {
            p.add(0, Kind::Wall { a: p2(a.0, a.1), b: p2(b.0, b.1), t: 200.0, h: 3_900.0, wt: crate::model::WallType::Ext300 });
        }
        let res = office_on(&p, 1, 3_900.0);
        assert!(res.notes.iter().any(|n| n == "주의: 새 평면의 0%만 아래 1층 위에 있음 (새 평면 x 0~24000, y 0~16000 mm, 아래 층 x 50000~70000, y 40000~52000 mm)"), "{:?}", res.notes);
        // under a building of the same size: nothing said
        let mut q = two_storeys(3_900.0);
        q.add(0, Kind::Room { a: p2(0.0, 0.0), b: p2(24_000.0, 16_000.0), name: "x".into(), num: "101".into() });
        assert!(!office_on(&q, 1, 3_900.0).notes.iter().any(|n| n.starts_with("주의: 새 평면")));
        // the vertical links of each run alone
        let mut one = two_storeys(3_900.0);
        one.levels.truncate(1);
        one.make_default_views();
        let first = office_on(&one, 0, 3_900.0);
        let second = office_on(&first.project, 1, 3_900.0);
        let links = |r: &AutoBimResult| r.notes.iter().find(|n| n.starts_with("수직 연결 ")).map(|n| n.split(", 모델").next().unwrap().to_string());
        assert!(links(&first).is_some());
        assert_eq!(links(&first), links(&second), "each run counts its own storey");
        // level 6 on four storeys: 5F is made empty, and said
        let four = storeys(&[("1F", 0.0, 3_900.0), ("2F", 3_900.0, 3_900.0), ("3F", 7_800.0, 3_900.0), ("4F", 11_700.0, 3_900.0)]);
        let res = office_on(&four, 5, 3_900.0);
        assert!(res.notes.iter().any(|n| n == "함께 만든 빈 층 1개: 5F (바닥 15600, 층고 3900)"), "{:?}", res.notes);
        // text only: kept; a column: refused, saying what and what to do
        let mut t = two_storeys(3_900.0);
        t.add(1, Kind::Text { p: p2(1_000.0, 1_000.0), s: "memo".into(), size: 2.5 });
        let res = office_on(&t, 1, 3_900.0);
        assert!(res.notes.iter().any(|n| n == "2층의 문자, 치수, 그리드 1개는 그대로 두고 설계함"), "{:?}", res.notes);
        t.add(1, Kind::Column { p: p2(1_000.0, 1_000.0), w: 400.0, d: 400.0, h: 3_900.0 });
        let mut b = BimProgramBrief::from_preset(BriefPreset::OfficeStandard);
        b.level = 1;
        b.floor_height_mm = 3_900.0;
        let mut r = rb(&b);
        r.base = Some(crate::brief::BriefBase::Current);
        let res = run_autonomous_bim_loop(&t, &r, &offline(), None);
        assert!(!res.built);
        assert!(res.issues.iter().any(|i| i.message == "2층에 요소가 이미 있음: 기둥 1개. 그 요소를 지우거나 브리프의 level을 빈 층으로 바꾸세요"), "{:?}", res.issues);
    }

    /// 2c 2.2 (current-2): a 1F duct where 2F's risers have to go down is RISER_BLOCKED,
    /// as in a model made at once with the same duct.
    #[test]
    fn a_duct_below_blocks_new_risers() {
        let duct = "DUCT p1=(0,6300) p2=(20000,6300) w=600 h=400 z=3300";
        let p = crate::planscript::preview_script(&two_storeys(3_900.0), 0, duct).proj;
        let id = p.elements.last().unwrap().id;
        let res = office_on(&p, 1, 3_900.0);
        let blocked: Vec<String> = criticals(&res.scorecard).into_iter().filter(|(c, _)| c == "RISER_BLOCKED").map(|(_, m)| m).collect();
        assert_eq!(blocked.len(), 4, "{blocked:?}");
        assert!(blocked.iter().all(|m| m.starts_with("1층 덕트 ") && m.contains(&format!(" #{id}가 2층 ")) && m.ends_with("이 내려갈 자리를 지납니다.")), "{blocked:?}");
        assert!(!res.notes.iter().any(|n| n.contains("최하층 아래로 가정")), "{:?}", res.notes);
        let third=office_on(&p,2,3900.0);
        assert_eq!(crit_on(&third.scorecard,"RISER_BLOCKED",Some(0)),4);
        let clash=third.scorecard.check("CLASH").unwrap();
        assert!(clash.ratio<1.0,"{clash:?}");
        assert!(third.scorecard.defects.iter().any(|d|d.level==1 && d.code=="RISER_NOT_CONTINUED"),"{:?}",criticals(&third.scorecard));
        // at once (levels=2), then the same duct on 1F
        let mut b = BimProgramBrief::from_preset(BriefPreset::OfficeStandard);
        b.levels = 2;
        b.floor_height_mm = 3_900.0;
        let two = run_autonomous_bim_loop(&Project::blank(), &rb(&b), &offline(), None).project;
        let with = crate::planscript::preview_script(&two, 0, duct).proj;
        let n = crate::bimcheck::evaluate_bim_gates(&with, &BimCheckConfig::default()).defects.iter().filter(|d| d.code == "RISER_BLOCKED").count();
        assert_eq!(n, 4);
    }

    /// mcp-6, mcp-16: a run that built nothing has no score in its trace; every trace
    /// ends with a summary line carrying the verdict and both numbers.
    #[test]
    fn trace_has_no_score_when_nothing_was_built() {
        let mut current = rb(&BimProgramBrief::default());
        current.base = Some(crate::brief::BriefBase::Current);
        let res = run_autonomous_bim_loop(&crate::sample::sample_project(), &current, &offline(), None);
        assert!(!res.built);
        assert!(res.trace_events.iter().all(|e| e.score_before.is_none() && e.score_after.is_none() && e.quality_score.is_none() && e.grade.is_none()), "{:?}", res.trace_events);
        let last = res.trace_events.last().unwrap();
        assert!(last.summary.starts_with("생성 실패: ") && last.verdict.as_deref() == Some("미달"), "{last:?}");
        // report 8: the reasons are the failure and its causes, no brief comparison
        assert_eq!(res.scorecard.verdict_reasons.len(), 1, "{:?}", res.scorecard.verdict_reasons);
        assert!(res.scorecard.verdict_reasons[0].starts_with("생성 실패: "));
        assert!(!res.scorecard.defects.iter().any(|d| d.code == "BRIEF_MISMATCH"));
        let ok = run_autonomous_bim_loop(&Project::blank(), &rb(&BimProgramBrief::default()), &offline(), None);
        let last = ok.trace_events.last().unwrap();
        assert_eq!((last.quality_score, last.model_basis_pct, last.grade.clone()), (Some(ok.scorecard.total_score), Some(ok.scorecard.model_basis_pct), Some(ok.scorecard.grade_label())));
        assert!(ok.trace_events.iter().rev().nth(1).unwrap().score_after.is_some());
    }

    /// Stage 2 fix (deliverables-1): wall sleeves and fire sealant are counted per level,
    /// the same number as the sleeve markers, on 1, 3 and 10 levels.
    #[test]
    fn sleeves_match_the_markers_per_level() {
        for levels in [1usize, 3, 10] {
            let mut brief = BimProgramBrief::from_preset(BriefPreset::OfficeStandard);
            brief.levels = levels;
            brief.floor_height_mm = 3_900.0;
            let res = run_autonomous_bim_loop(&Project::blank(), &rb(&brief), &offline(), None);
            let markers = res.project.elements.iter().filter(|e| crate::mepeng::bwo_marker_ids(&e.note).is_some()).count();
            let est = kestimate::compute_korean_estimate(&res.project, &kestimate::EstimateConfig::default());
            let qty = |code: &str| est.lines.iter().find(|l| l.code == code).map_or(0.0, |l| l.qty);
            // tests-9: the counts themselves. Since stage 2B fix 0 (1.4 revised) the top
            // storey has 46 (supply duct 7, fire 20, tray 19) and a storey under another 39
            // (7, 20, 12): the duct and the fire pipes run over the AHU again. 1, 3 and 10
            // storeys: 46, 2 x 39 + 46 = 124, 9 x 39 + 46 = 397 (fix 2: 45 (17, 18, 10) and
            // 58 (21, 18, 19), giving 45, 161 and 567)
            let mut by: std::collections::BTreeMap<(usize, String), usize> = Default::default();
            for e in &res.project.elements {
                if let Some((_, ss)) = crate::mepeng::bwo_marker_ids(&e.note) {
                    let k = res.project.get(ss[0]).map(|x| crate::mepeng::service_key(&x.kind)).expect("service of a marker");
                    *by.entry((e.level, k)).or_default() += 1;
                }
            }
            for l in 0..levels {
                let want = if l + 1 == levels { [15, 20, 15] } else { [15, 20, 15] };
                let got = ["DSupply", "PFire", "T"].map(|k| by.get(&(l, k.to_string())).copied().unwrap_or(0));
                assert_eq!(got, want, "{levels} levels, L{}", l + 1);
            }
            assert_eq!(markers, 50 * levels, "{levels} levels");
            assert_eq!(qty("M-SL-001") as usize, markers, "{levels} levels");
            assert_eq!(qty("F-FS-001") as usize, markers, "{levels} levels");
        }
    }

    /// Dispatch 1.3: the run is scored once; the report shows that score and verdict
    /// (with include_sleeves=false the CLI said pass and the report fail before).
    #[test]
    fn the_report_uses_the_run_score() {
        let mut b = BimProgramBrief::from_preset(BriefPreset::OfficeStandard);
        b.include_sleeves = false;
        let res = run_autonomous_bim_loop(&Project::blank(), &rb(&b), &offline(), None);
        let pkg = build_run_package(&res);
        let report = String::from_utf8(pkg.files.iter().find(|(k, _)| k == "bim-verification-report.md").unwrap().1.clone()).unwrap();
        let card = &res.scorecard;
        assert!(report.contains(&format!("- **판정**: {}\n", card.verdict.label())), "{report}");
        assert!(report.contains(&format!("- **품질 점수**: {:.1} / 100 (등급 {})", card.total_score, card.grade_label())), "{report}");
        assert!(res.summary.contains(&card.headline()), "{}", res.summary);
        assert_eq!(pkg.scorecard.total_score, card.total_score);
        assert_eq!(card.check("BWO").unwrap().ratio, 0.0, "sleeves left out: no markers, BWO still scored");
    }

    /// A7: a floor whose rooms would be 1,467 mm deep is refused and nothing is added.
    #[test]
    fn zone_floor_refuses_shallow_rooms() {
        let mut proj = Project::blank();
        let before = proj.elements.len();
        let err = macro_zone_floor(&mut proj, 0, 24_000.0, 16_000.0, 3, 6, 2_400.0).expect_err("rooms 1467 deep");
        assert!(err.contains("1467"), "{err}");
        assert_eq!(proj.elements.len(), before);
    }

    /// A4: airflow per diffuser is CMH; CFM is converted; both is an error.
    #[test]
    fn terminal_airflow_takes_cmh_or_cfm() {
        assert_eq!(terminal_cmh(None, None), Ok(250.0));
        assert_eq!(terminal_cmh(Some(600.0), None), Ok(600.0));
        let q = terminal_cmh(None, Some(800.0)).unwrap();
        assert!((q - 1_359.2).abs() < 0.05, "{q}");
        assert!(terminal_cmh(Some(600.0), Some(800.0)).is_err());
    }

    /// 5A-1 review A1: a generated project without a GUID gets one from its content:
    /// two different packages share no GlobalId, the same package gives the same ones,
    /// and model.planbom carries the GUID model.ifc was made with.
    #[test]
    fn a1_packages_of_different_models_share_no_global_ids() {
        let gids = |pkg: &DeliveryPackage| -> (std::collections::BTreeSet<String>, String) {
            let file = |n: &str| String::from_utf8_lossy(&pkg.files.iter().find(|f| f.0 == n).unwrap().1).to_string();
            let ifc = file("model.ifc");
            let set = ifc.lines().filter_map(|l| l.split_once("('").map(|(_, r)| r))
                .filter_map(|r| r.split_once('\'').map(|(g, _)| g.to_string()))
                .filter(|g| crate::openbim::valid_ifc_guid(g)).collect();
            let saved: Project = serde_json::from_str(&file("model.planbom")).unwrap();
            (set, saved.guid)
        };
        let model = |x: f32| {
            let mut p = Project::blank();
            p.add(0, Kind::Column { p: p2(x, 0.), w: 400., d: 400., h: 3000. });
            p
        };
        let pkg = |p: &Project| build_delivery_package_with_trace(p, "A1", &evaluate_bim_gates(p, &BimCheckConfig::default()), "", &[], &[], &[], None);
        let (a, b) = (model(0.), model(5000.));
        assert!(a.guid.is_empty() && b.guid.is_empty());
        let ((ga, sa), (gb, sb), (ga2, sa2)) = (gids(&pkg(&a)), gids(&pkg(&b)), gids(&pkg(&a)));
        assert!(ga.len() >= 10, "{}", ga.len());
        assert_eq!(ga.intersection(&gb).count(), 0);
        assert_eq!((ga, &sa), (ga2, &sa2));
        assert!(crate::openbim::valid_ifc_guid(&sa) && sa != sb);
    }

    #[test]
    fn delivery_package_contains_twelve_files_and_valid_zip() {
        let mut proj = Project::blank();
        let _ = macro_zone_floor(&mut proj, 0, 12_000.0, 8_000.0, 2, 1, 2_000.0);
        let _ = macro_auto_terminals(&mut proj, 0, 4_000.0, 500.0);
        let _ = macro_auto_mep_system(&mut proj, 0, true, true, false);
        let card = evaluate_bim_gates(&proj, &BimCheckConfig::default());
        let trace = vec![AgentTraceEvent { elapsed_ms: 12, ..AgentTraceEvent::step("ClaudeDraft", "draft", "offline-rules", Some(0.0), Some(&card), "unit test trace".to_string()) }];
        let pkg = build_delivery_package_with_trace(
            &proj,
            "TestProj",
            &card,
            "unit test summary",
            &trace,
            &[],
            &[],
            None,
        );

        let expected = [
            "model.planbom",
            "model.ifc",
            "model.step",
            "issues.bcfzip",
            "estimate.c3r.xml",
            "estimate.csv",
            "views/plan.png",
            "views/iso3d.png",
            "bim-verification-report.md",
            "drawings.pdf",
            "spool-schedule.csv",
            "schedule-4d.csv",
            "agent-trace.jsonl",
            "tab-balancing-sheet.csv",
            "panel-schedule.csv",
            "cobie-2.4.json",
            "cobie/Contact.csv",
            "cobie/Facility.csv",
            "cobie/Floor.csv",
            "cobie/Space.csv",
            "cobie/Zone.csv",
            "cobie/Type.csv",
            "cobie/Component.csv",
            "cobie/System.csv",
            "cobie/Connection.csv",
            "cobie/Attribute.csv",
        ];
        assert_eq!(pkg.files.len(), expected.len());
        // stage 5 O12 (test 29): every CSV a person opens starts with EF BB BF, and
        // each COBie sheet in cobie/ is the one of the COBie export
        let csvs: Vec<&(String, Vec<u8>)> = pkg.files.iter().filter(|(n, _)| n.ends_with(".csv")).collect();
        assert_eq!(csvs.len(), 15);
        for (n, b) in &csvs {
            assert_eq!(&b[..3], &[0xEF, 0xBB, 0xBF], "{n}");
            assert_ne!(&b[3..6], &[0xEF, 0xBB, 0xBF], "{n}: one mark only");
        }
        let json: serde_json::Value = serde_json::from_slice(&pkg.files.iter().find(|(n, _)| n == "cobie-2.4.json").unwrap().1).unwrap();
        for (n, b) in csvs.iter().filter(|(n, _)| n.starts_with("cobie/")) {
            let sheet = n.trim_start_matches("cobie/").trim_end_matches(".csv");
            let rows = json["sheets"][sheet].as_array().unwrap_or_else(|| panic!("{sheet}"));
            let text = std::str::from_utf8(&b[3..]).unwrap();
            assert!(!text.contains('\r') && !text.contains("\"\n"), "{sheet}: no line break in a cell here");
            assert_eq!(text.lines().count(), rows.len() + 1, "{sheet}");
        }
        for name in expected {
            let found = pkg.files.iter().find(|(k, _)| k == name);
            assert!(found.is_some(), "missing deliverable: {name}");
            assert!(!found.unwrap().1.is_empty(), "empty deliverable: {name}");
        }

        // Verify agent-trace.jsonl parses as valid JSONL
        let trace_bytes = &pkg
            .files
            .iter()
            .find(|(k, _)| k == "agent-trace.jsonl")
            .unwrap()
            .1;
        let trace_str = std::str::from_utf8(trace_bytes).expect("utf8 jsonl");
        let lines: Vec<&str> = trace_str.lines().filter(|l| !l.trim().is_empty()).collect();
        assert!(!lines.is_empty());
        for line in lines {
            let parsed: AgentTraceEvent = serde_json::from_str(line).expect("valid trace jsonl");
            assert!(!parsed.stage.is_empty());
        }

        // Verify ZIP bundle roundtrip
        let zip_bytes = build_delivery_zip(&pkg).unwrap();
        let listed = ziputil::list_zip_entries(&zip_bytes).expect("list delivery zip");
        assert_eq!(listed.len(), expected.len());
    }

    /// Fix item 9: packages of models without a GUID share no GlobalId, not even when they
    /// differ by one duct 1 mm higher or by the name only; the same model twice gives the same ids.
    #[test]
    fn f9_packages_of_models_without_a_guid_share_no_global_id() {
        // the review's case: the office brief, one level, its GUID taken away
        let mut rb = crate::brief::parse_brief_bytes(br#"{"preset":"office","levels":1}"#).unwrap();
        crate::brief::finish_references(&mut rb, None, None).unwrap();
        let mut a = run_autonomous_bim_loop(&Project::blank(), &rb, &AutoBimConfig { offline_mode: true, ..Default::default() }, None).project;
        a.guid.clear();
        let mut b = a.clone();
        let duct = b.elements.iter_mut().find(|e| matches!(e.kind, Kind::Duct { .. })).expect("a duct");
        if let Kind::Duct { z, .. } = &mut duct.kind {
            *z += 1.0;
        }
        let mut c = a.clone();
        c.name.push('!');
        // every 22-letter first argument of an entity, with the entity's name
        // one score card for all, as in the review
        let card = score_current(&a, None);
        let ids = |p: &Project| -> std::collections::BTreeMap<String, String> {
            let pkg = build_delivery_package(p, "x", &card, "s");
            let ifc = pkg.files.iter().find(|(n, _)| n.ends_with(".ifc")).map(|(_, b)| String::from_utf8_lossy(b).to_string()).unwrap();
            let ents = crate::openbim::parse_step_entities(&ifc).unwrap();
            ents.values()
                .filter_map(|e| {
                    let g = crate::openbim::split_step_args(&e.args).first()?.trim().to_string();
                    let g = g.strip_prefix('\'')?.strip_suffix('\'')?.to_string();
                    crate::openbim::valid_ifc_guid(&g).then(|| (g, e.name.to_string()))
                })
                .collect()
        };
        let (ga, gb, gc) = (ids(&a), ids(&a.clone()), ids(&b));
        assert!(ga.len() > 100, "{}", ga.len());
        assert_eq!(ga, gb, "the same model twice");
        let gd = ids(&c);
        for (other, what) in [(&gc, "one duct 1 mm higher"), (&gd, "the name only")] {
            let shared: Vec<_> = ga.iter().filter(|(g, _)| other.contains_key(*g)).collect();
            assert!(shared.is_empty(), "{what}: {} of {} shared: {shared:?}", shared.len(), ga.len());
        }
    }

    #[test]
    fn delivery_report_states_assumptions_and_issues_no_pass() {
        let mut proj = Project::blank();
        let _ = macro_zone_floor(&mut proj, 0, 12_000.0, 8_000.0, 2, 1, 2_000.0);
        let _ = macro_auto_terminals(&mut proj, 0, 4_000.0, 500.0);
        let _ = macro_auto_mep_system(&mut proj, 0, true, true, false);
        // A light on level 2, which has no Panel: the schedule invents one.
        proj.add(1, Kind::Light { p: p2(1000.0, 1000.0), w: 600.0, d: 600.0, z: 2700.0, rot: 0.0 });
        // without an unnamed room the unknown-usage sentence is not written
        let named = build_delivery_package(&proj, "TestProj", &evaluate_bim_gates(&proj, &BimCheckConfig::default()), "unit test summary");
        let named = String::from_utf8(named.files.iter().find(|(k, _)| k == "bim-verification-report.md").unwrap().1.clone()).unwrap();
        let line = named.lines().find(|l| l.starts_with("- Total Cooling Load")).unwrap();
        assert!(!line.contains("용도 모름") && line.contains("오피스로 가정 0개"), "{line}");
        // one room with no name
        proj.add(0, Kind::Room { a: p2(20_000.0, 0.0), b: p2(24_000.0, 4_000.0), name: String::new(), num: String::new() });
        let card = evaluate_bim_gates(&proj, &BimCheckConfig::default());
        let before = crate::openbim::iso8601_utc_from_unix(crate::platform::unix_time_secs().unwrap());
        let pkg = build_delivery_package(&proj, "TestProj", &card, "unit test summary");
        let after = crate::openbim::iso8601_utc_from_unix(crate::platform::unix_time_secs().unwrap());
        let file = |name: &str| {
            String::from_utf8(pkg.files.iter().find(|(k, _)| k == name).unwrap().1.clone()).unwrap()
        };
        let report = file("bim-verification-report.md");
        let eng = &report[report.find("## Wave 7 Engineering Summary").expect("summary section")..];
        assert!(!eng.contains("pass="), "{eng}");
        assert!(!eng.contains("ok="), "{eng}");
        let nfpc = eng.lines().find(|l| l.starts_with("- NFPC 103")).unwrap();
        assert!(!nfpc.contains("pass") && !nfpc.starts_with("- NFPC 103 Sprinkler: 합격"), "{nfpc}");
        assert!(nfpc.contains("급수압 미입력") && nfpc.contains("압력 판정 보류") && !nfpc.contains("0.45 MPa"), "{nfpc}");
        let cooling = eng.lines().find(|l| l.starts_with("- Total Cooling Load")).unwrap();
        assert!(cooling.contains("용도 모름, 오피스로 계산 1개 (실-"), "{cooling}");
        let kec = eng.lines().find(|l| l.starts_with("- KEC")).unwrap();
        assert!(kec.contains("가정값") && kec.contains("프레임 기본값"), "{kec}");
        assert!(kec.contains("역률/수용률/전압/상"), "{kec}");
        assert!(kec.contains("_on_assumed_values"), "{kec}");
        let kec_rep = crate::kecpanel::evaluate_kec_panels(&proj, crate::kecpanel::KecSupplyMode::LowVoltage);
        let virt: Vec<&str> = kec_rep.panels.iter().filter(|p| p.virtual_panel).map(|p| p.panel_tag.as_str()).collect();
        assert!(!virt.is_empty());
        assert!(kec.contains(&format!("가상 분전반 {}개", virt.len())) && virt.iter().all(|t| kec.contains(t)), "{kec}");
        let carbon = eng.lines().find(|l| l.starts_with("- 내재탄소(설비만, 간이 추정) Embodied Carbon")).unwrap();
        assert!(carbon.contains("고정 질량") && carbon.contains("EPD 아님") && carbon.contains("출처 미확인, 설비만, 제출용 아님"), "{carbon}");
        let tab_line = eng.lines().find(|l| l.starts_with("- TAB")).unwrap();
        assert!(tab_line.contains("미측정"), "{tab_line}");
        if let Some(tdh) = report.lines().find(|l| l.contains("TDH")) {
            assert!(tdh.contains("유량 없음") && tdh.contains("35 kPa") && tdh.contains("설계 유량 아님"), "{tdh}");
        } else {
            panic!("no TDH line in the report");
        }
        let esp = report.lines().find(|l| l.contains("ESP")).expect("no ESP line in the report");
        assert!(esp.contains("예비값") && esp.contains("70 Pa 고정") && esp.contains("0.35") && esp.contains("1.10") && esp.contains("간이식"), "{esp}");
        // stage 2 B: one row per item; this model has no tray, so the tray row says so and
        // the cable assumption is checked on a model with one
        let row = |code: &str| report.lines().find(|l| l.starts_with("| G") && l.contains(&format!(" | {code} "))).unwrap_or_else(|| panic!("no {code} row"));
        assert!(row("TRAY").contains("트레이 없음"), "{}", row("TRAY"));
        let mut tp = Project::blank();
        tp.add(0, Kind::Panel { p: p2(0.0, 0.0), w: 600.0, d: 300.0, h: 1800.0, rot: 0.0, name: "EP".into() });
        tp.add(0, Kind::Tray { a: p2(0.0, 0.0), b: p2(4000.0, 0.0), w: 300.0, h: 100.0, z: 2800.0, sys: crate::model::TraySys::Power });
        let tray = evaluate_bim_gates(&tp, &BimCheckConfig::default()).check("TRAY").unwrap().reason.clone();
        // 4C W6: no 63 A / 1.15 ohm/km any more; the fill rule says the single layer is unchecked
        assert!(tray.contains("과충전") && tray.contains("12000 mm2") && !tray.contains("63 A") && tray.contains("가정") && tray.contains(crate::mepeng::TRAY_SINGLE_LAYER_UNCHECKED), "{tray}");
        assert!(row("IFC_RT").contains("요소별 일치") && !row("IFC_RT").contains("무결성"), "{}", row("IFC_RT"));
        assert!(row("BUDGET").contains("예산 없음"), "{}", row("BUDGET"));

        let tab = file("tab-balancing-sheet.csv");
        assert!(!tab.contains("합격"));
        assert!(tab.lines().skip(1).all(|l| l.contains(",,,,미측정,")), "{tab}");
        let cobie = file("cobie-2.4.json");
        assert!(!cobie.contains("SN-") && !cobie.contains("\"Manufacturer\": \"PlanBOM\""));
        // CreatedOn is the export time in UTC, not a constant.
        let cv: serde_json::Value = serde_json::from_str(&cobie).unwrap();
        let created = cv["sheets"]["Facility"][0]["CreatedOn"].as_str().unwrap();
        assert!(created >= before.as_str() && created <= after.as_str() && created.ends_with('Z'), "{created}");
        let ifc = file("model.ifc");
        assert!(!ifc.contains("2026-12-27") && !ifc.contains("VelocityMps") && !ifc.contains("SeismicZone"));
    }
}

/// Section 5: the size sweep. Models from a fixed seed go through the pipeline and a
/// checker written here (it does not call `mepnet` or `floorplan`) looks at the result:
/// every room reachable from the main door, door openings clear 900 mm deep, diffusers
/// in their room and 1200 mm apart, each room's airflow met, each AHU deep enough for
/// the air its ducts carry and at most 18,000 CMH, and the drops of diffusers, heads and
/// lights clear of other services. A checker problem must come with a critical issue, a
/// critical issue of those kinds must be one the checker finds, and plain two-row offices
/// must have none. An impossible input must instead be rejected before drawing;
/// also check a feasible office with the same dimensions and one extra bay.
#[cfg(test)]
mod size_sweep {
    use super::*;
    use crate::model::{Element, WallType};
    use std::collections::BTreeMap;

    /// What one model gave.
    pub(super) struct Outcome {
        pub name: String,
        pub plain: bool,
        pub rejected_capacity: bool,
        pub problems: Vec<(String, String)>,
        pub criticals: Vec<String>,
        pub verdict: Verdict,
    }

    /// Codes of critical issues the checker can confirm, with its kind for them.
    const CHECKED: [(&str, &str); 7] = [
        ("ROOM_UNREACHABLE", "reach"),
        ("DOOR_BLOCKED", "door"),
        ("FIXTURE_NO_ROOM", "cell"),
        ("AIRFLOW_SHORT", "air"),
        ("AHU_UNDERSIZED", "ahu"),
        ("AHU 수량", "zone"),
        ("VERTICAL_LINK_BLOCKED", "drop"),
    ];


    struct Rng(u64);
    impl Rng {
        fn next(&mut self) -> f32 {
            self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            ((self.0 >> 33) as f32) / ((1u64 << 31) as f32)
        }
        fn range(&mut self, lo: f32, hi: f32, step: f32) -> f32 {
            lo + ((self.next() * ((hi - lo) / step + 1.0)).floor() * step).min(hi - lo)
        }
        fn int(&mut self, lo: usize, hi: usize) -> usize {
            lo + ((self.next() * (hi - lo + 1) as f32) as usize).min(hi - lo)
        }
    }

    /// `n` briefs from `seed`; every other one is a plain two-row office.
    pub(super) fn briefs(seed: u64, n: usize) -> Vec<(String, bool, BimProgramBrief)> {
        let mut rng = Rng(seed);
        let mut out = Vec::new();
        for i in 0..n {
            let mut b = BimProgramBrief::from_preset(BriefPreset::OfficeStandard);
            b.budget_krw = None;
            let plain = i % 2 == 0;
            if plain {
                b.rooms_y = 2;
                b.rooms_x = rng.int(2, 8);
                b.width_mm = rng.range((b.rooms_x as f32 * 5_000.0).max(16_000.0), 64_000.0, 1_000.0);
                b.depth_mm = rng.range(14_000.0, 24_000.0, 1_000.0);
                b.floor_height_mm = rng.range(3_600.0, 4_500.0, 100.0);
                b.levels = 1;
            } else {
                b.rooms_y = rng.int(1, 5);
                b.rooms_x = rng.int(1, 9);
                b.width_mm = rng.range(10_000.0, 90_000.0, 1_000.0);
                b.depth_mm = rng.range(8_000.0, 60_000.0, 1_000.0);
                b.floor_height_mm = rng.range(2_600.0, 6_000.0, 100.0);
                b.levels = rng.int(1, 3);
                b.room_usage = [crate::floorplan::RoomUsage::Office, crate::floorplan::RoomUsage::Cleanroom, crate::floorplan::RoomUsage::Datacenter, crate::floorplan::RoomUsage::Ward][rng.int(0, 3)];
            }
            let name = format!(
                "#{i} {:.0}x{:.0} {}x{} H{:.0} {}층 {:?}",
                b.width_mm,
                b.depth_mm,
                b.rooms_x,
                b.rooms_y,
                b.floor_height_mm,
                b.levels,
                b.room_usage
            );
            out.push((name, plain, b));
        }
        out
    }

    fn corners(p: P2, hw: f32, hd: f32, rot: f32) -> [P2; 4] {
        let (c, s) = (rot.cos(), rot.sin());
        [(-hw, -hd), (hw, -hd), (hw, hd), (-hw, hd)].map(|(x, y)| p2(p.x + x * c - y * s, p.y + x * s + y * c))
    }

    fn bbox(ps: &[P2]) -> (P2, P2) {
        let lo = p2(ps.iter().map(|p| p.x).fold(f32::INFINITY, f32::min), ps.iter().map(|p| p.y).fold(f32::INFINITY, f32::min));
        let hi = p2(ps.iter().map(|p| p.x).fold(f32::NEG_INFINITY, f32::max), ps.iter().map(|p| p.y).fold(f32::NEG_INFINITY, f32::max));
        (lo, hi)
    }

    fn meet(a: (P2, P2), b: (P2, P2), tol: f32) -> bool {
        a.0.x < b.1.x - tol && b.0.x < a.1.x - tol && a.0.y < b.1.y - tol && b.0.y < a.1.y - tol
    }

    /// Plan box of a duct, pipe or tray piece with its height range and system name.
    fn run_box(e: &Element) -> Option<((P2, P2), (f32, f32), String)> {
        let (a, b, w, h, z, sys) = match &e.kind {
            Kind::Duct { a, b, w, h, z, sys } => (*a, *b, *w, *h, *z, format!("D{sys:?}")),
            Kind::Pipe { a, b, dia, z, sys } => (*a, *b, *dia, *dia, *z, format!("P{sys:?}")),
            Kind::Tray { a, b, w, h, z, .. } => (*a, *b, *w, *h, *z, "T".to_string()),
            _ => return None,
        };
        // a piece is its own length (no half width past the ends) and its width across;
        // a slanted one is boxed with the half width all round
        let (lo, hi) = bbox(&[a, b]);
        let (ex, ey) = if (a.y - b.y).abs() < 0.5 { (0.0, w * 0.5) } else if (a.x - b.x).abs() < 0.5 { (w * 0.5, 0.0) } else { (w * 0.5, w * 0.5) };
        Some(((p2(lo.x - ex, lo.y - ey), p2(hi.x + ex, hi.y + ey)), (z - h * 0.5, z + h * 0.5), sys))
    }

    pub(super) fn check(p: &Project) -> Vec<(String, String)> {
        // a drop counts as blocked past the gate's clash tolerance, as gate 3 counts it
        let drop_tol = crate::bimcheck::BimCheckConfig::default().clash_tolerance_mm;
        let mut out: Vec<(String, String)> = Vec::new();
        for lvl in 0..p.levels.len() {
            let on: Vec<&Element> = p.elements.iter().filter(|e| e.level == lvl).collect();
            let rooms: Vec<(u64, P2, P2, String)> = on
                .iter()
                .filter_map(|e| match &e.kind {
                    Kind::Room { a, b, name, .. } => Some((e.id, p2(a.x.min(b.x), a.y.min(b.y)), p2(a.x.max(b.x), a.y.max(b.y)), name.clone())),
                    _ => None,
                })
                .collect();
            if rooms.is_empty() {
                continue;
            }
            let room_at = |q: P2| rooms.iter().position(|r| q.x > r.1.x && q.x < r.2.x && q.y > r.1.y && q.y < r.2.y);
            // doors: the rooms on both sides, the main door from outside
            let mut adj: Vec<Vec<usize>> = vec![Vec::new(); rooms.len()];
            let mut start: Vec<usize> = Vec::new();
            let mut fronts: Vec<(u64, (P2, P2))> = Vec::new();
            for e in &on {
                let Kind::Door { host, d, w, .. } = &e.kind else { continue };
                let Some(Kind::Wall { a, b, t, wt, .. }) = p.get(*host).map(|h| &h.kind) else { continue };
                let len = a.dist(*b).max(1.0);
                let u = p2((b.x - a.x) / len, (b.y - a.y) / len);
                let n = p2(-u.y, u.x);
                let c = p2(a.x + u.x * d, a.y + u.y * d);
                let off = t * 0.5 + 100.0;
                let s1 = room_at(p2(c.x + n.x * off, c.y + n.y * off));
                let s2 = room_at(p2(c.x - n.x * off, c.y - n.y * off));
                match (s1, s2) {
                    (Some(i), Some(j)) => {
                        adj[i].push(j);
                        adj[j].push(i);
                    }
                    (Some(i), None) | (None, Some(i)) if *wt == WallType::Ext300 => start.push(i),
                    _ => {}
                }
                // 900 mm clear in front of the opening on each side (inside the building)
                for sg in [1.0f32, -1.0] {
                    let q0 = p2(c.x - u.x * w * 0.5 + n.x * sg * t * 0.5, c.y - u.y * w * 0.5 + n.y * sg * t * 0.5);
                    let q1 = p2(c.x + u.x * w * 0.5 + n.x * sg * (t * 0.5 + 900.0), c.y + u.y * w * 0.5 + n.y * sg * (t * 0.5 + 900.0));
                    fronts.push((e.id, bbox(&[q0, q1])));
                }
            }
            let mut seen = vec![false; rooms.len()];
            let mut st: Vec<usize> = start.clone();
            for &s in &start {
                seen[s] = true;
            }
            while let Some(i) = st.pop() {
                for &j in &adj[i] {
                    if !seen[j] {
                        seen[j] = true;
                        st.push(j);
                    }
                }
            }
            for (i, r) in rooms.iter().enumerate() {
                if !seen[i] {
                    out.push(("reach".into(), format!("L{} {} (#{}) 주 출입문에서 닿지 않음", lvl + 1, r.3, r.0)));
                }
            }
            for e in &on {
                let fp = match &e.kind {
                    Kind::Equip { p, w, d, rot, .. } | Kind::Panel { p, w, d, rot, .. } => bbox(&corners(*p, w * 0.5, d * 0.5, *rot)),
                    Kind::Column { p, w, d, .. } => bbox(&corners(*p, w * 0.5, d * 0.5, 0.0)),
                    _ => continue,
                };
                for (door, fr) in &fronts {
                    if meet(fp, *fr, 1.0) {
                        out.push(("door".into(), format!("L{} 문 #{door} 앞 900 mm를 #{}가 막음", lvl + 1, e.id)));
                    }
                }
            }
            // diffusers: inside a room, 1200 mm apart; the room's air
            let diffs: Vec<(u64, P2, f32, f32)> = on
                .iter()
                .filter_map(|e| match &e.kind {
                    Kind::Terminal { p, size, flow, sys: DuctSys::Supply, .. } => Some((e.id, *p, *size, *flow)),
                    _ => None,
                })
                .collect();
            let loads = crate::hvacload::room_airflow_rows(p);
            for (i, r) in rooms.iter().enumerate() {
                let load = loads.iter().find(|a|a.room_id==r.0).unwrap();
                let usage = load.usage;
                if usage == crate::hvacload::RoomUsageKind::Mechanical {
                    continue;
                }
                let need = load.supply_cmh;
                let got: f32 = diffs.iter().filter(|d| room_at(d.1) == Some(i)).map(|d| d.3).sum();
                if got + 0.5 < need && !diffs.is_empty() {
                    out.push(("air".into(), format!("L{} {} 풍량 {got:.0} < {need:.0} CMH", lvl + 1, r.3)));
                }
            }
            // cells (1.2): the diffusers of a room lie on lines along its long side (one
            // side coordinate per line); a room of L x D with m lines of n has cells L/n x
            // D/m, and the j-th diffuser of the i-th line must be inside cell (j, i)
            for (i, r) in rooms.iter().enumerate() {
                let mine: Vec<&(u64, P2, f32, f32)> = diffs.iter().filter(|d| room_at(d.1) == Some(i)).collect();
                if mine.is_empty() {
                    continue;
                }
                let (lx, ly) = (r.2.x - r.1.x, r.2.y - r.1.y);
                let long_x = lx >= ly;
                let al = |q: P2| if long_x { q.x - r.1.x } else { q.y - r.1.y };
                let sd = |q: P2| if long_x { q.y - r.1.y } else { q.x - r.1.x };
                let (len, dep) = if long_x { (lx, ly) } else { (ly, lx) };
                let mut lines: Vec<(f32, Vec<&(u64, P2, f32, f32)>)> = Vec::new();
                for d in &mine {
                    match lines.iter_mut().find(|(y, _)| (y - sd(d.1)).abs() < 1.0) {
                        Some(l) => l.1.push(d),
                        None => lines.push((sd(d.1), vec![d])),
                    }
                }
                lines.sort_by(|x, y| x.0.total_cmp(&y.0));
                let m = lines.len() as f32;
                for (li, (y, ds)) in lines.iter_mut().enumerate() {
                    if *y < li as f32 * dep / m - 0.5 || *y > (li + 1) as f32 * dep / m + 0.5 {
                        out.push(("cell".into(), format!("L{} {} 디퓨저 줄 {} (옆 {:.0} mm)이 제 칸 밖", lvl + 1, r.3, li + 1, y)));
                    }
                    ds.sort_by(|x, y| al(x.1).total_cmp(&al(y.1)));
                    let n = ds.len() as f32;
                    for (j, d) in ds.iter().enumerate() {
                        let x = al(d.1);
                        if x < j as f32 * len / n - 0.5 || x > (j + 1) as f32 * len / n + 0.5 {
                            out.push(("cell".into(), format!("L{} {} 디퓨저 #{}가 제 칸 밖 ({:.0} mm, 칸 {:.0}~{:.0})", lvl + 1, r.3, d.0, x, j as f32 * len / n, (j + 1) as f32 * len / n)));
                        }
                    }
                }
            }
            for (k, d) in diffs.iter().enumerate() {
                if room_at(d.1).is_none() {
                    out.push(("cell".into(), format!("L{} 디퓨저 #{}가 실 밖", lvl + 1, d.0)));
                }
                for o in &diffs[k + 1..] {
                    if (d.1.x - o.1.x).abs() < (d.2 + o.2) * 0.5 - 0.5 && (d.1.y - o.1.y).abs() < (d.2 + o.2) * 0.5 - 0.5 {
                        out.push(("cell".into(), format!("L{} 디퓨저 #{}와 #{}가 겹침", lvl + 1, d.0, o.0)));
                    }
                }
            }
            // AHUs: the air of the ducts leaving them, the depth it needs and the limit
            let runs: Vec<(&Element, ((P2, P2), (f32, f32), String))> = on.iter().filter_map(|e| run_box(e).map(|b| (*e, b))).collect();
            for e in &on {
                let Kind::Equip { p, w, d, rot, et: EquipType::Ahu, .. } = &e.kind else { continue };
                let fp = bbox(&corners(*p, w * 0.5, d * 0.5, *rot));
                let inside = |q: P2| q.x >= fp.0.x - 1.0 && q.x <= fp.1.x + 1.0 && q.y >= fp.0.y - 1.0 && q.y <= fp.1.y + 1.0;
                // the pieces that leave it: routed pieces run root-outwards (a to b), so a
                // piece whose start is in the outline and is no other piece's end; one that
                // turns inside the outline is counted once
                let ends: Vec<P2> = runs.iter().filter_map(|(r, _)| match &r.kind { Kind::Duct { b, sys: DuctSys::Supply, .. } => Some(*b), _ => None }).collect();
                let q: f32 = runs
                    .iter()
                    .filter_map(|(r, _)| match &r.kind {
                        Kind::Duct { a, sys: DuctSys::Supply, .. } if inside(*a) && !ends.iter().any(|b| b.dist(*a) < 1.0) => crate::mepeng::note_val(&r.note, "Q"),
                        _ => None,
                    })
                    .sum();
                let want = (((q / 9000.0 / 1.2) * 1000.0 / 50.0).ceil() * 50.0).clamp(900.0, 3000.0);
                if *d + 0.5 < want {
                    out.push(("ahu".into(), format!("L{} AHU #{} 깊이 {d:.0} < {want:.0} mm ({q:.0} CMH)", lvl + 1, e.id)));
                }
                if q > 18_000.0 + 0.5 {
                    out.push(("zone".into(), format!("L{} AHU #{} {q:.0} CMH > 18000", lvl + 1, e.id)));
                }
            }
            // drops: from each diffuser, head and light up to the nearest service above it
            let fixtures: Vec<(u64, P2, f32, f32, &str, Vec<&str>)> = on
                .iter()
                .filter_map(|e| match &e.kind {
                    Kind::Terminal { p, z, sys: DuctSys::Supply, .. } => Some((e.id, *p, *z, 125.0, "디퓨저", vec!["DSupply"])),
                    Kind::Sprinkler { p, z } => Some((e.id, *p, *z, 12.5, "헤드", vec!["PFire"])),
                    Kind::Light { p, z, .. } => Some((e.id, *p, *z, 75.0, "조명", vec!["T"])),
                    _ => None,
                })
                .collect();
            let bodies: Vec<(u64, (P2, P2), (f32, f32))> = on
                .iter()
                .filter_map(|e| match &e.kind {
                    Kind::Terminal { p, size, z, .. } => Some((e.id, bbox(&corners(*p, size * 0.5, size * 0.5, 0.0)), (*z, z + 100.0))),
                    Kind::Light { p, w, d, z, rot } => Some((e.id, bbox(&corners(*p, w * 0.5, d * 0.5, *rot)), (*z, z + 100.0))),
                    _ => None,
                })
                .collect();
            for (id, fp, fz, half, what, sys) in &fixtures {
                let near = |b: &(P2, P2)| fp.x >= b.0.x - 150.0 && fp.x <= b.1.x + 150.0 && fp.y >= b.0.y - 150.0 && fp.y <= b.1.y + 150.0;
                let Some((top, _)) = runs.iter().filter(|(_, (b, zr, s))| sys.contains(&s.as_str()) && near(b) && zr.0 >= *fz - 1.0).map(|(r, (_, zr, _))| (zr.0, r.id)).min_by(|x, y| x.0.total_cmp(&y.0)) else { continue };
                let col = (p2(fp.x - half, fp.y - half), p2(fp.x + half, fp.y + half));
                for (r, (b, zr, s)) in &runs {
                    if sys.contains(&s.as_str()) {
                        continue;
                    }
                    if zr.1 > *fz + 1.0 && zr.0 < top - 1.0 && meet(col, *b, drop_tol) {
                        out.push(("drop".into(), format!("L{} {what} #{id}의 수직 구간이 #{}에 막힘", lvl + 1, r.id)));
                    }
                }
                for (bid, b, zr) in &bodies {
                    if bid != id && zr.1 > *fz + 1.0 && zr.0 < top - 1.0 && meet(col, *b, drop_tol) {
                        out.push(("drop".into(), format!("L{} {what} #{id}의 수직 구간이 기구 #{bid} 몸체에 막힘", lvl + 1)));
                    }
                }
            }
            // drops into AHUs and panels: every run end over the footprint goes down to its
            // top in the run's own section
            for e in &on {
                let (p0, w, d, rot, top, what) = match &e.kind {
                    Kind::Equip { p, w, d, h, rot, et: EquipType::Ahu, .. } => (*p, *w, *d, *rot, *h, "AHU"),
                    Kind::Panel { p, w, d, h, rot, .. } => (*p, *w, *d, *rot, *h, "분전반"),
                    _ => continue,
                };
                let fp = bbox(&corners(p0, w * 0.5, d * 0.5, rot));
                for (r, (_, zr, sys)) in &runs {
                    let (a, b, rw, rh) = match &r.kind {
                        Kind::Duct { a, b, w, h, .. } | Kind::Tray { a, b, w, h, .. } => (*a, *b, *w, *h),
                        Kind::Pipe { a, b, dia, .. } => (*a, *b, *dia, *dia),
                        _ => continue,
                    };
                    // the drop keeps the run's section: its width across the run, its depth along it
                    let (hx, hy) = if (b.x - a.x).abs() >= (b.y - a.y).abs() { (rh * 0.5, rw * 0.5) } else { (rw * 0.5, rh * 0.5) };
                    if r.note.starts_with("RISER ") || zr.0 <= top {
                        continue;
                    }
                    for q in [a, b] {
                        if q.x < fp.0.x || q.x > fp.1.x || q.y < fp.0.y || q.y > fp.1.y {
                            continue;
                        }
                        // the end must be free: no other piece of the system starts there
                        if runs.iter().any(|(o, (_, _, os))| o.id != r.id && os == sys && match &o.kind {
                            Kind::Duct { a, b, .. } | Kind::Tray { a, b, .. } | Kind::Pipe { a, b, .. } => a.dist(q) < 1.0 || b.dist(q) < 1.0,
                            _ => false,
                        }) {
                            continue;
                        }
                        let col = (p2(q.x - hx, q.y - hy), p2(q.x + hx, q.y + hy));
                        for (o, (ob, oz, os)) in &runs {
                            if os != sys && oz.1 > top + 1.0 && oz.0 < zr.0 - 1.0 && meet(col, *ob, drop_tol) {
                                out.push(("drop".into(), format!("L{} {what} #{}에 내려가는 #{}의 수직 구간이 #{}에 막힘", lvl + 1, e.id, r.id, o.id)));
                            }
                        }
                        for (bid, b, bz) in &bodies {
                            if bz.1 > top + 1.0 && bz.0 < zr.0 - 1.0 && meet(col, *b, drop_tol) {
                                out.push(("drop".into(), format!("L{} {what} #{}에 내려가는 #{}의 수직 구간이 기구 #{bid} 몸체에 막힘", lvl + 1, e.id, r.id)));
                            }
                        }
                    }
                }
            }
        }
        out
    }

    // Independent lower bound for the generated two-row offices. Even granting
    // each bay its own 4 m plant room and its own AHU, every room must receive
    // its load in whole terminals. The actual grid can only require more.
    fn office_slots(b: &BimProgramBrief) -> Option<(usize, usize)> {
        use crate::hvacload::{ room_load_for_box, RoomUsageKind };
        let bay = b.width_mm / b.rooms_x as f32;
        if bay < 6500.0 { return None; }
        let depth = (b.depth_mm - b.corridor_mm) * 0.5;
        // Independent lower bound, even with the largest allowed plant room.
        // Any rectangular array has at least ceil(W/s)*ceil(D/s) cells.
        let pitch=b.terminal_spacing_mm;
        let need = |usage, w:f32, d:f32| {
            let grid=(w/pitch).ceil() as usize * (d/pitch).ceil() as usize;
            let air=room_load_for_box(usage, w, d, b.floor_height_mm, Default::default(), crate::hvacload::LoadInputs::for_room(&b.engineering, usage)).supply_cmh;
            grid.max((air / b.cmh_per_terminal).ceil() as usize)
        };
        let reduced=(((bay-4000.)/pitch).ceil()-1.)*pitch;
        let south=if reduced>=2500. {reduced} else {bay-4000.};
        let per_bay = need(RoomUsageKind::Office, bay, depth) + need(RoomUsageKind::Office, south, depth);
        let minimum = per_bay * b.rooms_x + need(RoomUsageKind::Lobby, b.width_mm, b.corridor_mm);
        let maximum = (18_000.0 / b.cmh_per_terminal).floor() as usize * b.rooms_x;
        (minimum > maximum).then_some((minimum, maximum))
    }

    pub(super) fn run(seed: u64, n: usize) -> Vec<Outcome> {
        briefs(seed, n)
            .into_iter()
            .map(|(name, plain, b)| {
                let res = run_autonomous_bim_loop(&Project::blank(), &tests::rb(&b), &tests::offline(), None);
                // 1.2: the model's critical faults, and the run's critical problems the
                // model cannot show (the others are found again in the model)
                let mut criticals: Vec<String> = res.issues.iter().filter(|i| i.critical && i.kind == crate::bimcheck::IssueKind::Run).map(|i| i.message.clone()).collect();
                criticals.extend(res.scorecard.defects.iter().filter(|d| d.severity == DefectSeverity::Critical).map(|d| format!("{} {}", d.code, d.message)));
                let problems = check(&res.project);
                if let Some((min, max)) = plain.then(|| office_slots(&b)).flatten() {
                    // Keep the original input, failure and verdict in the 300 results.
                    // A different error, partial design or silent success is a failure.
                    assert_eq!(res.scorecard.verdict, Verdict::Fail, "{name}");
                    assert!(res.project.elements.is_empty() && problems.is_empty(), "{name}");
                    assert_eq!(criticals.len(), 1, "{name} {criticals:?}");
                    assert!(criticals[0].starts_with("구역을 ") && criticals[0].contains("18000 CMH"), "{name} {criticals:?}");
                    let mut control = b.clone();
                    control.rooms_x += 1;
                    while office_slots(&control).is_some() && control.rooms_x < 10 { control.rooms_x+=1; }
                    let fixed = run_autonomous_bim_loop(&Project::blank(), &tests::rb(&control), &tests::offline(), None);
                    assert!(!fixed.project.elements.is_empty() && !fixed.issues.iter().any(|i| i.critical), "{name}");
                    assert!(fixed.scorecard.critical_defects() == 0 && check(&fixed.project).is_empty(), "{name}");
                    eprintln!("INPUT LIMIT {name} terminals >= {min} > {max}, control rooms_x={} {:?}", control.rooms_x, fixed.scorecard.verdict);
                    return Outcome { name, plain, rejected_capacity: true, problems, criticals, verdict: res.scorecard.verdict };
                }
                Outcome { name, plain, rejected_capacity: false, problems, criticals, verdict: res.scorecard.verdict }
            })
            .collect()
    }

    /// The three pass rules and a summary by reason.
    pub(super) fn judge(all: &[Outcome]) -> (Vec<String>, String) {
        let mut bad = Vec::new();
        let mut by: BTreeMap<String, usize> = BTreeMap::new();
        let (mut pass, mut cond, mut fail) = (0usize, 0usize, 0usize);
        for o in all {
            match o.verdict {
                Verdict::Pass => pass += 1,
                Verdict::Conditional => cond += 1,
                _ => fail += 1,
            }
            for c in &o.criticals {
                let key = c.split([' ', ':']).next().unwrap_or("").to_string();
                *by.entry(if key.chars().all(|c| c.is_ascii_uppercase() || c == '_') && !key.is_empty() { key } else { c.chars().take(24).collect() }).or_default() += 1;
            }
            if !o.problems.is_empty() && o.criticals.is_empty() {
                bad.push(format!("확인됐지만 심각 문제 없음: {} {:?}", o.name, o.problems.iter().take(4).collect::<Vec<_>>()));
            }
            for c in &o.criticals {
                if let Some((_, kind)) = CHECKED.iter().find(|(code, _)| c.contains(code)) {
                    if !o.problems.iter().any(|(k, _)| k == kind) {
                        bad.push(format!("확인 안 되는 심각 문제: {} {c}", o.name));
                    }
                }
            }
            if o.plain && !o.rejected_capacity && !o.criticals.is_empty() {
                bad.push(format!("2열 사무실 심각 문제: {} {:?}", o.name, o.criticals.iter().take(4).collect::<Vec<_>>()));
            }
        }
        let summary = format!("합격 {pass}, 조건부 {cond}, 미달 {fail} / {}; 심각 사유별 {:?}", all.len(), by);
        (bad, summary)
    }

    /// 30 models in the normal run.
    #[test]
    fn size_sweep_30() {
        let all = run(20261228, 30);
        let (bad, summary) = judge(&all);
        eprintln!("SIZE SWEEP 30: {summary}");
        assert!(bad.is_empty(), "{}\n{}", summary, bad.join("\n"));
    }

    /// 300 models (150 plain two-row offices), release build: `cargo test --release size_sweep_300 -- --ignored`.
    #[test]
    #[ignore]
    fn size_sweep_300() {
        let all = run(20261228, 300);
        assert_eq!(all.iter().filter(|o| o.plain).count(), 150);
        let rejected: Vec<_> = all.iter().enumerate().filter(|(_, o)| o.rejected_capacity).map(|(i, _)| i).collect();
        assert_eq!(rejected, [2,42,148,150,210,222,226,242,256,282,292]);
        assert_eq!(all[242].criticals[0].matches("27500 CMH").count(), 2);
        let (bad, summary) = judge(&all);
        eprintln!("SIZE SWEEP 300: {summary}");
        for o in &all {
            eprintln!("MODEL {} {:?} 문제 {} 심각 {}", o.name, o.verdict, o.problems.len(), o.criticals.len());
        }
        assert!(bad.is_empty(), "{}\n{}", summary, bad.join("\n"));
    }
}

#[cfg(test)] use crate::bimcheck::DefectSeverity;
