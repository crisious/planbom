//! NFPC 103 sprinkler hydraulic calculation, pipe schedule verification,
//! and Hunter FU / DFU sanitary pipe sizing engine.
//!
//! Pure Rust, compatible with both desktop and `wasm32` targets.

use crate::model::{Kind, PipeSys, Project};
use serde::{Deserialize, Serialize};

/// Hazen-Williams C factor for steel fire-protection piping (NFPC 103).
const FIRE_PIPE_C: f32 = 120.0;
/// Standard sprinkler discharge coefficient K (L/min / bar^0.5).
const STANDARD_HEAD_K: f32 = 80.0;
/// Minimum required discharge pressure at the most remote sprinkler head (MPa).
const MIN_HEAD_PRESSURE_MPA: f32 = 0.1;
/// Minimum required discharge flow at the most remote sprinkler head (L/min).
const MIN_HEAD_FLOW_LPM: f32 = 80.0;
// ---------------------------------------------------------------------------
// 1. NFPC 103 Sprinkler Hydraulics & Pipe Schedule
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SprinklerCheck {
    pub end_pressure_mpa: f32,
    pub end_flow_lpm: f32,
    pub friction_loss_mpa: f32,
    pub static_elevation_mpa: f32,
    pub required_source_mpa: f32,
    /// This one run (given flow, diameter, length) meets 0.1 MPa and 80 L/min at the head.
    /// Not a verdict on the building: see `ProjectNfpc103Report::status`.
    pub meets_head_minimum: bool,
}

/// Verify NFPC 103 hydraulic performance for a single sprinkler branch run
/// using Hazen-Williams (`C = 120.0`) friction loss.
pub fn verify_nfpc103_sprinkler(flow_lpm: f32, inner_d_mm: f32, length_m: f32, source_mpa: f32) -> SprinklerCheck {
    let q = flow_lpm.max(0.0);
    let d = inner_d_mm.max(15.0);
    let l = length_m.max(0.0);

    // Spec formula: P_loss_MPa = 6.05e5 * Q^1.85 * D^-4.87 * C^-1.85 * L * 0.1
    let friction_loss_mpa = if q > 0.0 && l > 0.0 {
        6.05e5 * q.powf(1.85) * d.powf(-4.87) * FIRE_PIPE_C.powf(-1.85) * l * 0.1
    } else {
        0.0
    };

    let end_pressure_mpa = (source_mpa - friction_loss_mpa).max(0.0);
    let head_flow = STANDARD_HEAD_K * (10.0 * end_pressure_mpa).sqrt();
    let end_flow_lpm = head_flow.max(0.0);
    let required_source_mpa = MIN_HEAD_PRESSURE_MPA + friction_loss_mpa;
    let meets_head_minimum =
        q >= MIN_HEAD_FLOW_LPM && end_pressure_mpa >= MIN_HEAD_PRESSURE_MPA && end_flow_lpm >= MIN_HEAD_FLOW_LPM;

    SprinklerCheck {
        end_pressure_mpa,
        end_flow_lpm,
        friction_loss_mpa,
        static_elevation_mpa: 0.0,
        required_source_mpa,
        meets_head_minimum,
    }
}

/// NFPC 103 별표 1 가란, NFTC 103 표 2.5.3.3 (2026-07-01).
/// Closed heads only. Not paired ceiling installations or special hazards.
/// DN100 at 100 heads additionally requires hydraulic velocity verification.
const HEAD_TABLE: [(f32, usize); 10] = [
    (25., 2),
    (32., 3),
    (40., 5),
    (50., 10),
    (65., 30),
    (80., 60),
    (90., 80),
    (100., 100),
    (125., 160),
    (150., usize::MAX),
];

pub fn nfpc103_max_heads_for_dn(dn_mm: f32) -> usize {
    HEAD_TABLE.iter().rev().find(|(d, _)| *d <= dn_mm).map_or(0, |r| r.1)
}

pub fn nfpc103_recommended_dn_for_heads(head_count: usize) -> f32 {
    HEAD_TABLE
        .iter()
        .find(|(d, n)| *d != 90. && head_count <= *n)
        .unwrap()
        .0
}

/// Most heavily loaded section for each element over the prescriptive table.
/// This is an alternative to a hydraulic design, not a violation.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ScheduleOverTable {
    pub element_id: u64,
    pub level: usize,
    pub current_dn_mm: f32,
    pub downstream_heads: usize,
    pub limit: usize,
    pub required_dn_mm: f32,
}
pub const SCHEDULE_BASIS:&str="NFPC 103 제8조제3항 별표 1 가란 적용(폐쇄형 일반 가정). 반자 위아래, 특수가연물 등은 별도 확인. NFTC 103 2.5.3.3 관경표 또는 수리계산.";

fn fire_schedule(
    g: &PipeGraph,
    roots: &BTreeSet<usize>,
    heads: &BTreeMap<u64, f64>,
) -> (Vec<ScheduleOverTable>, String) {
    let mut result = g.trace(roots, heads);
    // A breadth-first parent is not a hydraulic split. Never publish its counts.
    if result.cyclic {
        return (vec![], "가란 적용 보류, 격자형/루프 배관은 계산하지 않음".into());
    }
    if roots.is_empty() {
        let ends = g.open_ends();
        // Widest open inlets, worst section counts over candidate directions.
        let width = |i: usize| g.edges[g.adj[i][0].1].w;
        for &i in ends.iter().take_while(|&&i| width(i) == width(ends[0])) {
            let t = g.trace(&BTreeSet::from([i]), &heads);
            result.reached.extend(t.reached);
            for (a, b) in result.downstream.iter_mut().zip(t.downstream) {
                *a = a.max(b)
            }
        }
    }
    let missing: Vec<_> = heads.keys().filter(|id| !result.reached.contains(id)).collect();
    let mut rows = BTreeMap::<u64, ScheduleOverTable>::new();
    let mut velocity = BTreeSet::new();
    for (edge, n) in g.edges.iter().zip(result.downstream) {
        if result.unallocated.contains(&edge.id) {
            continue;
        }
        let n = n as usize;
        let limit = nfpc103_max_heads_for_dn(edge.w);
        if edge.w == 100. && n >= 100 {
            velocity.insert(edge.id);
        }
        if n > limit && rows.get(&edge.id).is_none_or(|prev| prev.downstream_heads < n) {
            rows.insert(
                edge.id,
                ScheduleOverTable {
                    element_id: edge.id,
                    level: edge.level,
                    current_dn_mm: edge.w,
                    downstream_heads: n,
                    limit,
                    required_dn_mm: nfpc103_recommended_dn_for_heads(n),
                },
            );
        }
    }
    let mut note = String::from("폐쇄형 가란 적용 가정");
    if result.shared_source {
        note.push_str(", 같은 소화망의 여러 수원 간 유량 분담 미확인, 해당 망 가란 판정 보류, 수리계산 필요");
    }
    if roots.is_empty() {
        note.push_str(", 수원 미상 예비")
    }
    if !missing.is_empty() {
        note.push_str(&format!(", 미연결 헤드 {missing:?}"))
    }
    if !velocity.is_empty() {
        note.push_str(&format!(", 100A 유속 확인 필요 {velocity:?}"))
    }
    if g.discarded > 0 {
        note.push_str(&format!(", 중복 마디 구간 {}개 제외", g.discarded))
    }
    if !rows.is_empty() {
        note.push_str(&format!(", 하류 헤드 관경표 초과 {}건, 수리계산 필요", rows.len()))
    } else if !result.shared_source
        && !roots.is_empty()
        && missing.is_empty()
        && velocity.is_empty()
        && g.discarded == 0
    {
        note.push_str(", 관경표 만족(가란 조건부)")
    } else {
        note.push_str(", 관경표 판정 보류")
    }
    (rows.into_values().collect(), note)
}

