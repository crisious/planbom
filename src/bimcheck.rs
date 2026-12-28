//! Deterministic 7-gate BIM quality verification and 0-100 scorecard engine.
//!
//! Pure Rust, compatible with both desktop and `wasm32` targets (no `std::fs`).
//! All UI and report strings stick to NanumGothic-safe characters (Korean, ASCII
//! alphanumerics, and basic ASCII symbols `% + - / ( ) [ ] . , : = < > _`).

use crate::airflow;
use crate::clash::{self, Group as ClashGroup, Who};
use crate::kestimate;
use crate::mepeng;
use crate::model::{seg_dist, Kind, Project, P2};
use crate::openbim;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

/// Seven deterministic BIM quality gates (weights sum to exactly 100.0).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum BimGateId {
    ArchSpace,
    MepConnectivity,
    ClashClearance,
    DuctAirflow,
    HydronicPiping,
    TrayAndSleeves,
    OpenBimAndBudget,
}

impl BimGateId {
    pub const ALL: [BimGateId; 7] = [
        BimGateId::ArchSpace,
        BimGateId::MepConnectivity,
        BimGateId::ClashClearance,
        BimGateId::DuctAirflow,
        BimGateId::HydronicPiping,
        BimGateId::TrayAndSleeves,
        BimGateId::OpenBimAndBudget,
    ];

    pub fn code(self) -> &'static str {
        match self {
            BimGateId::ArchSpace => "G1_ARCH",
            BimGateId::MepConnectivity => "G2_CONN",
            BimGateId::ClashClearance => "G3_CLASH",
            BimGateId::DuctAirflow => "G4_DUCT",
            BimGateId::HydronicPiping => "G5_PIPE",
            BimGateId::TrayAndSleeves => "G6_TRAY_BWO",
            BimGateId::OpenBimAndBudget => "G7_IFC_COST",
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            BimGateId::ArchSpace => "건축 공간 및 개구부 정합성",
            BimGateId::MepConnectivity => "MEP 연결성",
            BimGateId::ClashClearance => "3D 간섭 및 클리어런스",
            BimGateId::DuctAirflow => "덕트 풍량 및 유속",
            BimGateId::HydronicPiping => "수배관 수리 계산(Hazen-Williams)",
            BimGateId::TrayAndSleeves => "케이블 트레이 및 BWO 슬리브",
            BimGateId::OpenBimAndBudget => "IFC4 왕복 무결성 및 원가 예산",
        }
    }

    pub fn weight(self) -> f32 {
        match self {
            BimGateId::ArchSpace => 15.0,
            BimGateId::MepConnectivity => 15.0,
            BimGateId::ClashClearance => 20.0,
            BimGateId::DuctAirflow => 15.0,
            BimGateId::HydronicPiping => 10.0,
            BimGateId::TrayAndSleeves => 10.0,
            BimGateId::OpenBimAndBudget => 15.0,
        }
    }
}

/// Severity of a detected BIM defect.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum DefectSeverity {
    Info,
    Warning,
    Critical,
}

impl DefectSeverity {
    pub fn label(self) -> &'static str {
        match self {
            DefectSeverity::Info => "INFO",
            DefectSeverity::Warning => "WARN",
            DefectSeverity::Critical => "CRITICAL",
        }
    }
}

/// Single machine-readable BIM defect record.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct BimDefect {
    pub gate: BimGateId,
    pub code: String,
    pub severity: DefectSeverity,
    pub element_ids: Vec<u64>,
    pub level: usize,
    pub position_mm: Option<[f32; 2]>,
    pub measured: String,
    pub threshold: String,
    pub message: String,
    pub suggested_planscript: Option<String>,
}

/// Evaluation result for one quality gate.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct GateScore {
    pub gate: BimGateId,
    pub title: String,
    pub weight: f32,
    pub score: f32,
    pub passed: bool,
    pub summary: String,
    pub defects: Vec<BimDefect>,
}

/// Threshold configuration for the 7 BIM quality gates.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct BimCheckConfig {
    pub duct_max_velocity_ms: f64,
    pub duct_max_friction_pa_m: f64,
    pub pipe_max_velocity_ms: f32,
    pub pipe_max_friction_pa_m: f32,
    pub tray_max_fill_pct: f32,
    pub tray_max_vdrop_pct: f32,
    pub clash_tolerance_mm: f32,
    pub min_clearance_mm: f32,
    pub bwo_margin_mm: f32,
    pub target_budget_krw: Option<f64>,
    pub max_budget_delta_pct: f64,
    pub min_pass_score: f32,
}

impl Default for BimCheckConfig {
    fn default() -> Self {
        Self {
            duct_max_velocity_ms: 8.0,
            duct_max_friction_pa_m: 1.5,
            pipe_max_velocity_ms: 1.8,
            pipe_max_friction_pa_m: 350.0,
            tray_max_fill_pct: 60.0,
            tray_max_vdrop_pct: 5.0,
            clash_tolerance_mm: 5.0,
            min_clearance_mm: 50.0,
            bwo_margin_mm: 50.0,
            target_budget_krw: None,
            max_budget_delta_pct: 10.0,
            min_pass_score: 90.0,
        }
    }
}

/// Aggregated 0-100 BIM quality scorecard.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct BimScorecard {
    pub total_score: f32,
    pub grade: String,
    pub all_passed: bool,
    pub gates: Vec<GateScore>,
    pub defects: Vec<BimDefect>,
    pub repair_planscript_hints: Vec<String>,
}

