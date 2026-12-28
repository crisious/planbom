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
/// Default fire pump discharge pressure when caller passes <= 0.0 (MPa).
const DEFAULT_FIRE_SOURCE_MPA: f32 = 0.45;
/// Local fitting equivalent-length allowance factor (20%).
const EQUIV_LENGTH_FACTOR: f32 = 1.20;
/// Hydrostatic head conversion factor (MPa per metre of water column).
const MPA_PER_M_WATER: f32 = 0.009_806_65;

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
    pub pass: bool,
}

/// Verify NFPC 103 hydraulic performance for a single sprinkler branch run
/// using Hazen-Williams (`C = 120.0`) friction loss.
pub fn verify_nfpc103_sprinkler(
    flow_lpm: f32,
    inner_d_mm: f32,
    length_m: f32,
    source_mpa: f32,
) -> SprinklerCheck {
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
    let pass = q >= MIN_HEAD_FLOW_LPM
        && end_pressure_mpa >= MIN_HEAD_PRESSURE_MPA
        && end_flow_lpm >= MIN_HEAD_FLOW_LPM;

    SprinklerCheck {
        end_pressure_mpa,
        end_flow_lpm,
        friction_loss_mpa,
        static_elevation_mpa: 0.0,
        required_source_mpa,
        pass,
    }
}

/// Maximum allowed sprinkler heads for a given nominal diameter (DN, mm)
/// under the NFPC 103 prescriptive pipe schedule.
pub fn nfpc103_max_heads_for_dn(dn_mm: f32) -> usize {
    if dn_mm >= 150.0 {
        200
    } else if dn_mm >= 125.0 {
        120
    } else if dn_mm >= 100.0 {
        80
    } else if dn_mm >= 80.0 {
        40
    } else if dn_mm >= 65.0 {
        20
    } else if dn_mm >= 50.0 {
        10
    } else if dn_mm >= 40.0 {
        5
    } else if dn_mm >= 32.0 {
        3
    } else if dn_mm >= 25.0 {
        2
    } else {
        0
    }
}

