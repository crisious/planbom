//! MEP engineering calculations, auto-crossing resolution, vertical risers,
//! and builders work openings (BWO) detection.
//!
//! Pure Rust, compatible with both desktop and `wasm32` targets.

use crate::i18n::t;
use crate::model::{p2, seg_intersect, DuctSys, Kind, PipeSys, Project, P2};
use crate::theme;
use eframe::egui::{self, Color32, RichText};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::f32::consts::PI;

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
    Copper,
    Pvc,
}

impl PipeMaterial {
    pub const ALL: [PipeMaterial; 3] = [PipeMaterial::Steel, PipeMaterial::Copper, PipeMaterial::Pvc];

    pub fn name(self) -> &'static str {
        match self {
            PipeMaterial::Steel => t("강관 (C=120)", "Steel (C=120)"),
            PipeMaterial::Copper => t("동관 (C=140)", "Copper (C=140)"),
            PipeMaterial::Pvc => t("PVC/배수 (C=150)", "PVC/Drain (C=150)"),
        }
    }

    pub fn c_factor(self) -> f32 {
        match self {
            PipeMaterial::Steel => 120.0,
            PipeMaterial::Copper => 140.0,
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
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct HydronicReport {
    pub rows: Vec<PipeCalcRow>,
    pub total_length_m: f32,
    pub total_head_loss_pa: f32,
    pub warn_count: usize,
    pub over_count: usize,
    pub resize_needed_count: usize,
}

/// Default design flow (LPM) estimated from system and current nominal diameter.
fn default_flow_lpm(sys: PipeSys, dn: f32) -> f32 {
    let base_v = match sys {
        PipeSys::HwSupply | PipeSys::HwReturn => 1.4,
        PipeSys::ColdWater | PipeSys::HotWater => 1.5,
        PipeSys::Sanitary => 0.9,
        PipeSys::Fire => 2.2,
    };
    let d_m = (dn.max(15.0)) * 0.001;
    let area = PI * d_m * d_m * 0.25;
    let q_m3s = base_v * area;
    q_m3s * 60_000.0
}

/// Bridge helper estimating domestic/sanitary design flow (LPM) from Hunter fixture units (FU).
pub fn default_sanitary_flow_from_fu(fu: f32, flush_valve_dominant: bool) -> f32 {
    crate::nfpc::hunter_fu_to_lpm(fu, flush_valve_dominant)
}

fn material_for_sys(sys: PipeSys, fallback: PipeMaterial) -> PipeMaterial {
    match sys {
        PipeSys::Sanitary => PipeMaterial::Pvc,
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
    for dn in STANDARD_PIPE_DNS {
        let (v, _, pa_m) = hazen_williams(flow_lpm, dn, c_factor);
        if v <= max_v && pa_m <= max_pa_m {
            return dn;
        }
    }
    *STANDARD_PIPE_DNS.last().unwrap_or(&300.0)
}

pub fn analyze_hydronics(proj: &Project, cfg: &HydronicConfig) -> HydronicReport {
    let mut report = HydronicReport::default();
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
        let mat = material_for_sys(*sys, cfg.material);
        let flow_lpm = if cfg.override_flow_lpm > 0.0 {
            cfg.override_flow_lpm
        } else {
            default_flow_lpm(*sys, *dia)
        };
        let (v, maq_m, pa_m) = hazen_williams(flow_lpm, *dia, mat.c_factor());
        let rec_dn = recommend_pipe_dn(flow_lpm, mat.c_factor(), cfg.max_velocity_ms, cfg.max_friction_pa_m);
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
        });
    }
    report
}