fn grade_for(score: f32) -> String {
    if score >= 95.0 {
        "A".to_string()
    } else if score >= 85.0 {
        "B".to_string()
    } else if score >= 75.0 {
        "C".to_string()
    } else if score >= 60.0 {
        "D".to_string()
    } else {
        "F".to_string()
    }
}

fn make_gate(gate: BimGateId, defects: Vec<BimDefect>, penalty: f32, summary: String) -> GateScore {
    let weight = gate.weight();
    let score = (weight - penalty.max(0.0)).clamp(0.0, weight);
    let has_critical = defects.iter().any(|d| d.severity == DefectSeverity::Critical);
    let passed = !has_critical && score >= weight * 0.7;
    GateScore {
        gate,
        title: gate.title().to_string(),
        weight,
        score,
        passed,
        summary,
        defects,
    }
}

/// Evaluate all 7 deterministic BIM quality gates against `proj`.
pub fn evaluate_bim_gates(proj: &Project, cfg: &BimCheckConfig) -> BimScorecard {
    evaluate_bim_gates_with_obstacles(proj, cfg, &[])
}

/// Evaluate all 7 deterministic BIM quality gates against `proj` and optional
/// external reference obstacles (e.g. linked NWD/IFC AABBs `[min, max]` in mm).
pub fn evaluate_bim_gates_with_obstacles(
    proj: &Project,
    cfg: &BimCheckConfig,
    ref_obstacles: &[([f32; 3], [f32; 3])],
) -> BimScorecard {
    let gates = vec![
        eval_gate1_arch(proj),
        eval_gate2_connectivity(proj),
        eval_gate3_clash_with_obstacles(proj, cfg, ref_obstacles),
        eval_gate4_duct(proj, cfg),
        eval_gate5_hydronics(proj, cfg),
        eval_gate6_tray_bwo(proj, cfg),
        eval_gate7_openbim_budget(proj, cfg),
    ];

    let total_score: f32 = gates.iter().map(|g| g.score).sum::<f32>().clamp(0.0, 100.0);
    let mut defects: Vec<BimDefect> = gates.iter().flat_map(|g| g.defects.iter().cloned()).collect();
    // Sort highest severity first, then by gate code.
    defects.sort_by(|a, b| {
        b.severity
            .cmp(&a.severity)
            .then_with(|| a.gate.code().cmp(b.gate.code()))
            .then_with(|| a.code.cmp(&b.code))
    });

    let mut seen_hints: BTreeSet<String> = BTreeSet::new();
    let mut repair_planscript_hints: Vec<String> = Vec::new();
    for d in &defects {
        if let Some(hint) = &d.suggested_planscript {
            let trimmed = hint.trim();
            if !trimmed.is_empty() && seen_hints.insert(trimmed.to_string()) {
                repair_planscript_hints.push(trimmed.to_string());
            }
        }
    }

    let all_passed = total_score >= cfg.min_pass_score && gates.iter().all(|g| g.passed);

    BimScorecard {
        total_score,
        grade: grade_for(total_score),
        all_passed,
        gates,
        defects,
        repair_planscript_hints,
    }
}

// ---------------------------------------------------------------------------
// Gate 1: Architecture Space & Opening Integrity
// ---------------------------------------------------------------------------

fn eval_gate1_arch(proj: &Project) -> GateScore {
    let mut defects = Vec::new();
    let mut penalty = 0.0f32;
    let mut walls: Vec<(u64, usize, P2, P2)> = Vec::new();
    let mut openings: Vec<(u64, usize, P2, &str)> = Vec::new();

    for e in &proj.elements {
        match &e.kind {
            Kind::Wall { a, b, .. } => {
                if a.dist(*b) < 10.0 {
                    penalty += 3.0;
                    defects.push(BimDefect {
                        gate: BimGateId::ArchSpace,
                        code: "ARCH_ZERO_WALL".into(),
                        severity: DefectSeverity::Critical,
                        element_ids: vec![e.id],
                        level: e.level,
                        position_mm: Some([a.x, a.y]),
                        measured: format!("{:.1}mm", a.dist(*b)),
                        threshold: ">= 10.0mm".into(),
                        message: format!("벽체 #{} 길이가 0에 가깝습니다.", e.id),
                        suggested_planscript: Some(format!("DELETE id={}", e.id)),
                    });
                } else {
                    walls.push((e.id, e.level, *a, *b));
                }
            }
            Kind::Door { host, d, .. } => {
                if let Some(p) = proj.get(*host).and_then(|w| w.ends()).map(|(a, b)| {
                    let len = a.dist(b).max(1.0);
                    let u = (*d / len).clamp(0.0, 1.0);
                    a + (b - a) * u
                }) {
                    openings.push((e.id, e.level, p, "문"));
                }
            }
            Kind::Window { host, d, .. } => {
                if let Some(p) = proj.get(*host).and_then(|w| w.ends()).map(|(a, b)| {
                    let len = a.dist(b).max(1.0);
                    let u = (*d / len).clamp(0.0, 1.0);
                    a + (b - a) * u
                }) {
                    openings.push((e.id, e.level, p, "창"));
                }
            }
            _ => {}
        }
    }

    // Duplicate walls (same level and matching endpoints within 20mm).
    for i in 0..walls.len() {
        for j in (i + 1)..walls.len() {
            let (id_a, lvl_a, aa, ab) = walls[i];
            let (id_b, lvl_b, ba, bb) = walls[j];
            if lvl_a != lvl_b {
                continue;
            }
            let same_dir = aa.dist(ba) < 20.0 && ab.dist(bb) < 20.0;
            let rev_dir = aa.dist(bb) < 20.0 && ab.dist(ba) < 20.0;
            if same_dir || rev_dir {
                penalty += 2.5;
                defects.push(BimDefect {
                    gate: BimGateId::ArchSpace,
                    code: "ARCH_DUP_WALL".into(),
                    severity: DefectSeverity::Warning,
                    element_ids: vec![id_a, id_b],
                    level: lvl_a,
                    position_mm: Some([(aa.x + ab.x) * 0.5, (aa.y + ab.y) * 0.5]),
                    measured: "duplicate".into(),
                    threshold: "0 duplicates".into(),
                    message: format!("벽체 #{}와 #{}가 중복 배치되었습니다.", id_a, id_b),
                    suggested_planscript: Some(format!("DELETE id={}", id_b)),
                });
            }
        }
    }

    // Orphan doors / windows (not attached to any wall on the same level within 250mm).
    for (oid, olvl, op, label) in openings {
        let attached = walls
            .iter()
            .any(|(_, wlvl, wa, wb)| *wlvl == olvl && seg_dist(op, *wa, *wb) <= 250.0);
        if !attached {
            penalty += 3.5;
            defects.push(BimDefect {
                gate: BimGateId::ArchSpace,
                code: "ARCH_ORPHAN_OPENING".into(),
                severity: DefectSeverity::Critical,
                element_ids: vec![oid],
                level: olvl,
                position_mm: Some([op.x, op.y]),
                measured: "> 250mm".into(),
                threshold: "<= 250mm".into(),
                message: format!("{} #{}가 인접 벽체에 부착되지 않았습니다.", label, oid),
                suggested_planscript: Some(format!("DELETE id={}", oid)),
            });
        }
    }

    let summary = if defects.is_empty() {
        format!("벽체 {}건 검사 완료, 결함 0건", walls.len())
    } else {
        format!("벽체 {}건 중 결함 {}건 발견", walls.len(), defects.len())
    };
    make_gate(BimGateId::ArchSpace, defects, penalty, summary)
}

