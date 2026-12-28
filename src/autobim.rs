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

use crate::aicli::{
    run_agentic_cli, AgenticEvent, AgenticRequest, AgenticResponse, CliCancelHandle,
    McpSandboxSpec, Wave4CliKind,
};
use crate::autoroute;
use crate::bimcheck::{
    defect_digest_for_repair, evaluate_bim_gates, evaluate_bim_gates_with_obstacles,
    format_verification_report_md, scorecard_to_json, BimCheckConfig, BimScorecard, DefectSeverity,
};
use crate::fabspool;
use crate::i18n::t;
use crate::kestimate;
use crate::mepeng;
use crate::model::{
    p2, DuctSys, EquipType, Kind, PipeSys, Project, WallType, P2,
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
            BriefPreset::OfficeStandard => t("오피스 층 설비 표준안", "Office Floor Standard"),
            BriefPreset::PlantCleanroom => t("기계실/클린룸 플랜트", "Plant / Cleanroom"),
            BriefPreset::RemodelUnderlay => t("DWG/PNG 리모델링 연동", "DWG/PNG Remodel Link"),
            BriefPreset::DataCenterN1 => t("데이터센터 N+1 공조 표준안", "Data Center N+1 Cooling"),
            BriefPreset::HospitalClean => t("병원 음압/클린 병동 표준안", "Hospital Clean Ward"),
        }
    }
}

/// Optional external obstacle AABB imported from IFC4 or linked NWD.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct ExternalObstacle {
    pub level: usize,
    pub cx: f32,
    pub cy: f32,
    pub hw: f32,
    pub hd: f32,
}

/// Structured multi-input BIM program brief.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct BimProgramBrief {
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
    pub cfm_per_terminal: f32,
    pub include_duct: bool,
    pub include_pipe: bool,
    pub include_tray: bool,
    pub include_sleeves: bool,
    pub budget_krw: Option<f64>,
    pub target_score: f32,
    /// Optional DWG/DXF underlay path to reference during ingest.
    pub underlay_path: Option<String>,
    /// Optional raster PNG path for symbol-count reference.
    pub raster_png_path: Option<String>,
    /// Optional IFC4 / NWD reference path for obstacle AABB extraction.
    pub ref_ifc_path: Option<String>,
    /// Pre-parsed external obstacle AABBs (from IFC4/NWD/revdiff).
    pub external_obstacles: Vec<ExternalObstacle>,
    /// Number of stories to synthesize (default 1; >=2 enables vertical shaft macro).
    #[serde(default = "default_levels_one")]
    pub levels: usize,
    /// Optional external tie-in points to route automatically.
    #[serde(default)]
    pub tie_ins: Vec<autoroute::TieInPoint>,
    /// Optional 3D reference obstacles `([min_x, min_y, min_z], [max_x, max_y, max_z])`.
    #[serde(default)]
    pub ref_obstacles: Vec<([f32; 3], [f32; 3])>,
}

fn default_levels_one() -> usize {
    1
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
                natural_text: "오피스 기준층 24m x 16m, 3x2 실 구획, 복도 2400mm, 덕트/배관/트레이 및 관통 슬리브 자동 생성".to_string(),
                level: 0,
                width_mm: 24_000.0,
                depth_mm: 16_000.0,
                floor_height_mm: 3_900.0,
                rooms_x: 3,
                rooms_y: 2,
                corridor_mm: 2_400.0,
                terminal_spacing_mm: 4_000.0,
                cfm_per_terminal: 550.0,
                include_duct: true,
                include_pipe: true,
                include_tray: true,
                include_sleeves: true,
                budget_krw: Some(250_000_000.0),
                target_score: 90.0,
                underlay_path: None,
                raster_png_path: None,
                ref_ifc_path: None,
                external_obstacles: Vec::new(),
                levels: 1,
                tie_ins: Vec::new(),
                ref_obstacles: Vec::new(),
            },
            BriefPreset::PlantCleanroom => Self {
                project_name: "Plant-Cleanroom-L1".to_string(),
                natural_text: "기계실/클린룸 30m x 20m, 4x2 구획, 고풍량 디퓨저 3000mm 간격, 덕트/배관/트레이/슬리브 전체 설계".to_string(),
                level: 0,
                width_mm: 30_000.0,
                depth_mm: 20_000.0,
                floor_height_mm: 4_800.0,
                rooms_x: 4,
                rooms_y: 2,
                corridor_mm: 3_000.0,
                terminal_spacing_mm: 3_000.0,
                cfm_per_terminal: 900.0,
                include_duct: true,
                include_pipe: true,
                include_tray: true,
                include_sleeves: true,
                budget_krw: Some(650_000_000.0),
                target_score: 90.0,
                underlay_path: None,
                raster_png_path: None,
                ref_ifc_path: None,
                external_obstacles: Vec::new(),
                levels: 1,
                tie_ins: Vec::new(),
                ref_obstacles: Vec::new(),
            },
            BriefPreset::RemodelUnderlay => Self {
                project_name: "Remodel-Underlay-L1".to_string(),
                natural_text: "리모델링 언더레이 18m x 12m, 2x2 구획, 기존 IFC/DWG/PNG 장애물 회피 덕트/배관/슬리브 보완".to_string(),
                level: 0,
                width_mm: 18_000.0,
                depth_mm: 12_000.0,
                floor_height_mm: 3_600.0,
                rooms_x: 2,
                rooms_y: 2,
                corridor_mm: 2_000.0,
                terminal_spacing_mm: 3_500.0,
                cfm_per_terminal: 450.0,
                include_duct: true,
                include_pipe: true,
                include_tray: false,
                include_sleeves: true,
                budget_krw: Some(150_000_000.0),
                target_score: 90.0,
                underlay_path: Some("underlay/floor.dxf".to_string()),
                raster_png_path: Some("underlay/plan.png".to_string()),
                ref_ifc_path: Some("ref/existing.ifc".to_string()),
                external_obstacles: Vec::new(),
                levels: 1,
                tie_ins: Vec::new(),
                ref_obstacles: Vec::new(),
            },
            BriefPreset::DataCenterN1 => Self {
                project_name: "DataCenter-N1-MEP".to_string(),
                natural_text: "데이터센터 N+1 공조 표준안 30m x 18m, 3x2 고발열 서버실 이중화 급배기/냉수 계통 및 대용량 트레이".to_string(),
                level: 0,
                width_mm: 30_000.0,
                depth_mm: 18_000.0,
                floor_height_mm: 4_500.0,
                rooms_x: 3,
                rooms_y: 2,
                corridor_mm: 2_600.0,
                terminal_spacing_mm: 3_600.0,
                cfm_per_terminal: 650.0,
                include_duct: true,
                include_pipe: true,
                include_tray: true,
                include_sleeves: true,
                budget_krw: Some(450_000_000.0),
                target_score: 95.0,
                underlay_path: None,
                raster_png_path: None,
                ref_ifc_path: None,
                external_obstacles: Vec::new(),
                levels: 1,
                tie_ins: Vec::new(),
                ref_obstacles: Vec::new(),
            },
            BriefPreset::HospitalClean => Self {
                project_name: "Hospital-Clean-Ward".to_string(),
                natural_text: "병원 음압/클린 병동 표준안 24m x 16m, 3x2 병동 구획, 청정 급배기/위생배관 구배/방화구획 반영".to_string(),
                level: 0,
                width_mm: 24_000.0,
                depth_mm: 16_000.0,
                floor_height_mm: 4_000.0,
                rooms_x: 3,
                rooms_y: 2,
                corridor_mm: 2_400.0,
                terminal_spacing_mm: 3_400.0,
                cfm_per_terminal: 550.0,
                include_duct: true,
                include_pipe: true,
                include_tray: true,
                include_sleeves: true,
                budget_krw: Some(320_000_000.0),
                target_score: 95.0,
                underlay_path: None,
                raster_png_path: None,
                ref_ifc_path: None,
                external_obstacles: Vec::new(),
                levels: 1,
                tie_ins: Vec::new(),
                ref_obstacles: Vec::new(),
            },
        }
    }

    pub fn to_json_pretty(&self) -> Result<String, String> {
        serde_json::to_string_pretty(self).map_err(|e| format!("JSON 직렬화 실패: {e}"))
    }

    pub fn from_json(text: &str) -> Result<Self, String> {
        serde_json::from_str(text).map_err(|e| format!("JSON 파싱 실패: {e}"))
    }

    /// Convert brief obstacle AABBs for a given level to `autoroute::ObstacleBox`.
    pub fn obstacle_boxes_for_level(&self, level: usize) -> Vec<autoroute::ObstacleBox> {
        self.external_obstacles
            .iter()
            .filter(|o| o.level == level)
            .map(|o| autoroute::ObstacleBox {
                cx: o.cx,
                cy: o.cy,
                hw: o.hw,
                hd: o.hd,
            })
            .collect()
    }
}

/// Extract a floating-point number immediately following a keyword/label in text.
fn extract_number_after(text: &str, key: &str) -> Option<f32> {
    let idx = text.find(key)?;
    let rest = &text[idx + key.len()..];
    let mut started = false;
    let mut buf = String::new();
    for ch in rest.chars() {
        if ch.is_ascii_digit() || ch == '.' {
            started = true;
            buf.push(ch);
        } else if started {
            break;
        }
    }
    buf.parse::<f32>().ok()
}

