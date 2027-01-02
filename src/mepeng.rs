//! MEP engineering calculations, auto-crossing resolution, vertical risers,
//! and builders work openings (BWO) detection.
//!
//! Pure Rust, compatible with both desktop and `wasm32` targets.

use crate::i18n::t;
use crate::model::{p2, seg_intersect, DuctSys, Kind, PipeSys, Project, P2};
use crate::theme;
use eframe::egui::{self, Color32, RichText};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::f32::consts::PI;

/// Read a calculation tag `KEY=<number><unit>` from an element note, such as
/// `AUTOROUTE Q=1650CMH` or `RISER L1->L3 FP HEADS=6`. Only whitespace-separated
/// tokens whose key is exactly `key` count (`EQ=5` is not `Q`); see [`note_val_unit`]
/// for the number and unit allowed. The unit is not converted here.
pub fn note_val(note: &str, key: &str) -> Option<f32> {
    note_val_unit(note, key).map(|(x, _)| x)
}

/// Units a tag may carry; anything else after the number makes the tag unreadable.
pub const TAG_UNITS: [&str; 7] = ["", "CMH", "LPM", "MM2","KW","W","V"];

/// The units each key accepts (gates-14): flows `Q` and `CHW` take LPM, CMH or none,
/// a cable area `A` takes MM2 or none, counts and zone numbers take none.
pub fn tag_units(key: &str) -> &'static [&'static str] {
    match key {
        "Q" | "CHW" => &["", "CMH", "LPM"],
        "A" => &["", "MM2"],
        _ => crate::engineering::units(key).unwrap_or(&[""]),
    }
}

/// `KEY=<number><unit>` from a note: a plain decimal number (no sign, comma or exponent)
/// followed by one of [`TAG_UNITS`] (any case), with the unit as written in
/// [`TAG_UNITS`]. `Q=1,319LPM`, `Q=1.3E3LPM` and `Q=5GPM` are `None`.
pub fn note_val_unit(note: &str, key: &str) -> Option<(f32, &'static str)> {
    note.split_whitespace().find_map(|tok| {
        let (k, v) = tok.split_once('=')?;
        if k != key {
            return None;
        }
        let num: String = v.chars().take_while(|c| c.is_ascii_digit() || *c == '.').collect();
        if num.is_empty() || num.matches('.').count() > 1 {
            return None;
        }
        let rest = &v[num.len()..];
        let unit = tag_units(key).iter().copied().find(|u| u.eq_ignore_ascii_case(rest))?;
        let x = num.parse::<f32>().ok()?;
        x.is_finite().then_some((x, unit))
    })
}

/// What the pipe check used: `Q 태그 n건, 유량 없음 m건 제외, 소화배관 k건 제외` (gate 5,
/// HYDRONICS and the hydronics table).
pub fn hydronic_basis(rep: &HydronicReport) -> String {
    let tagged = rep.rows.iter().filter(|r| r.flow_from_tag).count();
    let mut s=format!("Q 태그 {tagged}건, 유량 없음 {}건 제외, 소화배관 {}건 제외, 연결 장비 및 기구 등 {}건, 규격표에 없음 {}건 제외",rep.no_flow,rep.fire_skipped,rep.rows.len()-tagged,rep.unknown_size);
    s.push_str(&format!(", 배수관 {}건 압력 계산 제외",rep.sanitary_skipped));
    for warning in &rep.conflicts {s.push_str(&format!(" / {warning}"));}
    s
}

/// What the tray check used: `A 태그 n건, <a> mm2 가정 m건, 분전반 미연결 k건` (gate 6,
/// TRAYCHECK and the tray table).
pub fn tray_basis(rep: &TrayReport, assumed_mm2: f32) -> String {
    // 4C W2: communication trays are neither assumed nor unconnected; listed apart
    let power: Vec<&TrayCalcRow> = rep.rows.iter().filter(|r| r.sys.is_power()).collect();
    let tagged = power.iter().filter(|r| r.area_from_tag).count();
    let no_panel = power.iter().filter(|r| r.panel_id.is_none()).count();
    let mut s = format!("A 태그 {tagged}건, {assumed_mm2:.0} mm2 가정 {}건, 분전반 미연결 {no_panel}건", power.len() - tagged);
    let comm = rep.rows.len() - power.len();
    if comm > 0 {
        let missing = rep.rows.iter().filter(|r| !r.fill_judged()).count();
        s.push_str(&format!(", 통신 트레이 {comm}건 ({COMM_AREA_MISSING} {missing}건, {TRAY_DROP_NOT_APPLICABLE})"));
    }
    // 4C W6 rule E13: the fill rule and the KEC circuits' drop (not scored here)
    s.push_str(&format!(", 채움은 60% 단면적 기준({TRAY_SINGLE_LAYER_UNCHECKED})"));
    // 4C W6b: trays fed over a riser from another level's panel are counted apart
    // (one on a level with its own panel carries no load: it counts with no circuit)
    let unreviewed = |r: &TrayCalcRow| r.riser_from.as_ref().is_some_and(|f| !f.own_panel);
    let none = power.iter().filter(|r| r.worst_circuit.is_none() && !unreviewed(r)).count();
    let risers: Vec<&&TrayCalcRow> = power.iter().filter(|r| r.worst_circuit.is_none() && unreviewed(r)).collect();
    match &rep.worst {
        Some((id, c)) => s.push_str(&format!(", 전압강하는 KEC 회로 값(점수는 KEC): 합계/한도 최대 트레이 #{id} {}, {TRAY_NO_CIRCUIT} {none}건", c.text())),
        None if !power.is_empty() && risers.is_empty() => s.push_str(&format!(", 전압강하는 KEC 회로 값: 모든 전력 트레이 {TRAY_NO_CIRCUIT}")),
        None if !power.is_empty() => s.push_str(&format!(", 전압강하는 KEC 회로 값: {TRAY_NO_CIRCUIT} {none}건")),
        None => {}
    }
    // the longest such path (equal: the lower tray id, rows are in model order)
    let far = risers.iter().fold(None::<&&TrayCalcRow>, |best, r| match best {
        Some(b) if b.riser_from.as_ref().unwrap().path_m >= r.riser_from.as_ref().unwrap().path_m => Some(b),
        _ => Some(r),
    });
    if let Some(r) = far {
        let f = r.riser_from.as_ref().unwrap();
        s.push_str(&format!(", {TRAY_RISER_FED}에서 입상으로 이어진 트레이 {}건({TRAY_DROP_UNREVIEWED}, 최장 트레이 #{} {})", risers.len(), r.id, f.text()));
    }
    s
}

/// AHUs whose `CHW=` tag differs from the `Q=` tag of a chilled-water supply pipe ending
/// in their footprint (+150 mm): `(ahu, chw, pipe, q)` in LPM. Tags are the values the
/// routes were made with; a mismatch means one of them was edited.
pub fn chw_mismatches(proj: &Project) -> Vec<(u64, f32, u64, f32)> {
    let mut out = Vec::new();
    for e in &proj.elements {
        let Kind::Equip { p, w, d, rot, et: crate::model::EquipType::Ahu, .. } = &e.kind else { continue };
        let Some((chw, _)) = water_lpm(&e.note, "CHW") else { continue };
        // the turned outline (rot in radians, code-2) + 150 mm
        let quad = crate::mepnet::rect_quad(*p, w * 0.5, d * 0.5, *rot);
        let inside = |q: P2| crate::mepnet::point_gap(q, &quad) <= 150.0;
        for pe in proj.elements.iter().filter(|x| x.level == e.level) {
            let Kind::Pipe { a, b, sys: PipeSys::HwSupply, .. } = &pe.kind else { continue };
            if !(inside(*a) || inside(*b)) {
                continue;
            }
            let Some((q, _)) = pipe_q_lpm(&pe.note) else { continue };
            if (q - chw).abs() > chw * 0.01 {
                out.push((e.id, chw, pe.id, q));
            }
        }
    }
    out
}

/// A pipe's `Q=` tag in LPM (a CMH tag converted), and whether it was CMH.
pub fn pipe_q_lpm(note: &str) -> Option<(f32, bool)> {
    water_lpm(note, "Q")
}

/// A water flow tag (`Q` of a pipe, `CHW` of an AHU) in LPM: CMH is m3/h, x 1000 / 60;
/// LPM and a bare number are LPM. The bool says it was CMH.
pub fn water_lpm(note: &str, key: &str) -> Option<(f32, bool)> {
    match note_val_unit(note, key)? {
        (q, "CMH") => Some((q * 1000.0 / 60.0, true)),
        (q, _) => Some((q, false)),
    }
}

/// Standard nominal pipe diameters (DN, mm).
pub const STANDARD_PIPE_DNS: [f32; 14] = [
    15.0, 20.0, 25.0, 32.0, 40.0, 50.0, 65.0, 80.0, 100.0, 125.0, 150.0, 200.0, 250.0, 300.0,
];

/// Standard cable tray widths (mm).
pub const STANDARD_TRAY_WIDTHS: [f32; 10] = [
    100.0, 150.0, 200.0, 300.0, 400.0, 500.0, 600.0, 750.0, 900.0, 1000.0,
];

// ---------------------------------------------------------------------------
// 1. Hydronics (Hazen-Williams)
// ---------------------------------------------------------------------------

/// Roughness coefficient C for Hazen-Williams equation.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum PipeMaterial {
    Steel,
    Stainless,
    Copper,
    Pvc,
}

impl PipeMaterial {
    pub const ALL: [PipeMaterial; 4] = [PipeMaterial::Steel, PipeMaterial::Stainless, PipeMaterial::Copper, PipeMaterial::Pvc];

    pub fn name(self) -> &'static str {
        match self {
            PipeMaterial::Stainless => t("스테인리스 Su (C=140 가정)", "Stainless Su (assumed C=140)"),
            PipeMaterial::Steel => t("강관 (C=120)", "Steel (C=120)"),
            PipeMaterial::Copper => t("동관 (C=140)", "Copper (C=140)"),
            PipeMaterial::Pvc => t("PVC/배수 (C=150)", "PVC/Drain (C=150)"),
        }
    }

    pub fn c_factor(self) -> f32 {
        match self {
            PipeMaterial::Steel => 120.0,
            PipeMaterial::Stainless | PipeMaterial::Copper => 140.0,
            PipeMaterial::Pvc => 150.0,
        }
    }
}

/// Engineering status for calculation checks.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum CheckStatus {
    Ok,
    Warn,
    Over,
}