// ---------------------------------------------------------------------------
// Gate 2: MEP Connectivity
// ---------------------------------------------------------------------------

fn eval_gate2_connectivity(proj: &Project) -> GateScore {
    let mut defects = Vec::new();
    let mut penalty = 0.0f32;

    let mut runs: Vec<(u64, usize, P2, P2, &'static str)> = Vec::new();
    let mut anchors: Vec<(usize, P2, f32)> = Vec::new();

    for e in &proj.elements {
        match &e.kind {
            Kind::Duct { a, b, .. } if a.dist(*b) >= 1.0 => {
                runs.push((e.id, e.level, *a, *b, "덕트"));
            }
            Kind::Pipe { a, b, .. } if a.dist(*b) >= 1.0 => {
                runs.push((e.id, e.level, *a, *b, "배관"));
            }
            Kind::Tray { a, b, .. } if a.dist(*b) >= 1.0 => {
                runs.push((e.id, e.level, *a, *b, "트레이"));
            }
            Kind::Equip { p, w, d, .. } | Kind::Panel { p, w, d, .. } => {
                anchors.push((e.level, *p, w.max(*d) * 0.6 + 150.0));
            }
            Kind::Terminal { p, size, .. } => {
                anchors.push((e.level, *p, size * 0.8 + 150.0));
            }
            Kind::Sprinkler { p, .. } => {
                anchors.push((e.level, *p, 250.0));
            }
            _ => {}
        }
    }

    let mut open_ends = 0usize;
    for (i, &(id, lvl, a, b, label)) in runs.iter().enumerate() {
        let mut connected_a = false;
        let mut connected_b = false;

        for (j, &(_, olvl, oa, ob, _)) in runs.iter().enumerate() {
            if i == j || olvl != lvl {
                continue;
            }
            if seg_dist(a, oa, ob) <= 150.0 {
                connected_a = true;
            }
            if seg_dist(b, oa, ob) <= 150.0 {
                connected_b = true;
            }
            if connected_a && connected_b {
                break;
            }
        }

        if !connected_a || !connected_b {
            for &(alvl, ap, tol) in &anchors {
                if alvl != lvl {
                    continue;
                }
                if a.dist(ap) <= tol {
                    connected_a = true;
                }
                if b.dist(ap) <= tol {
                    connected_b = true;
                }
                if connected_a && connected_b {
                    break;
                }
            }
        }

        if !connected_a && !connected_b {
            open_ends += 2;
            penalty += 2.0;
            defects.push(BimDefect {
                gate: BimGateId::MepConnectivity,
                code: "MEP_ISOLATED_RUN".into(),
                severity: DefectSeverity::Warning,
                element_ids: vec![id],
                level: lvl,
                position_mm: Some([a.x, a.y]),
                measured: "2 open ends".into(),
                threshold: "0 open ends".into(),
                message: format!("{} #{}가 양단 모두 미연결(고립) 상태입니다.", label, id),
                suggested_planscript: None,
            });
        } else if !connected_a || !connected_b {
            open_ends += 1;
            penalty += 0.5;
            let p = if !connected_a { a } else { b };
            defects.push(BimDefect {
                gate: BimGateId::MepConnectivity,
                code: "MEP_OPEN_END".into(),
                severity: DefectSeverity::Info,
                element_ids: vec![id],
                level: lvl,
                position_mm: Some([p.x, p.y]),
                measured: "1 open end".into(),
                threshold: "0 open ends".into(),
                message: format!("{} #{}의 한쪽 끝단이 미연결 상태입니다.", label, id),
                suggested_planscript: None,
            });
        }
    }

    let summary = format!("MEP 선형 {}건 중 미연결 단부 {}개", runs.len(), open_ends);
    make_gate(BimGateId::MepConnectivity, defects, penalty, summary)
}

// ---------------------------------------------------------------------------
// Gate 3: 3D Clash & Clearance
// ---------------------------------------------------------------------------

fn eval_gate3_clash_with_obstacles(
    proj: &Project,
    cfg: &BimCheckConfig,
    ref_obstacles: &[([f32; 3], [f32; 3])],
) -> GateScore {
    let mut defects = Vec::new();
    let mut penalty = 0.0f32;
    let skip = BTreeSet::new();
    let own = clash::own_solids(proj, &skip);

    let mut group_a = BTreeSet::new();
    group_a.insert(ClashGroup::Duct);
    group_a.insert(ClashGroup::Pipe);
    group_a.insert(ClashGroup::Tray);

    let mut group_b = group_a.clone();
    group_b.insert(ClashGroup::Column);

    let (clashes, total) = clash::find(&own, &[], &group_a, &group_b, cfg.clash_tolerance_mm);

    for c in clashes.iter().take(20) {
        let mut ids = Vec::new();
        if let Who::Own(id) = c.a {
            ids.push(id);
        }
        if let Who::Own(id) = c.b {
            ids.push(id);
        }
        let mid = c.middle();
        penalty += 5.0;
        let is_mep_pair = matches!(
            (c.groups.0, c.groups.1),
            (
                ClashGroup::Duct | ClashGroup::Pipe | ClashGroup::Tray,
                ClashGroup::Duct | ClashGroup::Pipe | ClashGroup::Tray
            )
        );
        let hint = if is_mep_pair {
            format!("CROSSING clearance={:.0}", cfg.min_clearance_mm.max(50.0))
        } else if let Some(&move_id) = ids.first() {
            format!("MOVE id={} dx=0 dy=300", move_id)
        } else {
            "CROSSING clearance=50".to_string()
        };

        defects.push(BimDefect {
            gate: BimGateId::ClashClearance,
            code: "CLASH_HARD_3D".into(),
            severity: DefectSeverity::Critical,
            element_ids: ids,
            level: c.level,
            position_mm: Some([mid[0], mid[1]]),
            measured: format!("{:.1}mm", c.depth),
            threshold: format!("<= {:.1}mm", cfg.clash_tolerance_mm),
            message: format!(
                "{} vs {} 3D 간섭 발생 (침투 깊이 {:.1}mm)",
                c.groups.0.name(),
                c.groups.1.name(),
                c.depth
            ),
            suggested_planscript: Some(hint),
        });
    }

    // Check against external linked NWD/IFC reference obstacles (AABB [min, max] in mm)
    let mut linked_clashes = 0usize;
    let tol = cfg.clash_tolerance_mm.max(0.0);
    if !ref_obstacles.is_empty() {
        for e in &proj.elements {
            let Some((a, b, hw, hz, z_mid, label)) = (match &e.kind {
                Kind::Duct { a, b, w, h, z, .. } => Some((*a, *b, w * 0.5, h * 0.5, *z, "덕트")),
                Kind::Pipe { a, b, dia, z, .. } => Some((*a, *b, dia * 0.5, dia * 0.5, *z, "배관")),
                Kind::Tray { a, b, w, h, z } => Some((*a, *b, w * 0.5, h * 0.5, *z, "트레이")),
                _ => None,
            }) else {
                continue;
            };
            let mn_x = a.x.min(b.x) - hw;
            let mx_x = a.x.max(b.x) + hw;
            let mn_y = a.y.min(b.y) - hw;
            let mx_y = a.y.max(b.y) + hw;
            let mn_z = z_mid - hz;
            let mx_z = z_mid + hz;
            for (ob_idx, (omin, omax)) in ref_obstacles.iter().enumerate() {
                let ox0 = omin[0].min(omax[0]) + tol;
                let ox1 = omin[0].max(omax[0]) - tol;
                let oy0 = omin[1].min(omax[1]) + tol;
                let oy1 = omin[1].max(omax[1]) - tol;
                let oz0 = omin[2].min(omax[2]) + tol;
                let oz1 = omin[2].max(omax[2]) - tol;
                if mx_x >= ox0 && mn_x <= ox1 && mx_y >= oy0 && mn_y <= oy1 && mx_z >= oz0 && mn_z <= oz1 {
                    linked_clashes += 1;
                    if linked_clashes <= 20 {
                        penalty += 5.0;
                        let mid_x = (a.x + b.x) * 0.5;
                        let mid_y = (a.y + b.y) * 0.5;
                        defects.push(BimDefect {
                            gate: BimGateId::ClashClearance,
                            code: "REF_CLASH".into(),
                            severity: DefectSeverity::Critical,
                            element_ids: vec![e.id],
                            level: e.level,
                            position_mm: Some([mid_x, mid_y]),
                            measured: format!("ref_obstacle#{}", ob_idx),
                            threshold: "0 linked clashes".into(),
                            message: format!(
                                "링크 NWD/IFC 장애물 #{}와 {} #{} 간섭 발생",
                                ob_idx, label, e.id
                            ),
                            suggested_planscript: Some(format!(
                                "TIE_IN / CROSSING / MOVE id={} dx=0 dy=300",
                                e.id
                            )),
                        });
                    }
                }
            }
        }
    }

    let summary = if total == 0 && linked_clashes == 0 {
        "3D 간섭 0건 (내부 0 / 링크 0, 통과)".to_string()
    } else {
        format!(
            "3D 간섭 내부 {}건 / 링크 {}건 발견 (상위 {}건 기록)",
            total,
            linked_clashes,
            defects.len()
        )
    };
    make_gate(BimGateId::ClashClearance, defects, penalty, summary)
}

// ---------------------------------------------------------------------------
// Gate 4: Duct Airflow & Velocity
// ---------------------------------------------------------------------------

fn eval_gate4_duct(proj: &Project, cfg: &BimCheckConfig) -> GateScore {
    let lim = airflow::Limits {
        v_max: cfg.duct_max_velocity_ms,
        r_max: cfg.duct_max_friction_pa_m,
        ..airflow::Limits::default()
    };
    let res = airflow::compute(proj, &lim);
    let mut defects = Vec::new();
    let mut penalty = 0.0f32;
    let mut over_count = 0usize;

    for d in &res.ducts {
        match d.state {
            airflow::State::Fast | airflow::State::Lossy => {
                over_count += 1;
                penalty += 3.0;
                defects.push(BimDefect {
                    gate: BimGateId::DuctAirflow,
                    code: "DUCT_OVER_LIMIT".into(),
                    severity: DefectSeverity::Warning,
                    element_ids: vec![d.id],
                    level: d.level,
                    position_mm: Some([(d.ends.0.x + d.ends.1.x) * 0.5, (d.ends.0.y + d.ends.1.y) * 0.5]),
                    measured: format!("v={:.2}m/s r={:.2}Pa/m", d.v, d.r),
                    threshold: format!("v<={:.1}m/s r<={:.1}Pa/m", cfg.duct_max_velocity_ms, cfg.duct_max_friction_pa_m),
                    message: format!("덕트 #{} 유속/마찰 기준 초과 ({})", d.id, d.state.name()),
                    suggested_planscript: Some("AUTOSIZE DUCT".to_string()),
                });
            }
            _ => {}
        }
    }

    let esp = airflow::analyze_duct_esp_and_nc(proj);
    let summary = format!(
        "덕트 {}건 검토 완료, 초과 {}건 (ESP {:.1}Pa, 최대 NC {:.1})",
        res.ducts.len(),
        over_count,
        esp.required_esp_pa,
        esp.peak_nc
    );
    make_gate(BimGateId::DuctAirflow, defects, penalty, summary)
}

// ---------------------------------------------------------------------------
// Gate 5: Hydronic Piping (Hazen-Williams)
// ---------------------------------------------------------------------------

fn eval_gate5_hydronics(proj: &Project, cfg: &BimCheckConfig) -> GateScore {
    let hcfg = mepeng::HydronicConfig {
        max_velocity_ms: cfg.pipe_max_velocity_ms,
        max_friction_pa_m: cfg.pipe_max_friction_pa_m,
        ..mepeng::HydronicConfig::default()
    };
    let report = mepeng::analyze_hydronics(proj, &hcfg);
    let mut defects = Vec::new();
    let mut penalty = 0.0f32;

    for row in &report.rows {
        if row.status == mepeng::CheckStatus::Over {
            penalty += 2.5;
            defects.push(BimDefect {
                gate: BimGateId::HydronicPiping,
                code: "PIPE_HYDRONIC_OVER".into(),
                severity: DefectSeverity::Warning,
                element_ids: vec![row.id],
                level: row.level,
                position_mm: None,
                measured: format!("v={:.2}m/s p={:.0}Pa/m", row.velocity_ms, row.friction_pa_m),
                threshold: format!("v<={:.1}m/s p<={:.0}Pa/m", cfg.pipe_max_velocity_ms, cfg.pipe_max_friction_pa_m),
                message: format!(
                    "배관 #{} 수리 기준 초과 (권장 관경 DN{:.0})",
                    row.id, row.recommended_dn
                ),
                suggested_planscript: Some("HYDRONICS".to_string()),
            });
        }
    }

    // Drain/sanitary slope check (do not penalize pressurized piping)
    for e in &proj.elements {
        if let Kind::Pipe { a, b, sys: crate::model::PipeSys::Sanitary, .. } = &e.kind {
            if a.dist(*b) >= 500.0 && !e.note.to_ascii_uppercase().contains("SLOPE") {
                defects.push(BimDefect {
                    gate: BimGateId::HydronicPiping,
                    code: "PIPE_DRAIN_SLOPE_UNSPEC".into(),
                    severity: DefectSeverity::Info,
                    element_ids: vec![e.id],
                    level: e.level,
                    position_mm: Some([(a.x + b.x) * 0.5, (a.y + b.y) * 0.5]),
                    measured: "unspecified".into(),
                    threshold: "1/100 - 1/50".into(),
                    message: format!("오수/배수 배관 #{} 구배(1/100~1/50) 표기가 없습니다.", e.id),
                    suggested_planscript: None,
                });
            }
        }
    }

    let crit = mepeng::analyze_critical_index_runs(proj, &hcfg);
    let summary = format!(
        "배관 {}건 검토 (주의 {} / 초과 {}, 최대 TDH {:.2}mAq, BV/PICV {}개)",
        report.rows.len(),
        report.warn_count,
        report.over_count,
        crit.max_tdh_m,
        crit.balancing_valves.len()
    );
    make_gate(BimGateId::HydronicPiping, defects, penalty, summary)
}

// ---------------------------------------------------------------------------
// Gate 6: Cable Tray Fill Ratio / Voltage Drop & BWO Sleeves
// ---------------------------------------------------------------------------

fn eval_gate6_tray_bwo(proj: &Project, cfg: &BimCheckConfig) -> GateScore {
    let mut defects = Vec::new();
    let mut penalty = 0.0f32;

    let tray_report = mepeng::analyze_cable_trays(proj, &mepeng::TrayConfig::default());
    for row in &tray_report.rows {
        if row.fill_pct > cfg.tray_max_fill_pct {
            penalty += 3.0;
            defects.push(BimDefect {
                gate: BimGateId::TrayAndSleeves,
                code: "TRAY_OVERFILL".into(),
                severity: DefectSeverity::Critical,
                element_ids: vec![row.id],
                level: row.level,
                position_mm: None,
                measured: format!("{:.1}%", row.fill_pct),
                threshold: format!("<= {:.1}%", cfg.tray_max_fill_pct),
                message: format!(
                    "케이블 트레이 #{} 충전율 초과 (권장 폭 {:.0}mm)",
                    row.id, row.recommended_width_mm
                ),
                suggested_planscript: Some("TRAYCHECK".to_string()),
            });
        }
        if row.voltage_drop_pct > cfg.tray_max_vdrop_pct {
            penalty += 2.0;
            defects.push(BimDefect {
                gate: BimGateId::TrayAndSleeves,
                code: "TRAY_VDROP_OVER".into(),
                severity: DefectSeverity::Warning,
                element_ids: vec![row.id],
                level: row.level,
                position_mm: None,
                measured: format!("{:.2}%", row.voltage_drop_pct),
                threshold: format!("<= {:.2}%", cfg.tray_max_vdrop_pct),
                message: format!("케이블 트레이 #{} 전압강하 기준 초과", row.id),
                suggested_planscript: Some("TRAYCHECK".to_string()),
            });
        }
    }

    let openings = mepeng::detect_bwo_openings(proj, cfg.bwo_margin_mm);
    let existing_bwo: Vec<(usize, P2)> = proj
        .elements
        .iter()
        .filter_map(|e| match &e.kind {
            Kind::Text { p, s, .. } if s.contains("BWO") => Some((e.level, *p)),
            _ => None,
        })
        .collect();

    let mut missing_bwo = 0usize;
    for op in &openings {
        let covered = existing_bwo
            .iter()
            .any(|(lvl, p)| *lvl == op.level && p.dist(op.center) <= 250.0);
        if !covered {
            missing_bwo += 1;
            penalty += 2.0;
            defects.push(BimDefect {
                gate: BimGateId::TrayAndSleeves,
                code: "BWO_MISSING_SLEEVE".into(),
                severity: DefectSeverity::Warning,
                element_ids: vec![op.wall_id, op.service_id],
                level: op.level,
                position_mm: Some([op.center.x, op.center.y]),
                measured: "missing".into(),
                threshold: "0 missing".into(),
                message: format!("벽체 #{} 관통 설비 #{}의 BWO 슬리브 누락 ({})", op.wall_id, op.service_id, op.label),
                suggested_planscript: Some(format!("AUTO_SLEEVES margin={:.0}", cfg.bwo_margin_mm)),
            });
        }
    }

    let summary = format!(
        "트레이 {}건 (과충전 {}), BWO 누락 {}건",
        tray_report.rows.len(),
        tray_report.over_count,
        missing_bwo
    );
    make_gate(BimGateId::TrayAndSleeves, defects, penalty, summary)
}

// ---------------------------------------------------------------------------
// Gate 7: OpenBIM IFC4 Round-Trip Integrity & Korean Estimate Budget
// ---------------------------------------------------------------------------

fn count_ifc_exportable(proj: &Project) -> BTreeMap<&'static str, usize> {
    let mut map = BTreeMap::new();
    for e in &proj.elements {
        let key = match &e.kind {
            Kind::Wall { .. } => "Wall",
            Kind::Column { .. } => "Column",
            Kind::Door { .. } => "Door",
            Kind::Window { .. } => "Window",
            Kind::Duct { .. } => "Duct",
            Kind::Pipe { .. } => "Pipe",
            Kind::Tray { .. } => "Tray",
            Kind::Terminal { .. } => "Terminal",
            Kind::Equip { .. } => "Equip",
            Kind::Light { .. } => "Light",
            Kind::Panel { .. } => "Panel",
            Kind::Sprinkler { .. } => "Sprinkler",
            _ => continue,
        };
        *map.entry(key).or_insert(0) += 1;
    }
    map
}