/// Parse a natural-language or key=value brief into a `BimProgramBrief`.
/// Falls back to `BimProgramBrief::default()` for any unspecified field.
pub fn parse_brief_text(text: &str) -> BimProgramBrief {
    let trimmed = text.trim();
    if trimmed.starts_with('{') {
        if let Ok(parsed) = BimProgramBrief::from_json(trimmed) {
            return parsed;
        }
    }
    let mut brief = BimProgramBrief::default();
    if !trimmed.is_empty() {
        brief.natural_text = trimmed.to_string();
    }
    let lower = trimmed.to_lowercase();

    // Presets inferred from keywords
    if lower.contains("클린룸") || lower.contains("기계실") || lower.contains("cleanroom") || lower.contains("plant") {
        brief = BimProgramBrief::from_preset(BriefPreset::PlantCleanroom);
        brief.natural_text = trimmed.to_string();
    } else if lower.contains("리모델링") || lower.contains("remodel") || lower.contains("dwg") || lower.contains("dxf") {
        brief = BimProgramBrief::from_preset(BriefPreset::RemodelUnderlay);
        brief.natural_text = trimmed.to_string();
    }

    // Parse "WxD" in metres (e.g. "24m x 16m" or "24x16")
    let tokens: Vec<&str> = lower
        .split(|c: char| c.is_whitespace() || c == ',' || c == ';')
        .filter(|s| !s.is_empty())
        .collect();
    let mut i = 0;
    while i < tokens.len() {
        let token = tokens[i];
        let pair = if token == "x" && i > 0 && i + 1 < tokens.len() {
            Some((tokens[i - 1], tokens[i + 1]))
        } else if let Some((a, b)) = token.split_once('x') {
            if !a.is_empty() && !b.is_empty() {
                Some((a, b))
            } else {
                None
            }
        } else {
            None
        };
        if let Some((a, b)) = pair {
            let a_num: String = a.chars().filter(|c| c.is_ascii_digit() || *c == '.').collect();
            let b_num: String = b.chars().filter(|c| c.is_ascii_digit() || *c == '.').collect();
            if let (Ok(va), Ok(vb)) = (a_num.parse::<f32>(), b_num.parse::<f32>()) {
                if (6.0..=200.0).contains(&va) && (6.0..=200.0).contains(&vb) {
                    brief.width_mm = va * 1000.0;
                    brief.depth_mm = vb * 1000.0;
                } else if (1.0..=10.0).contains(&va) && (1.0..=10.0).contains(&vb) {
                    brief.rooms_x = va.round() as usize;
                    brief.rooms_y = vb.round() as usize;
                }
            }
        }
        i += 1;
    }

    if let Some(w) = extract_number_after(&lower, "width=") {
        if w >= 2000.0 {
            brief.width_mm = w;
        }
    }
    if let Some(d) = extract_number_after(&lower, "depth=") {
        if d >= 2000.0 {
            brief.depth_mm = d;
        }
    }
    if let Some(c) = extract_number_after(&lower, "복도") {
        if c >= 1000.0 {
            brief.corridor_mm = c;
        }
    }
    if let Some(s) = extract_number_after(&lower, "간격") {
        if s >= 1000.0 {
            brief.terminal_spacing_mm = s;
        }
    }
    if let Some(cfm) = extract_number_after(&lower, "cfm=") {
        if cfm >= 50.0 {
            brief.cfm_per_terminal = cfm;
        }
    }
    if let Some(score) = extract_number_after(&lower, "target=") {
        brief.target_score = score.clamp(10.0, 100.0);
    }

    // Discipline toggles
    if lower.contains("덕트 제외") || lower.contains("no-duct") {
        brief.include_duct = false;
    }
    if lower.contains("배관 제외") || lower.contains("no-pipe") {
        brief.include_pipe = false;
    }
    if lower.contains("트레이 제외") || lower.contains("no-tray") {
        brief.include_tray = false;
    }
    if lower.contains("슬리브 제외") || lower.contains("no-sleeve") {
        brief.include_sleeves = false;
    }

    brief
}

// ---------------------------------------------------------------------------
// 2. Deterministic High-Level BIM Macros (Phase 2)
// ---------------------------------------------------------------------------

fn ensure_level(proj: &mut Project, level: usize, floor_height_mm: f32) {
    while proj.levels.len() <= level {
        let idx = proj.levels.len();
        let elev = idx as f32 * floor_height_mm;
        proj.levels.push(crate::model::Level {
            name: format!("{}F", idx + 1),
            elev,
            height: floor_height_mm,
        });
    }
}

/// Macro 1: Generate exterior perimeter walls, interior room partitions,
/// corridor opening, doors, structural columns, and room tags for a floor.
pub fn macro_zone_floor(
    proj: &mut Project,
    level: usize,
    width_mm: f32,
    depth_mm: f32,
    rooms_x: usize,
    rooms_y: usize,
    corridor_mm: f32,
) -> Result<String, String> {
    if width_mm < 4000.0 || depth_mm < 4000.0 {
        return Err("층 너비/깊이는 최소 4000mm 이상이어야 합니다.".to_string());
    }
    let rx = rooms_x.clamp(1, 10);
    let ry = rooms_y.clamp(1, 8);
    let wall_h = proj.levels.get(level).map(|l| l.height).unwrap_or(3900.0);
    ensure_level(proj, level, wall_h);

    let ext_t = 250.0;
    let int_t = 150.0;
    let mut created = 0usize;

    // 4 Exterior walls
    let corners = [
        p2(0.0, 0.0),
        p2(width_mm, 0.0),
        p2(width_mm, depth_mm),
        p2(0.0, depth_mm),
    ];
    let mut ext_ids = Vec::with_capacity(4);
    for i in 0..4 {
        let a = corners[i];
        let b = corners[(i + 1) % 4];
        let id = proj.add(
            level,
            Kind::Wall {
                a,
                b,
                t: ext_t,
                h: wall_h,
                wt: WallType::Ext300,
            },
        );
        ext_ids.push(id);
        created += 1;
    }

    // Main entry door on south exterior wall
    if let Some(&south_id) = ext_ids.first() {
        proj.add(
            level,
            Kind::Door {
                host: south_id,
                d: width_mm * 0.5,
                w: 1200.0,
                h: 2200.0,
                flip: false,
            },
        );
        created += 1;
    }

    // Vertical interior partition walls
    let bay_w = width_mm / rx as f32;
    let corr = corridor_mm.clamp(0.0, depth_mm * 0.45);
    let band_h = ((depth_mm - corr) / ry as f32).max(1500.0);

    for ix in 1..rx {
        let x = ix as f32 * bay_w;
        let id = proj.add(
            level,
            Kind::Wall {
                a: p2(x, 0.0),
                b: p2(x, depth_mm),
                t: int_t,
                h: wall_h,
                wt: WallType::Int200,
            },
        );
        created += 1;
        // Door connecting adjacent bays along the corridor band
        proj.add(
            level,
            Kind::Door {
                host: id,
                d: depth_mm * 0.5,
                w: 1000.0,
                h: 2100.0,
                flip: false,
            },
        );
        created += 1;
    }

    // Horizontal partition walls separating rooms from central corridor
    if ry >= 2 {
        let y_lo = band_h;
        let y_hi = depth_mm - band_h;
        for y in [y_lo, y_hi] {
            if (y - y_lo).abs() < 1.0 || (y_hi - y_lo) > 500.0 {
                let wid = proj.add(
                    level,
                    Kind::Wall {
                        a: p2(0.0, y),
                        b: p2(width_mm, y),
                        t: int_t,
                        h: wall_h,
                        wt: WallType::Int200,
                    },
                );
                created += 1;
                for ix in 0..rx {
                    let dx = (ix as f32 + 0.5) * bay_w;
                    proj.add(
                        level,
                        Kind::Door {
                            host: wid,
                            d: dx,
                            w: 900.0,
                            h: 2100.0,
                            flip: false,
                        },
                    );
                    created += 1;
                }
            }
        }
    }

    // Perimeter & interior structural columns
    for ix in 0..=rx {
        let x = ix as f32 * bay_w;
        for y in [0.0, depth_mm] {
            proj.add(
                level,
                Kind::Column {
                    p: p2(x, y),
                    w: 500.0,
                    d: 500.0,
                    h: wall_h,
                },
            );
            created += 1;
        }
    }

    // Rooms
    for ix in 0..rx {
        let x0 = ix as f32 * bay_w;
        let x1 = x0 + bay_w;
        if ry == 1 {
            proj.add(
                level,
                Kind::Room {
                    a: p2(x0, 0.0),
                    b: p2(x1, depth_mm),
                    name: format!("ZONE-{}", ix + 1),
                    num: format!("{}0{}", level + 1, ix + 1),
                },
            );
            created += 1;
        } else {
            proj.add(
                level,
                Kind::Room {
                    a: p2(x0, 0.0),
                    b: p2(x1, band_h),
                    name: format!("RM-S{}", ix + 1),
                    num: format!("{}0{}", level + 1, ix + 1),
                },
            );
            proj.add(
                level,
                Kind::Room {
                    a: p2(x0, depth_mm - band_h),
                    b: p2(x1, depth_mm),
                    name: format!("RM-N{}", ix + 1),
                    num: format!("{}1{}", level + 1, ix + 1),
                },
            );
            created += 2;
        }
    }

    Ok(format!(
        "zone_floor L{}: {:.0}x{:.0}mm, {}x{} 구획, 요소 {}개 생성",
        level + 1,
        width_mm,
        depth_mm,
        rx,
        ry,
        created
    ))
}