impl CheckStatus {
    pub fn label(self) -> &'static str {
        match self {
            CheckStatus::Ok => t("정상", "OK"),
            CheckStatus::Warn => t("주의", "WARN"),
            CheckStatus::Over => t("경고", "OVER"),
        }
    }

    pub fn color(self) -> Color32 {
        match self {
            CheckStatus::Ok => Color32::from_rgb(0x1E, 0x8C, 0x3C),
            CheckStatus::Warn => Color32::from_rgb(0xC8, 0x7A, 0x00),
            CheckStatus::Over => Color32::from_rgb(0xC8, 0x20, 0x20),
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct HydronicConfig {
    /// Maximum allowable velocity (m/s).
    pub max_velocity_ms: f32,
    /// Maximum allowable friction loss (Pa/m).
    pub max_friction_pa_m: f32,
    /// Default roughness material when not inferred from pipe system.
    pub material: PipeMaterial,
    /// Optional explicit flow override (LPM) applied uniformly when > 0.
    pub override_flow_lpm: f32,
    /// Filter by level index; `None` checks all levels.
    pub level: Option<usize>,
}

impl Default for HydronicConfig {
    fn default() -> Self {
        HydronicConfig {
            max_velocity_ms: 1.8,
            max_friction_pa_m: 350.0,
            material: PipeMaterial::Steel,
            override_flow_lpm: 0.0,
            level: None,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PipeCalcRow {
    pub id: u64,
    pub level: usize,
    pub sys: PipeSys,
    pub material: PipeMaterial,
    pub length_m: f32,
    pub current_dn: f32,
    pub flow_lpm: f32,
    pub velocity_ms: f32,
    pub friction_maq_m: f32,
    pub friction_pa_m: f32,
    pub head_loss_pa: f32,
    pub recommended_dn: f32,
    pub status: CheckStatus,
    /// The flow is the pipe's `Q=` tag, not the assumed velocity.
    #[serde(default)]
    pub flow_from_tag: bool,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct HydronicReport {
    pub rows: Vec<PipeCalcRow>,
    pub total_length_m: f32,
    pub total_head_loss_pa: f32,
    pub warn_count: usize,
    pub over_count: usize,
    pub resize_needed_count: usize,
    /// Fire pipes left out: they are sized by the heads they feed, not by water velocity.
    #[serde(default)]
    pub fire_skipped: usize,
    #[serde(default)]
    pub sanitary_skipped:usize,
    #[serde(default)]
    pub no_flow:usize,
    #[serde(default)]
    pub unknown_size:usize,
    #[serde(default)]
    pub conflicts:Vec<String>,
}

/// Bridge helper estimating domestic/sanitary design flow (LPM) from Hunter fixture units (FU).
pub fn default_sanitary_flow_from_fu(fu: f32, flush_valve_dominant: bool) -> Option<f32> {
    crate::nfpc::hunter_fu_to_lpm(fu, flush_valve_dominant)
}

fn material_for_sys(sys: PipeSys, fallback: PipeMaterial) -> PipeMaterial {
    match sys {
        PipeSys::Sanitary => PipeMaterial::Pvc,
        PipeSys::ColdWater => PipeMaterial::Stainless,
        PipeSys::HotWater => PipeMaterial::Copper,
        _ => fallback,
    }
}

/// Compute velocity (m/s) and Hazen-Williams friction loss (mAq/m, Pa/m).
pub fn hazen_williams(flow_lpm: f32, dia_mm: f32, c_factor: f32) -> (f32, f32, f32) {
    let d_m = (dia_mm.max(1.0)) * 0.001;
    let q_m3s = (flow_lpm.max(0.0)) / 60_000.0;
    let area = PI * d_m * d_m * 0.25;
    let velocity = if area > 0.0 { q_m3s / area } else { 0.0 };
    if q_m3s <= 0.0 || c_factor <= 0.0 {
        return (velocity, 0.0, 0.0);
    }
    let s = 10.67 * q_m3s.powf(1.852) / (c_factor.powf(1.852) * d_m.powf(4.8704));
    let pa_m = s * 9806.65;
    (velocity, s, pa_m)
}

/// Recommend the smallest standard pipe DN meeting both velocity and friction limits.
pub fn recommend_pipe_dn(flow_lpm: f32, c_factor: f32, max_v: f32, max_pa_m: f32) -> f32 {
    recommend_material_dn(PipeMaterial::Steel,flow_lpm,c_factor,max_v,max_pa_m).unwrap_or(300.0)
}

fn recommend_material_dn(mat:PipeMaterial, flow_lpm:f32, c_factor:f32,max_v:f32,max_pa_m:f32)->Option<f32>{
    let mut largest=None;
    for dn in [15.,20.,25.,30.,32.,40.,50.,60.,65.,75.,80.,100.,125.,150.,200.,250.,300.] {
        if mat==PipeMaterial::Steel && !STANDARD_PIPE_DNS.contains(&dn) {continue;}
        let Some(dim)=crate::mepdim::pipe_dim(mat,dn) else {continue};
        largest=Some(dn);
        let (v, _, pa_m) = hazen_williams(flow_lpm, dim.bore(), c_factor);
        if v <= max_v && pa_m <= max_pa_m {
            return Some(dn);
        }
    }
    largest
}

/// 2e 2.4 (storeys-11): what each chilled and hot water riser section carries in the
/// whole building, counted on the model (`mepnet::riser_groups`), by stub id.
pub fn riser_flows(proj: &Project) -> std::collections::BTreeMap<u64, f32> {
    if !proj.elements.iter().any(|e| e.note.starts_with("RISER ") && matches!(e.kind, Kind::Pipe { sys: PipeSys::HwSupply | PipeSys::HwReturn, .. })) {
        return std::collections::BTreeMap::new();
    }
    crate::mepnet::riser_groups(proj)
        .into_iter()
        .filter(|g| g.sized() && matches!(g.class, crate::mepnet::RunClass::Pipe(PipeSys::HwSupply | PipeSys::HwReturn)))
        .flat_map(|g| g.stubs.into_iter().map(|s| (s.id, s.carried)))
        .collect()
}

pub fn analyze_hydronics(proj: &Project, cfg: &HydronicConfig) -> HydronicReport {
    let mut report = HydronicReport::default();
    let flows=crate::airflow::design::water(proj);
    for e in &proj.elements {
        if let Some(lvl) = cfg.level {
            if e.level != lvl {
                continue;
            }
        }
        let Kind::Pipe { a, b, dia, sys, .. } = &e.kind else {
            continue;
        };
        let len_m = a.dist(*b) * 0.001;
        if len_m <= 1e-4 {
            continue;
        }
        if *sys == PipeSys::Fire {
            report.fire_skipped += 1;
            continue;
        }
        if *sys==PipeSys::Sanitary{report.sanitary_skipped+=1;continue}
        let mat = material_for_sys(*sys, cfg.material);
        let Some(flow)=flows.get(&e.id) else {report.no_flow+=1;continue;};
        if let Some(w)=&flow.conflict {report.conflicts.push(w.clone())}
        let Some(dim)=crate::mepdim::pipe_dim(mat,*dia) else {report.unknown_size+=1;continue;};
        let flow_lpm=flow.value;
        let flow_from_tag=flow.source=="Q 태그";
        let (v, maq_m, pa_m) = hazen_williams(flow_lpm,dim.bore(),mat.c_factor());
        let rec_dn = recommend_material_dn(mat,flow_lpm, mat.c_factor(), cfg.max_velocity_ms, cfg.max_friction_pa_m).unwrap_or(*dia);
        let status = if v > cfg.max_velocity_ms || pa_m > cfg.max_friction_pa_m {
            CheckStatus::Over
        } else if v > cfg.max_velocity_ms * 0.85 || pa_m > cfg.max_friction_pa_m * 0.85 {
            CheckStatus::Warn
        } else {
            CheckStatus::Ok
        };
        let head_loss_pa = pa_m * len_m;
        report.total_length_m += len_m;
        report.total_head_loss_pa += head_loss_pa;
        match status {
            CheckStatus::Warn => report.warn_count += 1,
            CheckStatus::Over => report.over_count += 1,
            CheckStatus::Ok => {}
        }
        if (rec_dn - *dia).abs() > 0.5 {
            report.resize_needed_count += 1;
        }
        report.rows.push(PipeCalcRow {
            id: e.id,
            level: e.level,
            sys: *sys,
            material: mat,
            length_m: len_m,
            current_dn: *dia,
            flow_lpm,
            velocity_ms: v,
            friction_maq_m: maq_m,
            friction_pa_m: pa_m,
            head_loss_pa,
            recommended_dn: rec_dn,
            status,
            flow_from_tag,
        });
    }
    report
}

/// Apply recommended pipe diameters from a hydronic report back into the project.
/// Returns the number of modified pipe elements.
pub fn apply_recommended_pipe_sizes(proj: &mut Project, report: &HydronicReport) -> usize {
    let mut changed = 0usize;
    let flows=crate::airflow::design::water(proj);
    for row in &report.rows {
        if row.sys==PipeSys::Fire || flows.get(&row.id).is_none_or(|f|f.value!=row.flow_lpm) {continue}
        if (row.recommended_dn - row.current_dn).abs() <= 0.5 {
            continue;
        }
        if let Some(elem) = proj.get_mut(row.id) {
            // studio-10: only the pipe the row was worked out for (same system and size)
            if let Kind::Pipe { dia, sys, .. } = &mut elem.kind {
                if *sys == row.sys && (*dia - row.current_dn).abs() <= 0.5 {
                    *dia = row.recommended_dn;
                    changed += 1;
                }
            }
        }
    }
    changed
}

// ---------------------------------------------------------------------------
// 1b. Critical Index Run (TDH & Balancing Valve Recommendations)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct BalancingValveRec {
    pub element_id: u64,
    pub level: usize,
    pub sys: PipeSys,
    pub sys_label: String,
    pub dn_mm: f32,
    pub excess_pressure_kpa: f32,
    pub valve_type: String,
    pub setting_pct: f32,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct IndexRunSummary {
    pub sys: PipeSys,
    pub sys_label: String,
    pub path_ids: Vec<u64>,
    pub total_length_m: f32,
    pub friction_loss_pa: f32,
    pub fitting_loss_pa: f32,
    pub equipment_loss_pa: f32,
    pub safety_factor: f32,
    pub total_drop_kpa: f32,
    pub required_tdh_m: f32,
    pub recommended_valve: Option<String>,
    pub static_head_m:f32,
    pub basis:String,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct CriticalHydronicReport {
    pub index_runs: Vec<IndexRunSummary>,
    pub balancing_valves: Vec<BalancingValveRec>,
    pub max_tdh_m: Option<f32>,
    pub notes:Vec<String>,
}

fn pipe_sys_label(sys: PipeSys) -> String {
    match sys {
        PipeSys::HwSupply => "HW-S".to_string(),
        PipeSys::HwReturn => "HW-R".to_string(),
        PipeSys::ColdWater => "CW".to_string(),
        PipeSys::HotWater => "HOT".to_string(),
        PipeSys::Sanitary => "SAN".to_string(),
        PipeSys::Fire => "FP".to_string(),
    }
}

#[derive(Clone, Default)]
struct WaterPath {
    ids: Vec<u64>,
    length: f32,
    pa: f32,
    rise: f32,
}
/// Match supply and return by the same coil ID. Never combine the worst
/// supply and the worst return when they belong to different coils.
pub fn analyze_critical_index_runs(proj: &Project, cfg: &HydronicConfig) -> CriticalHydronicReport {
    use crate::mepnet::{pipe_graph, RunClass};
    use crate::model::EquipType;
    use std::collections::{BTreeMap, BTreeSet};
    let mut report = CriticalHydronicReport {
        index_runs: vec![],
        balancing_valves: vec![],
        max_tdh_m: None,
        notes: vec![],
    };
    let flows = crate::airflow::design::water(proj);
    let active: BTreeSet<_> = proj
        .elements
        .iter()
        .filter_map(|e| {
            if let Kind::Pipe { sys, .. } = e.kind {
                Some(sys)
            } else {
                None
            }
        })
        .collect();
    let paths = |sys| -> Result<BTreeMap<u64, WaterPath>, String> {
        let g = pipe_graph(proj, RunClass::Pipe(sys));
        let mat = material_for_sys(sys, cfg.material);
        let closed = matches!(sys, PipeSys::HwSupply | PipeSys::HwReturn);
        let mut roots = g.sources.clone();
        if roots.is_empty() {
            roots.extend(&g.outlets)
        }
        if roots.is_empty() {
            roots.extend(
                proj.elements
                    .iter()
                    .filter(|e| {
                        matches!(
                            e.kind,
                            Kind::Equip {
                                et: EquipType::Pump | EquipType::Chiller,
                                ..
                            }
                        )
                    })
                    .flat_map(|e| g.device_nodes(e.id)),
            );
        }
        let mut ends = Vec::new();
        if closed {
            for e in &proj.elements {
                if matches!(
                    e.kind,
                    Kind::Equip {
                        et: EquipType::Ahu | EquipType::Fcu,
                        ..
                    }
                ) {
                    let ports = g.device_nodes(e.id).collect::<Vec<_>>();
                    if ports.len() > 1 {
                        return Err(format!("장비 #{} 접속점 불명확", e.id));
                    }
                    if let Some(&i) = ports.first() {
                        ends.push((e.id, i))
                    }
                }
            }
        }
        let open = g.open_ends();
        if roots.is_empty() && open.len() == 1 && !ends.is_empty() {
            roots.insert(open[0]);
        }
        if !closed {
            for (i, adj) in g.adj.iter().enumerate() {
                if adj.len() == 1 && !roots.contains(&i) {
                    ends.push((g.edges[adj[0].1].id, i))
                }
            }
        }
        if ends.is_empty() || roots.is_empty() {
            return Err("수원 또는 말단 경로 미확인".into());
        }
        let trace = g.trace(&roots, &BTreeMap::new());
        if trace.cyclic || trace.shared_source {
            return Err("루프 또는 여러 수원 유량 분담 미확인".into());
        }
        let walk = g.walk(roots);
        let mut out = BTreeMap::new();
        for (id, mut i) in ends {
            let root = walk.origin[i].ok_or_else(|| format!("#{id} 미연결"))?;
            let mut path = WaterPath {
                rise: (g.nodes[i].z - g.nodes[root].z) / 1000.,
                ..Default::default()
            };
            while let Some((j, k)) = walk.parent[i] {
                let edge = &g.edges[k];
                let q = flows
                    .get(&edge.id)
                    .ok_or_else(|| format!("#{} 유량 없음", edge.id))?
                    .value;
                let d = crate::mepdim::pipe_dim(mat, edge.w).ok_or_else(|| format!("#{} 안지름 미확인", edge.id))?;
                let len = edge.len_mm / 1000.;
                path.length += len;
                path.pa += hazen_williams(q, d.bore(), mat.c_factor()).2 * len;
                if path.ids.last() != Some(&edge.id) {
                    path.ids.push(edge.id)
                }
                i = j;
            }
            if !path.ids.is_empty() {
                out.insert(id, path);
            }
        }
        if out.is_empty() {
            return Err("경로 없음".into());
        }
        Ok(out)
    };
    for sys in [PipeSys::HwSupply, PipeSys::ColdWater, PipeSys::HotWater] {
        if !active.contains(&sys) {
            continue;
        }
        let name = pipe_sys_label(sys);
        let closed = sys == PipeSys::HwSupply;
        let returned = closed && active.contains(&PipeSys::HwReturn);
        let supply = match paths(sys) {
            Ok(x) => x,
            Err(e) => {
                report.notes.push(format!("{name} {e}, 양정 미산정"));
                continue;
            }
        };
        let ret = if returned {
            match paths(PipeSys::HwReturn) {
                Ok(r) if r.keys().eq(supply.keys()) => r,
                Err(e) => {
                    report.notes.push(format!("환수 {e}, 양정 미산정"));
                    continue;
                }
                _ => {
                    report.notes.push("공급·환수 말단 불일치, 양정 미산정".into());
                    continue;
                }
            }
        } else {
            BTreeMap::new()
        };
        let mut worst: Option<IndexRunSummary> = None;
        for (id, path) in supply {
            let mut ids = path.ids.clone();
            let (len, friction, device, rise, basis) = if closed {
                let other = ret.get(&id).unwrap_or(&path);
                ids.extend(other.ids.iter().rev().copied());
                (
                    path.length + other.length,
                    path.pa + other.pa,
                    35000.,
                    0.,
                    if returned {
                        "공급과 환수, 장비 35 kPa 가정"
                    } else {
                        "환수관 없음, 2배 가정, 장비 35 kPa 가정"
                    },
                )
            } else {
                (
                    path.length,
                    path.pa,
                    0.,
                    path.rise.max(0.),
                    "개방 계통, 말단압 제외, 장비 손실 0",
                )
            };
            let drop = (friction * 1.35 + device) * 1.15 + rise * 9806.65;
            let tdh = drop / 9806.65;
            if worst.as_ref().is_none_or(|v| tdh > v.required_tdh_m) {
                worst = Some(IndexRunSummary {
                    sys,
                    sys_label: name.clone(),
                    path_ids: ids,
                    total_length_m: len,
                    friction_loss_pa: friction,
                    fitting_loss_pa: friction * 0.35,
                    equipment_loss_pa: device,
                    safety_factor: 1.15,
                    total_drop_kpa: drop / 1000.,
                    required_tdh_m: tdh,
                    recommended_valve: None,
                    static_head_m: rise,
                    basis: format!("#{id} {basis}, 국부 손실 35%, 여유 1.15 가정, 밸브 설정 미확인"),
                });
            }
        }
        if let Some(row) = worst {
            report.max_tdh_m = Some(report.max_tdh_m.unwrap_or(0.).max(row.required_tdh_m));
            report.index_runs.push(row)
        }
    }
    if active.contains(&PipeSys::HwReturn) && !active.contains(&PipeSys::HwSupply) {
        report.notes.push("공급관 없음, 양정 미산정".into())
    }
    report
}

// ---------------------------------------------------------------------------
// 2. Electrical Cable Tray Analysis
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct TrayConfig {
    /// Assumed total cable cross-section area per tray segment (mm^2).
    pub cable_area_mm2: f32,
    /// Assumed cable mass per unit length per tray segment (kg/m).
    pub cable_weight_kg_m: f32,
    /// Target fill ratio (%) when recommending a tray width.
    pub target_fill_pct: f32,
    /// Filter by level index; `None` checks all levels.
    pub level: Option<usize>,
}

impl Default for TrayConfig {
    fn default() -> Self {
        TrayConfig {
            cable_area_mm2: 12_000.0,
            cable_weight_kg_m: 18.0,
            target_fill_pct: 40.0,
            level: None,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct TrayCalcRow {
    pub id: u64,
    pub level: usize,
    pub width_mm: f32,
    pub height_mm: f32,
    pub length_m: f32,
    pub tray_area_mm2: f32,
    pub fill_pct: f32,
    pub weight_kg_m: f32,
    pub total_weight_kg: f32,
    pub recommended_width_mm: f32,
    pub fill_status: CheckStatus,
    /// 4C W6 rule E13: of the KEC circuits traced on this tray, the one with the largest
    /// total drop / limit (`None`: no circuit passes, or a communication tray).
    #[serde(default)]
    pub worst_circuit: Option<TrayCircuit>,
    /// Run length from the feeding panel to the far end of this tray along the trays (m);
    /// for trays no panel reaches, the longest path in their connected group.
    #[serde(default)]
    pub feeder_len_m: f32,
    /// The panel or tray riser stub feeding this tray (`None`: nothing feeds it, `분전반
    /// 미연결`, the same trays as gate 2's `TRAY_NO_PANEL`).
    #[serde(default)]
    pub panel_id: Option<u64>,
    /// Cable cross-section used for the fill (mm2): the tray's `A=` tag, else the assumption.
    #[serde(default)]
    pub cable_area_mm2: f32,
    #[serde(default)]
    pub area_from_tag: bool,
    /// Tray system (4C W2). A communication tray has no feeder, no voltage drop and a
    /// fill only from its `A=` tag (rule 3); not written for power.
    #[serde(default, skip_serializing_if = "crate::model::TraySys::is_power")]
    pub sys: crate::model::TraySys,
    /// 4C W6b: no circuit passes this power tray and it is fed over a tray riser from a
    /// panel on another level: that panel and the path length (its drop is not reviewed:
    /// the KEC loads are on their own level's panel, a virtual one on a level without).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub riser_from: Option<TrayRiserFeed>,
}

/// 4C W6b: the panel on another level a power tray is fed from over a tray riser.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TrayRiserFeed {
    pub panel_id: u64,
    /// `EP-1(1F)` (`이름 없는 분전반 #id(1F)` for a panel without a name).
    pub panel: String,
    /// Run length from that panel to the far end of the tray, m (the tray's feeder length).
    pub path_m: f32,
    /// 5B-2 (w6b review later-2): the tray's own level has a panel, so every load there is
    /// on that panel's circuits and none is fed over this tray: no drop is left unchecked.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub own_panel: bool,
}

impl TrayRiserFeed {
    /// `다른 층 분전반 EP-1(1F)에서 입상으로 이어진 경로 205.2 m`.
    pub fn text(&self) -> String {
        format!("{TRAY_RISER_FED} {}에서 입상으로 이어진 경로 {:.1} m", self.panel, self.path_m)
    }
}

/// `EP-1(1F)`: a panel's name and level (`이름 없는 분전반 #id` without a name).
pub fn panel_label(proj: &Project, e: &crate::model::Element) -> String {
    let name = match &e.kind {
        Kind::Panel { name, .. } if !name.trim().is_empty() => name.trim().to_string(),
        _ => format!("이름 없는 분전반 #{}", e.id),
    };
    format!("{name}({})", proj.level_name(e.level))
}

/// 4C W6b: power trays no KEC circuit passes that are fed over a tray riser from a panel
/// on another level: (tray id, level, feed), in tray id order. `circuits` is
/// [`tray_circuits`] of the same model.
pub fn riser_fed_trays(proj: &Project, feeds: &crate::mepnet::TrayFeeds, circuits: &std::collections::BTreeMap<u64, Vec<TrayCircuit>>) -> Vec<(u64, usize, TrayRiserFeed)> {
    let mut out = Vec::new();
    if feeds.origin.is_empty() {
        return out;
    }
    // one pass over the model (Project::get is a scan)
    let panels: std::collections::BTreeSet<u64> = feeds.origin.values().copied().collect();
    let mut by_id: std::collections::BTreeMap<u64, &crate::model::Element> = std::collections::BTreeMap::new();
    for e in &proj.elements {
        if feeds.origin.contains_key(&e.id) || panels.contains(&e.id) {
            by_id.insert(e.id, e);
        }
    }
    let with_panel: std::collections::BTreeSet<usize> = proj.elements.iter().filter(|e| matches!(e.kind, Kind::Panel { .. })).map(|e| e.level).collect();
    for (&tray, &panel) in &feeds.origin {
        if circuits.get(&tray).is_some_and(|c| !c.is_empty()) {
            continue;
        }
        let (Some(e), Some(p), Some(&(len, _))) = (by_id.get(&tray), by_id.get(&panel), feeds.trays.get(&tray)) else { continue };
        // a panel of the same level reached back over a riser is not another level's
        if p.level == e.level || !matches!(&e.kind, Kind::Tray { a, b, sys, .. } if sys.is_power() && a.dist(*b) * 0.001 > 1e-4) {
            continue;
        }
        out.push((tray, e.level, TrayRiserFeed { panel_id: panel, panel: panel_label(proj, p), path_m: len, own_panel: with_panel.contains(&e.level) }));
    }
    out
}

impl TrayCalcRow {
    /// `분전반 미연결` when no panel feeds the tray, otherwise empty. A communication
    /// tray needs no panel (rule 2): `통신 케이블 단면 미입력` when its fill is not judged.
    pub fn feeder_note(&self) -> &'static str {
        if !self.sys.is_power() {
            if self.fill_judged() { "" } else { COMM_AREA_MISSING }
        } else if self.panel_id.is_none() {
            "분전반 미연결"
        } else {
            ""
        }
    }
}

impl TrayCalcRow {
    /// Is the fill judged? Always for power; for communication only with an `A=` tag.
    pub fn fill_judged(&self) -> bool {
        self.sys.is_power() || self.area_from_tag
    }
}

/// Row note of a communication tray without an `A=` tag (4C W2 rule 3).
pub const COMM_AREA_MISSING: &str = "통신 케이블 단면 미입력";
/// 4C W6: a power tray no KEC circuit is traced on.
pub const TRAY_NO_CIRCUIT: &str = "지나는 회로 없음";
/// 4C W6b: head of a power tray fed over a tray riser from a panel on another level.
pub const TRAY_RISER_FED: &str = "다른 층 분전반";
/// 4C W6b: the voltage drop along such a path is judged nowhere.
pub const TRAY_DROP_UNREVIEWED: &str = "전압강하 미검토";
/// 5B-2: such a tray on a level with its own panel carries no load (its loads are on
/// that panel's circuits), so there is no drop to check.
pub const TRAY_NO_LOAD_BEYOND: &str = "너머에 부하 없음(이 층 부하는 이 층 분전반 회로로 검토)";
/// 4C W6: a communication tray carries no power circuit.
pub const TRAY_DROP_NOT_APPLICABLE: &str = "전압강하 해당 없음";
/// 4C W6 rule E13: the fill is the 60 % cross-section rule until a cable diameter table
/// allows `sum of diameters <= inner width`.
pub const TRAY_SINGLE_LAYER_UNCHECKED: &str = "단층 포설 미확인";

/// 4C W6 rule E13: one KEC circuit (branch or MDB feeder) on a tray: its total drop and
/// limit from the KEC report (the same cable, current and length as the schedule).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TrayCircuit {
    /// `EP-101 C3 AHU-101` or `EP-201 Main Feeder`.
    pub name: String,
    pub total_drop_pct: f32,
    pub limit_pct: f32,
}

impl TrayCircuit {
    /// Total drop / limit (above 1 fails the KEC check, which scores it).
    pub fn ratio(&self) -> f32 {
        if self.limit_pct > 0.0 { self.total_drop_pct / self.limit_pct } else { 0.0 }
    }
    /// `EP-101 C3 AHU-101 2.32% / 5.00%`.
    pub fn text(&self) -> String {
        format!("{} {:.2}% / {:.2}%", self.name, self.total_drop_pct, self.limit_pct)
    }
}

impl TrayCalcRow {
    /// The voltage drop column: the worst circuit, [`TRAY_NO_CIRCUIT`] or, for a
    /// communication tray, [`TRAY_DROP_NOT_APPLICABLE`].
    pub fn drop_text(&self) -> String {
        match &self.worst_circuit {
            _ if !self.sys.is_power() => TRAY_DROP_NOT_APPLICABLE.to_string(),
            Some(c) => c.text(),
            None => match &self.riser_from {
                Some(r) if r.own_panel => format!("{}, {TRAY_NO_LOAD_BEYOND}", r.text()),
                Some(r) => format!("{}, {TRAY_DROP_UNREVIEWED}", r.text()),
                None => TRAY_NO_CIRCUIT.to_string(),
            },
        }
    }
}

/// Every KEC circuit traced on the trays: tray id -> circuits (4C W6).
pub fn tray_circuits(kec: &crate::kecpanel::KecProjectReport) -> std::collections::BTreeMap<u64, Vec<TrayCircuit>> {
    let mut out: std::collections::BTreeMap<u64, Vec<TrayCircuit>> = std::collections::BTreeMap::new();
    for p in &kec.panels {
        for b in &p.branches {
            let c = TrayCircuit { name: format!("{} C{} {}", p.panel_tag, b.circuit_no, b.circuit_name), total_drop_pct: b.selection.voltage_drop_pct, limit_pct: b.selection.allowed_drop_pct };
            for id in &b.tray_ids {
                out.entry(*id).or_default().push(c.clone());
            }
        }
        if !p.no_load {
            let c = TrayCircuit { name: format!("{} Main Feeder", p.panel_tag), total_drop_pct: p.main_breaker.voltage_drop_pct, limit_pct: p.main_breaker.allowed_drop_pct };
            for id in &p.feeder_tray_ids {
                out.entry(*id).or_default().push(c.clone());
            }
        }
    }
    out
}

/// The worst run of one panel (or of one group of trays no panel reaches).
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct TrayFeeder {
    pub panel_id: Option<u64>,
    pub worst_len_m: f32,
    pub tray_id: u64,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct TrayReport {
    pub rows: Vec<TrayCalcRow>,
    pub total_length_m: f32,
    pub total_weight_kg: f32,
    pub warn_count: usize,
    pub over_count: usize,
    #[serde(default)]
    pub feeders: Vec<TrayFeeder>,
    /// 4C W6: the tray whose worst circuit has the largest total drop / limit.
    #[serde(default)]
    pub worst: Option<(u64, TrayCircuit)>,
}

pub fn recommend_tray_width(cable_area_mm2: f32, height_mm: f32, target_fill_pct: f32) -> f32 {
    let h = height_mm.max(25.0);
    let target = (target_fill_pct / 100.0).clamp(0.1, 0.9);
    let needed_w = cable_area_mm2 / (h * target);
    for w in STANDARD_TRAY_WIDTHS {
        if w >= needed_w {
            return w;
        }
    }
    *STANDARD_TRAY_WIDTHS.last().unwrap_or(&1000.0)
}

pub fn analyze_cable_trays(proj: &Project, cfg: &TrayConfig) -> TrayReport {
    let mut report = TrayReport::default();
    let picked: Vec<(usize, u64)> = proj
        .elements
        .iter()
        .enumerate()
        .filter(|(_, e)| cfg.level.is_none_or(|l| e.level == l))
        .filter(|(_, e)| matches!(&e.kind, Kind::Tray { a, b, .. } if a.dist(*b) * 0.001 > 1e-4))
        .map(|(i, e)| (i, e.id))
        .collect();
    // 4C W3: the same tray graph as the circuits (mepnet::tray_feeds, decision 2.1)
    let feeds = crate::mepnet::tray_feeds(proj, None);
    // 4C W6 rule E13: the voltage drop is the KEC circuits' (no 63 A, 1.15 ohm/km run)
    let circuits = if picked.is_empty() { Default::default() } else { tray_circuits(&crate::kecpanel::evaluate_kec_project(proj, None)) };
    let riser_fed: std::collections::BTreeMap<u64, TrayRiserFeed> = riser_fed_trays(proj, &feeds, &circuits).into_iter().map(|(id, _, f)| (id, f)).collect();
    let feeders = feeds.trays;

    for &(idx, _) in &picked {
        let e = &proj.elements[idx];
        let Kind::Tray { a, b, w, h, sys, .. } = &e.kind else {
            continue;
        };
        let comm = !sys.is_power();
        let len_m = a.dist(*b) * 0.001;
        // 4C W2 rules 2-4: a communication tray has no feeder and no voltage drop
        let (feeder_len_m, panel_id) = if comm { (0.0, None) } else { feeders.get(&e.id).copied().unwrap_or((len_m, None)) };
        let tag_area = note_val(&e.note, "A");
        // rule 3: no assumed cable section for a communication tray
        let cable_area = if comm { tag_area.unwrap_or(0.0) } else { tag_area.unwrap_or(cfg.cable_area_mm2) };
        let tray_area = (w * h).max(1.0);
        // Avoid rounding 15000 / 25000 to 0.600000024 before comparing
        // the percentage with the inclusive 60% limit.
        let fill_pct = (f64::from(cable_area) * 100. / f64::from(tray_area)) as f32;
        let fill_status = if fill_pct > 60.0 {
            CheckStatus::Over
        } else if fill_pct >= 40.0 {
            CheckStatus::Warn
        } else {
            CheckStatus::Ok
        };

        // the passing circuit with the largest total / limit (equal: the first by panel
        // and circuit order); a communication tray carries none
        let worst_circuit = if comm {
            None
        } else {
            circuits.get(&e.id).and_then(|cs| cs.iter().fold(None::<&TrayCircuit>, |best, c| match best {
                Some(b) if b.ratio() >= c.ratio() => Some(b),
                _ => Some(c),
            })).cloned()
        };

        let rec_w = recommend_tray_width(cable_area, *h, cfg.target_fill_pct);
        // the assumed cable weight is a power cable's; none is assumed for communication
        let weight_kg_m = if comm { 0.0 } else { cfg.cable_weight_kg_m };
        let total_w = weight_kg_m * len_m;

        report.total_length_m += len_m;
        report.total_weight_kg += total_w;
        if let Some(c) = &worst_circuit {
            if report.worst.as_ref().is_none_or(|(_, w)| c.ratio() > w.ratio()) {
                report.worst = Some((e.id, c.clone()));
            }
        }
        match fill_status {
            CheckStatus::Warn => report.warn_count += 1,
            CheckStatus::Over => report.over_count += 1,
            CheckStatus::Ok => {}
        }

        report.rows.push(TrayCalcRow {
            id: e.id,
            level: e.level,
            width_mm: *w,
            height_mm: *h,
            length_m: len_m,
            tray_area_mm2: tray_area,
            fill_pct,
            weight_kg_m,
            total_weight_kg: total_w,
            recommended_width_mm: rec_w,
            fill_status,
            worst_circuit,
            feeder_len_m,
            panel_id,
            cable_area_mm2: cable_area,
            area_from_tag: tag_area.is_some(),
            sys: *sys,
            riser_from: riser_fed.get(&e.id).cloned(),
        });
    }
    // the worst run of each panel, and of each group no panel reaches
    let mut groups: Vec<TrayFeeder> = Vec::new();
    for row in report.rows.iter().filter(|r| r.sys.is_power()) {
        let slot = groups.iter_mut().find(|f| {
            f.panel_id == row.panel_id && (row.panel_id.is_some() || (f.worst_len_m - row.feeder_len_m).abs() < 1e-3)
        });
        // 4C W6: the longest run (no voltage drop of its own any more)
        match slot {
            Some(f) if row.feeder_len_m > f.worst_len_m => {
                f.worst_len_m = row.feeder_len_m;
                f.tray_id = row.id;
            }
            Some(_) => {}
            None => groups.push(TrayFeeder { panel_id: row.panel_id, worst_len_m: row.feeder_len_m, tray_id: row.id }),
        }
    }
    report.feeders = groups;
    report
}

// ---------------------------------------------------------------------------
// 3. Auto-Crossing Offset Generator
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct CrossingResult {
    pub resolved_count: usize,
    /// The first piece keeps the original id. Generated sleeve references
    /// follow the pieces that still pass through their walls.
    pub removed_ids: Vec<u64>,
    /// The three pieces of each resolved crossing; the first is the original id.
    pub created_ids: Vec<u64>,
    pub details: Vec<String>,
    /// Crossings found (each pair once).
    #[serde(default)]
    pub found: usize,
    /// Left alone because the piece is shorter than the bridge needs.
    #[serde(default)]
    pub too_short: usize,
    /// Left for a second run: the piece was already split for another crossing in this run.
    #[serde(default)]
    pub already_split: usize,
}

impl CrossingResult {
    /// Crossings still in the model after this run.
    pub fn remaining(&self) -> usize {
        self.found - self.resolved_count
    }
    /// `CROSSING 교차 n곳: 푼 a, 남은 b` plus why the rest were skipped.
    pub fn message(&self) -> String {
        let mut s = format!("CROSSING 교차 {}곳: 푼 {}, 남은 {}", self.found, self.resolved_count, self.remaining());
        let mut why = Vec::new();
        if self.too_short > 0 {
            why.push(format!("조각이 짧아 건너뜀 {}", self.too_short));
        }
        if self.already_split > 0 {
            why.push(format!("이번에 나눈 조각이라 다음 실행에서 처리 {}", self.already_split));
        }
        if !why.is_empty() {
            s.push_str(&format!(" ({})", why.join(", ")));
        }
        s
    }
}

/// Priority: higher number stays fixed, lower number yields (splits & offsets).
/// Duct (3) > Tray (2) > Pipe (1).
fn mep_priority(kind: &Kind) -> Option<u8> {
    match kind {
        Kind::Duct { .. } => Some(3),
        Kind::Tray { .. } => Some(2),
        Kind::Pipe { .. } => Some(1),
        _ => None,
    }
}

fn linear_z_range(kind: &Kind) -> Option<(f32, f32, f32)> {
    match kind {
        Kind::Duct { h, z, .. } => Some((z - h * 0.5, z + h * 0.5, *z)),
        Kind::Tray { h, z, .. } => Some((z - h * 0.5, z + h * 0.5, *z)),
        Kind::Pipe { dia, z, .. } => Some((z - dia * 0.5, z + dia * 0.5, *z)),
        _ => None,
    }
}

fn clone_with_ends_z(kind: &Kind, na: P2, nb: P2, nz: f32) -> Option<Kind> {
    match kind {
        Kind::Duct { w, h, sys, .. } => Some(Kind::Duct { a: na, b: nb, w: *w, h: *h, z: nz, sys: *sys }),
        Kind::Tray { w, h, sys, .. } => Some(Kind::Tray { a: na, b: nb, w: *w, h: *h, z: nz, sys: *sys }),
        Kind::Pipe { dia, sys, .. } => Some(Kind::Pipe { a: na, b: nb, dia: *dia, z: nz, sys: *sys }),
        _ => None,
    }
}

/// Resolve colliding linear MEP crossings by splitting the lower-priority element
/// (Duct > Tray > Pipe) into approach + offset bridge (duck-under/jump-over) + return segments.
pub fn auto_resolve_crossings(proj: &mut Project, level: Option<usize>, clearance_mm: f32) -> CrossingResult {
    let mut res = CrossingResult::default();
    let clear = clearance_mm.max(20.0);

    // Collect candidate pairs on the same level.
    let mut pending: Vec<(u64, u64, P2, f32, f32)> = vec![];
    let n = proj.elements.len();
    for i in 0..n {
        let ea = &proj.elements[i];
        if let Some(lvl) = level {
            if ea.level != lvl {
                continue;
            }
        }
        let Some(pa) = mep_priority(&ea.kind) else { continue };
        let Some((aa, ab)) = ea.ends() else { continue };
        let Some((az0, az1, _)) = linear_z_range(&ea.kind) else { continue };

        for j in (i + 1)..n {
            let eb = &proj.elements[j];
            if eb.level != ea.level {
                continue;
            }
            let Some(pb) = mep_priority(&eb.kind) else { continue };
            if pa == pb {
                continue;
            }
            let Some((ba, bb)) = eb.ends() else { continue };
            let Some((bz0, bz1, _)) = linear_z_range(&eb.kind) else { continue };

            // Check Z overlap with clearance.
            if az1 + clear <= bz0 || bz1 + clear <= az0 {
                continue;
            }
            let Some(ip) = seg_intersect(aa, ab, ba, bb) else { continue };

            // Exclude intersections right at endpoints (likely intentional joins).
            let end_margin = 50.0;
            if ip.dist(aa) < end_margin || ip.dist(ab) < end_margin || ip.dist(ba) < end_margin || ip.dist(bb) < end_margin {
                continue;
            }

            let (fixed_id, yield_id, fixed_z0, fixed_z1) = if pa > pb {
                (ea.id, eb.id, az0, az1)
            } else {
                (eb.id, ea.id, bz0, bz1)
            };
            pending.push((fixed_id, yield_id, ip, fixed_z0, fixed_z1));
        }
    }

    let mut handled_yields: BTreeSet<u64> = BTreeSet::new();
    res.found = pending.len();
    for (fixed_id, yield_id, ip, fixed_z0, fixed_z1) in pending {
        if handled_yields.contains(&yield_id) {
            res.already_split += 1;
            continue;
        }
        let Some(y_elem) = proj.get(yield_id).cloned() else { continue };
        let Some((ya, yb)) = y_elem.ends() else { continue };
        let Some((yz0, yz1, yz)) = linear_z_range(&y_elem.kind) else { continue };
        let y_half_h = (yz1 - yz0) * 0.5;
        let fixed_half_w = proj.get(fixed_id).map(|e| e.width() * 0.5).unwrap_or(150.0);

        let bridge_half = fixed_half_w + clear;
        let total_len = ya.dist(yb);
        if total_len < bridge_half * 2.5 {
            res.too_short += 1;
            continue;
        }
        let dir = (yb - ya).norm();
        let p1 = ip - dir * bridge_half;
        let p2_ = ip + dir * bridge_half;

        // Prefer duck-under if there is headroom above floor, otherwise jump-over.
        let duck_z = fixed_z0 - clear - y_half_h;
        let jump_z = fixed_z1 + clear + y_half_h;
        let offset_z = if duck_z >= 300.0 { duck_z } else { jump_z };

        let Some(k1) = clone_with_ends_z(&y_elem.kind, ya, p1, yz) else { continue };
        let Some(k2) = clone_with_ends_z(&y_elem.kind, p1, p2_, offset_z) else { continue };
        let Some(k3) = clone_with_ends_z(&y_elem.kind, p2_, yb, yz) else { continue };

        // The first piece keeps the id. Repair sleeve bindings after all cuts.
        if let Some(e) = proj.get_mut(yield_id) {
            e.kind = k1;
        }
        let id1 = yield_id;
        let id2 = proj.add(y_elem.level, k2);
        let id3 = proj.add(y_elem.level, k3);

        // the pieces keep the element's mark and calculation tags
        for id in [id1, id2, id3] {
            if let Some(piece) = proj.get_mut(id) {
                piece.mark = y_elem.mark.clone();
                piece.note = if id == id2 {
                    format!("{} AUTO-CROSSING #{} (z={:.0}->{:.0})", y_elem.note, fixed_id, yz, offset_z).trim_start().to_string()
                } else {
                    y_elem.note.clone()
                };
            }
        }

        handled_yields.insert(yield_id);
        res.resolved_count += 1;
        res.created_ids.extend([id1, id2, id3]);
        res.details.push(format!(
            "#{} vs #{} @ ({:.0}, {:.0}) -> z {:.0} -> {:.0}mm",
            fixed_id, yield_id, ip.x, ip.y, yz, offset_z
        ));
    }
    rebind_split_sleeves(proj, &res.created_ids);
    res
}

/// A split keeps the original id on only one piece. Resolve the wall on
/// the final geometry and leave other walls, notes and hand marks alone.
fn rebind_split_sleeves(proj: &mut Project, pieces: &[u64]) {
    let splits: BTreeMap<_, _> = pieces.chunks_exact(3).map(|p| (p[0], p)).collect();
    if splits.is_empty() || !proj.elements.iter().any(managed_bwo) { return; }
    let hits = detect_bwo_openings(proj, 0.0);
    for e in proj.elements.iter_mut().filter(|e| managed_bwo(e)) {
        let Some((wall, old)) = bwo_marker_ids(&e.note) else { continue };
        if !old.iter().any(|id| splits.contains_key(id)) { continue; }
        let mut services = Vec::new();
        for id in old {
            if let Some(parts) = splits.get(&id) {
                services.extend(parts.iter().copied().filter(|part| hits.iter().any(|o|
                    o.level == e.level && o.wall_id == wall && o.service_id == *part)));
            } else {
                services.push(id);
            }
        }
        if !services.is_empty() {
            bind_bwo(e, wall, &services);
        }
    }
}

// ---------------------------------------------------------------------------
// 4. Vertical Risers & BWO (Builders Work Openings)
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum RiserKind {
    DuctSupply,
    DuctReturn,
    DuctExhaust,
    Pipe(PipeSys),
    Tray,
}

impl RiserKind {
    pub fn name(self) -> &'static str {
        match self {
            RiserKind::DuctSupply => t("급기 덕트 입상", "Supply Duct Riser"),
            RiserKind::DuctReturn => t("환기 덕트 입상", "Return Duct Riser"),
            RiserKind::DuctExhaust => t("배기 덕트 입상", "Exhaust Duct Riser"),
            RiserKind::Pipe(s) => s.name(),
            RiserKind::Tray => t("케이블 트레이 입상", "Cable Tray Riser"),
        }
    }

    /// Short fixed code used in riser notes (the same in every language).
    pub fn code(self) -> &'static str {
        match self {
            RiserKind::DuctSupply => "SA",
            RiserKind::DuctReturn => "RA",
            RiserKind::DuctExhaust => "EA",
            RiserKind::Pipe(PipeSys::HwSupply) => "HW-S",
            RiserKind::Pipe(PipeSys::HwReturn) => "HW-R",
            RiserKind::Pipe(PipeSys::ColdWater) => "CW",
            RiserKind::Pipe(PipeSys::HotWater) => "HOT",
            RiserKind::Pipe(PipeSys::Sanitary) => "SAN",
            RiserKind::Pipe(PipeSys::Fire) => "FP",
            RiserKind::Tray => "TRAY",
        }
    }
}

/// Length of a riser stub: the piece of a riser drawn on each level (mm).
pub const RISER_STUB_MM: f32 = 200.0;

/// A riser drawn as one short stub per level, all at the same plan position.
#[derive(Clone, Debug)]
pub struct RiserSpec {
    pub kind: RiserKind,
    /// Inner end of every stub: where the level's main starts.
    pub x: f32,
    pub y: f32,
    /// Stub height on each storey of `levels` (the main's height on that storey).
    pub z_by_level: Vec<f32>,
    /// Size on each level: pipe DN in `.0`, or duct/tray width and height.
    pub size_by_level: Vec<(f32, f32)>,
    /// Direction from the inner end to the outer end, the riser itself (unit vector).
    pub dir: P2,
    /// 2e 1.1: the storeys of the riser, lowest first (by floor height).
    pub levels: Vec<usize>,
    /// Calculation tags per level appended to the note, e.g. `Q=388.5LPM`.
    pub tag: Vec<String>,
}

/// The riser kind a run would be a stub of.
fn riser_kind_of(k: &Kind) -> Option<RiserKind> {
    match k {
        Kind::Duct { sys: DuctSys::Supply, .. } => Some(RiserKind::DuctSupply),
        Kind::Duct { sys: DuctSys::Return, .. } => Some(RiserKind::DuctReturn),
        Kind::Duct { sys: DuctSys::Exhaust, .. } => Some(RiserKind::DuctExhaust),
        Kind::Pipe { sys, .. } => Some(RiserKind::Pipe(*sys)),
        Kind::Tray { .. } => Some(RiserKind::Tray),
        _ => None,
    }
}

/// Is there a riser stub of `kind` on `level` with an end at `a` (1 mm)? A second run
/// of RISER or SHAFT at the same spot skips it (3, commands-17).
pub fn riser_stub_at(proj: &Project, level: usize, kind: RiserKind, a: P2) -> bool {
    proj.elements.iter().any(|e| {
        e.level == level
            && e.note.starts_with("RISER ")
            && riser_kind_of(&e.kind) == Some(kind)
            && e.ends().is_some_and(|(p, q)| p.dist(a) < 1.0 || q.dist(a) < 1.0)
    })
}

pub(crate) fn riser_level_word(name: &str) -> String {
    name.split_whitespace().collect::<Vec<_>>().join("_")
}

/// 2e 1.1: the span of a riser in its note: the lowest and the top storey's names
/// (`1F->3F`), spaces in a name written `_` so the note stays one word per field.
pub fn riser_span_word(proj: &Project, lo: usize, hi: usize) -> String {
    let n = |l: usize| riser_level_word(&proj.level_name(l));
    format!("{}->{}", n(lo), n(hi))
}

/// Plan both sides against the original model. Inserting a lower stub first
/// must not turn it into an apparently live neighbour of the shared landing.
/// Keep the legacy span readable. A directional override takes precedence.
fn prepare_landings(proj: &mut Project, kind: RiserKind, inner: P2, at: P2, levels: &[usize]) -> Result<Vec<Option<u64>>, String> {
    let mut reuse = vec![None; levels.len()];
    if levels.len() < 2 && inner == at {
        return Ok(reuse);
    }
    let columns = proj.storey_columns();
    // Even in one tower a skipped stub must have the requested OUT.
    // Only the directional note updates require a shared landing.
    let mut changes = Vec::new();
    let mut links = None;
    for (i, &level) in levels.iter().enumerate() {
        // SHAFT specifies an inner connection AND an outer axis. An existing
        // axis can be reused even if its stub faces the opposite direction.
        if !riser_stub_at(proj, level, kind, inner) && (inner == at || !riser_stub_at(proj,level,kind,at)) {
            continue;
        }
        let mut matches = proj.elements.iter().filter(|e| {
            e.level == level && e.note.starts_with("RISER ") && riser_kind_of(&e.kind) == Some(kind)
                && e.ends().and_then(|(a,b)| crate::mepnet::outer_end(e,a,b)).is_some_and(|o| o.dist(at) < 1.0)
        });
        let (Some(e), None) = (matches.next(), matches.next()) else {
            return Err(format!("{} 입상의 바깥 끝을 하나로 정할 수 없습니다. 위치를 확인하세요", proj.level_name(level)));
        };
        reuse[i] = Some(e.id);
    }
    let shared = |level| columns.iter().filter(|c| c.contains(&level)).count() > 1;
    let mut verify = Vec::new();
    if inner == at && columns.len() > 1 {
        for (i,pair) in levels.windows(2).enumerate() {
            if !shared(pair[0]) && !shared(pair[1]) { continue; }
            let known = [reuse[i],reuse[i+1]];
            if known[0].is_some() != known[1].is_some() {
                if let Some([a,b]) = crate::mepnet::landing_pair(proj,[pair[0],pair[1]],known)? {
                    reuse[i] = Some(a);
                    reuse[i+1] = Some(b);
                }
            }
            if let (Some(a),Some(b)) = (reuse[i],reuse[i+1]) {
                verify.push((a,b));
            }
        }
    }
    for (&level,id) in levels.iter().zip(&reuse) {
        let Some(e) = id.and_then(|id| proj.get(id)) else { continue };
        if !shared(level) {
            continue;
        }
        let mut note = e.note.clone();
        let edges = links.get_or_insert_with(|| crate::mepnet::riser_links(proj));
        for (target, up, key) in [(levels[0], false, "DOWN="), (levels[levels.len()-1], true, "UP=")] {
            if target == level {
                continue;
            }
            let live = edges.iter().find_map(|l| match up {
                true if l.lower == e.id => proj.get(l.upper).map(|u| u.level),
                false if l.upper == e.id => Some(l.lower_level),
                _ => None,
            });
            if let Some(peer) = live {
                if !levels.contains(&peer) {
                    return Err(format!("{} 입상은 이미 {}에 연결되어 있습니다. {}로 바꾸려면 기존 연결을 먼저 지우거나 다른 위치를 지정하세요",
                        proj.level_name(level), proj.level_name(peer), proj.level_name(target)));
                }
                // Keep valid spans, including a longer span on this side.
                if crate::mepnet::riser_target(proj, e, up).is_some() {
                    continue;
                }
            }
            if crate::mepnet::riser_target(proj, e, up) == Some(target) {
                continue;
            }
            let name = riser_level_word(&proj.levels[target].name);
            let z = proj.levels[level].elev;
            if proj.levels.iter().filter(|l| (if up { l.elev > z + 1.0 } else { l.elev < z - 1.0 })
                && riser_level_word(&l.name) == name).count() != 1 {
                return Err(format!("입상 상대 층 {name}을 구별할 수 없습니다. 층 이름을 확인하세요"));
            }
            note = note.split_whitespace().filter(|w| !w.starts_with(key)).collect::<Vec<_>>().join(" ");
            note.push_str(&format!(" {key}{name}"));
        }
        if note != e.note {
            changes.push((e.id, note));
        }
    }
    // Recheck the actual matching, including neighbouring parallel shafts.
    // Keep the old notes until the complete selection has been confirmed.
    for (id, note) in &mut changes {
        std::mem::swap(&mut proj.get_mut(*id).unwrap().note, note);
    }
    if !verify.is_empty() {
        let actual = crate::mepnet::riser_links(proj);
        if let Some((a,b)) = verify.into_iter().find(|&(a,b)| !actual.iter().any(|l| (l.lower,l.upper)==(a,b))) {
            for (id, old) in changes {
                proj.get_mut(id).unwrap().note = old;
            }
            return Err(format!("입상 #{a} → #{b} 연결을 확정할 수 없습니다. 상대 층과 바깥 끝을 확인하세요"));
        }
    }
    Ok(reuse)
}

/// Create one 200 mm stub per storey of `levels` with the note
/// `RISER <lowest>-><top> <code> OUT=x,y <tag>` (`OUT` is the outer end, where the riser
/// is; routes start at the inner end `(x, y)`, see `mepnet::riser_start`). Levels without a height or size in `spec`
/// (or that do not exist) are not drawn, so the returned list can be shorter.
pub fn create_riser_stubs(proj: &mut Project, spec: &RiserSpec) -> Vec<u64> {
    draw_stubs(proj,spec).map(|(new,_)|new).unwrap_or_default()
}

/// New IDs and the actual ordered path, including existing landings.
pub(crate) fn draw_stubs(proj: &mut Project, spec: &RiserSpec) -> Result<(Vec<u64>,Vec<u64>),String> {
    let mut ids = Vec::new();
    let mut path = Vec::new();
    let a = p2(spec.x, spec.y);
    let b = a + spec.dir * RISER_STUB_MM;
    // the levels really drawn, for the note (3, commands-17)
    let drawn = spec
        .levels
        .iter()
        .enumerate()
        .take_while(|&(i, &lvl)| lvl < proj.levels.len() && spec.z_by_level.get(i).is_some() && spec.size_by_level.get(i).is_some())
        .count();
    if drawn == 0 {
        return Ok((ids,path));
    }
    let span = riser_span_word(proj, spec.levels[0], spec.levels[drawn - 1]);
    let reuse = prepare_landings(proj, spec.kind, a, b, &spec.levels[..drawn])?;
    for (i, &lvl) in spec.levels.iter().take(drawn).enumerate() {
        let (Some(&z), Some(&(s0, s1))) = (spec.z_by_level.get(i), spec.size_by_level.get(i)) else {
            break;
        };
        if let Some(id) = reuse[i] {
            path.push(id);
            continue;
        }
        let kind = match spec.kind {
            RiserKind::DuctSupply => Kind::Duct { a, b, w: s0, h: s1, z, sys: DuctSys::Supply },
            RiserKind::DuctReturn => Kind::Duct { a, b, w: s0, h: s1, z, sys: DuctSys::Return },
            RiserKind::DuctExhaust => Kind::Duct { a, b, w: s0, h: s1, z, sys: DuctSys::Exhaust },
            RiserKind::Pipe(sys) => Kind::Pipe { a, b, dia: s0, z, sys },
            RiserKind::Tray => Kind::Tray { a, b, w: s0, h: s1, z, sys: crate::model::TraySys::Power },
        };
        let id = proj.add(lvl, kind);
        let tag = spec.tag.get(i).map(String::as_str).unwrap_or("");
        if let Some(e) = proj.get_mut(id) {
            e.mark = format!("R-{}", id);
            e.note = format!("RISER {span} {} OUT={:.1},{:.1} END=B {}", spec.kind.code(), b.x, b.y, tag).trim_end().to_string();
        }
        ids.push(id);
        path.push(id);
    }
    Ok((ids,path))
}

/// What [`create_vertical_riser`] made.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RiserMade {
    /// A shared landing conflict is reported before writing any stub.
    pub conflict: Option<String>,
    /// An explicit tower choice can connect two existing endpoints.
    pub selected: Option<(u64,u64)>,
    pub ids: Vec<u64>,
    /// Levels that already had this stub at the spot.
    pub skipped: usize,
    /// The storeys really spanned, lowest and top (2e 1.1: by floor height), or None
    /// when no storey exists.
    pub span: Option<(usize, usize)>,
    /// Their names, `1F->3F`.
    pub span_names: String,
    /// The upper level asked for, when the model has fewer levels.
    pub cut_from: Option<usize>,
}

impl RiserMade {
    /// `RISER created=n` with the real range, what was skipped and where it was cut.
    pub fn message(&self) -> String {
        if let Some(reason) = &self.conflict {
            return reason.clone();
        }
        let mut s = format!("RISER created={}", self.ids.len());
        if self.span.is_some() {
            s.push_str(&format!(" ({})", self.span_names));
        }
        if let (Some((a,b)),Some((lo,hi))) = (self.selected,self.span) {
            s.push_str(&format!(", 기존 입상 연결 확인 {lo}번 층 #{a} → {hi}번 층 #{b}"));
        } else if self.skipped > 0 {
            s.push_str(&format!(", 같은 자리에 있어 건너뛴 층 {}개", self.skipped));
        }
        if let Some(asked) = self.cut_from {
            s.push_str(&format!(", 층 번호 {asked}가 없어 맨 위층까지만 만듦"));
        }
        s
    }
}

/// An isolated gap between two matching pipe stubs has an established
/// branch height and direction. A fork or conflicting neighbours has none.
fn missing_pipe_branch(proj: &Project, level: usize, kind: RiserKind, at: P2) -> Option<(P2, f32)> {
    let sibling = |l: usize| {
        let mut found = proj.elements.iter().filter_map(|e| {
            if e.level != l || !e.note.starts_with("RISER ") || riser_kind_of(&e.kind) != Some(kind) {
                return None;
            }
            let Kind::Pipe { a,b,z,.. } = e.kind else {return None};
            let out = crate::mepnet::outer_end(e,a,b)?;
            (out.dist(at) < 0.1).then_some((if out == a { b } else { a }, z))
        });
        match (found.next(),found.next()) { (v,None) => v, _ => None }
    };
    let (a,za) = sibling(proj.level_below(level)?)?;
    let (b,zb) = sibling(proj.level_above(level)?)?;
    (a.dist(b) < 0.1 && (za-zb).abs() < 0.1 && za > 0.0 && za < proj.levels[level].height).then_some((a,za))
}

/// Create vertical riser shaft elements on the storeys from `from_level`'s floor to
/// `to_level`'s (2e 1.1: by floor height; a `to_level` past the list is the top storey);
/// a storey that already has the stub at the spot is skipped.
pub fn create_vertical_riser(
    proj: &mut Project,
    kind: RiserKind,
    x_mm: f32,
    y_mm: f32,
    from_level: usize,
    to_level: usize,
) -> RiserMade {
    let mut made = RiserMade::default();
    if from_level >= proj.levels.len() {
        return made;
    }
    // Both the UI and PlanScript must identify exactly one route through
    // the towers before storeys_between can use a column or truncate a span.
    let columns = proj.storey_columns();
    let routes: Vec<_> = columns.iter().filter(|c| c.contains(&from_level)
        && (to_level >= proj.levels.len() || c.contains(&to_level))).collect();
    if columns.len() > 1 && from_level != to_level && routes.len() != 1 {
        let names = columns.iter().filter(|c| c.contains(&from_level))
            .filter_map(|c| c.iter().find_map(|&i| proj.storey_head(i).map(|_|format!("{} ({i}번)",proj.level_name(i)))))
            .collect::<Vec<_>>().join(", ");
        made.conflict = Some(format!("입상 양 끝이 같은 동 하나를 지정해야 합니다. 시작층과 도착층을 확인하세요. 동별 층 예시 {names}"));
        return made;
    }
    let top = routes.first().and_then(|c| c.last().copied()).unwrap_or(from_level);
    let to = if to_level < proj.levels.len() { to_level } else { top };
    made.cut_from = (to_level >= proj.levels.len()).then_some(to_level);
    let span = proj.storeys_between(from_level, to);
    let (Some(lo), Some(hi)) = (span.lowest(), span.top()) else {
        return made;
    };
    made.span = Some((lo, hi));
    made.span_names = riser_span_word(proj, lo, hi);
    let stub = 200.0;
    let a = p2(x_mm, y_mm);
    let b = p2(x_mm + stub, y_mm);

    let reuse = match prepare_landings(proj, kind, a, a, &span.0) {
        Ok(ids) => ids,
        Err(reason) => {
            made.conflict = Some(reason);
            return made;
        }
    };
    if let [Some(lower),Some(upper)] = reuse.as_slice() {
        if [lo,hi].iter().any(|l| columns.iter().filter(|c| c.contains(l)).count()>1) {
            // prepare_landings confirmed this precise link after applying the choice.
            made.selected = Some((*lower,*upper));
        }
    }
    for (i,lvl) in span.iter().enumerate() {
        if reuse[i].is_some() || (span.0.len()==1 && riser_stub_at(proj, lvl, kind, a)) {
            made.skipped += 1;
            continue;
        }
        let lvl_h = proj.levels.get(lvl).map(|l| l.height).unwrap_or(3000.0);
        let z_mid = lvl_h * 0.5;
        let elem_kind = match kind {
            RiserKind::DuctSupply => Kind::Duct { a, b, w: 400.0, h: 300.0, z: z_mid, sys: DuctSys::Supply },
            RiserKind::DuctReturn => Kind::Duct { a, b, w: 400.0, h: 300.0, z: z_mid, sys: DuctSys::Return },
            RiserKind::DuctExhaust => Kind::Duct { a, b, w: 300.0, h: 250.0, z: z_mid, sys: DuctSys::Exhaust },
            RiserKind::Pipe(sys) => {
                let (b, z) = missing_pipe_branch(proj,lvl,kind,a).unwrap_or((b,z_mid));
                Kind::Pipe { a, b, dia: 100.0, z, sys }
            }
            RiserKind::Tray => Kind::Tray { a, b, w: 400.0, h: 100.0, z: z_mid, sys: crate::model::TraySys::Power },
        };
        let id = proj.add(lvl, elem_kind);
        if let Some(e) = proj.get_mut(id) {
            e.mark = format!("R-{}", id);
            e.note = format!("RISER {} {} OUT={:.1},{:.1} END=A", made.span_names, kind.name(), a.x, a.y);
        }
        made.ids.push(id);
    }
    made
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct BwoOpening {
    pub wall_id: u64,
    pub service_id: u64,
    pub level: usize,
    pub center: P2,
    pub z_mm: f32,
    pub is_round: bool,
    pub width_mm: f32,
    pub height_mm: f32,
    pub label: String,
}

/// Keep the construction of a crossing until after the 50 mm tests. Only the
/// text position and the public BWO record are on the model's f32 grid.
#[derive(Clone, Copy)]
enum WallPoint {
    Fixed(P2),
    Intersection(P2, P2, P2, P2),
}

impl WallPoint {
    fn intersect(a: P2, b: P2, c: P2, d: P2) -> Option<(Self, P2)> {
        // Canonical endpoints give the same displayed point in either direction.
        let ordered = |a: P2, b: P2| if (a.x, a.y) <= (b.x, b.y) { (a, b) } else { (b, a) };
        let (a, b) = ordered(a, b);
        let (c, d) = ordered(c, d);
        let diff = |p: P2, q: P2| (p.x as f64 - q.x as f64, p.y as f64 - q.y as f64);
        let cross = |u: (f64, f64), v: (f64, f64)| u.0 * v.1 - u.1 * v.0;
        let (r, s, offset) = (diff(b, a), diff(d, c), diff(c, a));
        let den = cross(r, s);
        if den.abs() < 1e-6 { return None; } // same parallel cutoff as seg_intersect
        let (t, u) = (cross(offset, s) / den, cross(offset, r) / den);
        if !(0.0..=1.0).contains(&t) || !(0.0..=1.0).contains(&u) { return None; }
        let fixed = if a.y == b.y && c.x == d.x {
            p2(c.x, a.y)
        } else if a.x == b.x && c.y == d.y {
            p2(a.x, c.y)
        } else {
            let x = if c.x == d.x { c.x } else { (a.x as f64 + r.0 * t) as f32 };
            let y = if c.y == d.y { c.y } else { (a.y as f64 + r.1 * t) as f32 };
            return Some((Self::Intersection(a, b, c, d), p2(x, y)));
        };
        Some((Self::Fixed(fixed), fixed))
    }

    fn within_50(self, other: Self) -> bool {
        // Most floor plans are orthogonal. Both coordinates are then supplied
        // directly by endpoints, so the shared-axis test needs no intersection.
        if let (Self::Fixed(p), Self::Fixed(q)) = (self, other) {
            if p.y == q.y { return (p.x as f64 - q.x as f64).abs() <= 50.; }
            if p.x == q.x { return (p.y as f64 - q.y as f64).abs() <= 50.; }
        }

        // For oblique walls compare squared distances in homogeneous coordinates.
        // A non-integral intersection can be just beyond 50 even when its displayed
        // coordinates round to exactly 50. Retain the residuals of additions and
        // products (TwoSum and fused multiply-add) instead of padding the limit.
        struct Sum(Vec<f64>);
        impl Sum {
            fn add(&mut self, mut x: f64) {
                self.0.retain_mut(|y| {
                    let s = x + *y;
                    let t = s - x;
                    *y = (x - (s - t)) + (*y - t);
                    x = s;
                    *y != 0.
                });
                if x != 0. { self.0.push(x); }
            }

            fn sub(mut self, other: Self) -> Self {
                for y in other.0 { self.add(-y); }
                self
            }

            fn mul(&self, other: &Self) -> Self {
                let mut out = Self(Vec::new());
                for &x in &self.0 {
                    for &y in &other.0 {
                        let p = x * y;
                        out.add(x.mul_add(y, -p));
                        out.add(p);
                    }
                }
                out
            }
        }
        let val = |n: f32| Sum(vec![n as f64]);
        let line = |a: P2, b: P2| [
            val(a.y).sub(val(b.y)), val(b.x).sub(val(a.x)),
            val(a.x).mul(&val(b.y)).sub(val(a.y).mul(&val(b.x))),
        ];
        let coords = |p| match p {
            Self::Fixed(p) => [val(p.x), val(p.y), val(1.)],
            Self::Intersection(a, b, c, d) => {
                let (l, r) = (line(a, b), line(c, d));
                let det = |i: usize, j: usize| l[i].mul(&r[j]).sub(l[j].mul(&r[i]));
                [det(1, 2), det(2, 0), det(0, 1)]
            }
        };
        let ([x, y, w], [a, b, c]) = (coords(self), coords(other));
        let dx = x.mul(&c).sub(a.mul(&w));
        let dy = y.mul(&c).sub(b.mul(&w));
        let limit = w.mul(&c).mul(&val(50.));
        let left = limit.mul(&limit).sub(dx.mul(&dx)).sub(dy.mul(&dy));
        // Non-overlapping terms are ordered by magnitude. An empty sum is zero.
        left.0.last().is_none_or(|v| *v >= 0.)
    }
}

/// Detect all duct, pipe, and tray penetrations through walls on the same level.
pub fn detect_bwo_openings(proj: &Project, margin_mm: f32) -> Vec<BwoOpening> {
    wall_intersections(proj, margin_mm).into_iter().map(|(op, _)| op).collect()
}

fn wall_intersections(proj: &Project, margin_mm: f32) -> Vec<(BwoOpening, WallPoint)> {
    let mut out = vec![];
    let margin = margin_mm.max(0.0);

    for wall in &proj.elements {
        let Kind::Wall { a: wa, b: wb, h: wh, .. } = &wall.kind else {
            continue;
        };
        for svc in &proj.elements {
            if svc.level != wall.level {
                continue;
            }
            let Some((sa, sb)) = svc.ends() else { continue };
            let (is_round, w_mm, h_mm, z_mm, tag) = match &svc.kind {
                Kind::Duct { w, h, z, .. } => (false, w + 2.0 * margin, h + 2.0 * margin, *z, "BWO-D"),
                Kind::Tray { w, h, z, .. } => (false, w + 2.0 * margin, h + 2.0 * margin, *z, "BWO-T"),
                Kind::Pipe { dia, z, .. } => (true, dia + 2.0 * margin, dia + 2.0 * margin, *z, "BWO-P"),
                _ => continue,
            };
            if z_mm < 0.0 || z_mm > *wh {
                continue;
            }
            let Some((at, ip)) = WallPoint::intersect(*wa, *wb, sa, sb) else {
                continue;
            };
            let label = opening_label(tag, is_round, w_mm, h_mm);
            out.push((BwoOpening {
                wall_id: wall.id,
                service_id: svc.id,
                level: wall.level,
                center: ip,
                z_mm,
                is_round,
                width_mm: w_mm,
                height_mm: h_mm,
                label,
            }, at));
        }
    }
    out
}

/// The kind of service a sleeve is for: ducts and pipes by system, trays as one.
pub fn service_key(k: &Kind) -> String {
    match k {
        Kind::Duct { sys, .. } => format!("D{sys:?}"),
        Kind::Pipe { sys, .. } => format!("P{sys:?}"),
        // 4C W2b: a communication tray is another system (clashes, sleeves, wall runs);
        // a power tray keeps "T", so a model without communication trays is unchanged
        Kind::Tray { sys: crate::model::TraySys::Comm, .. } => "TC".to_string(),
        Kind::Tray { .. } => "T".to_string(),
        _ => String::new(),
    }
}

/// One physical opening, including every service that crosses it. Margins
/// affect the required label, never separation of the actual sections.
pub(crate) struct SleeveGroup {
    pub op: BwoOpening,
    pub services: Vec<u64>,
    at: WallPoint,
}

impl SleeveGroup {
    pub(crate) fn near_marker(&self, p: P2) -> bool {
        self.at.within_50(WallPoint::Fixed(p))
    }
}

pub(crate) fn wall_sleeves(proj: &Project, margin: f32) -> Vec<SleeveGroup> {
    let mut openings = wall_intersections(proj, margin);
    // Geometry order keeps the grouping independent of element order. Require
    // pairwise proximity so an intermediate run cannot bridge two distant holes.
    openings.sort_by(|(a, _), (b, _)| (a.level, a.wall_id).cmp(&(b.level, b.wall_id))
        .then(a.center.x.total_cmp(&b.center.x)).then(a.center.y.total_cmp(&b.center.y))
        .then(a.z_mm.total_cmp(&b.z_mm)).then(a.service_id.cmp(&b.service_id)));
    let sections: BTreeMap<_, _> = proj.elements.iter().filter_map(|e| {
        // Compare the unpadded sections before rounding top or bottom to f32.
        let (z, size) = match &e.kind {
            Kind::Duct { z, h, .. } | Kind::Tray { z, h, .. } | Kind::Pipe { z, dia: h, .. } =>
                (*z as f64, *h as f64),
            _ => return None,
        };
        Some((e.id, (service_key(&e.kind), z, size)))
    }).collect();
    type Opening = (BwoOpening, WallPoint);
    let mut groups: Vec<Vec<Opening>> = Vec::new();
    for (op, at) in openings {
        let (sys, z, size) = &sections[&op.service_id];
        let close = |(other, pos): &Opening| {
            let (key, z2, size2) = &sections[&other.service_id];
            key == sys && (z - z2).abs() <= 50.0 + (size + size2) * 0.5 && at.within_50(*pos)
        };
        let on_wall = |g: &&mut Vec<Opening>| g[0].0.level == op.level && g[0].0.wall_id == op.wall_id;
        if let Some(g) = groups.iter_mut().rev().take_while(on_wall).find(|g| g.iter().all(close)) {
            g.push((op, at));
        } else {
            groups.push(vec![(op, at)]);
        }
    }
    let mut out: Vec<_> = groups.into_iter().map(|members| {
        let (mut op, at) = members[0].clone();
        let mut services = Vec::with_capacity(members.len());
        for (m, _) in members {
            services.push(m.service_id);
            op.width_mm = op.width_mm.max(m.width_mm);
            op.height_mm = op.height_mm.max(m.height_mm);
        }
        if services.len() > 1 {
            let tag = op.label.split_whitespace().next().unwrap();
            op.label = opening_label(tag, op.is_round, op.width_mm, op.height_mm);
        }
        SleeveGroup { op, services, at }
    }).collect();
    out.sort_by_key(|g| (g.op.level, g.op.wall_id, g.op.service_id));
    out
}

fn opening_label(tag: &str, round: bool, w: f32, h: f32) -> String {
    if round { format!("{tag} DN{w:.0}") } else { format!("{tag} {w:.0}x{h:.0}") }
}

/// Wall and services a sleeve marker names: `BWO wall=#w svc=#s1,#s2` (a merged
/// sleeve lists every service through it).
pub fn bwo_marker_ids(note: &str) -> Option<(u64, Vec<u64>)> {
    let binding = note.split_once(" AUTO_BWO=").map_or(note, |(b, _)| b);
    let rest = binding.strip_prefix("BWO wall=#")?;
    let (w, s) = rest.split_once(" svc=")?;
    let svcs: Option<Vec<u64>> = s.split(',').map(|x| x.trim().strip_prefix('#')?.parse().ok()).collect();
    Some((w.parse().ok()?, svcs?))
}

// Keep the last writer's exact text and placement with the existing BWO binding.
// A copied, moved, renamed or manually marked annotation is no longer managed.
// Old files without this evidence are readable, but never authorize an edit.
fn bwo_stamp(e: &crate::model::Element) -> Option<String> {
    let Kind::Text { p, s, size } = &e.kind else { return None };
    Some(format!("{}:{}:{}:{}:{}", e.id, p.x, p.y, size, s.replace('_', "__").replace(' ', "_s")))
}

pub(crate) fn managed_bwo(e: &crate::model::Element) -> bool {
    let Some((_, saved)) = e.note.split_once(" AUTO_BWO=") else { return false };
    e.mark.is_empty() && bwo_marker_ids(&e.note).is_some()
        && bwo_stamp(e).is_some_and(|current| current == saved)
}

pub(crate) fn bind_bwo(e: &mut crate::model::Element, wall: u64, services: &[u64]) {
    if let Some(stamp) = bwo_stamp(e) {
        let ids = services.iter().map(|id| format!("#{id}")).collect::<Vec<_>>().join(",");
        e.note = format!("BWO wall=#{wall} svc={ids} AUTO_BWO={stamp}");
    }
}

pub(crate) fn place_sleeve(proj: &mut Project, group: &SleeveGroup) {
    let op = &group.op;
    let id = proj.add(op.level, Kind::Text { p: op.center, s: op.label.clone(), size: 2.5 });
    if let Some(e) = proj.get_mut(id) {
        bind_bwo(e, op.wall_id, &group.services);
    }
}

// ---------------------------------------------------------------------------
// 5. In-app UI
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MepEngTab {
    Hydronics,
    Tray,
    CrossingBwo,
}

pub struct MepEngUi {
    pub open: bool,
    pub tab: MepEngTab,
    pub hydro_cfg: HydronicConfig,
    pub hydro_report: Option<HydronicReport>,
    pub tray_cfg: TrayConfig,
    pub tray_report: Option<TrayReport>,
    pub clearance_mm: f32,
    pub bwo_margin_mm: f32,
    pub last_crossing: Option<CrossingResult>,
    pub last_bwo: Vec<BwoOpening>,
    pub riser_kind: RiserKind,
    pub riser_x: f32,
    pub riser_y: f32,
    pub riser_from: usize,
    pub riser_to: usize,
    pub status_msg: String,
    /// The project before a button here changed it; the app makes it an undo step
    /// (studio-11).
    pub pending_before: Option<Box<Project>>,
}

impl Default for MepEngUi {
    fn default() -> Self {
        MepEngUi {
            open: false,
            tab: MepEngTab::Hydronics,
            hydro_cfg: HydronicConfig::default(),
            hydro_report: None,
            tray_cfg: TrayConfig::default(),
            tray_report: None,
            clearance_mm: 100.0,
            bwo_margin_mm: 50.0,
            last_crossing: None,
            last_bwo: vec![],
            riser_kind: RiserKind::Pipe(PipeSys::HwSupply),
            riser_x: 0.0,
            riser_y: 0.0,
            riser_from: 0,
            riser_to: 1,
            status_msg: String::new(),
            pending_before: None,
        }
    }
}

pub fn show_window(ctx: &egui::Context, ui_state: &mut MepEngUi, proj: &mut Project) {
    if !ui_state.open {
        return;
    }
    let mut open = ui_state.open;
    egui::Window::new(t("MEP 엔지니어링 & 자동 우회/관통", "MEP Engineering & Auto-Crossing/BWO"))
        .open(&mut open)
        .default_size([760.0, 520.0])
        .resizable(true)
        .show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.selectable_value(&mut ui_state.tab, MepEngTab::Hydronics, t("수배관 계산", "Hydronics"));
                ui.selectable_value(&mut ui_state.tab, MepEngTab::Tray, t("케이블 트레이 검토", "Cable Tray"));
                ui.selectable_value(&mut ui_state.tab, MepEngTab::CrossingBwo, t("간섭 자동 우회 & 관통(BWO)", "Crossing & BWO"));
            });
            ui.separator();

            match ui_state.tab {
                MepEngTab::Hydronics => show_hydronics_tab(ui, ui_state, proj),
                MepEngTab::Tray => show_tray_tab(ui, ui_state, proj),
                MepEngTab::CrossingBwo => show_crossing_bwo_tab(ui, ui_state, proj),
            }

            if !ui_state.status_msg.is_empty() {
                ui.separator();
                ui.label(RichText::new(&ui_state.status_msg).color(theme::TEMP_DIM));
            }
        });
    ui_state.open = open;
}

fn show_hydronics_tab(ui: &mut egui::Ui, st: &mut MepEngUi, proj: &mut Project) {
    ui.horizontal(|ui| {
        ui.label(t("최대 유속 (m/s):", "Max v (m/s):"));
        ui.add(egui::DragValue::new(&mut st.hydro_cfg.max_velocity_ms).speed(0.1).range(0.3..=5.0));
        ui.label(t("최대 손실 (Pa/m):", "Max dP (Pa/m):"));
        ui.add(egui::DragValue::new(&mut st.hydro_cfg.max_friction_pa_m).speed(10.0).range(50.0..=1500.0));
        if ui.button(t("계산 실행", "Calculate")).clicked() {
            st.hydro_report = Some(analyze_hydronics(proj, &st.hydro_cfg));
            st.status_msg = t("수배관 Hazen-Williams 계산 완료", "Hydronic calculation finished").to_string();
        }
        if let Some(ref rep) = st.hydro_report {
            if ui.button(t("추천 관경 일괄 반영", "Apply Recommended DN")).clicked() {
                st.pending_before = Some(Box::new(proj.clone()));
                let n = apply_recommended_pipe_sizes(proj, rep);
                st.status_msg = format!("{} {} {}", t("관경 변경 완료:", "Updated:"), n, t("건", "pipes"));
                st.hydro_report = Some(analyze_hydronics(proj, &st.hydro_cfg));
            }
        }
    });

    if let Some(ref rep) = st.hydro_report {
        ui.label(format!(
            "{}: {:.1}m | {}: {:.0} Pa | {}: {} | {}: {}",
            t("총 길이", "Total len"),
            rep.total_length_m,
            t("총 손실", "Total loss"),
            rep.total_head_loss_pa,
            t("주의", "Warn"),
            rep.warn_count,
            t("경고", "Over"),
            rep.over_count
        ));
        ui.label(format!("{} | {}", hydronic_basis(rep), t("배관의 Q= 태그가 위 입력값보다 우선 (태그는 경로를 만들 때의 값)", "A pipe's Q= tag overrides the inputs above (tags are the values the routes were made with)")));
        for (ahu, chw, pipe, q) in chw_mismatches(proj) {
            ui.label(RichText::new(format!("AHU #{ahu} CHW {chw:.1} LPM / {} #{pipe} Q {q:.1} LPM", t("배관", "pipe"))).color(CheckStatus::Warn.color()));
        }
        egui::ScrollArea::vertical().max_height(340.0).show(ui, |ui| {
            egui::Grid::new("mepeng_hydro_grid").striped(true).show(ui, |ui| {
                ui.strong("ID");
                ui.strong(t("계통", "System"));
                ui.strong("DN");
                ui.strong(t("유량(LPM)", "Q(LPM)"));
                ui.strong(t("유속(m/s)", "v(m/s)"));
                ui.strong(t("손실(Pa/m)", "dP(Pa/m)"));
                ui.strong(t("추천 DN", "Rec DN"));
                ui.strong(t("상태", "Status"));
                ui.end_row();
                for r in &rep.rows {
                    ui.label(format!("#{}", r.id));
                    ui.label(r.sys.name());
                    ui.label(format!("{:.0}", r.current_dn));
                    ui.label(format!("{:.1}", r.flow_lpm));
                    ui.label(format!("{:.2}", r.velocity_ms));
                    ui.label(format!("{:.1}", r.friction_pa_m));
                    ui.label(format!("{:.0}", r.recommended_dn));
                    ui.label(RichText::new(r.status.label()).color(r.status.color()));
                    ui.end_row();
                }
            });
        });
    }
}

fn show_tray_tab(ui: &mut egui::Ui, st: &mut MepEngUi, proj: &mut Project) {
    ui.horizontal(|ui| {
        ui.label(t("케이블 단면적(mm2):", "Cable area(mm2):"));
        ui.add(egui::DragValue::new(&mut st.tray_cfg.cable_area_mm2).speed(500.0).range(100.0..=200_000.0));
        ui.label(t("중량(kg/m):", "Weight(kg/m):"));
        ui.add(egui::DragValue::new(&mut st.tray_cfg.cable_weight_kg_m).speed(1.0).range(0.5..=200.0));
        if ui.button(t("트레이 검토", "Analyze Trays")).clicked() {
            st.tray_report = Some(analyze_cable_trays(proj, &st.tray_cfg));
            st.status_msg = t("케이블 트레이 채움률 검토 완료 (전압강하는 KEC 회로 값)", "Cable tray analysis finished (voltage drop from the KEC circuits)").to_string();
        }
    });

    if let Some(ref rep) = st.tray_report {
        ui.label(format!(
            "{}: {:.1}m | {}: {:.1} kg | {}: {} | {}: {} | {}: {}",
            t("총 길이", "Total len"),
            rep.total_length_m,
            t("총 중량", "Total weight"),
            rep.total_weight_kg,
            t("합계/한도 최대 회로", "Worst circuit (total/limit)"),
            rep.worst.as_ref().map_or_else(|| TRAY_NO_CIRCUIT.to_string(), |(id, c)| format!("#{id} {}", c.text())),
            t("주의(40%)", "Warn(40%)"),
            rep.warn_count,
            t("경고(60%)", "Over(60%)"),
            rep.over_count
        ));
        ui.label(format!("{} | {}", tray_basis(rep, st.tray_cfg.cable_area_mm2), t("트레이의 A= 태그가 위 케이블 단면적보다 우선 (태그는 경로를 만들 때의 값)", "A tray's A= tag overrides the cable area above (tags are the values the routes were made with)")));
        egui::ScrollArea::vertical().max_height(340.0).show(ui, |ui| {
            egui::Grid::new("mepeng_tray_grid").striped(true).show(ui, |ui| {
                ui.strong("ID");
                ui.strong(t("규격(WxH)", "Size(WxH)"));
                ui.strong(t("채움률(%)", "Fill(%)"));
                ui.strong(t("추천 폭(W)", "Rec W"));
                ui.strong(t("중량(kg)", "Weight(kg)"));
                ui.strong(t("지나는 회로 중 최대 (합계/한도)", "Worst circuit (total/limit)"));
                ui.strong(t("분전반", "Panel"));
                ui.strong(t("상태", "Status"));
                ui.end_row();
                for r in &rep.rows {
                    ui.label(format!("#{}", r.id));
                    ui.label(format!("{:.0}x{:.0}", r.width_mm, r.height_mm));
                    if r.fill_judged() {
                        ui.label(format!("{:.1}%", r.fill_pct));
                    } else {
                        // 4C W2 rule 3: a communication tray without `A=` is not judged
                        ui.label(RichText::new(t("미입력", "no A=")).weak());
                    }
                    ui.label(format!("{:.0}", r.recommended_width_mm));
                    ui.label(format!("{:.1}", r.total_weight_kg));
                    ui.label(r.drop_text());
                    match r.panel_id {
                        Some(p) => ui.label(format!("#{p}")),
                        // rule 2: a communication tray needs no panel
                        None if !r.sys.is_power() => ui.label(t("통신", "comm")),
                        // TRAY_NO_PANEL
                        None => ui.label(RichText::new(t("미연결", "none")).color(CheckStatus::Warn.color())),
                    };
                    ui.label(RichText::new(r.fill_status.label()).color(r.fill_status.color()));
                    ui.end_row();
                }
            });
        });
    }
}

fn show_crossing_bwo_tab(ui: &mut egui::Ui, st: &mut MepEngUi, proj: &mut Project) {
    ui.horizontal(|ui| {
        ui.label(t("이격 여유(mm):", "Clearance(mm):"));
        ui.add(egui::DragValue::new(&mut st.clearance_mm).speed(10.0).range(20.0..=500.0));
        let cross = ui.button(t("간섭 자동 우회 실행", "Auto-Resolve Crossings"));
        #[cfg(test)]
        ui.ctx().data_mut(|d| d.insert_temp(egui::Id::new("test_cross_bwo"), cross.rect));
        if cross.clicked() {
            st.pending_before = Some(Box::new(proj.clone()));
            let res = auto_resolve_crossings(proj, None, st.clearance_mm);
            st.status_msg = format!("{} {} {}", t("우회 처리 완료:", "Resolved crossings:"), res.resolved_count, t("건", "items"));
            st.last_crossing = Some(res);
        }
    });

    ui.separator();
    ui.horizontal(|ui| {
        ui.label(t("입상 좌표 X:", "Riser X:"));
        ui.add(egui::DragValue::new(&mut st.riser_x).speed(100.0));
        ui.label("Y:");
        ui.add(egui::DragValue::new(&mut st.riser_y).speed(100.0));
        ui.label(t("시작 층:", "From:"));
        ui.add(egui::DragValue::new(&mut st.riser_from).range(0..=proj.levels.len().saturating_sub(1)));
        ui.label(t("끝 층:", "To:"));
        ui.add(egui::DragValue::new(&mut st.riser_to).range(0..=proj.levels.len().saturating_sub(1)));
        if ui.button(t("수직 입상 생성", "Create Riser")).clicked() {
            let before = Box::new(proj.clone());
            let made = create_vertical_riser(proj, st.riser_kind, st.riser_x, st.riser_y, st.riser_from, st.riser_to);
            if !made.ids.is_empty() || before.elements.iter().zip(&proj.elements).any(|(a,b)| a.note != b.note) {
                st.pending_before = Some(before);
            }
            st.status_msg = made.message();
        }
    });

    ui.separator();
    ui.horizontal(|ui| {
        ui.label(t("관통 여유(mm):", "BWO Margin(mm):"));
        ui.add(egui::DragValue::new(&mut st.bwo_margin_mm).speed(5.0).range(0.0..=200.0));
        let detect = ui.button(t("벽 관통(BWO) 검출", "Detect BWO"));
        #[cfg(test)]
        ui.ctx().data_mut(|d| d.insert_temp(egui::Id::new("test_detect_bwo"), detect.rect));
        if detect.clicked() {
            st.last_bwo = wall_sleeves(proj, st.bwo_margin_mm)
                .into_iter().map(|g| g.op).collect();
            st.status_msg = format!("{} {} {}", t("관통 검출:", "Detected BWO:"), st.last_bwo.len(), t("건", "openings"));
        }
        if st.last_bwo.is_empty() { return; }
        let place = ui.button(t("마커 주석 생성", "Place Markers"));
        #[cfg(test)]
        ui.ctx().data_mut(|d| d.insert_temp(egui::Id::new("test_place_bwo"), place.rect));
        if place.clicked() {
            st.pending_before = Some(Box::new(proj.clone()));
            // Re-read current geometry. The list may predate a move or split.
            st.status_msg = crate::autobim::refresh_sleeves(proj, None, st.bwo_margin_mm)
                .map_or_else(|err| err, |out| out.text);
            st.last_bwo = wall_sleeves(proj, st.bwo_margin_mm)
                .into_iter().map(|g| g.op).collect();
        }
    });

    egui::ScrollArea::vertical().max_height(240.0).show(ui, |ui| {
        if let Some(ref c) = st.last_crossing {
            ui.strong(format!("{} ({})", t("우회 결과", "Crossing Results"), c.resolved_count));
            for d in &c.details {
                ui.label(d);
            }
        }
        if !st.last_bwo.is_empty() {
            ui.strong(format!("{} ({})", t("벽 관통(BWO) 목록", "BWO Openings"), st.last_bwo.len()));
            for op in &st.last_bwo {
                ui.label(format!(
                    "{} {} @ ({:.0}, {:.0}, z={:.0}) wall=#{} svc=#{}",
                    proj.level_name(op.level),
                    op.label,
                    op.center.x,
                    op.center.y,
                    op.z_mm,
                    op.wall_id,
                    op.service_id
                ));
            }
        }
    });
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{DuctSys, Kind, PipeSys, Project, WallType};

    /// cli-6: a recommended size is applied only to a pipe of the system it was worked
    /// out for.
    #[test]
    fn recommended_sizes_follow_the_system() {
        let mut p = crate::sample::sample_project();
        // every pipe too small, so each has a recommended size
        for e in p.elements.iter_mut() {
            if let Kind::Pipe { dia, .. } = &mut e.kind {
                *dia = 15.0;
                e.note="Q=131.9LPM".into();
            }
        }
        let report = analyze_hydronics(&p, &HydronicConfig::default());
        let rows = report.rows.iter().filter(|r| (r.recommended_dn - r.current_dn).abs() > 0.5).count();
        assert!(rows > 0, "the sample has pipes to resize");
        let mut q = p.clone();
        assert!(apply_recommended_pipe_sizes(&mut q, &report) > 0);
        for e in p.elements.iter_mut() {
            if let Kind::Pipe { sys, .. } = &mut e.kind {
                *sys = if *sys == crate::model::PipeSys::ColdWater { crate::model::PipeSys::HwSupply } else { crate::model::PipeSys::ColdWater };
            }
        }
        assert_eq!(apply_recommended_pipe_sizes(&mut p, &report), 0);
    }

    /// gates-7: the voltage drop uses the connection check's tray network, so gate 2's
    /// TRAY_NO_PANEL trays are the rows of gate 6 with no panel, on the built-in examples
    /// and the presets; a tray run from a tray riser stub is fed by that stub.
    #[test]
    fn gates_two_and_six_count_the_same_unfed_trays() {
        use crate::autobim::{run_autonomous_bim_loop, AutoBimConfig, BimProgramBrief, BriefPreset};
        use crate::brief::ResolvedBrief;
        let dxf = crate::examples::drawing("office-plan.dxf").expect("office-plan.dxf");
        let mut models = vec![crate::sample::sample_project(), crate::examples::office_project(), crate::examples::build_all(&dxf, "office-plan.dxf")];
        for preset in [BriefPreset::OfficeStandard, BriefPreset::DataCenterN1] {
            let rb = ResolvedBrief { brief: BimProgramBrief::from_preset(preset), ..ResolvedBrief::default() };
            models.push(run_autonomous_bim_loop(&Project::blank(), &rb, &AutoBimConfig { offline_mode: true, ..AutoBimConfig::default() }, None).project);
        }
        let mut unfed = 0;
        for p in &models {
            let gate2 = crate::mepnet::trays_without_panel(p);
            let rep = analyze_cable_trays(p, &TrayConfig::default());
            let gate6: BTreeSet<u64> = rep.rows.iter().filter(|r| r.panel_id.is_none()).map(|r| r.id).collect();
            assert_eq!(gate2, gate6);
            unfed += gate6.len();
        }
        // school 4, office 1, office-plan.dxf 1
        assert_eq!(unfed, 6);
        // 2e 2 (gates-0): a tray from a tray riser stub with no panel on any storey: fed by
        // nothing (before 2e the stub itself was the source)
        let mut p = Project::blank();
        let stub = p.add(0, Kind::Tray { a: p2(0.0, 0.0), b: p2(200.0, 0.0), w: 300.0, h: 100.0, z: 3000.0, sys: crate::model::TraySys::Power });
        p.get_mut(stub).unwrap().note = "RISER 1층->2층 TRAY OUT=0.0,0.0".into();
        let run = p.add(0, Kind::Tray { a: p2(200.0, 0.0), b: p2(10_200.0, 0.0), w: 300.0, h: 100.0, z: 3000.0, sys: crate::model::TraySys::Power });
        let rep = analyze_cable_trays(&p, &TrayConfig::default());
        let row = rep.rows.iter().find(|r| r.id == run).expect("row");
        assert_eq!(row.panel_id, None, "{rep:?}");
        assert!(crate::mepnet::trays_without_panel(&p).contains(&run));
        // the riser's 2F stub on a panel: the 1F tray is fed through the riser, its feeder
        // the 2F stub, the storey height (4 m) and the tray
        let up = p.add(1, Kind::Tray { a: p2(0.0, 0.0), b: p2(200.0, 0.0), w: 300.0, h: 100.0, z: 3000.0, sys: crate::model::TraySys::Power });
        p.get_mut(up).unwrap().note = "RISER 1층->2층 TRAY OUT=0.0,0.0".into();
        p.add(1, Kind::Panel { p: p2(350.0, 0.0), w: 250.0, d: 600.0, h: 1800.0, rot: 0.0, name: "EP".into() });
        let rep = analyze_cable_trays(&p, &TrayConfig::default());
        let row = rep.rows.iter().find(|r| r.id == run).expect("row");
        assert_eq!(row.panel_id, Some(stub), "{rep:?}");
        assert!((row.feeder_len_m - 14.4).abs() < 0.01, "{}", row.feeder_len_m);
        assert!(crate::mepnet::trays_without_panel(&p).is_empty());
    }

    #[test]
    fn hazen_williams_velocity_and_recommend() {
        let (v, maq_m, pa_m) = hazen_williams(60.0, 50.0, PipeMaterial::Steel.c_factor());
        // Q = 0.001 m3/s, D = 0.05 m -> A = 0.0019635 m2 -> v ~ 0.509 m/s
        assert!((v - 0.509).abs() < 0.02, "unexpected velocity: {v}");
        assert!(maq_m > 0.0 && pa_m > 0.0);

        let small_rec = recommend_pipe_dn(60.0, 120.0, 1.5, 350.0);
        let big_rec = recommend_pipe_dn(600.0, 120.0, 1.5, 350.0);
        assert!(big_rec > small_rec, "higher flow should recommend larger DN");
    }

    #[test]
    fn cable_tray_fill_over_60_warning() {
        let mut proj = Project::blank();
        // Tray 200x100 = 20,000 mm2; cable area = 14,000 mm2 -> 70% (> 60% Over)
        proj.add(
            0,
            Kind::Tray {
                a: p2(0.0, 0.0),
                b: p2(5000.0, 0.0),
                w: 200.0,
                h: 100.0,
                z: 2800.0,
                sys: crate::model::TraySys::Power,
            },
        );
        let cfg = TrayConfig {
            cable_area_mm2: 14_000.0,
            ..Default::default()
        };
        let rep = analyze_cable_trays(&proj, &cfg);
        assert_eq!(rep.rows.len(), 1);
        assert!(rep.rows[0].fill_pct > 60.0);
        assert_eq!(rep.rows[0].fill_status, CheckStatus::Over);
        assert_eq!(rep.over_count, 1);
        assert!(rep.rows[0].recommended_width_mm > 200.0);
        // no panel in the model: the tray is not fed and says so
        assert_eq!(rep.rows[0].panel_id, None);
    }

    fn panel_at(proj: &mut Project, x: f32, y: f32) -> u64 {
        proj.add(0, Kind::Panel { p: p2(x, y), w: 600.0, d: 300.0, h: 1800.0, rot: 0.0, name: "EP".into() })
    }

    fn tray(proj: &mut Project, a: P2, b: P2) -> u64 {
        proj.add(0, Kind::Tray { a, b, w: 300.0, h: 100.0, z: 3650.0, sys: crate::model::TraySys::Power })
    }

    /// A7: the feeder length from the panel is summed along the path. 4C W6: the tray has
    /// no voltage drop of its own (was sqrt3 x 63 A x 1.15 ohm/km / 380 V: 0.91 / 3.00 /
    /// 4.46 / 5.00 / 5.28 %); with no load on it no circuit passes.
    #[test]
    fn tray_voltage_drop_follows_the_feeder_length() {
        for len_m in [27.7f32, 90.8, 135.0, 151.4, 160.0] {
            let mut proj = Project::blank();
            let pid = panel_at(&mut proj, 0.0, 0.0);
            // the run in 4 pieces, so the length is summed along the path
            let step = len_m * 1000.0 / 4.0;
            for k in 0..4 {
                tray(&mut proj, p2(step * k as f32, 0.0), p2(step * (k + 1) as f32, 0.0));
            }
            let rep = analyze_cable_trays(&proj, &TrayConfig::default());
            let worst = rep.rows.iter().map(|r| r.feeder_len_m).fold(0.0f32, f32::max);
            assert!((worst - len_m).abs() < 0.01, "{len_m} m: {worst:.3} m");
            assert!((rep.rows[3].feeder_len_m - len_m).abs() < 0.01);
            assert!(rep.rows.iter().all(|r| r.worst_circuit.is_none() && r.drop_text() == TRAY_NO_CIRCUIT) && rep.worst.is_none());
            assert!((rep.feeders[0].worst_len_m - len_m).abs() < 0.01);
            assert!(rep.rows.iter().all(|r| r.panel_id == Some(pid)));
            assert_eq!(rep.feeders.len(), 1);
        }
    }

    /// A7: two panels each 100 m from their far end are 100 m each, not 200 m (4C W6: was
    /// 3.30 % each, not 6.60 %, by the old 63 A drop).
    #[test]
    fn two_panels_are_not_added_up() {
        // separate runs
        let mut proj = Project::blank();
        panel_at(&mut proj, 0.0, 0.0);
        panel_at(&mut proj, 0.0, 50_000.0);
        tray(&mut proj, p2(0.0, 0.0), p2(100_000.0, 0.0));
        tray(&mut proj, p2(0.0, 50_000.0), p2(100_000.0, 50_000.0));
        let rep = analyze_cable_trays(&proj, &TrayConfig::default());
        assert_eq!(rep.feeders.len(), 2);
        for f in &rep.feeders {
            assert!((f.worst_len_m - 100.0).abs() < 0.01, "{f:?}");
        }
        // one 200 m run fed from both ends: every point is at most 100 m from a panel
        let mut proj = Project::blank();
        let pa = panel_at(&mut proj, 0.0, 0.0);
        let pb = panel_at(&mut proj, 200_000.0, 0.0);
        tray(&mut proj, p2(0.0, 0.0), p2(100_000.0, 0.0));
        tray(&mut proj, p2(100_000.0, 0.0), p2(200_000.0, 0.0));
        let rep = analyze_cable_trays(&proj, &TrayConfig::default());
        let far = rep.rows.iter().map(|r| r.feeder_len_m).fold(0.0f32, f32::max);
        assert!((far - 100.0).abs() < 0.01, "{far}");
        assert_eq!(rep.rows[0].panel_id, Some(pa));
        assert_eq!(rep.rows[1].panel_id, Some(pb));
    }

    /// Stage 2 fix (checks-5): one 400 m tray with a panel at each end is farthest at its
    /// middle, 200 m from a panel (4C W6: was 6.60 % by the old 63 A drop).
    #[test]
    fn one_tray_fed_from_both_ends_is_farthest_in_the_middle() {
        let mut proj = Project::blank();
        panel_at(&mut proj, 0.0, 0.0);
        panel_at(&mut proj, 400_000.0, 0.0);
        tray(&mut proj, p2(0.0, 0.0), p2(400_000.0, 0.0));
        let rep = analyze_cable_trays(&proj, &TrayConfig::default());
        let far = |r: &TrayReport| r.rows.iter().map(|x| x.feeder_len_m).fold(0.0f32, f32::max);
        assert!((far(&rep) - 200.0).abs() < 0.01, "{}", far(&rep));
        // the same as four 100 m pieces
        let mut four = Project::blank();
        panel_at(&mut four, 0.0, 0.0);
        panel_at(&mut four, 400_000.0, 0.0);
        for k in 0..4 {
            tray(&mut four, p2(100_000.0 * k as f32, 0.0), p2(100_000.0 * (k + 1) as f32, 0.0));
        }
        let rep4 = analyze_cable_trays(&four, &TrayConfig::default());
        assert!((far(&rep4) - far(&rep)).abs() < 0.01, "{} {}", far(&rep4), far(&rep));
    }

    /// Stage 2 fix (checks-4): ends that meet in plan at another height are one feeder
    /// with the height added: 80 m + 80 m with a 100 mm step is 160.1 m, and a CROSSING
    /// detour keeps the length at least as long (4C W6: the old 63 A drop was 5.287 % and
    /// "over 5 %" before and after; now the length itself, over the 151.4 m of 5 %).
    #[test]
    fn tray_steps_and_crossings_keep_the_feeder() {
        let mut proj = Project::blank();
        panel_at(&mut proj, 0.0, 0.0);
        tray(&mut proj, p2(0.0, 0.0), p2(80_000.0, 0.0));
        proj.add(0, Kind::Tray { a: p2(80_000.0, 0.0), b: p2(160_000.0, 0.0), w: 300.0, h: 100.0, z: 3750.0, sys: crate::model::TraySys::Power });
        let rep = analyze_cable_trays(&proj, &TrayConfig::default());
        let far = |r: &TrayReport| r.rows.iter().map(|x| x.feeder_len_m).fold(0.0f32, f32::max);
        assert!((far(&rep) - 160.1).abs() < 0.001, "{}", far(&rep));
        assert!(rep.rows.iter().all(|r| r.panel_id.is_some()), "{:?}", rep.rows);
        // 160 m crossed by a duct, before and after CROSSING
        let mut proj = Project::blank();
        panel_at(&mut proj, 0.0, 0.0);
        tray(&mut proj, p2(0.0, 0.0), p2(160_000.0, 0.0));
        proj.add(0, Kind::Duct { a: p2(80_000.0, -3000.0), b: p2(80_000.0, 3000.0), w: 600.0, h: 400.0, z: 3650.0, sys: crate::model::DuctSys::Supply });
        let before = analyze_cable_trays(&proj, &TrayConfig::default());
        let over = |r: &TrayReport| r.rows.iter().filter(|x| x.feeder_len_m > 151.4).count();
        assert!(over(&before) >= 1, "{:?}", before.rows);
        let res = auto_resolve_crossings(&mut proj, None, 50.0);
        let trays = proj.elements.iter().filter(|e| matches!(e.kind, Kind::Tray { .. })).count();
        assert!(trays > 1, "no detour made: {res:?}");
        let after = analyze_cable_trays(&proj, &TrayConfig::default());
        assert!(over(&after) >= 1 && far(&after) >= far(&before) - 0.01, "{} -> {} {:?}", far(&before), far(&after), after.rows);
    }

    /// Stage 2 fix (checks-7): only a plain number with a known unit is read; a pipe's
    /// CMH tag is converted (79.1 CMH = 1,318 LPM).
    #[test]
    fn tags_need_a_plain_number_and_a_known_unit() {
        assert_eq!(note_val("Q=1,319LPM", "Q"), None);
        assert_eq!(note_val("Q=1.3E3LPM", "Q"), None);
        assert_eq!(note_val("Q=5GPM", "Q"), None);
        assert_eq!(note_val("Q=1.2.3", "Q"), None);
        assert_eq!(note_val("Q=1319LPM", "Q"), Some(1319.0));
        assert_eq!(note_val("Q=1319lpm", "Q"), Some(1319.0));
        assert_eq!(note_val_unit("A=170MM2", "A"), Some((170.0, "MM2")));
        assert_eq!(note_val("HEADS=6", "HEADS"), Some(6.0));
        let (q, cmh)=pipe_q_lpm("AUTOROUTE Q=79.1CMH").unwrap();
        assert!(cmh && (q - 1318.3).abs() < 0.1, "{q}");
        assert_eq!(pipe_q_lpm("Q=1,319LPM"),None);
    }

    /// A7: tags are read as whole keys.
    #[test]
    fn tag_units_are_set_per_key() {
        // gates-14: Q and CHW take LPM, CMH or none; A takes MM2 or none; counts none
        assert_eq!(note_val_unit("Q=120LPM", "Q"), Some((120.0, "LPM")));
        assert_eq!(note_val_unit("Q=900cmh", "Q"), Some((900.0, "CMH")));
        assert_eq!(note_val_unit("Q=900MM2", "Q"), None);
        assert_eq!(note_val_unit("CHW=120LPM", "CHW"), Some((120.0, "LPM")));
        assert_eq!(note_val_unit("CHW=3MM2", "CHW"), None);
        assert_eq!(note_val_unit("A=560MM2", "A"), Some((560.0, "MM2")));
        assert_eq!(note_val_unit("A=560", "A"), Some((560.0, "")));
        assert_eq!(note_val_unit("A=560LPM", "A"), None);
        assert_eq!(note_val_unit("A=560CMH", "A"), None);
        assert_eq!(note_val_unit("HEADS=6CMH", "HEADS"), None);
        assert_eq!(note_val_unit("ZONE=2", "ZONE"), Some((2.0, "")));
        // CHW in CMH is converted like a pipe Q: 6 CMH = 100 LPM
        let (q, cmh) = water_lpm("CHW=6CMH", "CHW").unwrap();
        assert!(cmh && (q - 100.0).abs() < 1e-3, "{q}");
        assert_eq!(water_lpm("ZONE=1 CHW=100", "CHW"), Some((100.0, false)));
        let mut p = Project::blank();
        let ahu = p.add(0, Kind::Equip { p: p2(0.0, 0.0), w: 2000.0, d: 1000.0, h: 1600.0, rot: 0.0, et: crate::model::EquipType::Ahu, name: "AHU-1".into() });
        let pipe = p.add(0, Kind::Pipe { a: p2(500.0, 0.0), b: p2(5000.0, 0.0), dia: 65.0, z: 2800.0, sys: PipeSys::HwSupply });
        p.get_mut(ahu).unwrap().note = "CHW=6CMH".into();
        p.get_mut(pipe).unwrap().note = "AUTOROUTE Q=100LPM".into();
        assert!(chw_mismatches(&p).is_empty(), "{:?}", chw_mismatches(&p));
        p.get_mut(pipe).unwrap().note = "AUTOROUTE Q=6LPM".into();
        assert_eq!(chw_mismatches(&p).len(), 1);
    }

    #[test]
    fn note_tags_need_the_whole_key() {
        assert_eq!(note_val("EQ=5", "Q"), None);
        assert_eq!(note_val("Q=1650CMH", "Q"), Some(1650.0));
        assert_eq!(note_val("AUTOROUTE Q=1650CMH", "Q"), Some(1650.0));
        assert_eq!(note_val("AUTOROUTE A=-5MM2", "A"), None);
        assert_eq!(note_val("AUTOROUTE", "Q"), None);
    }

    /// 131.9 LPM at 120: internal diameters 69.0, 53.2, 42.1 mm.
    #[test]
    fn zone_chilled_water_uses_actual_bores() {
        assert_eq!(recommend_pipe_dn(131.9,120.,1.8,350.),50.);
        for (dn,speed,loss) in [(65.,0.58790,79.775),(50.,0.98896,283.086),(40.,1.57921,884.902)]{
            let d=crate::mepdim::for_system(PipeSys::HwSupply,dn).unwrap();
            let (v,_,pa)=hazen_williams(131.9,d.bore(),120.);
            assert!((v-speed).abs()<0.0001 && (pa-loss).abs()<0.02,"{v} {pa}");
        }
    }

    /// A7: heads downstream give the NFPC 103 sizes.
    #[test]
    fn head_counts_give_the_fire_pipe_sizes() {
        for (n, dn) in [(1usize, 25.0f32), (3, 32.0), (5, 40.0), (10, 50.0), (20, 65.0), (40, 80.0), (66, 100.0)] {
            assert_eq!(crate::nfpc::nfpc103_recommended_dn_for_heads(n), dn, "{n} heads");
        }
    }

    /// A7: the mark and tags survive a crossing split.
    #[test]
    fn crossing_split_keeps_tags() {
        let mut proj = Project::blank();
        proj.add(0, Kind::Duct { a: p2(0.0, 1000.0), b: p2(4000.0, 1000.0), w: 400.0, h: 300.0, z: 2800.0, sys: DuctSys::Supply });
        let pipe_id = proj.add(0, Kind::Pipe { a: p2(2000.0, 0.0), b: p2(2000.0, 2000.0), dia: 100.0, z: 2800.0, sys: PipeSys::Fire });
        if let Some(e) = proj.elements.iter_mut().find(|e| e.id == pipe_id) {
            e.note = "AUTOROUTE HEADS=12".into();
            e.mark = "FP-7".into();
        }
        let res = auto_resolve_crossings(&mut proj, Some(0), 100.0);
        assert_eq!(res.created_ids.len(), 3);
        for id in &res.created_ids {
            let e = proj.get(*id).expect("piece");
            assert_eq!(e.mark, "FP-7");
            assert_eq!(note_val(&e.note, "HEADS"), Some(12.0), "{}", e.note);
        }
    }

    #[test]
    fn auto_resolve_crossings_separates_duct_and_pipe() {
        let mut proj = Project::blank();
        let duct_id = proj.add(
            0,
            Kind::Duct {
                a: p2(0.0, 1000.0),
                b: p2(4000.0, 1000.0),
                w: 400.0,
                h: 300.0,
                z: 2800.0,
                sys: DuctSys::Supply,
            },
        );
        let pipe_id = proj.add(
            0,
            Kind::Pipe {
                a: p2(2000.0, 0.0),
                b: p2(2000.0, 2000.0),
                dia: 100.0,
                z: 2800.0,
                sys: PipeSys::HwSupply,
            },
        );

        let res = auto_resolve_crossings(&mut proj, Some(0), 100.0);
        assert_eq!(res.resolved_count, 1);
        assert!(proj.get(duct_id).is_some(), "duct should stay fixed");
        // 3 (commands-11): the pipe is split and its first piece keeps the id
        assert_eq!(res.created_ids.len(), 3, "pipe split into 3 segments");
        assert_eq!(res.created_ids[0], pipe_id);
        let first = proj.get(pipe_id).expect("first piece");
        assert!(matches!(first.kind, Kind::Pipe { a, b, .. } if a == p2(2000.0, 0.0) && b.y < 1000.0), "{:?}", first.kind);
        assert_eq!((res.found, res.remaining()), (1, 0));
        assert_eq!(res.message(), "CROSSING 교차 1곳: 푼 1, 남은 0");

        // Verify middle bridge segment is vertically separated from duct z=2800 (2650..2950).
        let mid = proj.get(res.created_ids[1]).expect("bridge segment missing");
        if let Kind::Pipe { z, .. } = mid.kind {
            assert!((z - 2800.0).abs() > 200.0, "bridge z={z} should clear duct");
        } else {
            panic!("expected Pipe segment");
        }
    }

    #[test]
    fn sleeve_editor_clicks_use_live_geometry_and_keep_the_redo_branch() {
        use egui::{Event, PointerButton, Pos2};
        let ctx = egui::Context::default();
        let cc = eframe::CreationContext::_new_kittest(ctx.clone());
        let mut app = crate::app::App::new(&cc, Some("x.png".into()), None, None);
        let (mut model, _, pipe) = wall_pipe();
        model.add(0, Kind::Duct {a: p2(0., 3500.), b: p2(3000., 3500.), w: 400., h: 200., z: 2950., sys: DuctSys::Supply});
        app.proj = model;
        app.mepeng.open = true;
        app.mepeng.tab = MepEngTab::CrossingBwo;
        let frame = |app: &mut crate::app::App, events| {
            let screen = egui::Rect::from_min_size(Pos2::ZERO, egui::vec2(1600., 1100.));
            let _ = ctx.run(egui::RawInput { screen_rect: Some(screen), events, ..Default::default()}, |ctx| {
                show_window(ctx, &mut app.mepeng, &mut app.proj);
            });
            if let Some(before) = app.mepeng.pending_before.take() {
                app.push_undo_from(&before);
            }
        };
        let click = |app: &mut crate::app::App, k: &str| {
            for _ in 0..4 { frame(app, vec![]); }
            let pos = ctx.data(|d|d.get_temp::<egui::Rect>(egui::Id::new(k))).unwrap().center();
            frame(app, vec![Event::PointerMoved(pos)]);
            for pressed in [true, false] {
                frame(app, vec![Event::PointerButton{ pos, button: PointerButton::Primary, pressed, modifiers: Default::default()}]);
            }
        };
        click(&mut app, "test_detect_bwo");
        assert_eq!(app.mepeng.last_bwo.len(), 1);
        if let Kind::Pipe { a, b, ..} = &mut app.proj.get_mut(pipe).unwrap().kind { a.x += 1000.; b.x += 1000.; }
        click(&mut app, "test_place_bwo");
        let before = markers(&app.proj);
        assert_eq!(before.len(), 1);
        assert!((before[0].1-1500.).abs()<0.001);
        click(&mut app, "test_cross_bwo");
        let after = markers(&app.proj);
        assert_eq!(after[0].0, before[0].0);
        assert_eq!(after[0].3, [app.mepeng.last_crossing.as_ref().unwrap().created_ids[2]]);
        app.undo();
        assert_eq!(markers(&app.proj), before);
        click(&mut app, "test_place_bwo");
        app.redo();
        assert_eq!(markers(&app.proj), after);
        assess_holes(&app.proj, 1);
    }

    fn wall_pipe() -> (Project, u64, u64) {
        let mut p = Project::blank();
        let w = p.add(0, Kind::Wall {a: p2(0., 6800.), b: p2(24000., 6800.), t: 150., h: 3900., wt: WallType::Int200 });
        let pipe = p.add(0, Kind::Pipe {a: p2(500., 1000.), b: p2(500., 8000.), dia: 100., z: 2950., sys: PipeSys::Fire });
        (p, w, pipe)
    }

    fn markers(p: &Project) -> Vec<(u64, f32, String, Vec<u64>)> {
        p.elements.iter().filter_map(|e| {
            let Kind::Text { p, s, .. } = &e.kind else { return None };
            Some((e.id, p.x, s.clone(), bwo_marker_ids(&e.note)?.1))
        }).collect()
    }

    fn assess_holes(p: &Project, count: usize) {
        let bill = crate::kestimate::compute_korean_estimate(p, &Default::default());
        assert_eq!(bill.sleeve_count, count);
        for (code, rate) in [("M-SL-001", 44700.), ("F-FS-001", 29900.)] {
            let row = bill.lines.iter().find(|x| x.code == code).unwrap();
            assert_eq!((row.qty, row.total_amt), (count as f64, count as f64*rate));
        }
        let c = crate::bimcheck::evaluate_bim_gates(p, &Default::default());
        assert_eq!(c.check("BWO").unwrap().reason, format!("표식 있는 관통 {count} / (관통 {count} + 고아 표식 0)"));
    }

    fn sleeve_pair(origin: P2, diagonal: bool, flip: u8, x: f32, z: f32, dia: f32) -> Project {
        let mut p = Project::blank();
        let span = if diagonal { p2(3000., 4000.) } else { p2(4000., 0.) };
        let (mut a, mut b) = (origin - span, origin + span);
        if flip & 1 != 0 { std::mem::swap(&mut a, &mut b); }
        p.add(0, Kind::Wall { a, b, t: 150., h: 3900., wt: WallType::Int200 });
        for (x, z, dia) in [(origin.x, 2950., 100.), (x, z, dia)] {
            let (mut a, mut b) = (p2(x, origin.y - 600.), p2(x, origin.y + 1200.));
            if flip & 2 != 0 { std::mem::swap(&mut a, &mut b); }
            p.add(0, Kind::Pipe { a, b, dia, z, sys: PipeSys::Fire });
        }
        if flip & 4 != 0 { p.elements.reverse(); }
        p
    }

    #[test]
    fn sleeve_boundary_exact_and_adjacent_model_values() {
        for origin in [p2(4000., 6800.), p2(12000., 6800.), p2(-64000., 56000.)] {
            for (diagonal, dx) in [(false, 50.), (true, 30.)] {
                // A 3:4 wall gives a (30,40) offset, exactly 50 mm.
                let x = origin.x + dx;
                for flip in 0..8 {
                    for (end, n) in [(x, 1), (x.next_down(), 1), (x.next_up(), 2)] {
                        let mut p = sleeve_pair(origin, diagonal, flip, end, 2750., 250.);
                        crate::autobim::macro_auto_sleeves(&mut p, None).unwrap();
                        let m = markers(&p);
                        assert_eq!(m.len(), n, "{origin:?} {diagonal} {end} {flip} {m:?}");
                        if n == 1 {
                            assert_eq!((&*m[0].2, m[0].3.len()), ("BWO-P DN350", 2));
                        }
                        assess_holes(&p, n);
                    }
                }
            }
        }
    }

    #[test]
    fn sleeve_boundary_keeps_the_original_marker_at_fifty() {
        let origin = p2(4000., 6800.);
        for flip in 0..4 {
            for diagonal in [false, true] {
                let x = if diagonal { 4030_f32 } else { 4050_f32 };
                for end in [x, x.next_down(), x.next_up()] {
                    let mut p = sleeve_pair(origin, diagonal, flip, x, 2750., 250.);
                    p.elements.pop();
                    let refresh = |p: &mut Project| { crate::autobim::macro_auto_sleeves(p, None).unwrap(); };
                    refresh(&mut p);
                    let before = markers(&p);
                    if let Kind::Pipe { a, b, .. } = &mut p.elements[1].kind {
                        a.x = end;
                        b.x = end;
                    }
                    refresh(&mut p);
                    let after = markers(&p);
                    assert_eq!(after == before, end <= x, "{diagonal} {flip} {end} {after:?}");
                    refresh(&mut p);
                    assert_eq!(markers(&p), after);
                }
            }
        }
    }

    #[test]
    fn sleeve_boundary_does_not_round_an_oblique_crossing_to_the_marker_grid() {
        for flip in 0..8 {
            let origin = p2(4000., 6800.);
            let x = 4050_f32;
            for end in [x.next_down(), x, x.next_up()] {
                let mut p = sleeve_pair(origin, false, flip, x, 2750., 250.);
                for e in &mut p.elements {
                    if let Kind::Pipe { a, b, .. } = &mut e.kind {
                        // At the wall only a third of the endpoint displacement remains.
                        if a.x == x { if a.y > b.y { a.x = end; } else { b.x = end; } }
                    }
                }
                assert_eq!(wall_sleeves(&p, 50.).len(), if end > x { 2 } else { 1 });
            }
        }
    }

    #[test]
    fn sleeve_boundary_vertical_gap_uses_the_unrounded_section() {
        let origin = p2(4000., 6800.);
        let (z, d) = (2725_f32, 250_f32);
        for flip in 0..8 {
            for (h, dia, n) in [(z, d, 1), (z.next_down(), d, 2), (z.next_up(), d, 1),
                                (z, d.next_down(), 2), (z, d.next_up(), 1)] {
                let p = sleeve_pair(origin, false, flip, 4030., h, dia);
                assert_eq!(wall_sleeves(&p, 50.).len(), n, "{h} {dia} {flip}");
            }
        }
    }

    #[test]
    fn sleeve_refresh_follows_service_only_beyond_limit() {
        for dx in [50., 51., 1000.] {
            let (mut p, _, pipe) = wall_pipe();
            crate::autobim::macro_auto_sleeves(&mut p, None).unwrap();
            let first = markers(&p)[0].0;
            if let Kind::Pipe { a, b, .. } = &mut p.get_mut(pipe).unwrap().kind { a.x += dx; b.x += dx; }
            crate::autobim::macro_auto_sleeves(&mut p, None).unwrap();
            let after = markers(&p);
            assert_eq!(after.len(), 1);
            assert!((after[0].1 - if dx>50. { 500.+dx } else { 500. }).abs()<0.001, "{after:?}");
            assert_eq!(after[0].0 == first, dx<=50.);
            assess_holes(&p, 1);
            crate::autobim::macro_auto_sleeves(&mut p, None).unwrap();
            assert_eq!(markers(&p), after);
        }
    }

    #[test]
    fn sleeve_crossing_binds_the_piercing_piece() {
        for rev in [false, true] {
            let (mut p, w, pipe) = wall_pipe();
            p.add(0, Kind::Duct {a: p2(0., 3500.), b: p2(3000., 3500.), z: 2950., w: 400., h: 200., sys: DuctSys::Supply });
            if rev {
                p.elements.reverse();
                if let Kind::Pipe { a, b, ..} = &mut p.get_mut(pipe).unwrap().kind { std::mem::swap(a, b)}
            }
            crate::autobim::macro_auto_sleeves(&mut p, None).unwrap();
            let mid = markers(&p)[0].0;
            let cut = auto_resolve_crossings(&mut p, Some(0), 150.);
            assert_eq!(cut.resolved_count, 1);
            let correct = cut.created_ids[if rev {0} else {2}];
            assert_eq!(bwo_marker_ids(&p.get(mid).unwrap().note), Some((w, vec![correct])));
            assess_holes(&p, 1);
        }
    }

    #[test]
    fn sleeve_regroup_updates_only_live_members_and_charges_each_height_once() {
        let (mut p, _, first) = wall_pipe();
        let second = p.add(0, Kind::Pipe {a: p2(530., 6200.), b: p2(530., 8000.), dia: 250., z: 2950., sys: PipeSys::Fire });
        let refresh = |p: &mut Project| { crate::autobim::macro_auto_sleeves(p, None).unwrap(); };
        refresh(&mut p);
        assess_holes(&p, 1);
        let marker = markers(&p)[0].0;
        for _ in 0..2 {
            if let Kind::Pipe { z, ..} = &mut p.get_mut(second).unwrap().kind { *z = 1200.; }
            let card = crate::bimcheck::evaluate_bim_gates(&p, &Default::default());
            assert_eq!(card.check("BWO").unwrap().ratio, 0.5);
            refresh(&mut p);
            assess_holes(&p, 2);
            assert!(markers(&p).iter().any(|x|x.3 == [first] && x.2 == "BWO-P DN200"));
            if let Kind::Pipe { z, ..} = &mut p.get_mut(second).unwrap().kind { *z = 2950.; }
            refresh(&mut p);
            assess_holes(&p, 1);
            assert_eq!(markers(&p), [(marker, 500., "BWO-P DN350".to_owned(), vec![first, second])]);
        }
        p.remove(&[second].into_iter().collect());
        refresh(&mut p);
        assert_eq!(markers(&p), [(marker, 500., "BWO-P DN200".to_owned(), vec![first])]);
        assess_holes(&p, 1);
    }

    #[test]
    fn sleeve_merges_only_close_sections_using_both_maxima() {
        for (dx, dz, dia, count) in [(30., 1750., 100., 2), (30., 0., 250., 1), (50., 225., 250., 1), (50., 225.25, 250., 2), (50.25, 0., 100., 2)] {
            for rev in [false, true] {
                for refresh in [false, true] {
                    let (mut p, _, pipe) = wall_pipe();
                    if refresh { crate::autobim::macro_auto_sleeves(&mut p, None).unwrap(); }
                    let x = 500.+dx;
                    let second = p.add(0, Kind::Pipe {a: p2(x, 6200.), b: p2(x, 8000.), dia, z: 2950.-dz, sys: PipeSys::Fire });
                    if rev { p.elements.reverse()}
                    crate::autobim::macro_auto_sleeves(&mut p, None).unwrap();
                    let m = markers(&p);
                    assert_eq!(m.len(), count, "{dx} {dz} {dia} {m:?}");
                    if count == 1 {
                        assert_eq!(m[0].2, "BWO-P DN350");
                        assert_eq!(m[0].3, vec![pipe, second]);
                    } else { assert!(m.iter().any(|x|x.3 == [second])); }
                    assess_holes(&p, count);
                }
            }
        }
        for rev in [false, true] {
            let (mut p, _, pipe)=wall_pipe();
            p.remove(&[pipe].into_iter().collect());
            for (x, w, h) in [(500., 600., 200.), (530., 300., 350.)] {
                p.add(0, Kind::Duct {a: p2(x, 6200.), b: p2(x, 8000.), z: 2900., w, h, sys: DuctSys::Supply});
            }
            if rev { p.elements.reverse()}
            crate::autobim::macro_auto_sleeves(&mut p, None).unwrap();
            assert_eq!(markers(&p)[0].2, "BWO-D 700x450");
            assess_holes(&p, 1);
        }
    }

    #[test]
    fn detect_bwo_openings_finds_wall_penetrations() {
        let mut proj = Project::blank();
        let wall_id = proj.add(
            0,
            Kind::Wall {
                a: p2(2000.0, 0.0),
                b: p2(2000.0, 4000.0),
                t: 200.0,
                h: 3500.0,
                wt: WallType::Int200,
            },
        );
        let duct_id = proj.add(
            0,
            Kind::Duct {
                a: p2(0.0, 1000.0),
                b: p2(4000.0, 1000.0),
                w: 400.0,
                h: 300.0,
                z: 2700.0,
                sys: DuctSys::Supply,
            },
        );
        let pipe_id = proj.add(
            0,
            Kind::Pipe {
                a: p2(0.0, 2500.0),
                b: p2(4000.0, 2500.0),
                dia: 100.0,
                z: 2600.0,
                sys: PipeSys::ColdWater,
            },
        );

        let openings = detect_bwo_openings(&proj, 50.0);
        assert_eq!(openings.len(), 2);
        let d_op = openings.iter().find(|o| o.service_id == duct_id).unwrap();
        assert_eq!(d_op.wall_id, wall_id);
        assert!(!d_op.is_round);
        assert!((d_op.width_mm - 500.0).abs() < 0.1);
        assert!((d_op.height_mm - 400.0).abs() < 0.1);

        let p_op = openings.iter().find(|o| o.service_id == pipe_id).unwrap();
        assert!(p_op.is_round);
        assert!((p_op.width_mm - 200.0).abs() < 0.1);
    }

    #[test]
    fn critical_index_run_tdh_and_balancing_valves() {
        let mut proj = Project::blank();
        // Long main run + long critical branch + short parallel branch sharing node (10000, 0)
        proj.add(
            0,
            Kind::Pipe {
                a: p2(0.0, 0.0),
                b: p2(10_000.0, 0.0),
                dia: 50.0,
                z: 2700.0,
                sys: PipeSys::HwSupply,
            },
        );
        // Critical branch: 80m long -> high friction loss
        proj.add(
            0,
            Kind::Pipe {
                a: p2(10_000.0, 0.0),
                b: p2(90_000.0, 0.0),
                dia: 32.0,
                z: 2700.0,
                sys: PipeSys::HwSupply,
            },
        );
        // Short parallel branch: 2m long -> large excess pressure -> BV or PICV
        let short_branch = proj.add(
            0,
            Kind::Pipe {
                a: p2(10_000.0, 0.0),
                b: p2(10_000.0, 2_000.0),
                dia: 32.0,
                z: 2700.0,
                sys: PipeSys::HwSupply,
            },
        );

        for e in &mut proj.elements{if matches!(e.kind,Kind::Pipe{..}){e.note="Q=60LPM".into();}}
        let cfg = HydronicConfig::default();
        let rep = analyze_critical_index_runs(&proj, &cfg);
        assert!(rep.index_runs.is_empty() && rep.max_tdh_m.is_none() && rep.balancing_valves.is_empty());
        assert!(proj.get(short_branch).is_some());
        for x in [0.,90000.]{
            proj.add(0,Kind::Equip{p:p2(x,0.),w:500.,d:500.,h:2700.,rot:0.,et:if x==0.{crate::model::EquipType::Pump}else{crate::model::EquipType::Ahu},name:"plant".into()});
        }
        let rep=analyze_critical_index_runs(&proj,&cfg);
        assert_eq!(rep.index_runs.len(),1,"{rep:?}");
        let run=&rep.index_runs[0];
        assert!(run.required_tdh_m>0.&&rep.max_tdh_m==Some(run.required_tdh_m));
        assert_eq!(run.total_length_m,180.);
        assert!(rep.balancing_valves.is_empty()&&run.recommended_valve.is_none());
    }
}

#[cfg(test)]
#[path = "tests4c/w6.rs"]
mod tests4c_w6;

#[cfg(test)]
#[path = "tests4c/w6b.rs"]
mod tests4c_w6b;