fn eval_gate7_openbim_budget(proj: &Project, cfg: &BimCheckConfig) -> GateScore {
    let mut defects = Vec::new();
    let mut penalty = 0.0f32;

    let src_counts = count_ifc_exportable(proj);
    let src_total: usize = src_counts.values().sum();
    let mut rt_total = 0usize;

    if src_total > 0 {
        let ifc_text = openbim::export_ifc4(proj, "BIMCheck");
        match openbim::import_ifc(&ifc_text) {
            Ok(imported) => {
                let dst_counts = count_ifc_exportable(&imported);
                rt_total = dst_counts.values().sum();
                if rt_total != src_total {
                    penalty += 6.0;
                    defects.push(BimDefect {
                        gate: BimGateId::OpenBimAndBudget,
                        code: "IFC_ROUNDTRIP_COUNT".into(),
                        severity: DefectSeverity::Warning,
                        element_ids: vec![],
                        level: 0,
                        position_mm: None,
                        measured: format!("{} elements", rt_total),
                        threshold: format!("{} elements", src_total),
                        message: format!(
                            "IFC4 왕복 변환 후 요소 수 불일치 ({} -> {})",
                            src_total, rt_total
                        ),
                        suggested_planscript: None,
                    });
                }
            }
            Err(err) => {
                penalty += 10.0;
                defects.push(BimDefect {
                    gate: BimGateId::OpenBimAndBudget,
                    code: "IFC_ROUNDTRIP_ERR".into(),
                    severity: DefectSeverity::Critical,
                    element_ids: vec![],
                    level: 0,
                    position_mm: None,
                    measured: "error".into(),
                    threshold: "valid IFC4".into(),
                    message: format!("IFC4 왕복 파싱 실패: {}", err),
                    suggested_planscript: None,
                });
            }
        }
    }

    let est = kestimate::compute_korean_estimate(proj, &kestimate::EstimateConfig::default());
    let grand_total = est.summary.grand_total;
    if let Some(budget) = cfg.target_budget_krw {
        if budget > 0.0 {
            let delta_pct = ((grand_total - budget) / budget) * 100.0;
            if delta_pct > cfg.max_budget_delta_pct {
                penalty += 8.0;
                defects.push(BimDefect {
                    gate: BimGateId::OpenBimAndBudget,
                    code: "BUDGET_EXCEEDED".into(),
                    severity: DefectSeverity::Critical,
                    element_ids: vec![],
                    level: 0,
                    position_mm: None,
                    measured: format!("{:.0} KRW (+{:.1}%)", grand_total, delta_pct),
                    threshold: format!("<= {:.0} KRW (+{:.1}%)", budget, cfg.max_budget_delta_pct),
                    message: format!(
                        "예상 공사비가 목표 예산 대비 {:.1}% 초과되었습니다.",
                        delta_pct
                    ),
                    suggested_planscript: None,
                });
            }
        }
    }

    let summary = format!(
        "IFC4 왕복 {}/{}, 총 공사비 {:.0}원",
        rt_total, src_total, grand_total
    );
    make_gate(BimGateId::OpenBimAndBudget, defects, penalty, summary)
}