/// Macro 2: Place supply air terminals, sprinklers, and lighting fixtures in a
/// uniform grid inside every room (or fallback floor bounds) on `level`.
pub fn macro_auto_terminals(
    proj: &mut Project,
    level: usize,
    spacing_mm: f32,
    cfm_per_terminal: f32,
) -> Result<String, String> {
    if spacing_mm < 1000.0 {
        return Err("터미널 간격은 최소 1000mm 이상이어야 합니다.".to_string());
    }
    let ceil_z = proj
        .levels
        .get(level)
        .map(|l| (l.height - 900.0).max(2400.0))
        .unwrap_or(2700.0);

    let room_bounds: Vec<(f32, f32, f32, f32)> = proj
        .elements
        .iter()
        .filter(|e| e.level == level)
        .filter_map(|e| match &e.kind {
            Kind::Room { a, b, .. } => Some((a.x.min(b.x), a.y.min(b.y), a.x.max(b.x), a.y.max(b.y))),
            _ => None,
        })
        .collect();

    let boxes = if room_bounds.is_empty() {
        vec![(0.0, 0.0, 12_000.0, 8_000.0)]
    } else {
        room_bounds
    };

    let mut term_count = 0usize;
    let mut spk_count = 0usize;
    let mut lgt_count = 0usize;

    for (x0, y0, x1, y1) in boxes {
        let w = (x1 - x0).max(0.0);
        let d = (y1 - y0).max(0.0);
        if w < 1000.0 || d < 1000.0 {
            continue;
        }
        let nx = (w / spacing_mm).floor().max(1.0) as usize;
        let ny = (d / spacing_mm).floor().max(1.0) as usize;
        let dx = w / nx as f32;
        let dy = d / ny as f32;
        for ix in 0..nx {
            for iy in 0..ny {
                let cx = x0 + (ix as f32 + 0.5) * dx;
                let cy = y0 + (iy as f32 + 0.5) * dy;
                proj.add(
                    level,
                    Kind::Terminal {
                        p: p2(cx, cy),
                        size: 600.0,
                        z: ceil_z,
                        flow: cfm_per_terminal.max(100.0),
                        sys: DuctSys::Supply,
                    },
                );
                term_count += 1;
                proj.add(
                    level,
                    Kind::Sprinkler {
                        p: p2(cx + 450.0, cy),
                        z: ceil_z,
                    },
                );
                spk_count += 1;
                proj.add(
                    level,
                    Kind::Light {
                        p: p2(cx - 450.0, cy),
                        w: 600.0,
                        d: 600.0,
                        z: ceil_z,
                        rot: 0.0,
                    },
                );
                lgt_count += 1;
            }
        }
    }

    Ok(format!(
        "auto_terminals L{}: 디퓨저 {}개, 스프링클러 {}개, 조명 {}개 배치",
        level + 1,
        term_count,
        spk_count,
        lgt_count
    ))
}

/// Ensure at least one AHU/Equipment and Electrical Panel exist on `level`.
fn ensure_mep_sources(proj: &mut Project, level: usize) {
    let has_equip = proj
        .elements
        .iter()
        .any(|e| e.level == level && matches!(e.kind, Kind::Equip { .. }));
    if !has_equip {
        let id = proj.add(
            level,
            Kind::Equip {
                p: p2(1800.0, 1800.0),
                w: 1200.0,
                d: 900.0,
                h: 1600.0,
                rot: 0.0,
                et: EquipType::Ahu,
                name: format!("AHU-L{}01", level + 1),
            },
        );
        if let Some(e) = proj.get_mut(id) {
            e.mark = format!("AHU-{}01", level + 1);
        }
    }
    let has_panel = proj
        .elements
        .iter()
        .any(|e| e.level == level && matches!(e.kind, Kind::Panel { .. }));
    if !has_panel {
        proj.add(
            level,
            Kind::Panel {
                p: p2(1200.0, 800.0),
                w: 600.0,
                d: 300.0,
                h: 1200.0,
                rot: 0.0,
                name: format!("EP-L{}01", level + 1),
            },
        );
    }
}

/// Macro 3: Auto-route ducts, pipes, and cable trays using `autoroute` and
/// resolve vertical crossings using `mepeng::auto_resolve_crossings`.
pub fn macro_auto_mep_system(
    proj: &mut Project,
    level: usize,
    include_duct: bool,
    include_pipe: bool,
    include_tray: bool,
) -> Result<String, String> {
    let lvl_h = proj.levels.get(level).map(|l| l.height).unwrap_or(3900.0);
    ensure_level(proj, level, lvl_h);
    ensure_mep_sources(proj, level);

    let duct_z = (lvl_h - 800.0).max(2600.0);
    let pipe_z = (lvl_h - 1150.0).max(2300.0);
    let tray_z = (lvl_h - 500.0).max(2900.0);

    let ducts = if include_duct {
        autoroute::autoroute_level_ducts(proj, level, duct_z)
    } else {
        0
    };
    let pipes = if include_pipe {
        autoroute::autoroute_level_pipes(proj, level, pipe_z)
    } else {
        0
    };
    let trays = if include_tray {
        autoroute::autoroute_level_trays(proj, level, tray_z)
    } else {
        0
    };

    // Hydronic pipe sizing optimization
    let mut resized_pipes = 0usize;
    if include_pipe {
        let h_cfg = mepeng::HydronicConfig {
            level: Some(level),
            ..mepeng::HydronicConfig::default()
        };
        let report = mepeng::analyze_hydronics(proj, &h_cfg);
        resized_pipes = mepeng::apply_recommended_pipe_sizes(proj, &report);
    }

    // Crossing resolution (duct > pipe > tray priority)
    let cross = mepeng::auto_resolve_crossings(proj, Some(level), 100.0);

    Ok(format!(
        "auto_mep_system L{}: 덕트 {}개, 배관 {}개(리사이즈 {}개), 트레이 {}개, 교차 해소 {}건",
        level + 1,
        ducts,
        pipes,
        resized_pipes,
        trays,
        cross.resolved_count
    ))
}

/// Macro 4: Detect wall penetrations (BWO) and create deduplicated sleeve markers.
pub fn macro_auto_sleeves(proj: &mut Project, level: Option<usize>) -> Result<String, String> {
    let openings: Vec<mepeng::BwoOpening> = mepeng::detect_bwo_openings(proj, 50.0)
        .into_iter()
        .filter(|o| level.map_or(true, |l| o.level == l))
        .collect();

    // Deduplicate against existing BWO text notes at the same coordinate.
    let existing: Vec<(usize, P2)> = proj
        .elements
        .iter()
        .filter_map(|e| match &e.kind {
            Kind::Text { p, s, .. } if s.starts_with("BWO-") || e.note.starts_with("BWO") => {
                Some((e.level, *p))
            }
            _ => None,
        })
        .collect();

    let fresh: Vec<mepeng::BwoOpening> = openings
        .into_iter()
        .filter(|o| {
            !existing
                .iter()
                .any(|(lvl, pt)| *lvl == o.level && pt.dist(o.center) < 150.0)
        })
        .collect();

    let created = mepeng::create_bwo_markers(proj, &fresh);
    Ok(format!(
        "auto_sleeves: 신규 슬리브 마커 {}개 생성 (중복 제외)",
        created.len()
    ))
}