/// Minimum recommended nominal diameter (DN, mm) for the given number of heads
/// under the NFPC 103 prescriptive pipe schedule.
pub fn nfpc103_recommended_dn_for_heads(head_count: usize) -> f32 {
    if head_count <= 2 {
        25.0
    } else if head_count <= 3 {
        32.0
    } else if head_count <= 5 {
        40.0
    } else if head_count <= 10 {
        50.0
    } else if head_count <= 20 {
        65.0
    } else if head_count <= 40 {
        80.0
    } else if head_count <= 80 {
        100.0
    } else if head_count <= 120 {
        125.0
    } else {
        150.0
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PipeScheduleViolation {
    pub element_id: u64,
    pub level: usize,
    pub current_dn_mm: f32,
    pub downstream_heads: usize,
    pub recommended_dn_mm: f32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProjectNfpc103Report {
    pub total_sprinklers: usize,
    pub design_simultaneous_heads: usize,
    pub source_supply_mpa: f32,
    pub critical_head_id: Option<u64>,
    pub critical_path_length_m: f32,
    pub critical_check: SprinklerCheck,
    pub schedule_violations: Vec<PipeScheduleViolation>,
    pub all_pass: bool,
}

/// Evaluate NFPC 103 sprinkler hydraulics and prescriptive pipe schedule
/// across the whole project.
pub fn evaluate_project_nfpc103(proj: &Project, source_mpa: f32) -> ProjectNfpc103Report {
    let supply_mpa = if source_mpa <= 0.0 {
        DEFAULT_FIRE_SOURCE_MPA
    } else {
        source_mpa
    };

    struct HeadInfo {
        id: u64,
        level: usize,
        x_m: f32,
        y_m: f32,
        z_m: f32,
    }

    struct FirePipeInfo {
        id: u64,
        level: usize,
        ax_m: f32,
        ay_m: f32,
        bx_m: f32,
        by_m: f32,
        z_m: f32,
        dn_mm: f32,
    }

    let mut heads: Vec<HeadInfo> = Vec::new();
    let mut fire_pipes: Vec<FirePipeInfo> = Vec::new();

    for e in &proj.elements {
        let lvl_elev_m = proj.levels.get(e.level).map(|l| l.elev * 0.001).unwrap_or(0.0);
        match &e.kind {
            Kind::Sprinkler { p, z } => {
                heads.push(HeadInfo {
                    id: e.id,
                    level: e.level,
                    x_m: p.x * 0.001,
                    y_m: p.y * 0.001,
                    z_m: lvl_elev_m + z * 0.001,
                });
            }
            Kind::Pipe { a, b, dia, z, sys } if *sys == PipeSys::Fire => {
                fire_pipes.push(FirePipeInfo {
                    id: e.id,
                    level: e.level,
                    ax_m: a.x * 0.001,
                    ay_m: a.y * 0.001,
                    bx_m: b.x * 0.001,
                    by_m: b.y * 0.001,
                    z_m: lvl_elev_m + z * 0.001,
                    dn_mm: *dia,
                });
            }
            _ => {}
        }
    }

    let total_sprinklers = heads.len();
    let design_simultaneous_heads = total_sprinklers.min(10);

    if total_sprinklers == 0 {
        let empty_check = verify_nfpc103_sprinkler(0.0, 25.0, 0.0, supply_mpa);
        return ProjectNfpc103Report {
            total_sprinklers: 0,
            design_simultaneous_heads: 0,
            source_supply_mpa: supply_mpa,
            critical_head_id: None,
            critical_path_length_m: 0.0,
            critical_check: empty_check,
            schedule_violations: Vec::new(),
            all_pass: true,
        };
    }

    // Choose fire source anchor: lowest-elevation largest-DN pipe endpoint, else origin.
    let (src_x, src_y, src_z) = fire_pipes
        .iter()
        .min_by(|a, b| {
            a.z_m
                .total_cmp(&b.z_m)
                .then_with(|| b.dn_mm.total_cmp(&a.dn_mm))
        })
        .map(|p| (p.ax_m, p.ay_m, p.z_m))
        .unwrap_or((0.0, 0.0, 0.0));

    // Find most remote (critical) sprinkler head by Manhattan + vertical distance.
    let mut crit_id = heads[0].id;
    let mut crit_dist_m = -1.0_f32;
    let mut crit_dz_m = 0.0_f32;
    for h in &heads {
        let dx = (h.x_m - src_x).abs();
        let dy = (h.y_m - src_y).abs();
        let dz = (h.z_m - src_z).max(0.0);
        let d = dx + dy + dz;
        if d > crit_dist_m {
            crit_dist_m = d;
            crit_dz_m = dz;
            crit_id = h.id;
        }
    }

    let equiv_len_m = crit_dist_m.max(0.0) * EQUIV_LENGTH_FACTOR;
    let static_elev_mpa = crit_dz_m * MPA_PER_M_WATER;

    // Representative pipe diameter for the critical branch run.
    let rep_dn_mm = if !fire_pipes.is_empty() {
        let sum_dn: f32 = fire_pipes.iter().map(|p| p.dn_mm.max(15.0)).sum();
        (sum_dn / fire_pipes.len() as f32).max(25.0)
    } else {
        32.0
    };

    let effective_source_mpa = (supply_mpa - static_elev_mpa).max(0.0);
    let mut critical_check = verify_nfpc103_sprinkler(
        MIN_HEAD_FLOW_LPM,
        rep_dn_mm,
        equiv_len_m,
        effective_source_mpa,
    );
    critical_check.static_elevation_mpa = static_elev_mpa;
    critical_check.required_source_mpa =
        MIN_HEAD_PRESSURE_MPA + critical_check.friction_loss_mpa + static_elev_mpa;

    // Check prescriptive pipe schedule violations on fire pipes per level.
    let mut schedule_violations = Vec::new();
    for p in &fire_pipes {
        let level_heads = heads.iter().filter(|h| h.level == p.level).count();
        if level_heads == 0 {
            continue;
        }
        let max_allowed = nfpc103_max_heads_for_dn(p.dn_mm);
        // Conservative check: count heads on the same level whose distance from the
        // pipe midpoint is closer to its downstream end.
        let da = (p.ax_m - src_x).abs() + (p.ay_m - src_y).abs();
        let db = (p.bx_m - src_x).abs() + (p.by_m - src_y).abs();
        let ref_d = da.min(db);
        let downstream = heads
            .iter()
            .filter(|h| {
                h.level == p.level
                    && ((h.x_m - src_x).abs() + (h.y_m - src_y).abs()) >= ref_d - 0.5
            })
            .count();
        if downstream > max_allowed {
            schedule_violations.push(PipeScheduleViolation {
                element_id: p.id,
                level: p.level,
                current_dn_mm: p.dn_mm,
                downstream_heads: downstream,
                recommended_dn_mm: nfpc103_recommended_dn_for_heads(downstream),
            });
        }
    }

    let all_pass = critical_check.pass && schedule_violations.is_empty();

    ProjectNfpc103Report {
        total_sprinklers,
        design_simultaneous_heads,
        source_supply_mpa: supply_mpa,
        critical_head_id: Some(crit_id),
        critical_path_length_m: equiv_len_m,
        critical_check,
        schedule_violations,
        all_pass,
    }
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
        SanitaryFixtureKind::WaterClosetFlushValve => (10.0, 6.0),
        SanitaryFixtureKind::WaterClosetTank => (5.0, 4.0),
        SanitaryFixtureKind::UrinalFlushValve => (5.0, 4.0),
        SanitaryFixtureKind::Lavatory => (2.0, 1.0),
        SanitaryFixtureKind::KitchenSink => (3.0, 2.0),
        SanitaryFixtureKind::Shower => (4.0, 2.0),
    }
}

/// Convert Hunter fixture units (`FU`) to simultaneous design flow (`LPM`).
/// Continuous and strictly monotonically increasing for `fu > 0.0`.
pub fn hunter_fu_to_lpm(fu: f32, flush_valve_dominant: bool) -> f32 {
    if fu <= 0.0 {
        return 0.0;
    }
    let q_at = |x: f32| -> f32 {
        if flush_valve_dominant {
            35.0 + 13.5 * x.powf(0.45)
        } else {
            14.2 * x.powf(0.47)
        }
    };
    if fu >= 10.0 {
        q_at(fu)
    } else {
        // Linear interpolation from (0, 0) to (10, q_at(10)) for continuity.
        q_at(10.0) * (fu / 10.0)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SanitarySizingSummary {
    pub total_supply_fu: f32,
    pub simultaneous_flow_lpm: f32,
    pub recommended_main_supply_dn_mm: f32,
    pub total_drain_dfu: f32,
    pub recommended_drain_stack_dn_mm: f32,
    pub recommended_vent_dn_mm: f32,
    pub min_horizontal_slope: String,
}

fn recommend_supply_dn_from_lpm(lpm: f32) -> f32 {
    // Target velocity ~1.5 m/s for domestic water supply mains.
    const STD_DNS: [f32; 11] = [
        15.0, 20.0, 25.0, 32.0, 40.0, 50.0, 65.0, 80.0, 100.0, 125.0, 150.0,
    ];
    let q_m3s = (lpm.max(0.0)) / 60_000.0;
    for dn in STD_DNS {
        let d_m = dn * 0.001;
        let area = std::f32::consts::PI * d_m * d_m * 0.25;
        if q_m3s / area <= 1.5 {
            return dn;
        }
    }
    150.0
}

fn recommend_drain_stack_dn(dfu: f32) -> f32 {
    if dfu <= 10.0 {
        50.0
    } else if dfu <= 24.0 {
        65.0
    } else if dfu <= 48.0 {
        80.0
    } else if dfu <= 240.0 {
        100.0
    } else if dfu <= 540.0 {
        125.0
    } else {
        150.0
    }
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
pub fn size_sanitary_from_units(
    supply_fu: f32,
    drain_dfu: f32,
    flush_valve_dominant: bool,
) -> SanitarySizingSummary {
    let total_supply_fu = supply_fu.max(0.0);
    let total_drain_dfu = drain_dfu.max(0.0);
    let simultaneous_flow_lpm = hunter_fu_to_lpm(total_supply_fu, flush_valve_dominant);
    let recommended_main_supply_dn_mm = recommend_supply_dn_from_lpm(simultaneous_flow_lpm);
    let recommended_drain_stack_dn_mm = recommend_drain_stack_dn(total_drain_dfu);
    let recommended_vent_dn_mm = recommend_vent_dn(recommended_drain_stack_dn_mm);
    let min_horizontal_slope = if recommended_drain_stack_dn_mm <= 75.0 {
        "1/50".to_string()
    } else {
        "1/100".to_string()
    };

    SanitarySizingSummary {
        total_supply_fu,
        simultaneous_flow_lpm,
        recommended_main_supply_dn_mm,
        total_drain_dfu,
        recommended_drain_stack_dn_mm,
        recommended_vent_dn_mm,
        min_horizontal_slope,
    }
}

/// Estimate project-level sanitary supply FU and drain DFU from rooms and
/// domestic/sanitary pipes, then return the recommended sizing summary.
pub fn evaluate_project_sanitary_units(proj: &Project) -> SanitarySizingSummary {
    let mut total_fu = 0.0_f32;
    let mut total_dfu = 0.0_f32;
    let mut flush_valve_dominant = false;

    for e in &proj.elements {
        if let Kind::Room { a, b, name, .. } = &e.kind {
            let area_m2 = ((b.x - a.x).abs() * (b.y - a.y).abs()) * 1e-6;
            let lower = name.to_lowercase();
            let is_restroom = lower.contains("restroom")
                || lower.contains("toilet")
                || lower.contains("wc")
                || lower.contains("bath")
                || name.contains("화장실")
                || name.contains("욕실")
                || name.contains("위생");
            let is_kitchen = lower.contains("kitchen")
                || lower.contains("pantry")
                || name.contains("주방")
                || name.contains("싱크")
                || name.contains("탕비");

            if is_restroom {
                let groups = (area_m2 / 12.0).ceil().max(1.0);
                let (wc_fu, wc_dfu) = fixture_fu_dfu(SanitaryFixtureKind::WaterClosetFlushValve);
                let (ur_fu, ur_dfu) = fixture_fu_dfu(SanitaryFixtureKind::UrinalFlushValve);
                let (lv_fu, lv_dfu) = fixture_fu_dfu(SanitaryFixtureKind::Lavatory);
                total_fu += groups * (wc_fu + ur_fu + lv_fu);
                total_dfu += groups * (wc_dfu + ur_dfu + lv_dfu);
                flush_valve_dominant = true;
            } else if is_kitchen {
                let sinks = (area_m2 / 15.0).ceil().max(1.0);
                let (sk_fu, sk_dfu) = fixture_fu_dfu(SanitaryFixtureKind::KitchenSink);
                total_fu += sinks * sk_fu;
                total_dfu += sinks * sk_dfu;
            }
        }
    }

    // Fallback when no restroom/kitchen rooms are tagged: estimate from domestic pipes.
    if total_fu <= 0.0 && total_dfu <= 0.0 {
        let mut domestic_pipe_len_m = 0.0_f32;
        for e in &proj.elements {
            if let Kind::Pipe { a, b, sys, .. } = &e.kind {
                if matches!(
                    sys,
                    PipeSys::ColdWater | PipeSys::HotWater | PipeSys::Sanitary
                ) {
                    domestic_pipe_len_m += a.dist(*b) * 0.001;
                }
            }
        }
        if domestic_pipe_len_m > 0.0 {
            let est_sets = (domestic_pipe_len_m / 10.0).ceil().max(1.0);
            let (wc_fu, wc_dfu) = fixture_fu_dfu(SanitaryFixtureKind::WaterClosetTank);
            let (lv_fu, lv_dfu) = fixture_fu_dfu(SanitaryFixtureKind::Lavatory);
            total_fu = est_sets * (wc_fu + lv_fu);
            total_dfu = est_sets * (wc_dfu + lv_dfu);
        }
    }

    size_sanitary_from_units(total_fu, total_dfu, flush_valve_dominant)
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{p2, Project};

    #[test]
    fn verify_nfpc103_sprinkler_pass_and_fail() {
        let ok = verify_nfpc103_sprinkler(80.0, 32.0, 10.0, 0.45);
        assert!(ok.pass, "expected pass at 0.45 MPa, got {:?}", ok);
        assert!(ok.end_pressure_mpa >= 0.1);
        assert!(ok.end_flow_lpm >= 80.0);

        let low = verify_nfpc103_sprinkler(80.0, 32.0, 10.0, 0.08);
        assert!(!low.pass, "expected fail at 0.08 MPa, got {:?}", low);
        assert!(low.end_pressure_mpa < 0.1);
    }

    #[test]
    fn nfpc103_pipe_schedule_bounds() {
        assert_eq!(nfpc103_max_heads_for_dn(25.0), 2);
        assert_eq!(nfpc103_max_heads_for_dn(32.0), 3);
        assert_eq!(nfpc103_max_heads_for_dn(40.0), 5);
        assert_eq!(nfpc103_max_heads_for_dn(50.0), 10);
        assert_eq!(nfpc103_max_heads_for_dn(65.0), 20);
        assert_eq!(nfpc103_max_heads_for_dn(80.0), 40);
        assert_eq!(nfpc103_max_heads_for_dn(100.0), 80);
        assert_eq!(nfpc103_max_heads_for_dn(125.0), 120);
        assert_eq!(nfpc103_max_heads_for_dn(150.0), 200);
        assert_eq!(nfpc103_max_heads_for_dn(200.0), 200);

        assert_eq!(nfpc103_recommended_dn_for_heads(2), 25.0);
        assert_eq!(nfpc103_recommended_dn_for_heads(3), 32.0);
        assert_eq!(nfpc103_recommended_dn_for_heads(10), 50.0);
        assert_eq!(nfpc103_recommended_dn_for_heads(80), 100.0);
        assert_eq!(nfpc103_recommended_dn_for_heads(150), 150.0);
    }

    #[test]
    fn hunter_fu_monotonic_and_valve_vs_tank() {
        assert_eq!(hunter_fu_to_lpm(0.0, false), 0.0);
        assert_eq!(hunter_fu_to_lpm(-5.0, true), 0.0);

        let mut prev_tank = 0.0;
        let mut prev_fv = 0.0;
        for fu in [1.0, 5.0, 10.0, 25.0, 50.0, 100.0] {
            let qt = hunter_fu_to_lpm(fu, false);
            let qf = hunter_fu_to_lpm(fu, true);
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
        assert!(small.simultaneous_flow_lpm > 0.0);
        assert!(small.recommended_main_supply_dn_mm >= 15.0);
        assert!(small.recommended_drain_stack_dn_mm >= 50.0);
        assert!(small.recommended_vent_dn_mm >= 32.0);
        assert_eq!(small.min_horizontal_slope, "1/50");

        let large = size_sanitary_from_units(120.0, 80.0, true);
        assert!(large.simultaneous_flow_lpm > small.simultaneous_flow_lpm);
        assert!(large.recommended_main_supply_dn_mm > small.recommended_main_supply_dn_mm);
        assert!(large.recommended_drain_stack_dn_mm > small.recommended_drain_stack_dn_mm);
        assert_eq!(large.min_horizontal_slope, "1/100");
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
        let rep = evaluate_project_nfpc103(&proj, 0.0);
        assert_eq!(rep.total_sprinklers, 1);
        assert_eq!(rep.source_supply_mpa, 0.45);
        assert!(rep.critical_head_id.is_some());
        assert!(rep.critical_check.pass);
    }
}