// ---------------------------------------------------------------------------
// Serialization & Repair Digest / Markdown Report
// ---------------------------------------------------------------------------

/// Serialize scorecard to pretty-printed JSON.
pub fn scorecard_to_json(card: &BimScorecard) -> String {
    serde_json::to_string_pretty(card).unwrap_or_else(|_| "{}".to_string())
}

/// Produce a compact digest of defects and PlanScript repair hints for CLI repair loops.
pub fn defect_digest_for_repair(card: &BimScorecard, max_items: usize) -> String {
    let mut out = String::new();
    let _ = writeln!(
        out,
        "Score: {:.1}/100 (Grade {}), Passed: {}, Total Defects: {}",
        card.total_score,
        card.grade,
        card.all_passed,
        card.defects.len()
    );
    for (i, d) in card.defects.iter().take(max_items).enumerate() {
        let _ = writeln!(
            out,
            "{}. [{}][{}] {} (ids={:?}, measured={}, threshold={})",
            i + 1,
            d.severity.label(),
            d.gate.code(),
            d.message,
            d.element_ids,
            d.measured,
            d.threshold
        );
        if let Some(hint) = &d.suggested_planscript {
            let _ = writeln!(out, "   suggested_planscript: {}", hint);
        }
    }
    out
}

/// Render a human-readable Markdown verification report (`bim-verification-report.md`).
pub fn format_verification_report_md(project_name: &str, card: &BimScorecard) -> String {
    let mut md = String::new();
    let _ = writeln!(md, "# BIM 품질 검증 리포트: {}", project_name);
    let _ = writeln!(md);
    let _ = writeln!(
        md,
        "- **총점**: {:.1} / 100.0 (등급: **{}**)",
        card.total_score, card.grade
    );
    let _ = writeln!(
        md,
        "- **판정**: {}",
        if card.all_passed { "PASS" } else { "FAIL" }
    );
    let _ = writeln!(md, "- **총 결함 수**: {}", card.defects.len());
    let _ = writeln!(md);
    let _ = writeln!(md, "## 7대 게이트 점수표");
    let _ = writeln!(md);
    let _ = writeln!(md, "| 게이트 | 점수 | 가중치 | 통과 | 요약 |");
    let _ = writeln!(md, "| :--- | ---: | ---: | :---: | :--- |");
    for g in &card.gates {
        let _ = writeln!(
            md,
            "| {} | {:.1} | {:.1} | {} | {} |",
            g.title,
            g.score,
            g.weight,
            if g.passed { "PASS" } else { "FAIL" },
            g.summary
        );
    }
    if !card.defects.is_empty() {
        let _ = writeln!(md);
        let _ = writeln!(md, "## 주요 결함 목록");
        let _ = writeln!(md);
        for d in &card.defects {
            let _ = writeln!(
                md,
                "- [{}][{}] {} ({} / 기준: {})",
                d.severity.label(),
                d.gate.code(),
                d.message,
                d.measured,
                d.threshold
            );
        }
    }
    if !card.repair_planscript_hints.is_empty() {
        let _ = writeln!(md);
        let _ = writeln!(md, "## 권장 PlanScript 수정 힌트");
        let _ = writeln!(md);
        for h in &card.repair_planscript_hints {
            let _ = writeln!(md, "- `{}`", h);
        }
    }
    md
}