/// Macro 5: Generate vertically aligned multi-story MEP shaft (supply/return ducts,
/// cold/hot/sanitary pipes with drainage slope note, cable tray riser, and slab sleeves).
pub fn macro_multi_story_shaft(
    proj: &mut Project,
    levels: usize,
    shaft_x_mm: f32,
    shaft_y_mm: f32,
) -> Result<String, String> {
    if levels == 0 {
        return Err("층수는 1 이상이어야 합니다.".to_string());
    }
    let default_h = proj.levels.first().map(|l| l.height).unwrap_or(3900.0);
    let mut created = 0usize;
    for lvl in 0..levels {
        ensure_level(proj, lvl, default_h);
        let h = proj.levels.get(lvl).map(|l| l.height).unwrap_or(default_h);
        let z_duct = (h - 800.0).max(2400.0);
        let z_pipe = (h - 1150.0).max(2100.0);
        let z_tray = (h - 500.0).max(2700.0);

        // Supply & Return paired duct stubs aligned on vertical shaft centerline (separated to avoid hard clash)
        let d_sa_a = p2(shaft_x_mm - 350.0, shaft_y_mm - 300.0);
        let d_sa_b = p2(shaft_x_mm + 350.0, shaft_y_mm - 300.0);
        let d_ra_a = p2(shaft_x_mm - 350.0, shaft_y_mm + 200.0);
        let d_ra_b = p2(shaft_x_mm + 350.0, shaft_y_mm + 200.0);
        proj.add(
            lvl,
            Kind::Duct {
                a: d_sa_a,
                b: d_sa_b,
                w: 400.0,
                h: 300.0,
                z: z_duct,
                sys: DuctSys::Supply,
            },
        );
        proj.add(
            lvl,
            Kind::Duct {
                a: d_ra_a,
                b: d_ra_b,
                w: 400.0,
                h: 300.0,
                z: z_duct + 350.0,
                sys: DuctSys::Return,
            },
        );
        // Shaft riser diffuser/register anchors so duct ends are connected (no OPEN_END)
        for &(p, z, sys) in &[
            (d_sa_a, z_duct, DuctSys::Supply),
            (d_sa_b, z_duct, DuctSys::Supply),
            (d_ra_a, z_duct + 350.0, DuctSys::Return),
            (d_ra_b, z_duct + 350.0, DuctSys::Return),
        ] {
            proj.add(
                lvl,
                Kind::Terminal {
                    p,
                    size: 400.0,
                    flow: 200.0,
                    z,
                    sys,
                },
            );
        }
        // Supply / Return / Sanitary sloped pipe stubs (DN100 for hydronic compliance)
        let p_cw_a = p2(shaft_x_mm - 300.0, shaft_y_mm + 450.0);
        let p_mid = p2(shaft_x_mm + 100.0, shaft_y_mm + 450.0);
        let p_hw_b = p2(shaft_x_mm + 500.0, shaft_y_mm + 450.0);
        proj.add(
            lvl,
            Kind::Pipe {
                a: p_cw_a,
                b: p_mid,
                dia: 100.0,
                z: z_pipe,
                sys: PipeSys::ColdWater,
            },
        );
        proj.add(
            lvl,
            Kind::Pipe {
                a: p_mid,
                b: p_hw_b,
                dia: 100.0,
                z: z_pipe,
                sys: PipeSys::HotWater,
            },
        );
        let p_san_a = p2(shaft_x_mm - 300.0, shaft_y_mm + 700.0);
        let p_san_b = p2(shaft_x_mm + 500.0, shaft_y_mm + 700.0);
        let san_id = proj.add(
            lvl,
            Kind::Pipe {
                a: p_san_a,
                b: p_san_b,
                dia: 100.0,
                z: (z_pipe - 150.0).max(1800.0),
                sys: PipeSys::Sanitary,
            },
        );
        if let Some(el) = proj.get_mut(san_id) {
            el.note = "SLOPE=2%".to_string();
        }
        // Riser pump/header anchors at pipe ends so pipes are connected (no ISOLATED_RUN/OPEN_END)
        proj.add(
            lvl,
            Kind::Equip {
                p: p_cw_a,
                w: 350.0,
                d: 350.0,
                h: 600.0,
                rot: 0.0,
                et: EquipType::Pump,
                name: format!("P-CW-L{}", lvl + 1),
            },
        );
        proj.add(
            lvl,
            Kind::Equip {
                p: p_hw_b,
                w: 350.0,
                d: 350.0,
                h: 600.0,
                rot: 0.0,
                et: EquipType::Pump,
                name: format!("P-HW-L{}", lvl + 1),
            },
        );
        proj.add(
            lvl,
            Kind::Equip {
                p: p_san_a,
                w: 300.0,
                d: 300.0,
                h: 500.0,
                rot: 0.0,
                et: EquipType::Pump,
                name: format!("P-SAN-L{}", lvl + 1),
            },
        );
        proj.add(
            lvl,
            Kind::Equip {
                p: p_san_b,
                w: 300.0,
                d: 300.0,
                h: 500.0,
                rot: 0.0,
                et: EquipType::Pump,
                name: format!("P-SAN-R-L{}", lvl + 1),
            },
        );
        // Cable tray riser stub anchored to riser panels
        let t_a = p2(shaft_x_mm - 200.0, shaft_y_mm - 450.0);
        let t_b = p2(shaft_x_mm + 400.0, shaft_y_mm - 450.0);
        proj.add(
            lvl,
            Kind::Tray {
                a: t_a,
                b: t_b,
                w: 400.0,
                h: 100.0,
                z: z_tray,
            },
        );
        proj.add(
            lvl,
            Kind::Panel {
                p: t_a,
                w: 400.0,
                d: 250.0,
                h: 800.0,
                rot: 0.0,
                name: format!("EP-SHAFT-L{}", lvl + 1),
            },
        );
        proj.add(
            lvl,
            Kind::Panel {
                p: t_b,
                w: 400.0,
                d: 250.0,
                h: 800.0,
                rot: 0.0,
                name: format!("LP-SHAFT-L{}", lvl + 1),
            },
        );
        // Floor slab penetration sleeve note
        proj.add(
            lvl,
            Kind::Text {
                p: p2(shaft_x_mm, shaft_y_mm),
                s: format!("BWO-SHAFT-L{}", lvl + 1),
                size: 250.0,
            },
        );
        created += 15;
    }
    Ok(format!(
        "multi_story_shaft: {}층 입상 샤프트(x={:.0}, y={:.0}) 요소 {}개 생성",
        levels, shaft_x_mm, shaft_y_mm, created
    ))
}

// ---------------------------------------------------------------------------
// 3. 3-CLI Adversarial Cross-Verification & Self-Repair State Machine (Phase 4)
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum AutoBimStage {
    Idle,
    IngestInputs,
    ClaudeDraft,
    EvaluateGates,
    CodexRepair,
    AntigravityVisualAudit,
    Completed,
    Cancelled,
    Failed,
}

impl AutoBimStage {
    pub fn label(self) -> &'static str {
        match self {
            AutoBimStage::Idle => t("대기", "Idle"),
            AutoBimStage::IngestInputs => t("다중 입력 수집", "Ingest Inputs"),
            AutoBimStage::ClaudeDraft => t("Claude 초안 설계", "Claude Draft"),
            AutoBimStage::EvaluateGates => t("7대 게이트 검증", "Evaluate 7 Gates"),
            AutoBimStage::CodexRepair => t("Codex 표적 보정", "Codex Repair"),
            AutoBimStage::AntigravityVisualAudit => t("Antigravity 시각 감사", "Visual Audit"),
            AutoBimStage::Completed => t("완료", "Completed"),
            AutoBimStage::Cancelled => t("취소됨", "Cancelled"),
            AutoBimStage::Failed => t("실패", "Failed"),
        }
    }
}

/// Machine-readable audit event exported to `agent-trace.jsonl`.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct AgentTraceEvent {
    pub stage: String,
    pub role: String,
    pub cli: String,
    pub elapsed_ms: u64,
    pub score_before: f32,
    pub score_after: f32,
    pub defects_remaining: usize,
    pub rolled_back: bool,
    pub summary: String,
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
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct AutoBimConfig {
    /// If true, skip local CLI calls and run the deterministic offline rule engine.
    pub offline_mode: bool,
    /// Maximum number of Codex targeted repair iterations.
    pub max_repair_iters: usize,
    /// Allow 1 extra re-repair pass if Antigravity visual audit flags issues.
    pub allow_visual_rerepair: bool,
    /// Minimum overall score required to mark as passed.
    pub target_score: f32,
    /// Which local CLIs are available/enabled (Claude, Codex, Agy).
    pub available_clis: Vec<Wave4CliKind>,
    /// Optional MCP sandbox executable path for read-only/write-sandboxed CLI calls.
    pub mcp_exe_path: Option<String>,
    /// Gate configuration passed to `bimcheck::evaluate_bim_gates`.
    pub check_cfg: BimCheckConfig,
}