/// Apply recommended pipe diameters from a hydronic report back into the project.
/// Returns the number of modified pipe elements.
pub fn apply_recommended_pipe_sizes(proj: &mut Project, report: &HydronicReport) -> usize {
    let mut changed = 0usize;
    for row in &report.rows {
        if (row.recommended_dn - row.current_dn).abs() <= 0.5 {
            continue;
        }
        if let Some(elem) = proj.get_mut(row.id) {
            if let Kind::Pipe { dia, .. } = &mut elem.kind {
                *dia = row.recommended_dn;
                changed += 1;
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
    pub recommended_valve: String,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct CriticalHydronicReport {
    pub index_runs: Vec<IndexRunSummary>,
    pub balancing_valves: Vec<BalancingValveRec>,
    pub max_tdh_m: f32,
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

fn snap_node_3d(nodes: &mut Vec<[f32; 3]>, pt: [f32; 3], tol_mm: f32) -> usize {
    let tol2 = tol_mm * tol_mm;
    for (idx, n) in nodes.iter().enumerate() {
        let dx = n[0] - pt[0];
        let dy = n[1] - pt[1];
        let dz = n[2] - pt[2];
        if dx * dx + dy * dy + dz * dz <= tol2 {
            return idx;
        }
    }
    let idx = nodes.len();
    nodes.push(pt);
    idx
}

pub fn analyze_critical_index_runs(
    proj: &Project,
    cfg: &HydronicConfig,
) -> CriticalHydronicReport {
    use std::collections::{BTreeMap, VecDeque};

    struct PipeEdge {
        id: u64,
        level: usize,
        dn_mm: f32,
        len_m: f32,
        friction_pa: f32,
        u: usize,
        v: usize,
    }

    let mut by_sys: BTreeMap<PipeSys, Vec<usize>> = BTreeMap::new();
    for (idx, e) in proj.elements.iter().enumerate() {
        if let Some(lvl) = cfg.level {
            if e.level != lvl {
                continue;
            }
        }
        if let Kind::Pipe { a, b, sys, .. } = &e.kind {
            if a.dist(*b) * 0.001 > 1e-4 {
                by_sys.entry(*sys).or_default().push(idx);
            }
        }
    }

    let mut index_runs = Vec::new();
    let mut balancing_valves = Vec::new();
    let mut max_tdh_m = 0.0f32;
    let safety_factor = 1.15f32;

    for (sys, elem_indices) in by_sys {
        let mut nodes: Vec<[f32; 3]> = Vec::new();
        let mut edges: Vec<PipeEdge> = Vec::new();

        for idx in elem_indices {
            let e = &proj.elements[idx];
            let Kind::Pipe { a, b, dia, z, .. } = &e.kind else {
                continue;
            };
            let lvl_elev = proj.levels.get(e.level).map(|l| l.elev).unwrap_or(0.0);
            let zw = lvl_elev + *z;
            let len_m = a.dist(*b) * 0.001;
            let mat = material_for_sys(sys, cfg.material);
            let flow_lpm = if cfg.override_flow_lpm > 0.0 {
                cfg.override_flow_lpm
            } else {
                default_flow_lpm(sys, *dia)
            };
            let (_, _, pa_m) = hazen_williams(flow_lpm, *dia, mat.c_factor());
            let friction_pa = pa_m * len_m;
            let u = snap_node_3d(&mut nodes, [a.x, a.y, zw], 60.0);
            let v = snap_node_3d(&mut nodes, [b.x, b.y, zw], 60.0);
            edges.push(PipeEdge {
                id: e.id,
                level: e.level,
                dn_mm: *dia,
                len_m,
                friction_pa,
                u,
                v,
            });
        }

        if edges.is_empty() {
            continue;
        }

        let n_nodes = nodes.len();
        let mut adj: Vec<Vec<usize>> = vec![Vec::new(); n_nodes];
        for (ei, ed) in edges.iter().enumerate() {
            adj[ed.u].push(ei);
            if ed.v != ed.u {
                adj[ed.v].push(ei);
            }
        }

        // Track best critical path and leaf paths across all connected components.
        let mut visited_node = vec![false; n_nodes];
        let mut best_path_ids: Vec<u64> = Vec::new();
        let mut best_len_m = 0.0f32;
        let mut best_fric_pa = -1.0f32;
        let mut leaf_records: Vec<(u64, usize, f32, f32)> = Vec::new(); // (last_id, level, dn_mm, fric_pa)

        for start in 0..n_nodes {
            if visited_node[start] || adj[start].is_empty() {
                continue;
            }
            // Gather component nodes.
            let mut comp = vec![start];
            visited_node[start] = true;
            let mut q = VecDeque::from([start]);
            while let Some(u) = q.pop_front() {
                for &ei in &adj[u] {
                    let ed = &edges[ei];
                    let nxt = if ed.u == u { ed.v } else { ed.u };
                    if !visited_node[nxt] {
                        visited_node[nxt] = true;
                        comp.push(nxt);
                        q.push_back(nxt);
                    }
                }
            }

            // Pick root: prefer degree-1 node with largest pipe DN, else widest node.
            let max_dn_at = |nd: usize| -> f32 {
                adj[nd].iter().map(|&ei| edges[ei].dn_mm).fold(0.0f32, f32::max)
            };
            let root = comp
                .iter()
                .copied()
                .filter(|&nd| adj[nd].len() == 1)
                .max_by(|&a, &b| max_dn_at(a).total_cmp(&max_dn_at(b)))
                .or_else(|| comp.iter().copied().max_by(|&a, &b| max_dn_at(a).total_cmp(&max_dn_at(b))))
                .unwrap_or(start);

            // BFS tree from root to compute cumulative friction loss.
            let mut parent_edge: Vec<Option<usize>> = vec![None; n_nodes];
            let mut seen = vec![false; n_nodes];
            let mut cum_fric = vec![0.0f32; n_nodes];
            let mut cum_len = vec![0.0f32; n_nodes];
            let mut bq = VecDeque::from([root]);
            seen[root] = true;
            let mut tree_leaves: Vec<usize> = Vec::new();

            while let Some(u) = bq.pop_front() {
                let mut has_child = false;
                for &ei in &adj[u] {
                    let ed = &edges[ei];
                    let nxt = if ed.u == u { ed.v } else { ed.u };
                    if !seen[nxt] {
                        seen[nxt] = true;
                        has_child = true;
                        parent_edge[nxt] = Some(ei);
                        cum_fric[nxt] = cum_fric[u] + ed.friction_pa;
                        cum_len[nxt] = cum_len[u] + ed.len_m;
                        bq.push_back(nxt);
                    }
                }
                if !has_child && u != root {
                    tree_leaves.push(u);
                }
            }

            if tree_leaves.is_empty() {
                tree_leaves.push(root);
            }

            for leaf in tree_leaves {
                let mut path_ids = Vec::new();
                let mut cur = leaf;
                while let Some(ei) = parent_edge[cur] {
                    let ed = &edges[ei];
                    path_ids.push(ed.id);
                    cur = if ed.u == cur { ed.v } else { ed.u };
                }
                path_ids.reverse();
                if let Some(ei) = parent_edge[leaf] {
                    let ed = &edges[ei];
                    leaf_records.push((ed.id, ed.level, ed.dn_mm, cum_fric[leaf]));
                }
                if cum_fric[leaf] > best_fric_pa {
                    best_fric_pa = cum_fric[leaf];
                    best_len_m = cum_len[leaf];
                    best_path_ids = path_ids;
                }
            }
        }

        let friction_loss_pa = best_fric_pa.max(0.0);
        let fitting_loss_pa = friction_loss_pa * 0.35;
        let equipment_loss_pa = if sys == PipeSys::Sanitary { 0.0 } else { 35_000.0 };
        let total_drop_pa = (friction_loss_pa + fitting_loss_pa + equipment_loss_pa) * safety_factor;
        let total_drop_kpa = total_drop_pa * 0.001;
        let required_tdh_m = total_drop_pa / 9806.65;
        max_tdh_m = max_tdh_m.max(required_tdh_m);

        let recommended_valve = if sys == PipeSys::Sanitary {
            "NONE".to_string()
        } else if total_drop_kpa >= 40.0 {
            "PICV".to_string()
        } else if total_drop_kpa >= 15.0 {
            "BV".to_string()
        } else {
            "NONE".to_string()
        };

        let sys_label = pipe_sys_label(sys);
        let crit_branch_kpa = (friction_loss_pa + fitting_loss_pa) * 0.001;

        if sys != PipeSys::Sanitary {
            for (elem_id, level, dn_mm, leaf_fric_pa) in leaf_records {
                let leaf_kpa = (leaf_fric_pa * 1.35) * 0.001;
                let excess_kpa = (crit_branch_kpa - leaf_kpa).max(0.0);
                if excess_kpa >= 40.0 {
                    let setting_pct = (100.0 * (40.0 / excess_kpa.max(1.0))).clamp(20.0, 90.0);
                    balancing_valves.push(BalancingValveRec {
                        element_id: elem_id,
                        level,
                        sys,
                        sys_label: sys_label.clone(),
                        dn_mm,
                        excess_pressure_kpa: excess_kpa,
                        valve_type: "PICV".to_string(),
                        setting_pct,
                    });
                } else if excess_kpa >= 15.0 {
                    let setting_pct = (100.0 * (1.0 - excess_kpa / 55.0)).clamp(25.0, 95.0);
                    balancing_valves.push(BalancingValveRec {
                        element_id: elem_id,
                        level,
                        sys,
                        sys_label: sys_label.clone(),
                        dn_mm,
                        excess_pressure_kpa: excess_kpa,
                        valve_type: "BV".to_string(),
                        setting_pct,
                    });
                }
            }
        }

        index_runs.push(IndexRunSummary {
            sys,
            sys_label,
            path_ids: best_path_ids,
            total_length_m: best_len_m,
            friction_loss_pa,
            fitting_loss_pa,
            equipment_loss_pa,
            safety_factor,
            total_drop_kpa,
            required_tdh_m,
            recommended_valve,
        });
    }

    CriticalHydronicReport {
        index_runs,
        balancing_valves,
        max_tdh_m,
    }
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
    /// Supply voltage (V) for approximate voltage drop calculation.
    pub voltage_v: f32,
    /// Design load current (A).
    pub current_a: f32,
    /// Cable conductor resistance (ohm/km).
    pub resistance_ohm_km: f32,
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
            voltage_v: 380.0,
            current_a: 63.0,
            resistance_ohm_km: 1.15,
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
    pub voltage_drop_pct: f32,
    pub recommended_width_mm: f32,
    pub fill_status: CheckStatus,
    pub vdrop_status: CheckStatus,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct TrayReport {
    pub rows: Vec<TrayCalcRow>,
    pub total_length_m: f32,
    pub total_weight_kg: f32,
    pub warn_count: usize,
    pub over_count: usize,
    pub max_vdrop_pct: f32,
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
    let mut cumulative_len_m = 0.0f32;
    let v_base = cfg.voltage_v.max(1.0);

    for e in &proj.elements {
        if let Some(lvl) = cfg.level {
            if e.level != lvl {
                continue;
            }
        }
        let Kind::Tray { a, b, w, h, .. } = &e.kind else {
            continue;
        };
        let len_m = a.dist(*b) * 0.001;
        if len_m <= 1e-4 {
            continue;
        }
        cumulative_len_m += len_m;
        let tray_area = (w * h).max(1.0);
        let fill_pct = (cfg.cable_area_mm2 / tray_area) * 100.0;
        let fill_status = if fill_pct > 60.0 {
            CheckStatus::Over
        } else if fill_pct >= 40.0 {
            CheckStatus::Warn
        } else {
            CheckStatus::Ok
        };

        // 3-phase approximate voltage drop: sqrt(3) * I * R * L(km) / V * 100
        let dv_pct = (3.0f32.sqrt() * cfg.current_a * cfg.resistance_ohm_km * (cumulative_len_m * 0.001) / v_base) * 100.0;
        let vdrop_status = if dv_pct > 5.0 {
            CheckStatus::Over
        } else if dv_pct > 3.0 {
            CheckStatus::Warn
        } else {
            CheckStatus::Ok
        };

        let rec_w = recommend_tray_width(cfg.cable_area_mm2, *h, cfg.target_fill_pct);
        let total_w = cfg.cable_weight_kg_m * len_m;

        report.total_length_m += len_m;
        report.total_weight_kg += total_w;
        report.max_vdrop_pct = report.max_vdrop_pct.max(dv_pct);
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
            weight_kg_m: cfg.cable_weight_kg_m,
            total_weight_kg: total_w,
            voltage_drop_pct: dv_pct,
            recommended_width_mm: rec_w,
            fill_status,
            vdrop_status,
        });
    }
    report
}

// ---------------------------------------------------------------------------
// 3. Auto-Crossing Offset Generator
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct CrossingResult {
    pub resolved_count: usize,
    pub removed_ids: Vec<u64>,
    pub created_ids: Vec<u64>,
    pub details: Vec<String>,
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
        Kind::Tray { w, h, .. } => Some(Kind::Tray { a: na, b: nb, w: *w, h: *h, z: nz }),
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
    for (fixed_id, yield_id, ip, fixed_z0, fixed_z1) in pending {
        if handled_yields.contains(&yield_id) {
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

        let mut remove_set = BTreeSet::new();
        remove_set.insert(yield_id);
        proj.remove(&remove_set);

        let id1 = proj.add(y_elem.level, k1);
        let id2 = proj.add(y_elem.level, k2);
        let id3 = proj.add(y_elem.level, k3);

        if let Some(e2) = proj.get_mut(id2) {
            e2.note = format!("AUTO-CROSSING #{} (z={:.0}->{:.0})", fixed_id, yz, offset_z);
        }

        handled_yields.insert(yield_id);
        res.resolved_count += 1;
        res.removed_ids.push(yield_id);
        res.created_ids.extend([id1, id2, id3]);
        res.details.push(format!(
            "#{} vs #{} @ ({:.0}, {:.0}) -> z {:.0} -> {:.0}mm",
            fixed_id, yield_id, ip.x, ip.y, yz, offset_z
        ));
    }
    res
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
}

/// Create vertical riser shaft elements spanning `from_level..=to_level`.
pub fn create_vertical_riser(
    proj: &mut Project,
    kind: RiserKind,
    x_mm: f32,
    y_mm: f32,
    from_level: usize,
    to_level: usize,
) -> Vec<u64> {
    let mut created = vec![];
    let lo = from_level.min(to_level);
    let hi = from_level.max(to_level);
    let max_lvl = proj.levels.len().saturating_sub(1);
    let stub = 200.0;
    let a = p2(x_mm, y_mm);
    let b = p2(x_mm + stub, y_mm);

    for lvl in lo..=hi.min(max_lvl) {
        let lvl_h = proj.levels.get(lvl).map(|l| l.height).unwrap_or(3000.0);
        let z_mid = lvl_h * 0.5;
        let elem_kind = match kind {
            RiserKind::DuctSupply => Kind::Duct { a, b, w: 400.0, h: 300.0, z: z_mid, sys: DuctSys::Supply },
            RiserKind::DuctReturn => Kind::Duct { a, b, w: 400.0, h: 300.0, z: z_mid, sys: DuctSys::Return },
            RiserKind::DuctExhaust => Kind::Duct { a, b, w: 300.0, h: 250.0, z: z_mid, sys: DuctSys::Exhaust },
            RiserKind::Pipe(sys) => Kind::Pipe { a, b, dia: 100.0, z: z_mid, sys },
            RiserKind::Tray => Kind::Tray { a, b, w: 400.0, h: 100.0, z: z_mid },
        };
        let id = proj.add(lvl, elem_kind);
        if let Some(e) = proj.get_mut(id) {
            e.mark = format!("R-{}", id);
            e.note = format!("RISER L{}->L{} {}", lo + 1, hi + 1, kind.name());
        }
        created.push(id);
    }
    created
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

/// Detect all duct, pipe, and tray penetrations through walls on the same level.
pub fn detect_bwo_openings(proj: &Project, margin_mm: f32) -> Vec<BwoOpening> {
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
            let Some(ip) = seg_intersect(*wa, *wb, sa, sb) else {
                continue;
            };
            let label = if is_round {
                format!("{} DN{:.0}", tag, w_mm)
            } else {
                format!("{} {:.0}x{:.0}", tag, w_mm, h_mm)
            };
            out.push(BwoOpening {
                wall_id: wall.id,
                service_id: svc.id,
                level: wall.level,
                center: ip,
                z_mm,
                is_round,
                width_mm: w_mm,
                height_mm: h_mm,
                label,
            });
        }
    }
    out
}

/// Add text note markers in the project for detected BWO openings.
pub fn create_bwo_markers(proj: &mut Project, openings: &[BwoOpening]) -> Vec<u64> {
    let mut ids = vec![];
    for op in openings {
        let id = proj.add(
            op.level,
            Kind::Text {
                p: op.center,
                s: op.label.clone(),
                size: 2.5,
            },
        );
        if let Some(e) = proj.get_mut(id) {
            e.note = format!("BWO wall=#{} svc=#{}", op.wall_id, op.service_id);
        }
        ids.push(id);
    }
    ids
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
            st.status_msg = t("케이블 트레이 채움률 및 전압강하 검토 완료", "Cable tray analysis finished").to_string();
        }
    });

    if let Some(ref rep) = st.tray_report {
        ui.label(format!(
            "{}: {:.1}m | {}: {:.1} kg | Max dV: {:.2}% | {}: {} | {}: {}",
            t("총 길이", "Total len"),
            rep.total_length_m,
            t("총 중량", "Total weight"),
            rep.total_weight_kg,
            rep.max_vdrop_pct,
            t("주의(40%)", "Warn(40%)"),
            rep.warn_count,
            t("경고(60%)", "Over(60%)"),
            rep.over_count
        ));
        egui::ScrollArea::vertical().max_height(340.0).show(ui, |ui| {
            egui::Grid::new("mepeng_tray_grid").striped(true).show(ui, |ui| {
                ui.strong("ID");
                ui.strong(t("규격(WxH)", "Size(WxH)"));
                ui.strong(t("채움률(%)", "Fill(%)"));
                ui.strong(t("추천 폭(W)", "Rec W"));
                ui.strong(t("중량(kg)", "Weight(kg)"));
                ui.strong(t("전압강하(%)", "dV(%)"));
                ui.strong(t("상태", "Status"));
                ui.end_row();
                for r in &rep.rows {
                    ui.label(format!("#{}", r.id));
                    ui.label(format!("{:.0}x{:.0}", r.width_mm, r.height_mm));
                    ui.label(format!("{:.1}%", r.fill_pct));
                    ui.label(format!("{:.0}", r.recommended_width_mm));
                    ui.label(format!("{:.1}", r.total_weight_kg));
                    ui.label(format!("{:.2}%", r.voltage_drop_pct));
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
        if ui.button(t("간섭 자동 우회 실행", "Auto-Resolve Crossings")).clicked() {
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
            let ids = create_vertical_riser(proj, st.riser_kind, st.riser_x, st.riser_y, st.riser_from, st.riser_to);
            st.status_msg = format!("{} {} {}", t("입상 생성:", "Created riser:"), ids.len(), t("개층", "levels"));
        }
    });

    ui.separator();
    ui.horizontal(|ui| {
        ui.label(t("관통 여유(mm):", "BWO Margin(mm):"));
        ui.add(egui::DragValue::new(&mut st.bwo_margin_mm).speed(5.0).range(0.0..=200.0));
        if ui.button(t("벽 관통(BWO) 검출", "Detect BWO")).clicked() {
            st.last_bwo = detect_bwo_openings(proj, st.bwo_margin_mm);
            st.status_msg = format!("{} {} {}", t("관통 검출:", "Detected BWO:"), st.last_bwo.len(), t("건", "openings"));
        }
        if !st.last_bwo.is_empty() && ui.button(t("마커 주석 생성", "Place Markers")).clicked() {
            let ids = create_bwo_markers(proj, &st.last_bwo);
            st.status_msg = format!("{} {} {}", t("주석 생성:", "Created markers:"), ids.len(), t("건", "notes"));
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
                    "L{} {} @ ({:.0}, {:.0}, z={:.0}) wall=#{} svc=#{}",
                    op.level + 1,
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
        assert!(proj.get(pipe_id).is_none(), "original pipe should be split");
        assert_eq!(res.created_ids.len(), 3, "pipe split into 3 segments");

        // Verify middle bridge segment is vertically separated from duct z=2800 (2650..2950).
        let mid = proj.get(res.created_ids[1]).expect("bridge segment missing");
        if let Kind::Pipe { z, .. } = mid.kind {
            assert!((z - 2800.0).abs() > 200.0, "bridge z={z} should clear duct");
        } else {
            panic!("expected Pipe segment");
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

        let cfg = HydronicConfig::default();
        let rep = analyze_critical_index_runs(&proj, &cfg);
        assert_eq!(rep.index_runs.len(), 1);
        let run = &rep.index_runs[0];
        assert!(run.required_tdh_m > 0.0, "expected positive TDH");
        assert!(rep.max_tdh_m >= run.required_tdh_m);
        let bv = rep
            .balancing_valves
            .iter()
            .find(|v| v.element_id == short_branch)
            .expect("expected balancing valve rec on short branch");
        assert!(
            bv.valve_type == "BV" || bv.valve_type == "PICV",
            "unexpected valve type: {}",
            bv.valve_type
        );
    }
}