use crate::{
    engineering, mepdim,
    mepnet::{
        self,
        graph::{FireRole, PipeGraph},
        RunClass,
    },
};
use std::collections::{BTreeMap, BTreeSet};
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NfpcStatus {
    NotApplicable,
    NotEvaluable,
    Preliminary,
    Fail,
}
impl NfpcStatus {
    pub fn code(self) -> &'static str {
        match self {
            Self::NotApplicable => "not_applicable",
            Self::NotEvaluable => "not_evaluable",
            Self::Preliminary => "preliminary",
            Self::Fail => "fail",
        }
    }
    pub fn label_ko(self) -> &'static str {
        match self {
            Self::NotApplicable => "해당 없음",
            Self::NotEvaluable => "판정 불가",
            Self::Preliminary => "예비 계산",
            Self::Fail => "불합격",
        }
    }
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NfpcCheck {
    pub code: String,
    pub verdict: String,
    pub measured: String,
    pub limit: String,
    pub element_ids: Vec<u64>,
    pub basis: String,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PressureSection {
    pub id: u64,
    pub dn_mm: f32,
    pub length_m: f64,
    pub equivalent_m: f64,
    pub flow_lpm: f64,
    pub pipe_mpa: f64,
    pub fitting_mpa: f64,
}
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct HeadPressureEstimate {
    pub end_pressure_mpa: Option<f64>,
    pub end_flow_lpm: Option<f64>,
    pub friction_loss_mpa: f64,
    pub friction_pipe_mpa: f64,
    pub friction_fittings_mpa: f64,
    pub alarm_loss_mpa: Option<f64>,
    pub static_elevation_mpa: f64,
    pub required_source_mpa: f64,
    pub optimistic_required_mpa: f64,
    pub sections: Vec<PressureSection>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProjectNfpc103Report {
    pub status: NfpcStatus,
    pub status_reason: String,
    pub total_sprinklers: usize,
    pub fire_pipe_count: usize,
    pub design_heads: usize,
    pub design_heads_basis: String,
    pub source_supply_mpa: Option<f32>,
    pub source_supply_assumed: bool,
    pub critical_head_id: Option<u64>,
    pub critical_path_length_m: f64,
    pub critical_check: Option<HeadPressureEstimate>,
    pub shortfall_expected: bool,
    pub schedule_over_table: Vec<ScheduleOverTable>,
    pub schedule_note: String,
    pub assumptions: Vec<String>,
    pub checks: Vec<NfpcCheck>,
}
impl ProjectNfpc103Report {
    pub fn summary_line(&self) -> String {
        let ps = self
            .source_supply_mpa
            .map_or_else(|| "급수압 미입력".into(), |v| format!("급수압 {v:.2} MPa (입력값)"));
        let mut s = format!(
            "{} - 헤드 {}개, 소화배관 {}본, {}, {}, {}",
            self.status.label_ko(),
            self.total_sprinklers,
            self.fire_pipe_count,
            ps,
            self.design_heads_basis,
            self.status_reason
        );
        if let Some(c) = &self.critical_check {
            s.push_str(&format!(
                ", 필요 급수압 {:.5} MPa (직관 {:.5}, 이음쇠 {:.5}, 낙차 {:+.5} MPa, {})",
                c.required_source_mpa,
                c.friction_pipe_mpa,
                c.friction_fittings_mpa,
                c.static_elevation_mpa,
                c.alarm_loss_mpa.map_or_else(
                    || "유수검지장치 손실 미확인".into(),
                    |v| format!("유수검지장치 {v} MPa")
                )
            ));
            if let (Some(p), Some(q)) = (c.end_pressure_mpa, c.end_flow_lpm) {
                s.push_str(&format!(
                    ", 말단 예비값 {p:.3} MPa / {q:.1} L/min, 여유 {:+.4} MPa",
                    p - 0.1
                ))
            }
        }
        s.push_str(&format!(", {}. 개폐밸브와 신축배관 손실 제외", self.schedule_note));
        for check in &self.checks {
            if check.verdict == "fail" || check.verdict == "preliminary" {
                s.push_str(&format!(
                    " / {} {} {} {}",
                    check.code, check.verdict, check.measured, check.basis
                ));
            }
        }
        s
    }
    fn check(&mut self, code: &str, verdict: &str, value: impl Into<String>, limit: &str, ids: Vec<u64>, basis: &str) {
        if verdict == "fail" {
            self.status = NfpcStatus::Fail
        }
        self.checks.push(NfpcCheck {
            code: code.into(),
            verdict: verdict.into(),
            measured: value.into(),
            limit: limit.into(),
            element_ids: ids,
            basis: basis.into(),
        })
    }
    pub fn score(&self) -> Option<f32> {
        if matches!(self.status, NfpcStatus::NotEvaluable | NfpcStatus::NotApplicable) {
            return None;
        }
        if self.shortfall_expected {
            return Some(0.);
        }
        let (mut n, mut ok) = (0, 0);
        for c in &self.checks {
            if c.verdict == "not_applicable"
                || c.verdict == "not_evaluable"
                    && self.source_supply_mpa.is_none()
                    && c.code.starts_with("NFPC_PRESSURE")
            {
                continue;
            }
            n += 1;
            ok += usize::from(
                c.verdict == "pass"
                    || c.code == "NFPC_PRESSURE_LOW"
                        && c.verdict == "preliminary"
                        && self.critical_check.is_some()
                        && self.source_supply_mpa.is_some(),
            );
        }
        (n > 0).then_some(ok as f32 / n as f32)
    }
}
pub fn fire_design_heads(p: &Project) -> (usize, String) {
    let mut floors = BTreeSet::new();
    let mut counts = BTreeMap::<usize, usize>::new();
    let mut high = false;
    for e in &p.elements {
        if p.levels.get(e.level).is_some_and(|l| {
            l.elev >= 0. && !l.name.contains("지하") && !l.name.trim().to_ascii_uppercase().starts_with('B')
        }) {
            floors.insert(e.level);
        }
        if let Kind::Sprinkler { z, .. } = e.kind {
            *counts.entry(e.level).or_default() += 1;
            high |= z >= 8000.;
        }
    }
    let mut usage = BTreeSet::new();
    let mut n = if floors.len() >= 11 {
        30
    } else if high {
        20
    } else {
        10
    };
    for &l in counts.keys() {
        let input = engineering::input(p, l, "fire_occupancy").and_then(|v| v.as_str());
        let occ = input.unwrap_or(
            if p.run_table
                .row(l)
                .is_some_and(|r| r.room_usage == crate::floorplan::RoomUsage::Cleanroom)
            {
                "factory"
            } else {
                "other"
            },
        );
        n = n.max(match occ {
            "special_factory" | "retail" | "mixed_retail" => 30,
            "factory" | "neighbourhood" | "transport" | "mixed" | "underground" => 20,
            _ => 10,
        });
        usage.insert(format!("{occ} {}", if input.is_none() { "가정" } else { "입력" }));
    }
    let max = counts.values().copied().max().unwrap_or(0);
    let design = n.min(max);
    (design,format!("동시개방 헤드 {design}개, NFTC 103 표 2.1.1.1 지상 {}층, {}, 높이 8 m 이상 {}, 기준 {n}개와 층 최대 {max}개 중 작은 값",floors.len(),usage.into_iter().collect::<Vec<_>>().join("/"),high))
}
pub fn static_pressure_mpa(from_mm: f32, to_mm: f32) -> f64 {
    0.00980665 * (to_mm - from_mm) as f64 / 1000.
}
pub fn hw_loss_mpa(q: f64, d: f64, l: f64) -> f64 {
    6.05e4 * (q / 120.).powf(1.85) / d.powf(4.87) * l
}
// Schedule 40 ID (inch), equivalent lengths (feet), C=120. NISTIR 5339
// Table 14 and review sheet, 90A and above secondary sources, 원문 대조 전.
pub fn equivalent_m(dn: f32, tee: bool) -> Option<f64> {
    let table = [
        (25., 1.049, 2., 5.),
        (32., 1.380, 3., 6.),
        (40., 1.610, 4., 8.),
        (50., 2.067, 5., 10.),
        (65., 2.469, 6., 12.),
        (80., 3.068, 7., 15.),
        (90., 3.548, 8., 17.),
        (100., 4.026, 10., 20.),
        (125., 5.047, 12., 25.),
        (150., 6.065, 14., 30.),
    ];
    let (_, id, el, t) = table.into_iter().find(|r| r.0 == dn)?;
    let bore = mepdim::for_system(PipeSys::Fire, dn)?.bore() as f64;
    Some(if tee { t } else { el } * 0.3048 * (bore / (id * 25.4)).powf(4.87))
}
fn candidates(g: &PipeGraph, roots: &BTreeSet<usize>) -> Vec<BTreeSet<usize>> {
    if !roots.is_empty() {
        return vec![roots.clone()];
    }
    let ends = g.open_ends();
    let width = |i: usize| g.edges[g.adj[i][0].1].w;
    ends.iter()
        .take_while(|&&i| width(i) == width(ends[0]))
        .map(|&i| BTreeSet::from([i]))
        .collect()
}
pub fn recorded_pressure(p: &Project) -> Option<f32> {
    p.run_table.pressure()?.value.map(|x| x as f32)
}
pub fn evaluate_project_nfpc103(proj: &Project, source_mpa: Option<f32>) -> ProjectNfpc103Report {
    let ps = source_mpa.or_else(|| recorded_pressure(proj));
    let (n, basis) = fire_design_heads(proj);
    let heads: BTreeMap<u64, usize> = proj
        .elements
        .iter()
        .filter(|e| matches!(e.kind, Kind::Sprinkler { .. }))
        .map(|e| (e.id, e.level))
        .collect();
    let pipes = proj
        .elements
        .iter()
        .filter(|e| matches!(e.kind, Kind::Pipe { sys: PipeSys::Fire, .. }))
        .count();
    let mut r=ProjectNfpc103Report{status:NfpcStatus::Preliminary,status_reason:String::new(),total_sprinklers:heads.len(),fire_pipe_count:pipes,design_heads:n,design_heads_basis:basis.clone(),source_supply_mpa:ps,source_supply_assumed:false,critical_head_id:None,critical_path_length_m:0.,critical_check:None,shortfall_expected:false,schedule_note:String::new(),schedule_over_table:vec![],assumptions:vec![basis,SCHEDULE_BASIS.into(),"수원 압력은 기준개수 x 80 L/min 유동 시. 한 층 동시개방, 헤드 1개 유량 80 L/min 고정, 압력에 따른 재분배 없음. C=120 가정, KS D 3507 원문 대조 전. 직진 통과 손실 0, 45도 엘보는 90도, 티 분기 환산. 개폐밸브, 신축배관 제외. NFTC 608 공동주택과 609 창고 미지원.".into()],checks:vec![]};
    let g = mepnet::pipe_graph(proj, RunClass::Pipe(PipeSys::Fire));
    let roots = g.fire_roots(proj);
    let known = !roots.is_empty();
    let loads = heads.keys().map(|&k| (k, 1.)).collect();
    let trace = g.trace(&roots, &loads);
    (r.schedule_over_table, r.schedule_note) = fire_schedule(&g, &roots, &loads);
    let reason = if heads.is_empty() {
        "헤드 없음"
    } else if pipes == 0 {
        "소화배관 없음"
    } else if ps.is_some_and(|p| !p.is_finite() || p <= 0.) {
        "급수압 0 이하 또는 유효하지 않은 입력"
    } else if trace.cyclic {
        "격자형/루프 배관은 계산하지 않음"
    } else if trace.shared_source {
        "여러 수원 간 유량 분담 미확인"
    } else {
        ""
    };
    if !reason.is_empty() {
        r.status = if heads.is_empty() {
            NfpcStatus::NotApplicable
        } else {
            NfpcStatus::NotEvaluable
        };
        r.status_reason = reason.into();
        for code in [
            "NFPC_SOURCE",
            "NFPC_UNREACHED",
            "NFPC_SCHEDULE",
            "NFPC_HEADS_PER_SIDE",
            "NFPC_CROSS_MAIN_DN",
            "NFPC_PRESSURE_LOW",
            "NFPC_PRESSURE_HIGH",
            "NFPC_VELOCITY",
            "NFPC_ZONE_AREA",
        ] {
            r.check(
                code,
                r.status.code(),
                "",
                "",
                if code == "NFPC_UNREACHED" {
                    heads.keys().filter(|id| !trace.reached.contains(id)).copied().collect()
                } else {
                    vec![]
                },
                reason,
            );
        }
        return r;
    }
    let mut reached = BTreeSet::new();
    let mut fail_dn = BTreeSet::new();
    let mut warn_dn = BTreeSet::new();
    let mut long = BTreeSet::new();
    let mut low = BTreeSet::new();
    let mut high = BTreeSet::new();
    let mut max_side = 0;
    let mut side_id = u64::MAX;
    let mut point = String::new();
    let mut main_points = BTreeMap::new();
    let mut worst_v = 0f64;
    let mut max_ratio = 0f64;
    let mut speed_ids = BTreeSet::new();
    let mut speed_fail = false;
    let mut unknown = BTreeSet::new();
    let mut area = 0f64;
    let mut rooms = BTreeMap::new();
    for e in &proj.elements {
        if let Kind::Room { a, b, .. } = e.kind {
            *rooms.entry(e.level).or_insert(0f64) += ((a.x - b.x) * (a.y - b.y)).abs() as f64 / 1e6
        }
    }
    let mut min_high = f64::INFINITY;
    for root in candidates(&g, &roots) {
        let walk = g.walk(root);
        let mut ports = BTreeMap::new();
        let mut level_counts = vec![BTreeMap::<usize, usize>::new(); g.nodes.len()];
        let mut zones = BTreeMap::<usize, BTreeMap<usize, usize>>::new();
        for (&id, &level) in &heads {
            if let Some(i) = g.device_nodes(id).find(|&i| walk.origin[i].is_some()) {
                ports.insert(id, i);
                reached.insert(id);
                *level_counts[i].entry(level).or_default() += 1;
                *zones
                    .entry(level)
                    .or_default()
                    .entry(walk.origin[i].unwrap())
                    .or_default() += 1;
            }
        }
        for (l, counts) in zones {
            let floor = proj
                .run_table
                .row(l)
                .map(|row| row.width_mm as f64 * row.depth_mm as f64 / 1e6)
                .unwrap_or(0.)
                .max(*rooms.get(&l).unwrap_or(&0.));
            area = area.max(
                floor * counts.values().max().copied().unwrap_or(0) as f64 / counts.values().sum::<usize>() as f64,
            );
        }
        let (roles, count) = g.classify(&walk, &ports.values().copied().collect());
        let mut eq = vec![Some(0.); g.edges.len()];
        for &j in walk.order.iter().rev() {
            let Some((i, k)) = walk.parent[j] else { continue };
            let mut child = std::mem::take(&mut level_counts[j]);
            for (l, num) in &child {
                *level_counts[i].entry(*l).or_default() += num
            }
            let total = child.values().sum::<usize>();
            let max = child.values().max().copied().unwrap_or(0).min(n);
            std::mem::swap(&mut level_counts[j], &mut child);
            if total == 0 {
                continue;
            }
            let edge = &g.edges[k];
            let role = roles[k];
            let main = matches!(role, FireRole::Main | FireRole::Extension);
            if edge.w < 40. && main {
                let q = g.nodes[j];
                main_points
                    .entry(edge.id)
                    .or_insert_with(|| format!("#{} {}A ({:.0},{:.0},{:.0}) mm", edge.id, edge.w, q.p.x, q.p.y, q.z));
                if role == FireRole::Main {
                    fail_dn.insert(edge.id);
                } else {
                    warn_dn.insert(edge.id);
                }
            }
            if let Some((_, up)) = walk.parent[i] {
                if g.bend(i, up, k) >= 14.9999 {
                    eq[k] = equivalent_m(edge.w, g.adj[i].len() >= 3)
                }
            }
            if role == FireRole::Branch
                && walk.parent[i].is_none_or(|(_, up)| matches!(roles[up], FireRole::Main | FireRole::Extension))
            {
                if count[j] > max_side || count[j] == max_side && edge.id < side_id {
                    max_side = count[j];
                    side_id = edge.id;
                    point = format!(
                        "#{} 분기 ({:.0},{:.0},{:.0}) mm",
                        edge.id, g.nodes[i].p.x, g.nodes[i].p.y, g.nodes[i].z
                    )
                }
                if total > 8 {
                    long.insert(edge.id);
                }
            }
            if total > nfpc103_max_heads_for_dn(edge.w) || edge.w == 100. && total == 100 {
                if let Some(dim) = mepdim::for_system(PipeSys::Fire, edge.w) {
                    let v = |d: f32| max as f64 * 80. / 60000. / (std::f64::consts::PI * (d as f64 / 2000.).powi(2));
                    let limit = if main { 10. } else { 6. };
                    if v(dim.bore()) / limit > max_ratio {
                        worst_v = v(dim.bore());
                        max_ratio = worst_v / limit
                    }
                    if v(dim.bore()) > limit {
                        speed_ids.insert(edge.id);
                    }
                    speed_fail |= v(dim.od) > limit;
                } else {
                    unknown.insert(edge.id);
                }
            }
        }
        for (&id, &port) in &ports {
            let l = heads[&id];
            let mut j = port;
            let mut c = HeadPressureEstimate::default();
            let mut high_loss = 0.;
            let mut len = 0.;
            let mut valid = true;
            c.alarm_loss_mpa = engineering::input(proj, l, "alarm_loss_mpa").and_then(|v| v.as_f64());
            while let Some((i, k)) = walk.parent[j] {
                let e = &g.edges[k];
                let (Some(d), Some(equiv)) = (mepdim::for_system(PipeSys::Fire, e.w), eq[k]) else {
                    unknown.insert(e.id);
                    valid = false;
                    break;
                };
                let q = 80. * n.min(level_counts[j][&l]) as f64;
                let m = e.len_mm as f64 / 1000.;
                let pipe = hw_loss_mpa(q, d.bore() as f64, m);
                let fitting = hw_loss_mpa(q, d.bore() as f64, equiv);
                c.friction_pipe_mpa += pipe;
                c.friction_fittings_mpa += fitting;
                c.optimistic_required_mpa += hw_loss_mpa(q, d.od as f64, m);
                high_loss += hw_loss_mpa(80. * 12f64.sqrt(), d.bore() as f64, m + equiv);
                c.sections.push(PressureSection {
                    id: e.id,
                    dn_mm: e.w,
                    length_m: m,
                    equivalent_m: equiv,
                    flow_lpm: q,
                    pipe_mpa: pipe,
                    fitting_mpa: fitting,
                });
                len += m;
                j = i;
            }
            if !valid {
                continue;
            }
            c.static_elevation_mpa = static_pressure_mpa(g.nodes[j].z, g.nodes[port].z);
            c.friction_loss_mpa = c.friction_pipe_mpa + c.friction_fittings_mpa;
            c.required_source_mpa = 0.1 + c.static_elevation_mpa + c.friction_loss_mpa + c.alarm_loss_mpa.unwrap_or(0.);
            c.optimistic_required_mpa += 0.1 + c.static_elevation_mpa;
            let threshold = 1.2 + c.static_elevation_mpa + high_loss;
            min_high = min_high.min(threshold);
            if let Some(p) = ps.map(f64::from) {
                let end = p - c.required_source_mpa + 0.1;
                c.end_pressure_mpa = Some(end);
                c.end_flow_lpm = Some(80. * (end.max(0.) / 0.1).sqrt());
                if p < c.optimistic_required_mpa {
                    low.insert(id);
                }
                if p > threshold {
                    high.insert(id);
                }
            }
            if r.critical_check.as_ref().is_none_or(|old| {
                c.required_source_mpa > old.required_source_mpa + 1e-8
                    || (c.required_source_mpa - old.required_source_mpa).abs() <= 1e-8
                        && id < r.critical_head_id.unwrap()
            }) {
                c.sections.reverse();
                r.critical_check = Some(c);
                r.critical_head_id = Some(id);
                r.critical_path_length_m = len;
            }
        }
    }
    let missing: Vec<_> = heads.keys().filter(|id| !reached.contains(id)).copied().collect();
    let normal = if known { "pass" } else { "preliminary" };
    let bad = if known { "fail" } else { "preliminary" };
    r.check(
        "NFPC_SOURCE",
        normal,
        if !known {
            "수원 미상"
        } else if roots == g.sources {
            "최하층 입상"
        } else {
            "펌프"
        },
        "펌프 또는 입상",
        vec![],
        "수원 미상 시 최대 관경 열린 끝 중 불리한 경로",
    );
    r.check(
        "NFPC_UNREACHED",
        if missing.is_empty() { normal } else { bad },
        format!("미연결 {}개", missing.len()),
        "0",
        missing,
        "수원에서 헤드까지 연결",
    );
    r.check(
        "NFPC_HEADS_PER_SIDE",
        if long.is_empty() { normal } else { bad },
        format!("{max_side}개 {point}"),
        "한쪽 8개",
        long.into_iter().collect(),
        "NFTC 103 2.5.9.2, 500 mm 이하 1헤드 팔 제외 가정",
    );
    let main_issue = !fail_dn.is_empty();
    r.check(
        "NFPC_CROSS_MAIN_DN",
        if main_issue {
            bad
        } else if warn_dn.is_empty() {
            normal
        } else {
            "preliminary"
        },
        format!(
            "분기 상류 {}건, 직선 연장 {}건 {}",
            fail_dn.len(),
            warn_dn.len(),
            main_points.into_values().collect::<Vec<_>>().join(", ")
        ),
        "40A 이상",
        fail_dn.into_iter().chain(warn_dn).collect(),
        "NFTC 103 2.5.10.1, 하류 분기와 10도 이내 직선 연장 구분",
    );
    let speed_ok = speed_ids.is_empty() && unknown.is_empty();
    r.check(
        "NFPC_VELOCITY",
        if !unknown.is_empty() {
            "not_evaluable"
        } else if max_ratio == 0. {
            "not_applicable"
        } else if speed_fail {
            bad
        } else if speed_ok {
            normal
        } else {
            "preliminary"
        },
        format!("한도 대비 최대 {max_ratio:.4} ({worst_v:.3} m/s)"),
        "가지 6, 그 밖 10 m/s",
        speed_ids.into_iter().collect(),
        "수리계산 구간과 100A 100개, 외경으로도 초과 시 확정",
    );
    r.shortfall_expected = r
        .critical_check
        .as_ref()
        .and_then(|c| c.end_pressure_mpa)
        .is_some_and(|v| v < 0.1);
    let can = ps.is_some() && unknown.is_empty() && r.critical_check.is_some();
    let alternative = known && can && speed_ok && !r.shortfall_expected;
    let table_ok = known && reached.len() == heads.len() && g.discarded == 0;
    r.check(
        "NFPC_SCHEDULE",
        if table_ok && (r.schedule_over_table.is_empty() || alternative) {
            "pass"
        } else {
            "preliminary"
        },
        format!("표 초과 {}건", r.schedule_over_table.len()),
        "별표 1 가란 또는 수리계산",
        r.schedule_over_table.iter().map(|x| x.element_id).collect(),
        if alternative && !r.schedule_over_table.is_empty() {
            "압력과 유속 조건부 만족"
        } else {
            SCHEDULE_BASIS
        },
    );
    let confirmed = known && !low.is_empty();
    if r.shortfall_expected && low.is_empty() {
        low.extend(r.critical_head_id)
    }
    let pressure = if confirmed {
        "불합격 (외경으로도 부족)"
    } else if r.shortfall_expected {
        "부족 예상(예비)"
    } else if can {
        "만족(조건부)"
    } else if !unknown.is_empty() {
        "규격 또는 등가길이 미확인"
    } else {
        "압력 판정 보류"
    };
    r.check(
        "NFPC_PRESSURE_LOW",
        if confirmed {
            "fail"
        } else if !can && !r.shortfall_expected {
            "not_evaluable"
        } else {
            "preliminary"
        },
        pressure,
        "0.1 MPa, 80 L/min",
        low.into_iter().chain(unknown.iter().copied()).collect(),
        "외경, 이음쇠와 밸브 손실 0 하한",
    );
    r.check(
        "NFPC_PRESSURE_HIGH",
        if !high.is_empty() {
            "preliminary"
        } else if can {
            normal
        } else {
            "not_evaluable"
        },
        if min_high.is_finite() {
            format!("과압 경계 {min_high:.5} MPa, 초과 {}개", high.len())
        } else {
            "경로 없음".into()
        },
        "1.2 MPa",
        high.into_iter().collect(),
        "단일 개방 277.1 L/min, 감압장치 미반영",
    );
    r.check(
        "NFPC_ZONE_AREA",
        if area == 0. {
            "not_applicable"
        } else if area > 3000. {
            "preliminary"
        } else {
            normal
        },
        format!("{area:.3} m2"),
        "3000 m2",
        vec![],
        "층 면적을 수원별 헤드 수로 배분한 예비값. 유수검지장치 구역 확인 필요",
    );
    r.status_reason = format!(
        "{pressure}, {}. 실제 급수압과 수원 위치 확인 필요",
        r.critical_head_id.map_or_else(
            || "계산 가능한 헤드 없음".into(),
            |id| format!("가장 불리한 헤드 #{id}")
        )
    );
    if r.critical_check.is_none() && r.status != NfpcStatus::Fail {
        r.status = NfpcStatus::NotEvaluable;
    }
    if r.checks
        .iter()
        .filter(|c| {
            matches!(
                c.code.as_str(),
                "NFPC_CROSS_MAIN_DN" | "NFPC_HEADS_PER_SIDE" | "NFPC_SCHEDULE" | "NFPC_UNREACHED"
            )
        })
        .all(|c| c.verdict == "pass")
        && r.schedule_over_table.is_empty()
    {
        r.status_reason.push_str(". 관경표, 배치 검사 통과")
    }
    r
}

// ---------------------------------------------------------------------------
// 2. Hunter FU / DFU Sanitary Pipe Sizing
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SanitaryFixtureKind {
    WaterClosetFlushValve,
    WaterClosetTank,
    UrinalFlushValve,
    Lavatory,
    KitchenSink,
    Shower,
}

/// Return `(supply_fu, drain_dfu)` for a public sanitary fixture (spec 3.2).
pub fn fixture_fu_dfu(kind: SanitaryFixtureKind) -> (f32, f32) {
    match kind {
        SanitaryFixtureKind::WaterClosetFlushValve => (10.0, 4.0),
        SanitaryFixtureKind::WaterClosetTank => (5.0, 4.0),
        SanitaryFixtureKind::UrinalFlushValve => (5.0, 4.0),
        SanitaryFixtureKind::Lavatory => (2.0, 1.0),
        SanitaryFixtureKind::KitchenSink => (4.0, 2.0),
        SanitaryFixtureKind::Shower => (4.0, 2.0),
    }
}

// NYC PC 2022 E103.3(3) gpm. 국내 적용 원문 대조 전. At 4000 FU the printed tank
// column says 535 but the adjacent 70.182 cfm gives 525, per the review order.
const HUNTER: &[(f32, f32, f32)] = &[
    (1., 3.0, 0.),
    (2., 5.0, 0.),
    (3., 6.5, 0.),
    (4., 8.0, 0.),
    (5., 9.4, 15.0),
    (6., 10.7, 17.4),
    (7., 11.8, 19.8),
    (8., 12.8, 22.2),
    (9., 13.7, 24.6),
    (10., 14.6, 27.0),
    (11., 15.4, 27.8),
    (12., 16.0, 28.6),
    (13., 16.5, 29.4),
    (14., 17.0, 30.2),
    (15., 17.5, 31.0),
    (16., 18.0, 31.8),
    (17., 18.4, 32.6),
    (18., 18.8, 33.4),
    (19., 19.2, 34.2),
    (20., 19.6, 35.0),
    (25., 21.5, 38.0),
    (30., 23.3, 42.0),
    (35., 24.9, 44.0),
    (40., 26.3, 46.0),
    (45., 27.7, 48.0),
    (50., 29.1, 50.0),
    (60., 32.0, 54.0),
    (70., 35.0, 58.0),
    (80., 38.0, 61.2),
    (90., 41.0, 64.3),
    (100., 43.5, 67.5),
    (120., 48.0, 73.0),
    (140., 52.5, 77.0),
    (160., 57.0, 81.0),
    (180., 61.0, 85.5),
    (200., 65.0, 90.0),
    (225., 70.0, 95.5),
    (250., 75.0, 101.0),
    (275., 80.0, 104.5),
    (300., 85.0, 108.0),
    (400., 105.0, 127.0),
    (500., 124.0, 143.0),
    (750., 170.0, 177.0),
    (1000., 208.0, 208.0),
    (1250., 239., 239.),
    (1500., 269., 269.),
    (1750., 297., 297.),
    (2000., 325., 325.),
    (2500., 380., 380.),
    (3000., 433., 433.),
    (4000., 525., 525.),
    (5000., 593., 593.),
];
pub fn hunter_fu_to_lpm(fu: f32, valve: bool) -> Option<f32> {
    if !fu.is_finite() || fu < if valve { 5. } else { 1. } || fu > 5000. {
        return None;
    }
    let i = HUNTER.partition_point(|r| r.0 < fu);
    let q = |i: usize| if valve { HUNTER[i].2 } else { HUNTER[i].1 };
    let gpm = if HUNTER[i].0 == fu {
        q(i)
    } else {
        let t = (fu - HUNTER[i - 1].0) / (HUNTER[i].0 - HUNTER[i - 1].0);
        q(i - 1) + (q(i) - q(i - 1)) * t
    };
    Some(3.785 * gpm)
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SanitarySizingSummary {
    pub total_supply_fu: f32,
    pub simultaneous_flow_lpm: Option<f32>,
    pub drain_branch_dn_mm: Option<f32>,
    pub building_drain_dn_mm: Option<f32>,
    pub water_closets: usize,
    pub valve_dominant: bool,
    /// `None` when there was nothing to estimate the fixtures from.
    pub recommended_main_supply_dn_mm: Option<f32>,
    pub total_drain_dfu: f32,
    pub recommended_drain_stack_dn_mm: Option<f32>,
    pub recommended_vent_dn_mm: Option<f32>,
    pub min_horizontal_slope: Option<String>,
    /// Where the fixture units came from. The model has no fixture elements, so a
    /// project-level result is always an estimate.
    pub basis: SanitaryBasis,
    /// Korean note on how FU, DFU, flow and pipe size were estimated.
    pub basis_note: String,
}

/// Source of the fixture units behind a [`SanitarySizingSummary`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SanitaryBasis {
    /// FU/DFU given by the caller.
    GivenUnits,
    Entered,
    Mixed,
    /// Fixtures guessed from restroom/kitchen room names and room area.
    EstimatedFromRoomArea,
    /// Fixtures guessed from domestic pipe length (one WC + lavatory per 10 m).
    EstimatedFromPipeLength,
    /// Nothing to estimate from; no pipe size is given.
    NoBasis,
}

pub fn supply_dn(lpm: f32, mat: crate::mepeng::PipeMaterial) -> Option<f32> {
    [
        15., 20., 25., 30., 32., 40., 50., 60., 65., 75., 80., 90., 100., 125., 150., 200., 250., 300.,
    ]
    .into_iter()
    .find(|&dn| {
        crate::mepdim::pipe_dim(mat, dn)
            .is_some_and(|d| lpm > 0. && lpm <= 1.5 * 60000. * std::f32::consts::PI * (d.bore() / 2000.).powi(2))
    })
}
// NYC PC 2022 709.1 / 710.1(1),(2) DFU. 국내 적용 원문 대조 전.
// Branch, stack (<=3 intervals), building drain (1/8 inch per foot).
fn drain(dfu: f32, wc: usize, column: usize) -> Option<f32> {
    let table = [
        (40., [3., 4., 0.]),
        (50., [6., 10., 0.]),
        (65., [12., 20., 0.]),
        (80., [20., 48., 36.]),
        (100., [160., 240., 180.]),
        (125., [360., 540., 390.]),
        (150., [620., 960., 700.]),
        (200., [1400., 2200., 1600.]),
        (250., [2500., 3800., 2500.]),
        (300., [3900., 6000., 3900.]),
    ];
    table
        .into_iter()
        .find(|(d, r)| dfu > 0. && (wc == 0 || *d >= 80.) && dfu <= r[column])
        .map(|r| r.0)
}
fn recommend_vent_dn(drain_dn_mm: f32) -> f32 {
    if drain_dn_mm <= 50.0 {
        32.0
    } else if drain_dn_mm <= 80.0 {
        40.0
    } else if drain_dn_mm <= 100.0 {
        50.0
    } else if drain_dn_mm <= 125.0 {
        65.0
    } else {
        80.0
    }
}

/// Size domestic supply main, drainage stack, and vent pipe from total FU / DFU.
pub fn size_sanitary_from_units(supply_fu: f32, drain_dfu: f32, flush_valve_dominant: bool) -> SanitarySizingSummary {
    sanitary(
        supply_fu,
        drain_dfu,
        flush_valve_dominant,
        0,
        SanitaryBasis::GivenUnits,
        "입력된 FU/DFU".into(),
    )
}
fn sanitary(
    fu: f32,
    dfu: f32,
    valve: bool,
    wc: usize,
    basis: SanitaryBasis,
    mut note: String,
) -> SanitarySizingSummary {
    let flow = hunter_fu_to_lpm(fu, valve);
    let supply = flow.and_then(|v| supply_dn(v, crate::mepeng::PipeMaterial::Stainless));
    let stack = drain(dfu, wc, 1);
    let branch = drain(dfu, wc, 0);
    let main = drain(dfu, wc, 2);
    note.push_str(". NYC PC 2022 E103.3(2,3), 709.1, 710.1(1,2) 국내 적용 원문 대조 전. 소변기 3/4, 식당 싱크 가정. 급수 Su 1.5 m/s, 배수 입관 3구간 이하, 횡주관 1/8 in/ft, 통기와 구배는 가정. 지관 합계와 입관은 독립 검토, 실제 연결 지관보다 작은 입관 사용 금지.");
    if fu > 0. && flow.is_none() {
        note.push_str(" Hunter 표 범위 밖.")
    }
    if flow.is_some() && supply.is_none() {
        note.push_str(" Su 규격표 범위 밖.")
    }
    if dfu > 0. && (stack.is_none() || branch.is_none() || main.is_none()) {
        note.push_str(" 배수 표 범위 밖.")
    }
    SanitarySizingSummary {
        total_supply_fu: fu,
        total_drain_dfu: dfu,
        simultaneous_flow_lpm: flow,
        recommended_main_supply_dn_mm: supply,
        recommended_drain_stack_dn_mm: stack,
        drain_branch_dn_mm: branch,
        building_drain_dn_mm: main,
        water_closets: wc,
        valve_dominant: valve,
        recommended_vent_dn_mm: stack.map(recommend_vent_dn),
        min_horizontal_slope: stack.map(|d| if d <= 75. { "1/50" } else { "1/100" }.into()),
        basis,
        basis_note: note,
    }
}
pub fn evaluate_project_sanitary_units(proj: &Project) -> SanitarySizingSummary {
    use SanitaryBasis::*;
    use SanitaryFixtureKind::*;
    let (mut fu, mut dfu, mut wc, mut valve, mut groups, mut sinks, mut entered, mut bad) =
        (0., 0., 0, false, 0., 0., 0, 0);
    // 07f2: pipe length in whole 0.1 mm, each pipe snapped before summing, so f32 noise
    // of moved or rotated coordinates (well under 0.05 mm a pipe) cannot add up.
    let mut length_01mm: i64 = 0;
    for e in &proj.elements {
        if let Kind::Pipe {
            sys: PipeSys::ColdWater | PipeSys::HotWater | PipeSys::Sanitary,
            a,
            b,
            ..
        } = e.kind
        {
            let (dx, dy) = (b.x as f64 - a.x as f64, b.y as f64 - a.y as f64);
            length_01mm += (dx.hypot(dy) * 10.).round() as i64;
        }
        let Kind::Room { a, b, name, .. } = &e.kind else {
            continue;
        };
        let area = (b.x - a.x).abs() * (b.y - a.y).abs() * 1e-6;
        let (rest, kitchen) = crate::hvacload::sanitary_use(e, name);
        let mut counts = [0.; 6];
        let mut found = false;
        for (i, key) in ["WC", "UR", "LAV", "SK", "SH", "FV"].iter().enumerate() {
            if let Some(x) = crate::engineering::tag(&e.kind, &e.note, key).and_then(|s| s.parse().ok()) {
                counts[i] = x;
                found |= i < 5;
            } else if e
                .note
                .split_whitespace()
                .any(|t| t.split_once('=').is_some_and(|(k, _)| k == *key))
            {
                bad += 1;
            }
        }
        if found {
            entered += 1
        } else if rest {
            let n = (area / 12.).ceil().max(1.);
            groups += n;
            counts = [n, n, n, 0., 0., 1.]
        } else if kitchen {
            counts[3] = (area / 15.).ceil().max(1.);
            sinks += counts[3]
        } else {
            continue;
        }
        wc += counts[0] as usize;
        valve |= counts[1] > 0. || counts[0] > 0. && counts[5] == 1.;
        for (n, k) in counts.into_iter().zip([
            if counts[5] == 1. {
                WaterClosetFlushValve
            } else {
                WaterClosetTank
            },
            UrinalFlushValve,
            Lavatory,
            KitchenSink,
            Shower,
        ]) {
            let (s, d) = fixture_fu_dfu(k);
            fu += n * s;
            dfu += n * d;
        }
    }
    let length = length_01mm as f64 * 1e-4;
    let (basis, note) = if entered > 0 || groups + sinks > 0. {
        let typ = if entered == 0 {
            EstimatedFromRoomArea
        } else if groups + sinks > 0. {
            Mixed
        } else {
            Entered
        };
        (typ,format!("기구 입력 {entered}실, 면적 추정값 화장실 12 m2당 대변기+소변기+세면기 {groups:.0}조, 주방 15 m2당 싱크 {sinks:.0}개. 잘못된 태그 {bad}건"))
    } else if length > 0. {
        // 07f2: one group per started 10 m; 0.05 mm over a whole 10 m still counts as whole.
        let n = ((length_01mm as f64 * 0.1 - 0.05) / 10_000.).ceil().max(1.) as f32;
        fu = 7. * n;
        dfu = 5. * n;
        wc = n as usize;
        (
            EstimatedFromPipeLength,
            format!("추정값 급수/급탕/배수관 {length:.1} m, 10 m당 탱크식 대변기와 세면기 1조 가정"),
        )
    } else {
        (NoBasis, "위생기구 근거 없음".into())
    };
    sanitary(fu, dfu, valve, wc, basis, note)
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{p2, Project};

    #[test]
    fn verify_nfpc103_sprinkler_pass_and_fail() {
        let ok = verify_nfpc103_sprinkler(80.0, 32.0, 10.0, 0.45);
        assert!(ok.meets_head_minimum, "expected pass at 0.45 MPa, got {:?}", ok);
        assert!(ok.end_pressure_mpa >= 0.1);
        assert!(ok.end_flow_lpm >= 80.0);

        let low = verify_nfpc103_sprinkler(80.0, 32.0, 10.0, 0.08);
        assert!(!low.meets_head_minimum, "expected fail at 0.08 MPa, got {:?}", low);
        assert!(low.end_pressure_mpa < 0.1);
    }

    #[test]
    fn nfpc103_pipe_schedule_bounds() {
        assert_eq!(nfpc103_max_heads_for_dn(25.0), 2);
        assert_eq!(nfpc103_max_heads_for_dn(32.0), 3);
        assert_eq!(nfpc103_max_heads_for_dn(40.0), 5);
        assert_eq!(nfpc103_max_heads_for_dn(50.0), 10);
        assert_eq!(nfpc103_max_heads_for_dn(65.0), 30);
        assert_eq!(nfpc103_max_heads_for_dn(80.0), 60);
        assert_eq!(nfpc103_max_heads_for_dn(100.0), 100);
        assert_eq!(nfpc103_max_heads_for_dn(125.0), 160);
        assert_eq!(nfpc103_max_heads_for_dn(150.0), usize::MAX);
        assert_eq!(nfpc103_max_heads_for_dn(200.0), usize::MAX);

        assert_eq!(nfpc103_recommended_dn_for_heads(2), 25.0);
        assert_eq!(nfpc103_recommended_dn_for_heads(3), 32.0);
        assert_eq!(nfpc103_recommended_dn_for_heads(10), 50.0);
        assert_eq!(nfpc103_recommended_dn_for_heads(80), 100.0);
        assert_eq!(nfpc103_recommended_dn_for_heads(150), 125.0);
    }

    #[test]
    fn hunter_fu_monotonic_and_valve_vs_tank() {
        assert_eq!(hunter_fu_to_lpm(0.0, false), None);
        assert_eq!(hunter_fu_to_lpm(-5.0, true), None);

        let mut prev_tank = 0.0;
        let mut prev_fv = 0.0;
        for fu in [1.0, 5.0, 10.0, 25.0, 50.0, 100.0] {
            let qt = hunter_fu_to_lpm(fu, false).unwrap();
            if fu < 5. {
                assert!(hunter_fu_to_lpm(fu, true).is_none());
                assert!(qt > prev_tank);
                prev_tank = qt;
                continue;
            }
            let qf = hunter_fu_to_lpm(fu, true).unwrap();
            assert!(qt > prev_tank, "tank curve must increase at fu={fu}");
            assert!(qf > prev_fv, "flush valve curve must increase at fu={fu}");
            assert!(qf > qt, "flush valve flow must exceed tank flow at fu={fu}");
            prev_tank = qt;
            prev_fv = qf;
        }
    }

    #[test]
    fn size_sanitary_recommends_valid_diameters() {
        let small = size_sanitary_from_units(10.0, 6.0, false);
        assert!(small.simultaneous_flow_lpm.unwrap() > 0.0);
        assert!(small.recommended_main_supply_dn_mm.unwrap() >= 15.0);
        assert!(small.recommended_drain_stack_dn_mm.unwrap() >= 50.0);
        assert!(small.recommended_vent_dn_mm.unwrap() >= 32.0);
        assert_eq!(small.min_horizontal_slope.as_deref(), Some("1/50"));

        let large = size_sanitary_from_units(120.0, 80.0, true);
        assert!(large.simultaneous_flow_lpm > small.simultaneous_flow_lpm);
        assert!(large.recommended_main_supply_dn_mm > small.recommended_main_supply_dn_mm);
        assert!(large.recommended_drain_stack_dn_mm > small.recommended_drain_stack_dn_mm);
        assert_eq!(large.min_horizontal_slope.as_deref(), Some("1/100"));
    }

    #[test]
    fn evaluate_project_nfpc103_smoke() {
        let mut proj = Project::blank();
        proj.add(
            0,
            Kind::Pipe {
                a: p2(0.0, 0.0),
                b: p2(10_000.0, 0.0),
                dia: 50.0,
                z: 2800.0,
                sys: PipeSys::Fire,
            },
        );
        proj.add(
            0,
            Kind::Sprinkler {
                p: p2(10_000.0, 0.0),
                z: 2700.0,
            },
        );
        // No pressure given: only the required pressure is available.
        let rep = evaluate_project_nfpc103(&proj, None);
        assert_eq!(rep.total_sprinklers, 1);
        assert_eq!(rep.source_supply_mpa, None);
        assert!(!rep.source_supply_assumed);
        assert!(rep.critical_head_id.is_some());
        let c = rep.critical_check.as_ref().expect("calculated");
        assert!(c.end_pressure_mpa.is_none() && c.end_flow_lpm.is_none() && c.required_source_mpa > 0.);
        assert!(!rep.shortfall_expected);
        // The run meets the minimum, but the network is not traced: no pass is issued.
        assert_eq!(rep.status, NfpcStatus::Preliminary);
        let v = serde_json::to_value(&rep).unwrap();
        assert!(v["critical_check"].get("meets_head_minimum").is_none(), "{v}");
        let line = rep.summary_line();
        assert!(line.starts_with("예비 계산"), "{line}");
        assert!(line.contains("급수압 미입력"), "{line}");
        assert!(line.contains("필요 급수압"), "{line}");
        assert!(!line.to_lowercase().contains("pass"), "{line}");
        assert!(rep.assumptions.iter().any(|a| a.contains("헤드 1개 유량")));

        let given = evaluate_project_nfpc103(&proj, Some(0.6));
        assert!(!given.source_supply_assumed);
        assert!(given.summary_line().contains("급수압 0.60 MPa (입력값)"));
    }

    fn one_head_with_fire_pipe() -> Project {
        let mut proj = Project::blank();
        proj.add(
            0,
            Kind::Pipe {
                a: p2(0.0, 0.0),
                b: p2(10_000.0, 0.0),
                dia: 50.0,
                z: 2800.0,
                sys: PipeSys::Fire,
            },
        );
        proj.add(
            0,
            Kind::Sprinkler {
                p: p2(10_000.0, 0.0),
                z: 2700.0,
            },
        );
        proj
    }

    #[test]
    fn zero_or_negative_supply_is_not_replaced_by_default() {
        let proj = one_head_with_fire_pipe();
        for bad in [0.0_f32, -0.2, f32::NAN] {
            let rep = evaluate_project_nfpc103(&proj, Some(bad));
            assert_eq!(rep.status, NfpcStatus::NotEvaluable, "supply {bad}");
            assert!(!rep.source_supply_assumed);
            assert!(rep.source_supply_mpa != Some(0.45), "supply {bad} became 0.45");
            assert!(rep.critical_check.is_none());
            assert!(rep.status_reason.contains("0 이하"), "{}", rep.status_reason);
        }
    }

    #[test]
    fn no_heads_is_not_applicable_not_pass() {
        let mut proj = Project::blank();
        proj.add(
            0,
            Kind::Pipe {
                a: p2(0.0, 0.0),
                b: p2(10_000.0, 0.0),
                dia: 50.0,
                z: 2800.0,
                sys: PipeSys::Fire,
            },
        );
        let rep = evaluate_project_nfpc103(&proj, None);
        assert_eq!(rep.status, NfpcStatus::NotApplicable);
        assert!(
            rep.critical_check.is_none(),
            "no pressure may be printed for a building without heads"
        );
        assert!(rep.summary_line().starts_with("해당 없음"));
        let v = serde_json::to_value(&rep).unwrap();
        assert_eq!(v["status"], "not_applicable");
        assert!(v.get("all_pass").is_none());
    }

    #[test]
    fn heads_without_fire_piping_are_not_evaluable() {
        let mut proj = Project::blank();
        // Heads fed by heating-water pipe, as the offline auto-BIM route does today.
        proj.add(
            0,
            Kind::Pipe {
                a: p2(0.0, 0.0),
                b: p2(10_000.0, 0.0),
                dia: 50.0,
                z: 2800.0,
                sys: PipeSys::HwSupply,
            },
        );
        proj.add(
            0,
            Kind::Sprinkler {
                p: p2(10_000.0, 0.0),
                z: 2700.0,
            },
        );
        let rep = evaluate_project_nfpc103(&proj, None);
        assert_eq!(rep.status, NfpcStatus::NotEvaluable);
        assert_eq!(rep.fire_pipe_count, 0);
        assert!(rep.critical_check.is_none());
        assert!(rep.status_reason.contains("소화배관"));
    }

    #[test]
    fn expected_shortfall_stays_preliminary_and_names_the_assumptions() {
        let mut proj = one_head_with_fire_pipe();
        // Unreachable high heads must not enter the hydraulic calculation.
        proj.levels[1].elev = 40000.;
        let high = proj.add(
            1,
            Kind::Sprinkler {
                p: p2(0., 0.),
                z: 2700.,
            },
        );
        for supply in [Some(0.08), None] {
            let rep = evaluate_project_nfpc103(&proj, supply);
            assert_eq!(rep.status, NfpcStatus::Preliminary);
            assert_eq!(rep.shortfall_expected, supply.is_some());
            assert_ne!(rep.critical_head_id, Some(high));
            assert!(rep
                .checks
                .iter()
                .any(|c| c.code == "NFPC_UNREACHED" && c.element_ids == [high]));
            assert!(rep.status_reason.contains("실제 급수압") && rep.status_reason.contains("수원 위치"));
            assert!(rep.summary_line().contains(if supply.is_some() {
                "부족 예상"
            } else {
                "급수압 미입력"
            }));
            let v = serde_json::to_value(&rep).unwrap();
            assert_eq!(v["status"], "preliminary");
            assert!(!v.to_string().contains("meets_head_minimum"));
        }
    }
    #[test]
    fn critical_head_is_the_lowest_end_pressure_and_matches_the_reason() {
        let mut p = one_head_with_fire_pipe();
        p.levels[0].elev = 0.;
        p.levels[1].elev = 30000.;
        for l in 0..2 {
            let stub = p.add(
                l,
                Kind::Pipe {
                    a: p2(0., 0.),
                    b: p2(-250., 0.),
                    dia: 100.,
                    z: 2800.,
                    sys: PipeSys::Fire,
                },
            );
            p.get_mut(stub).unwrap().note = "RISER 1F->2F FP END=B".into();
        }
        p.add(
            1,
            Kind::Pipe {
                a: p2(0., 0.),
                b: p2(5000., 0.),
                dia: 100.,
                z: 2800.,
                sys: PipeSys::Fire,
            },
        );
        let tower = p.add(
            1,
            Kind::Sprinkler {
                p: p2(5000., 0.),
                z: 2700.,
            },
        );
        let rep = evaluate_project_nfpc103(&p, Some(0.38));
        assert_eq!(rep.critical_head_id, Some(tower), "{rep:?}");
        let c = rep.critical_check.as_ref().unwrap();
        assert!(c.end_pressure_mpa.unwrap() < 0.1 && c.static_elevation_mpa > 0.25);
        assert!(rep.status_reason.contains(&format!("#{tower}")));
        assert!(rep
            .summary_line()
            .contains(&format!("{:.3}", c.end_pressure_mpa.unwrap())));
    }

    #[test]
    fn source_does_not_depend_on_pipe_drawing_direction() {
        let build = |reverse: bool| {
            let mut proj = Project::blank();
            let (a, b) = if reverse {
                (p2(40_000.0, 0.0), p2(0.0, 0.0))
            } else {
                (p2(0.0, 0.0), p2(40_000.0, 0.0))
            };
            proj.add(
                0,
                Kind::Pipe {
                    a,
                    b,
                    dia: 50.0,
                    z: 2800.0,
                    sys: PipeSys::Fire,
                },
            );
            proj.add(
                0,
                Kind::Sprinkler {
                    p: p2(40_000.0, 0.0),
                    z: 2700.0,
                },
            );
            proj.add(
                0,
                Kind::Sprinkler {
                    p: p2(1_000.0, 0.0),
                    z: 2700.0,
                },
            );
            evaluate_project_nfpc103(&proj, None)
        };
        let f = build(false);
        let r = build(true);
        assert_eq!(f.critical_head_id, r.critical_head_id);
        assert!((f.critical_path_length_m - r.critical_path_length_m).abs() < 1e-3);
    }

    #[test]
    fn schedule_counts_only_the_heads_downstream_of_each_branch() {
        // 2 heads on each DN25 branch. A third affects only its own branch.
        let mut proj = Project::blank();
        proj.add(
            0,
            Kind::Pipe {
                a: p2(0.0, 0.0),
                b: p2(10_000.0, 0.0),
                dia: 50.0,
                z: 2800.0,
                sys: PipeSys::Fire,
            },
        );
        proj.add(
            0,
            Kind::Pipe {
                a: p2(5_000.0, 0.0),
                b: p2(5_000.0, 4_000.0),
                dia: 25.0,
                z: 2800.0,
                sys: PipeSys::Fire,
            },
        );
        proj.add(
            0,
            Kind::Pipe {
                a: p2(8_000.0, 0.0),
                b: p2(8_000.0, -4_000.0),
                dia: 25.0,
                z: 2800.0,
                sys: PipeSys::Fire,
            },
        );
        for (x, y) in [
            (5_000.0, 2_000.0),
            (5_000.0, 4_000.0),
            (8_000.0, -2_000.0),
            (8_000.0, -4_000.0),
        ] {
            proj.add(0, Kind::Sprinkler { p: p2(x, y), z: 2700.0 });
        }
        let r = evaluate_project_nfpc103(&proj, Some(0.6));
        assert!(r.schedule_over_table.is_empty(), "{r:?}");
        assert!(r.assumptions.iter().any(|a| a == SCHEDULE_BASIS));
        assert!(r
            .assumptions
            .iter()
            .any(|a| a.starts_with("동시개방 헤드 4개") && a.contains("가정")));
        assert!(r.summary_line().contains("수원 미상"));
        let v = serde_json::to_value(&r).unwrap();
        assert_eq!(v["design_heads"], 4);
        assert!(v.get("schedule_violations").is_none() && v.get("design_simultaneous_heads").is_none());
        proj.add(
            0,
            Kind::Sprinkler {
                p: p2(5000., 1000.),
                z: 2700.,
            },
        );
        let r = evaluate_project_nfpc103(&proj, Some(0.6));
        assert_eq!(r.schedule_over_table.len(), 1, "{r:?}");
        let x = &r.schedule_over_table[0];
        assert_eq!(
            (x.element_id, x.downstream_heads, x.limit, x.required_dn_mm),
            (proj.elements[1].id, 3, 2, 32.)
        );
        assert!(r.summary_line().contains("수리계산 필요"));
    }

    #[test]
    fn sanitary_result_says_it_is_estimated_and_gives_no_size_without_a_basis() {
        let empty = evaluate_project_sanitary_units(&Project::blank());
        assert_eq!(empty.basis, SanitaryBasis::NoBasis);
        assert!(empty.recommended_main_supply_dn_mm.is_none());
        assert!(empty.recommended_drain_stack_dn_mm.is_none());
        assert!(empty.recommended_vent_dn_mm.is_none());
        let v = serde_json::to_value(&empty).unwrap();
        assert!(v["recommended_main_supply_dn_mm"].is_null(), "{v}");
        assert_eq!(v["basis"], "no_basis");

        let mut pipe = Project::blank();
        pipe.add(
            0,
            Kind::Pipe {
                a: p2(0.0, 0.0),
                b: p2(100_000.0, 0.0),
                dia: 15.0,
                z: 2800.0,
                sys: PipeSys::ColdWater,
            },
        );
        let p = evaluate_project_sanitary_units(&pipe);
        assert_eq!(p.basis, SanitaryBasis::EstimatedFromPipeLength);
        assert!(
            p.basis_note.starts_with("추정값") && p.basis_note.contains("100.0 m"),
            "{}",
            p.basis_note
        );
        assert!(p.recommended_main_supply_dn_mm.is_some());

        let mut room = Project::blank();
        room.add(
            0,
            Kind::Room {
                a: p2(0.0, 0.0),
                b: p2(6_000.0, 4_000.0),
                name: "화장실".into(),
                num: "101".into(),
            },
        );
        let r = evaluate_project_sanitary_units(&room);
        assert_eq!(r.basis, SanitaryBasis::EstimatedFromRoomArea);
        assert!(
            r.basis_note.contains("면적") && r.basis_note.contains("2조"),
            "{}",
            r.basis_note
        );
    }
}