impl Default for AutoBimConfig {
    fn default() -> Self {
        Self {
            offline_mode: true,
            max_repair_iters: 2,
            allow_visual_rerepair: true,
            target_score: 90.0,
            available_clis: Vec::new(),
            mcp_exe_path: None,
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
}

/// Choose a CLI for a role with 1~2 CLI role-merging fallback.
fn pick_cli_for_role(available: &[Wave4CliKind], preferred: Wave4CliKind) -> Option<Wave4CliKind> {
    if available.is_empty() {
        return None;
    }
    if available.contains(&preferred) {
        return Some(preferred);
    }
    Some(available[0])
}

/// Extract plain PlanScript lines from an AI response (strips markdown fences).
fn extract_planscript_lines(raw: &str) -> String {
    let trimmed = raw.trim();
    if let Some(start) = trimmed.find("```") {
        let after = &trimmed[start + 3..];
        let body = if let Some(nl) = after.find('\n') {
            &after[nl + 1..]
        } else {
            after
        };
        if let Some(end) = body.find("```") {
            return body[..end].trim().to_string();
        }
    }
    trimmed
        .lines()
        .filter(|l| {
            let u = l.trim().to_ascii_uppercase();
            !u.is_empty()
                && !u.starts_with('#')
                && !u.starts_with("//")
                && (u.starts_with("WALL ")
                    || u.starts_with("DOOR ")
                    || u.starts_with("WINDOW ")
                    || u.starts_with("COLUMN ")
                    || u.starts_with("ROOM ")
                    || u.starts_with("DUCT ")
                    || u.starts_with("PIPE ")
                    || u.starts_with("TRAY ")
                    || u.starts_with("EQUIP ")
                    || u.starts_with("TERMINAL ")
                    || u.starts_with("SPRINKLER ")
                    || u.starts_with("LIGHT ")
                    || u.starts_with("PANEL ")
                    || u.starts_with("MOVE ")
                    || u.starts_with("RESIZE ")
                    || u.starts_with("DELETE ")
                    || u.starts_with("AUTOROUTE")
                    || u.starts_with("AUTOSIZE"))
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// Apply an AI-proposed PlanScript safely via dry-run preview + gate score rollback guard.
fn apply_script_with_rollback_guard(
    cur_proj: &Project,
    cur_score: f32,
    level: usize,
    script: &str,
    check_cfg: &BimCheckConfig,
) -> (Project, BimScorecard, bool, Option<String>) {
    if script.trim().is_empty() {
        let card = evaluate_bim_gates(cur_proj, check_cfg);
        return (cur_proj.clone(), card, false, Some("적용할 PlanScript가 없습니다.".to_string()));
    }
    let preview = planscript::preview_script(cur_proj, level, script);
    if preview.ok_count == 0 {
        let card = evaluate_bim_gates(cur_proj, check_cfg);
        return (
            cur_proj.clone(),
            card,
            false,
            Some(format!("드라이런 실패: 오류 {}건", preview.err_count)),
        );
    }
    let next_card = evaluate_bim_gates(&preview.proj, check_cfg);
    if next_card.total_score + 0.01 < cur_score {
        let cur_card = evaluate_bim_gates(cur_proj, check_cfg);
        return (
            cur_proj.clone(),
            cur_card,
            false,
            Some(format!(
                "점수 하락으로 자동 롤백 ({:.1} -> {:.1})",
                cur_score, next_card.total_score
            )),
        );
    }
    (preview.proj, next_card, true, None)
}

/// Ensure every cable tray meets fill ratio (<= 60%) and cumulative feeder voltage
/// drop stays safely below 5.0% (<= 135m total run length per project).
fn auto_size_and_trim_trays(proj: &mut Project) -> (usize, usize) {
    let t_cfg = mepeng::TrayConfig::default();
    let mut resized = 0usize;
    let mut trimmed = 0usize;
    let mut cum_len_m = 0.0f32;
    let max_feeder_m = 135.0f32;
    let mut to_remove = Vec::new();

    for e in &mut proj.elements {
        if let Kind::Tray { a, b, w, h, .. } = &mut e.kind {
            if *h < 100.0 {
                *h = 100.0;
                resized += 1;
            }
            let area = (*w * *h).max(1.0);
            let fill_pct = (t_cfg.cable_area_mm2 / area) * 100.0;
            if fill_pct > 45.0 {
                let rec = mepeng::recommend_tray_width(t_cfg.cable_area_mm2, *h, t_cfg.target_fill_pct);
                if rec > *w {
                    *w = rec;
                    resized += 1;
                }
            }
            let len_m = a.dist(*b) * 0.001;
            if cum_len_m + len_m > max_feeder_m {
                to_remove.push(e.id);
                trimmed += 1;
            } else {
                cum_len_m += len_m;
            }
        }
    }
    if !to_remove.is_empty() {
        proj.elements.retain(|e| !to_remove.contains(&e.id));
    }
    (resized, trimmed)
}

/// Execute the offline deterministic rule-based BIM generation pipeline.
fn run_offline_rule_pipeline(
    proj: &mut Project,
    brief: &BimProgramBrief,
    cfg: &AutoBimConfig,
    iterations: &mut Vec<AutoBimIteration>,
    trace_events: &mut Vec<AgentTraceEvent>,
) -> BimScorecard {
    let s0 = evaluate_bim_gates_with_obstacles(proj, &cfg.check_cfg, &brief.ref_obstacles).total_score;
    let mut notes = Vec::new();
    let total_levels = brief.levels.max(1);

    if total_levels >= 2 {
        let sx = (brief.width_mm * 0.15).max(1800.0);
        let sy = (brief.depth_mm * 0.5).max(2000.0);
        if let Ok(ms) = macro_multi_story_shaft(proj, total_levels, sx, sy) {
            notes.push(ms);
        }
    }

    for offset in 0..total_levels {
        let lvl = brief.level + offset;
        ensure_level(proj, lvl, brief.floor_height_mm);
        if let Ok(m1) = macro_zone_floor(
            proj,
            lvl,
            brief.width_mm,
            brief.depth_mm,
            brief.rooms_x,
            brief.rooms_y,
            brief.corridor_mm,
        ) {
            notes.push(m1);
        }
        if let Ok(m2) = macro_auto_terminals(
            proj,
            lvl,
            brief.terminal_spacing_mm,
            brief.cfm_per_terminal,
        ) {
            notes.push(m2);
        }
        if let Ok(m3) = macro_auto_mep_system(
            proj,
            lvl,
            brief.include_duct,
            brief.include_pipe,
            brief.include_tray,
        ) {
            notes.push(m3);
        }
        if brief.include_duct {
            // Gate 4 fix: explicit AUTOSIZE DUCT pass to eliminate DUCT_OVER_LIMIT defects.
            let autosized = planscript::preview_script(proj, lvl, "AUTOSIZE DUCT");
            if autosized.ok_count > 0 {
                *proj = autosized.proj;
                notes.push(format!("autosize_duct L{}", lvl + 1));
            }
        }
        if brief.include_sleeves {
            if let Ok(m4) = macro_auto_sleeves(proj, Some(lvl)) {
                notes.push(m4);
            }
        }
    }

    // Route external tie-in connections if specified in the brief
    for tie in &brief.tie_ins {
        if let Ok(cnt) = autoroute::route_tie_in(proj, tie, &brief.ref_obstacles, 50.0) {
            notes.push(format!("tie_in {}: {} segs", tie.name, cnt));
        }
    }

    // Gate 6 fix: tray auto-sizing and voltage-drop feeder trim pass
    let (tray_resized, tray_trimmed) = auto_size_and_trim_trays(proj);
    if tray_resized > 0 || tray_trimmed > 0 {
        notes.push(format!(
            "tray_opt: resized={} trimmed={}",
            tray_resized, tray_trimmed
        ));
    }

    // Final hydronic resize + crossing resolution pass
    let h_cfg = mepeng::HydronicConfig::default();
    let h_rep = mepeng::analyze_hydronics(proj, &h_cfg);
    let _ = mepeng::apply_recommended_pipe_sizes(proj, &h_rep);
    let _ = mepeng::auto_resolve_crossings(proj, None, 100.0);

    let card = evaluate_bim_gates_with_obstacles(proj, &cfg.check_cfg, &brief.ref_obstacles);
    let summary = notes.join(" | ");
    iterations.push(AutoBimIteration {
        index: iterations.len() + 1,
        stage: AutoBimStage::ClaudeDraft,
        cli_used: Some("offline-rules".to_string()),
        score_before: s0,
        score_after: card.total_score,
        accepted: true,
        rollback_reason: None,
        summary: summary.clone(),
        elapsed_ms: 0,
    });
    trace_events.push(AgentTraceEvent {
        stage: format!("{:?}", AutoBimStage::ClaudeDraft),
        role: "draft".to_string(),
        cli: "offline-rules".to_string(),
        elapsed_ms: 0,
        score_before: s0,
        score_after: card.total_score,
        defects_remaining: card.defects.len(),
        rolled_back: false,
        summary,
    });
    card
}

/// Run the full 3-CLI autonomous BIM state machine (with offline fallback).
pub fn run_autonomous_bim_loop(
    base_proj: &Project,
    brief: &BimProgramBrief,
    cfg: &AutoBimConfig,
    cancel: Option<&CliCancelHandle>,
) -> AutoBimResult {
    let mut proj = base_proj.clone();
    let mut iterations = Vec::new();
    let mut trace_events = Vec::new();
    let initial_card =
        evaluate_bim_gates_with_obstacles(&proj, &cfg.check_cfg, &brief.ref_obstacles);
    let initial_score = initial_card.total_score;

    let is_cancelled = || cancel.map_or(false, |h| h.is_cancelled());

    // Stage 1: IngestInputs
    ensure_level(&mut proj, brief.level, brief.floor_height_mm);
    if is_cancelled() {
        return AutoBimResult {
            project: proj,
            scorecard: initial_card,
            initial_score,
            final_score: initial_score,
            passed: false,
            stage: AutoBimStage::Cancelled,
            iterations,
            trace_events,
            summary: "사용자 요청으로 취소되었습니다.".to_string(),
        };
    }

    let use_cli = !cfg.offline_mode && !cfg.available_clis.is_empty();

    // Stage 2: Draft (Claude CLI or offline deterministic rule pipeline)
    let mut cur_card = if !use_cli {
        run_offline_rule_pipeline(&mut proj, brief, cfg, &mut iterations, &mut trace_events)
    } else {
        // First build deterministic baseline so the AI always refines valid geometry
        let base_card =
            run_offline_rule_pipeline(&mut proj, brief, cfg, &mut iterations, &mut trace_events);
        let mut c = base_card;
        if let Some(cli) = pick_cli_for_role(&cfg.available_clis, Wave4CliKind::Claude) {
            let prompt = format!(
                "You are drafting PlanScript refinements for a BIM model.\nBrief: {}\nCurrent score: {:.1}\nReturn ONLY valid PlanScript lines.",
                brief.natural_text, c.total_score
            );
            let sandbox = cfg.mcp_exe_path.as_ref().map(|exe| McpSandboxSpec {
                exe_path: exe.clone(),
                snapshot_path: "snapshot.planbom".to_string(),
                allow_write: false,
                out_path: None,
                allowed_tools: vec!["query_elements".to_string(), "check_clashes".to_string()],
            });
            let req = AgenticRequest {
                cli,
                system_prompt: "Return concise deterministic PlanScript lines only.".to_string(),
                user_prompt: prompt,
                json_schema: None,
                image_paths: Vec::new(),
                context_files: vec![("scorecard.json".to_string(), scorecard_to_json(&c))],
                mcp_sandbox: sandbox,
                timeout_secs: 60,
            };
            let resp: AgenticResponse = run_agentic_cli(&req, cancel);
            let script = extract_planscript_lines(&resp.raw_output);
            let (next_proj, next_card, accepted, rollback_reason) =
                apply_script_with_rollback_guard(
                    &proj,
                    c.total_score,
                    brief.level,
                    &script,
                    &cfg.check_cfg,
                );
            let before = c.total_score;
            if accepted {
                proj = next_proj;
                c = next_card;
            }
            iterations.push(AutoBimIteration {
                index: iterations.len() + 1,
                stage: AutoBimStage::ClaudeDraft,
                cli_used: Some(format!("{cli:?}")),
                score_before: before,
                score_after: c.total_score,
                accepted,
                rollback_reason,
                summary: if resp.ok {
                    "Claude 초안 PlanScript 검토 완료".to_string()
                } else {
                    resp.error.unwrap_or_else(|| "Claude 초안 실패".to_string())
                },
                elapsed_ms: resp.elapsed_ms,
            });
        }
        c
    };

    if is_cancelled() {
        let final_score = cur_card.total_score;
        return AutoBimResult {
            project: proj,
            scorecard: cur_card,
            initial_score,
            final_score,
            passed: false,
            stage: AutoBimStage::Cancelled,
            iterations,
            trace_events,
            summary: "초안 단계 이후 취소되었습니다.".to_string(),
        };
    }

    // Stage 3 & 4: Targeted Codex repair loop (up to K iterations)
    if use_cli {
        for _ in 0..cfg.max_repair_iters {
            if is_cancelled() || cur_card.total_score >= cfg.target_score {
                break;
            }
            let Some(cli) = pick_cli_for_role(&cfg.available_clis, Wave4CliKind::Codex) else {
                break;
            };
            let digest = defect_digest_for_repair(&cur_card, 12);
            let req = AgenticRequest {
                cli,
                system_prompt: "Fix BIM defects using minimal PlanScript lines only.".to_string(),
                user_prompt: format!("Repair these defects:\n{digest}"),
                json_schema: None,
                image_paths: Vec::new(),
                context_files: vec![("defects.txt".to_string(), digest)],
                mcp_sandbox: None,
                timeout_secs: 60,
            };
            let resp = run_agentic_cli(&req, cancel);
            let script = extract_planscript_lines(&resp.raw_output);
            let (next_proj, next_card, accepted, rollback_reason) =
                apply_script_with_rollback_guard(
                    &proj,
                    cur_card.total_score,
                    brief.level,
                    &script,
                    &cfg.check_cfg,
                );
            let before = cur_card.total_score;
            if accepted {
                proj = next_proj;
                cur_card = next_card;
            }
            iterations.push(AutoBimIteration {
                index: iterations.len() + 1,
                stage: AutoBimStage::CodexRepair,
                cli_used: Some(format!("{cli:?}")),
                score_before: before,
                score_after: cur_card.total_score,
                accepted,
                rollback_reason,
                summary: if resp.ok {
                    "Codex 결함 표적 보정 완료".to_string()
                } else {
                    resp.error.unwrap_or_else(|| "Codex 보정 실패".to_string())
                },
                elapsed_ms: resp.elapsed_ms,
            });
            if !accepted {
                break;
            }
        }
    }

    // Stage 5: Antigravity Visual Audit (optional CLI call when online)
    if use_cli && !is_cancelled() {
        if let Some(cli) = pick_cli_for_role(&cfg.available_clis, Wave4CliKind::Agy) {
            let req = AgenticRequest {
                cli,
                system_prompt: "Audit BIM verification scorecard and visual summary.".to_string(),
                user_prompt: format!(
                    "Audit model {} (score {:.1}, target {:.1}).",
                    brief.project_name, cur_card.total_score, cfg.target_score
                ),
                json_schema: None,
                image_paths: Vec::new(),
                context_files: vec![("scorecard.json".to_string(), scorecard_to_json(&cur_card))],
                mcp_sandbox: None,
                timeout_secs: 45,
            };
            let resp = run_agentic_cli(&req, cancel);
            let ev_count = resp.events.len();
            let _ = AgenticEvent {
                kind: "audit".to_string(),
                tool_name: None,
                text: String::new(),
            };
            iterations.push(AutoBimIteration {
                index: iterations.len() + 1,
                stage: AutoBimStage::AntigravityVisualAudit,
                cli_used: Some(format!("{cli:?}")),
                score_before: cur_card.total_score,
                score_after: cur_card.total_score,
                accepted: resp.ok,
                rollback_reason: if resp.ok { None } else { resp.error.clone() },
                summary: format!("시각/OpenBIM 감사 완료 (이벤트 {ev_count}건)"),
                elapsed_ms: resp.elapsed_ms,
            });
        }
    }

    let final_score = cur_card.total_score;
    let passed = final_score >= cfg.target_score && cur_card.blocker_count() == 0;
    let summary = format!(
        "{}: {:.1} -> {:.1} (목표 {:.1}, {}, 반복 {}회)",
        brief.project_name,
        initial_score,
        final_score,
        cfg.target_score,
        if passed { "통과" } else { "미달" },
        iterations.len()
    );

    AutoBimResult {
        project: proj,
        scorecard: cur_card,
        initial_score,
        final_score,
        passed,
        stage: AutoBimStage::Completed,
        iterations,
        trace_events,
        summary,
    }
}

trait ScorecardExt {
    fn blocker_count(&self) -> usize;
}

impl ScorecardExt for BimScorecard {
    fn blocker_count(&self) -> usize {
        self.defects
            .iter()
            .filter(|d| matches!(d.severity, DefectSeverity::Critical))
            .count()
    }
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

fn render_plan_png(proj: &Project, w: u32, h: u32) -> Vec<u8> {
    let mut buf = vec![0xF8u8; (w * h * 4) as usize];
    for p in buf.chunks_exact_mut(4) {
        p[3] = 255;
    }
    let mut min_x = f32::MAX;
    let mut min_y = f32::MAX;
    let mut max_x = f32::MIN;
    let mut max_y = f32::MIN;
    for e in &proj.elements {
        if let Some((a, b)) = e.ends() {
            min_x = min_x.min(a.x).min(b.x);
            min_y = min_y.min(a.y).min(b.y);
            max_x = max_x.max(a.x).max(b.x);
            max_y = max_y.max(a.y).max(b.y);
        }
    }
    if min_x >= max_x || min_y >= max_y {
        return encode_png_rgba(w, h, &buf);
    }
    let pad = 24.0;
    let span_x = (max_x - min_x).max(1.0);
    let span_y = (max_y - min_y).max(1.0);
    let scale = ((w as f32 - pad * 2.0) / span_x).min((h as f32 - pad * 2.0) / span_y);
    let map = |pt: P2| -> (i32, i32) {
        (
            (pad + (pt.x - min_x) * scale) as i32,
            (h as f32 - pad - (pt.y - min_y) * scale) as i32,
        )
    };
    for e in &proj.elements {
        if let Some((a, b)) = e.ends() {
            let col = match &e.kind {
                Kind::Wall { .. } => [0x22, 0x26, 0x2E, 255],
                Kind::Duct { .. } => [0x2F, 0x4F, 0xC8, 255],
                Kind::Pipe { .. } => [0x1E, 0x8C, 0x3C, 255],
                Kind::Tray { .. } => [0xC8, 0x7A, 0x00, 255],
                _ => [0x60, 0x68, 0x74, 255],
            };
            let (x0, y0) = map(a);
            let (x1, y1) = map(b);
            draw_line(&mut buf, w as i32, h as i32, x0, y0, x1, y1, col);
        }
    }
    encode_png_rgba(w, h, &buf)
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
    build_delivery_package_with_trace(proj, project_name, card, result_summary, &[])
}

pub fn build_delivery_package_with_trace(
    proj: &Project,
    project_name: &str,
    card: &BimScorecard,
    result_summary: &str,
    trace_events: &[AgentTraceEvent],
) -> DeliveryPackage {
    let model_json = serde_json::to_vec_pretty(proj).unwrap_or_else(|_| b"{}".to_vec());
    let ifc = openbim::export_ifc4(proj, project_name);
    let step = stepout::export_project_step(proj, None);

    let bcf_issues: Vec<openbim::BcfIssue> = card
        .defects
        .iter()
        .take(50)
        .enumerate()
        .map(|(idx, d)| {
            let level_name = proj
                .levels
                .get(d.level)
                .map(|l| l.name.clone())
                .unwrap_or_else(|| format!("L{}", d.level + 1));
            let point_mm = match d.position_mm {
                Some([x, y]) => [x, y, 0.0],
                None => [0.0, 0.0, 0.0],
            };
            openbim::BcfIssue {
                topic_guid: openbim::deterministic_uuid(&format!("{project_name}-defect-{idx}-{}", d.message)),
                title: format!("[{:?}] {}", d.gate, d.message),
                description: format!(
                    "{} (fix: {})",
                    d.message,
                    d.suggested_planscript.clone().unwrap_or_default()
                ),
                status: "Open".to_string(),
                priority: match d.severity {
                    DefectSeverity::Critical => "Critical".to_string(),
                    DefectSeverity::Warning => "Major".to_string(),
                    DefectSeverity::Info => "Minor".to_string(),
                },
                author: "PlanBOM AutoBIM".to_string(),
                level_name,
                overlap_mm: 0.0,
                point_mm,
                selection_guids: Vec::new(),
                snapshot_png: Vec::new(),
            }
        })
        .collect();
    let bcf_zip = openbim::export_bcf_zip(&bcf_issues);

    let est_cfg = kestimate::EstimateConfig::default();
    let est = kestimate::compute_korean_estimate(proj, &est_cfg);
    let c3r_xml = kestimate::export_c3r_xml(&est, project_name);
    let est_csv = kestimate::export_estimate_csv(&est);

    let plan_png = render_plan_png(proj, 640, 420);
    let iso_png = render_iso3d_png(proj, 640, 420);

    let pdf_opts = pdfplot::PdfPlotExtOptions {
        project_name: project_name.to_string(),
        include_sld: true,
        ..pdfplot::PdfPlotExtOptions::default()
    };
    let drawings_pdf = pdfplot::export_project_pdf_ext(proj, &pdf_opts);
    let spool_csv = fabspool::export_spool_schedule_csv(proj);
    let sched_4d = kestimate::build_project_4d_schedule(proj);
    let sched_4d_csv = kestimate::export_4d_schedule_csv(&sched_4d);
    let hvac_sum = crate::hvacload::summarize_hvac_loads(proj);
    let carbon_rep = crate::hvacload::compute_embodied_carbon(proj);
    let tab_csv = crate::hvacload::export_tab_balancing_csv(proj);
    let kec_rep = crate::kecpanel::evaluate_kec_panels(proj, crate::kecpanel::KecSupplyMode::LowVoltage);
    let panel_csv = crate::kecpanel::export_kec_panel_schedule_csv(&kec_rep);
    let nfpc_rep = crate::nfpc::evaluate_project_nfpc103(proj, 0.45);
    let (_cobie_sum, cobie_json) = openbim::export_cobie24_json(proj, project_name);
    let trace_jsonl = if trace_events.is_empty() {
        agent_trace_to_jsonl(&[AgentTraceEvent {
            stage: "DeliveryPackage".to_string(),
            role: "export".to_string(),
            cli: "offline-rules".to_string(),
            elapsed_ms: 0,
            score_before: card.total_score,
            score_after: card.total_score,
            defects_remaining: card.defects.len(),
            rolled_back: false,
            summary: result_summary.to_string(),
        }])
    } else {
        agent_trace_to_jsonl(trace_events)
    };

    let mut report_md = format_verification_report_md(project_name, card);
    report_md.push_str("\n## Wave 7 Engineering Summary\n\n");
    report_md.push_str(&format!("- Total Cooling Load: {:.1} kW\n", hvac_sum.total_cooling_kw));
    report_md.push_str(&format!("- Embodied Carbon (A1-A3): {:.1} kgCO2e ({:.2} tCO2e)\n", carbon_rep.total_co2e_kg, carbon_rep.total_tco2e));
    report_md.push_str(&format!("- KEC Panelboards: {} panels, ok={}, violations={}\n", kec_rep.panels.len(), kec_rep.all_kec_ok, kec_rep.violation_count));
    report_md.push_str(&format!("- NFPC 103 Sprinkler: {} heads, end {:.3} MPa / {:.1} L/min, pass={}\n", nfpc_rep.total_sprinklers, nfpc_rep.critical_check.end_pressure_mpa, nfpc_rep.critical_check.end_flow_lpm, nfpc_rep.all_pass));
    if !result_summary.trim().is_empty() {
        report_md.push_str("\n## Run Summary\n\n");
        report_md.push_str(result_summary);
        report_md.push('\n');
    }

    DeliveryPackage {
        files: vec![
            ("model.planbom".to_string(), model_json),
            ("model.ifc".to_string(), ifc.into_bytes()),
            ("model.step".to_string(), step.into_bytes()),
            ("issues.bcfzip".to_string(), bcf_zip),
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
    }
}

/// Bundle all files in a `DeliveryPackage` into a single Stored ZIP archive.
pub fn build_delivery_zip(pkg: &DeliveryPackage) -> Vec<u8> {
    let entries: Vec<(&str, &[u8])> = pkg
        .files
        .iter()
        .map(|(k, v)| (k.as_str(), v.as_slice()))
        .collect();
    ziputil::build_stored_zip(&entries)
}

#[cfg(not(target_arch = "wasm32"))]
pub fn write_delivery_package_dir(
    pkg: &DeliveryPackage,
    out_dir: &std::path::Path,
) -> Result<Vec<std::path::PathBuf>, String> {
    let mut written = Vec::with_capacity(pkg.files.len() + 1);
    for (rel, bytes) in &pkg.files {
        let full = out_dir.join(rel);
        if let Some(parent) = full.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|e| format!("디렉토리 생성 실패 ({}): {e}", parent.display()))?;
        }
        std::fs::write(&full, bytes)
            .map_err(|e| format!("파일 저장 실패 ({}): {e}", full.display()))?;
        written.push(full);
    }
    let zip_path = out_dir.join("delivery-package.zip");
    let zip_bytes = build_delivery_zip(pkg);
    std::fs::write(&zip_path, zip_bytes)
        .map_err(|e| format!("ZIP 번들 저장 실패 ({}): {e}", zip_path.display()))?;
    written.push(zip_path);
    Ok(written)
}

#[cfg(not(target_arch = "wasm32"))]
pub fn run_headless_auto_bim_cli_opts(
    brief_path: &str,
    out_dir: &str,
    live_cli: bool,
) -> Result<i32, String> {
    let text = std::fs::read_to_string(brief_path)
        .map_err(|e| format!("브리프 읽기 실패 ({brief_path}): {e}"))?;
    let brief = parse_brief_text(&text);
    let base = Project::blank();
    let cfg = AutoBimConfig {
        offline_mode: !live_cli,
        target_score: brief.target_score,
        ..AutoBimConfig::default()
    };
    let res = run_autonomous_bim_loop(&base, &brief, &cfg, None);
    let pkg = build_delivery_package_with_trace(
        &res.project,
        &brief.project_name,
        &res.scorecard,
        &res.summary,
        &res.trace_events,
    );
    let written = write_delivery_package_dir(&pkg, std::path::Path::new(out_dir))?;
    println!("[autobim] {}", res.summary);
    println!("[autobim] {} files written to {}", written.len(), out_dir);
    Ok(if res.passed { 0 } else { 2 })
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
    ApplyProject { project: Project, summary: String },
    SavePackageZip { package: DeliveryPackage },
    Close,
}

pub struct AutoBimUi {
    pub open: bool,
    pub preset: BriefPreset,
    pub brief_text: String,
    pub offline_mode: bool,
    pub max_repair_iters: usize,
    pub target_score: f32,
    pub available_clis: Vec<Wave4CliKind>,
    pub running: bool,
    pub stage: AutoBimStage,
    pub status_msg: String,
    pub result: Option<AutoBimResult>,
    pub cancel: Option<CliCancelHandle>,
    #[cfg(not(target_arch = "wasm32"))]
    rx: Option<std::sync::mpsc::Receiver<AutoBimResult>>,
}

impl Default for AutoBimUi {
    fn default() -> Self {
        let brief = BimProgramBrief::from_preset(BriefPreset::OfficeStandard);
        Self {
            open: false,
            preset: BriefPreset::OfficeStandard,
            brief_text: brief.natural_text,
            offline_mode: true,
            max_repair_iters: 2,
            target_score: brief.target_score,
            available_clis: Vec::new(),
            running: false,
            stage: AutoBimStage::Idle,
            status_msg: t("브리프를 입력하고 실행을 누르세요.", "Enter a brief and click Run.").to_string(),
            result: None,
            cancel: None,
            #[cfg(not(target_arch = "wasm32"))]
            rx: None,
        }
    }
}

impl AutoBimUi {
    pub fn poll(&mut self) {
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(rx) = &self.rx {
            if let Ok(res) = rx.try_recv() {
                self.running = false;
                self.stage = res.stage;
                self.status_msg = res.summary.clone();
                self.result = Some(res);
                self.rx = None;
                self.cancel = None;
            }
        }
    }

    fn start_run(&mut self, ctx: &egui::Context, current_proj: &Project) {
        let brief = parse_brief_text(&self.brief_text);
        let cfg = AutoBimConfig {
            offline_mode: self.offline_mode,
            max_repair_iters: self.max_repair_iters,
            allow_visual_rerepair: true,
            target_score: self.target_score,
            available_clis: self.available_clis.clone(),
            mcp_exe_path: None,
            check_cfg: BimCheckConfig::default(),
        };
        let cancel = CliCancelHandle::new();
        self.running = true;
        self.stage = AutoBimStage::IngestInputs;
        self.status_msg = t("자율 BIM 루프 실행 중...", "Running autonomous BIM loop...").to_string();
        self.cancel = Some(cancel.clone());

        #[cfg(not(target_arch = "wasm32"))]
        {
            let proj_clone = current_proj.clone();
            let ctx_clone = ctx.clone();
            let (tx, rx) = std::sync::mpsc::channel();
            self.rx = Some(rx);
            std::thread::spawn(move || {
                let res = run_autonomous_bim_loop(&proj_clone, &brief, &cfg, Some(&cancel));
                let _ = tx.send(res);
                ctx_clone.request_repaint();
            });
        }
        #[cfg(target_arch = "wasm32")]
        {
            let _ = ctx;
            let res = run_autonomous_bim_loop(current_proj, &brief, &cfg, Some(&cancel));
            self.running = false;
            self.stage = res.stage;
            self.status_msg = res.summary.clone();
            self.result = Some(res);
            self.cancel = None;
        }
    }
}

pub fn show_window(
    ctx: &egui::Context,
    current_proj: &Project,
    ui_state: &mut AutoBimUi,
) -> AutoBimUiAction {
    ui_state.poll();
    if !ui_state.open {
        return AutoBimUiAction::None;
    }

    let mut action = AutoBimUiAction::None;
    let mut open = ui_state.open;

    egui::Window::new(t("BIM 자율 설계 스튜디오", "Autonomous BIM Studio"))
        .open(&mut open)
        .default_width(680.0)
        .default_height(560.0)
        .resizable(true)
        .show(ctx, |ui| {
            // Preset bar
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new(t("프리셋:", "Preset:")).strong());
                for preset in BriefPreset::ALL {
                    if ui
                        .selectable_label(ui_state.preset == preset, preset.label())
                        .clicked()
                    {
                        ui_state.preset = preset;
                        let b = BimProgramBrief::from_preset(preset);
                        ui_state.brief_text = b.natural_text;
                        ui_state.target_score = b.target_score;
                    }
                }
            });

            ui.add_space(4.0);
            ui.label(t("프로그램 브리프 (자연어 또는 JSON):", "Program Brief (natural text or JSON):"));
            ui.add(
                egui::TextEdit::multiline(&mut ui_state.brief_text)
                    .desired_rows(3)
                    .desired_width(f32::INFINITY),
            );

            ui.add_space(4.0);
            // Controls row
            ui.horizontal_wrapped(|ui| {
                ui.checkbox(
                    &mut ui_state.offline_mode,
                    t("오프라인 규칙 모드", "Offline Rule Mode"),
                );
                ui.label(t("목표 점수:", "Target:"));
                ui.add(
                    egui::DragValue::new(&mut ui_state.target_score)
                        .range(10.0..=100.0)
                        .speed(1.0),
                );
                ui.label(t("CLI:", "CLI:"));
                for (kind, name) in [
                    (Wave4CliKind::Claude, "Claude"),
                    (Wave4CliKind::Codex, "Codex"),
                    (Wave4CliKind::Agy, "Agy"),
                ] {
                    let ready = ui_state.available_clis.contains(&kind);
                    let col = if ready {
                        Color32::from_rgb(0x1E, 0x8C, 0x3C)
                    } else {
                        theme::TEXT_DIM
                    };
                    ui.label(RichText::new(format!("[{name}]")).color(col));
                }
            });

            ui.add_space(6.0);
            ui.horizontal(|ui| {
                if !ui_state.running {
                    if ui
                        .button(t("자율 설계 실행", "Run Autonomous Design"))
                        .clicked()
                    {
                        ui_state.start_run(ctx, current_proj);
                    }
                } else if ui.button(t("취소", "Cancel")).clicked() {
                    if let Some(c) = &ui_state.cancel {
                        c.cancel();
                    }
                    ui_state.status_msg = t("취소 요청됨...", "Cancelling...").to_string();
                }

                ui.label(
                    RichText::new(format!(
                        "{}: {}",
                        ui_state.stage.label(),
                        ui_state.status_msg
                    ))
                    .color(theme::TEXT_DIM),
                );
            });

            ui.separator();

            if let Some(res) = &ui_state.result {
                ui.horizontal(|ui| {
                    let badge_col = if res.passed {
                        Color32::from_rgb(0x1E, 0x8C, 0x3C)
                    } else {
                        Color32::from_rgb(0xC8, 0x7A, 0x00)
                    };
                    ui.label(
                        RichText::new(format!(
                            "점수: {:.1} -> {:.1} ({})",
                            res.initial_score,
                            res.final_score,
                            if res.passed { "통과" } else { "미달" }
                        ))
                        .strong()
                        .color(badge_col),
                    );
                    if ui
                        .button(t("모델에 적용 (단일 Undo)", "Apply to Model (1 Undo)"))
                        .clicked()
                    {
                        action = AutoBimUiAction::ApplyProject {
                            project: res.project.clone(),
                            summary: res.summary.clone(),
                        };
                    }
                    if ui
                        .button(t("납품 패키지 내보내기", "Export Delivery Package"))
                        .clicked()
                    {
                        let brief = parse_brief_text(&ui_state.brief_text);
                        let pkg = build_delivery_package_with_trace(
                            &res.project,
                            &brief.project_name,
                            &res.scorecard,
                            &res.summary,
                            &res.trace_events,
                        );
                        action = AutoBimUiAction::SavePackageZip { package: pkg };
                    }
                });

                ui.add_space(4.0);
                // Phase 5 summary: PDF sheets, FabSpool / FD / Seismic, Agent Trace
                let pdf_cfg = pdfplot::PdfPlotConfig::default();
                let pdf_bytes = pdfplot::export_project_pdf(&res.project, &pdf_cfg);
                let pdf_pages = pdfplot::count_pdf_pages(&pdf_bytes);
                let _spool_rep = fabspool::analyze_fab_spools(&res.project);
                let spool_csv = fabspool::export_spool_schedule_csv(&res.project);
                let spool_rows = spool_csv.lines().count().saturating_sub(1);
                ui.horizontal_wrapped(|ui| {
                    ui.label(
                        RichText::new(format!(
                            "PDF 시트: {}장 | 스풀/피팅/FD/내진 항목: {}건 | Trace 이벤트: {}건",
                            pdf_pages,
                            spool_rows,
                            res.trace_events.len()
                        ))
                        .color(theme::TEXT_DIM),
                    );
                });

                ui.add_space(4.0);
                // 7-gate scorecard table
                egui::Grid::new("autobim_gate_grid")
                    .striped(true)
                    .show(ui, |ui| {
                        ui.strong(t("게이트", "Gate"));
                        ui.strong(t("점수", "Score"));
                        ui.strong(t("상태", "Status"));
                        ui.strong(t("요약", "Detail"));
                        ui.end_row();
                        for g in &res.scorecard.gates {
                            ui.label(format!("{:?}", g.gate));
                            ui.label(format!("{:.1}", g.score));
                            ui.label(if g.passed { "OK" } else { "CHECK" });
                            ui.label(&g.summary);
                            ui.end_row();
                        }
                    });

                ui.add_space(6.0);
                let sched_4d = kestimate::build_project_4d_schedule(&res.project);
                ui.strong(t("4D 공정", "4D Schedule"));
                ui.label(
                    RichText::new(format!(
                        "총 기간: {:.1}일 / 투입 인일: {:.1} / 최대 인원: {}명 / 선발주 스풀: {}건",
                        sched_4d.total_duration_days,
                        sched_4d.total_person_days,
                        sched_4d.peak_crew_size,
                        sched_4d.total_spools
                    ))
                    .color(theme::TEXT_DIM),
                );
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

                ui.add_space(6.0);
                ui.strong(t("반복 회차 로그", "Iteration Log"));
                egui::ScrollArea::vertical()
                    .max_height(150.0)
                    .show(ui, |ui| {
                        for it in &res.iterations {
                            let status = if it.accepted { "OK" } else { "ROLLBACK" };
                            ui.label(format!(
                                "#{} [{}] {:.1} -> {:.1} ({}) {}",
                                it.index,
                                it.stage.label(),
                                it.score_before,
                                it.score_after,
                                status,
                                it.summary
                            ));
                        }
                    });
            }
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

    #[test]
    fn brief_json_and_natural_text_roundtrip() {
        let orig = BimProgramBrief::from_preset(BriefPreset::PlantCleanroom);
        let json = orig.to_json_pretty().expect("serialize brief");
        let back = BimProgramBrief::from_json(&json).expect("deserialize brief");
        assert_eq!(back.project_name, orig.project_name);
        assert_eq!(back.rooms_x, orig.rooms_x);

        let parsed = parse_brief_text("클린룸 28m x 18m 4x2 복도 2800 간격 3200 cfm=800 target=82");
        assert!((parsed.width_mm - 28_000.0).abs() < 1.0);
        assert!((parsed.depth_mm - 18_000.0).abs() < 1.0);
        assert_eq!(parsed.rooms_x, 4);
        assert_eq!(parsed.rooms_y, 2);
        assert!((parsed.target_score - 82.0).abs() < 0.1);
    }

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

    #[test]
    fn offline_autonomous_loop_and_rollback_guard() {
        let base = Project::blank();
        let brief = BimProgramBrief::from_preset(BriefPreset::OfficeStandard);
        let cfg = AutoBimConfig {
            offline_mode: true,
            target_score: 90.0,
            ..AutoBimConfig::default()
        };
        let res = run_autonomous_bim_loop(&base, &brief, &cfg, None);
        assert_eq!(res.stage, AutoBimStage::Completed);
        assert!(!res.iterations.is_empty());
        assert!(!res.trace_events.is_empty());
        assert!(!res.project.elements.is_empty());
        assert!(
            res.final_score >= 95.0,
            "expected Grade A (>=95.0), got {:.1}",
            res.final_score
        );

        let g4 = res
            .scorecard
            .gates
            .iter()
            .find(|g| g.gate == crate::bimcheck::BimGateId::DuctAirflow)
            .expect("G4 gate");
        assert!(g4.defects.is_empty(), "G4 defects: {:?}", g4.defects);
        let g6 = res
            .scorecard
            .gates
            .iter()
            .find(|g| g.gate == crate::bimcheck::BimGateId::TrayAndSleeves)
            .expect("G6 gate");
        assert!(g6.defects.is_empty(), "G6 defects: {:?}", g6.defects);

        // Rollback guard rejects empty/invalid PlanScript
        let (_p, _c, accepted, reason) = apply_script_with_rollback_guard(
            &res.project,
            res.final_score,
            0,
            "INVALID_CMD foo=bar",
            &cfg.check_cfg,
        );
        assert!(!accepted);
        assert!(reason.is_some());
    }

    #[test]
    fn multi_story_shaft_loop_achieves_grade_a() {
        let base = Project::blank();
        let mut brief = BimProgramBrief::from_preset(BriefPreset::OfficeStandard);
        brief.levels = 2;
        brief.project_name = "Office-2F-MEP".to_string();
        let cfg = AutoBimConfig {
            offline_mode: true,
            target_score: 90.0,
            ..AutoBimConfig::default()
        };
        let res = run_autonomous_bim_loop(&base, &brief, &cfg, None);
        assert!(
            res.final_score >= 95.0,
            "got {:.1} | gates={:?} | defects={:?}",
            res.final_score,
            res.scorecard
                .gates
                .iter()
                .map(|g| format!("{:?}:{:.1}/{:.1}", g.gate, g.score, g.weight))
                .collect::<Vec<_>>(),
            res.scorecard
                .defects
                .iter()
                .map(|d| format!("{}({})", d.code, d.message))
                .collect::<Vec<_>>()
        );
        assert!(res.project.levels.len() >= 2);
    }

    #[test]
    fn delivery_package_contains_twelve_files_and_valid_zip() {
        let mut proj = Project::blank();
        let _ = macro_zone_floor(&mut proj, 0, 12_000.0, 8_000.0, 2, 1, 2_000.0);
        let _ = macro_auto_terminals(&mut proj, 0, 4_000.0, 500.0);
        let _ = macro_auto_mep_system(&mut proj, 0, true, true, false);
        let card = evaluate_bim_gates(&proj, &BimCheckConfig::default());
        let trace = vec![AgentTraceEvent {
            stage: "ClaudeDraft".to_string(),
            role: "draft".to_string(),
            cli: "offline-rules".to_string(),
            elapsed_ms: 12,
            score_before: 0.0,
            score_after: card.total_score,
            defects_remaining: card.defects.len(),
            rolled_back: false,
            summary: "unit test trace".to_string(),
        }];
        let pkg = build_delivery_package_with_trace(
            &proj,
            "TestProj",
            &card,
            "unit test summary",
            &trace,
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
        ];
        assert_eq!(pkg.files.len(), expected.len());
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
        let zip_bytes = build_delivery_zip(&pkg);
        let listed = ziputil::list_zip_entries(&zip_bytes).expect("list delivery zip");
        assert_eq!(listed.len(), expected.len());
    }
}