// ---------------------------------------------------------------------------
// Unit Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{p2, DuctSys, PipeSys, WallType};

    #[test]
    fn gate_weights_sum_to_100() {
        let sum: f32 = BimGateId::ALL.iter().map(|g| g.weight()).sum();
        assert!((sum - 100.0).abs() < 1e-4, "expected 100.0, got {}", sum);
    }

    #[test]
    fn empty_project_scores_high_and_passes() {
        let proj = Project::blank();
        let card = evaluate_bim_gates(&proj, &BimCheckConfig::default());
        assert_eq!(card.gates.len(), 7);
        assert!(card.total_score >= 95.0);
        assert_eq!(card.grade, "A");
        assert!(card.all_passed);
    }

    #[test]
    fn defective_project_loses_points_and_reports_hints() {
        let mut proj = Project::blank();
        // Orphan door (no wall near it)
        proj.add(0, Kind::Door { host: 0, d: 0.0, w: 900.0, h: 2100.0, flip: false });
        // Overfilled cable tray (200x50 = 10000mm2 vs default 12000mm2 cable area -> 120%)
        proj.add(0, Kind::Tray { a: p2(0.0, 0.0), b: p2(4000.0, 0.0), w: 200.0, h: 50.0, z: 2500.0 });
        // Wall crossed by pipe without BWO marker
        proj.add(0, Kind::Wall { a: p2(2000.0, -1000.0), b: p2(2000.0, 1000.0), t: 200.0, h: 3000.0, wt: WallType::Part100 });
        proj.add(0, Kind::Pipe { a: p2(0.0, 0.0), b: p2(4000.0, 0.0), dia: 100.0, z: 2500.0, sys: PipeSys::ColdWater });
        // Duct clashing with pipe
        proj.add(0, Kind::Duct { a: p2(1000.0, -500.0), b: p2(1000.0, 500.0), w: 300.0, h: 200.0, z: 2500.0, sys: DuctSys::Supply });

        let cfg = BimCheckConfig {
            target_budget_krw: Some(1.0), // Force budget exceeded
            ..BimCheckConfig::default()
        };
        let card = evaluate_bim_gates(&proj, &cfg);
        assert!(card.total_score < 90.0);
        assert!(!card.all_passed);
        assert!(!card.defects.is_empty());
        assert!(!card.repair_planscript_hints.is_empty());
    }

    #[test]
    fn scorecard_json_roundtrip_contains_required_fields() {
        let proj = Project::blank();
        let card = evaluate_bim_gates(&proj, &BimCheckConfig::default());
        let json = scorecard_to_json(&card);
        let v: serde_json::Value = serde_json::from_str(&json).expect("valid json");
        assert!(v.get("total_score").is_some());
        assert!(v.get("grade").is_some());
        assert!(v.get("all_passed").is_some());
        assert_eq!(v["gates"].as_array().map(|a| a.len()), Some(7));
    }

    #[test]
    fn digest_and_markdown_report_format_correctly() {
        let mut proj = Project::blank();
        proj.add(
            0,
            Kind::Wall {
                a: p2(0.0, 0.0),
                b: p2(0.0, 0.0),
                t: 200.0,
                h: 3000.0,
                wt: crate::model::WallType::Int200,
            },
        );
        let card = evaluate_bim_gates(&proj, &BimCheckConfig::default());
        let digest = defect_digest_for_repair(&card, 1);
        assert!(digest.contains("suggested_planscript"));
        let md = format_verification_report_md("TestProject", &card);
        assert!(md.contains("TestProject"));
        assert!(md.contains("7대 게이트 점수표"));
    }

    #[test]
    fn ref_obstacles_trigger_ref_clash_and_penalty() {
        let mut proj = Project::blank();
        proj.add(
            0,
            Kind::Duct {
                a: p2(0.0, 0.0),
                b: p2(4000.0, 0.0),
                w: 400.0,
                h: 300.0,
                z: 2800.0,
                sys: DuctSys::Supply,
            },
        );
        let ref_obs = [([1500.0, -300.0, 2600.0], [2500.0, 300.0, 3000.0])];
        let card = evaluate_bim_gates_with_obstacles(&proj, &BimCheckConfig::default(), &ref_obs);
        assert!(card.defects.iter().any(|d| d.code == "REF_CLASH"));
        assert!(!card.all_passed);
        assert!(card.total_score < 100.0);
    }

    #[test]
    fn clean_sized_model_achieves_grade_a() {
        let mut proj = Project::blank();
        let eq = proj.add(
            0,
            Kind::Equip {
                p: p2(0.0, 0.0),
                w: 800.0,
                d: 600.0,
                h: 1000.0,
                rot: 0.0,
                et: crate::model::EquipType::Ahu,
                name: "AHU-1".into(),
            },
        );
        let _ = eq;
        proj.add(
            0,
            Kind::Terminal {
                p: p2(3000.0, 0.0),
                size: 600.0,
                flow: 400.0,
                z: 2800.0,
                sys: DuctSys::Supply,
            },
        );
        proj.add(
            0,
            Kind::Duct {
                a: p2(0.0, 0.0),
                b: p2(3000.0, 0.0),
                w: 600.0,
                h: 400.0,
                z: 2800.0,
                sys: DuctSys::Supply,
            },
        );
        let card = evaluate_bim_gates(&proj, &BimCheckConfig::default());
        assert!(card.total_score >= 95.0, "expected >= 95.0, got {}", card.total_score);
        assert_eq!(card.grade, "A");
        assert!(card.all_passed);
    }
}
