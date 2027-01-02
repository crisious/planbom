//! 4C W4b: fire / emergency lighting is lighting, so its voltage-drop limit is the
//! lighting one (low-voltage supply 3 %, high-voltage 6 %, plus the length allowance),
//! not the 5 % / 8 % of other loads. Demand factor 1.00, a circuit of its own and
//! `누전경보 대체 검토` stay. Fire loads that are not lights keep 5 % / 8 %.
use super::branch_drop_pct;
use crate::kecpanel::*;
use crate::model::{p2, EquipType, Kind, Project};

const LV: KecSupplyMode = KecSupplyMode::LowVoltage;
const HV: KecSupplyMode = KecSupplyMode::HighVoltageSubstation;
const FIRE: KecLoadCategory = KecLoadCategory::FireEmergency;

fn close(got: f64, want: f64, tol: f64, what: &str) {
    assert!((got - want).abs() <= tol, "{what}: got {got:.6}, want {want:.6} +- {tol}");
}

#[test]
fn w4b_limits_by_what_the_circuit_feeds() {
    assert!(uses_lighting_limit(KecLoadCategory::Lighting, false));
    assert!(uses_lighting_limit(FIRE, true));
    assert!(!uses_lighting_limit(FIRE, false));
    assert!(!uses_lighting_limit(KecLoadCategory::HvacMotor, false));
    for (supply, lit, other) in [(LV, 3.0, 5.0), (HV, 6.0, 8.0)] {
        close(circuit_drop_limit_pct(supply, uses_lighting_limit(FIRE, true), 50.0), lit, 1e-12, "fire lighting");
        close(circuit_drop_limit_pct(supply, uses_lighting_limit(FIRE, false), 50.0), other, 1e-12, "fire other");
        // length allowance as for lighting: 0.005 %/m above 100 m, at most 0.5 %
        close(circuit_drop_limit_pct(supply, true, 120.0), lit + 0.10, 1e-12, "120 m");
        close(circuit_drop_limit_pct(supply, true, 260.0), lit + 0.50, 1e-12, "capped");
        // the category-only form is unchanged
        close(drop_limit_pct(supply, FIRE, 50.0), other, 1e-12, "drop_limit_pct");
        close(drop_limit_pct(supply, KecLoadCategory::Lighting, 50.0), lit, 1e-12, "lighting");
    }
}

/// One 14.0 A single-phase branch on 2.5 mm2 alone, no feeder current: the branch
/// drop is the total. Lengths put it just under and just over each limit.
fn one_branch(supply: KecSupplyMode, feeds_lights: bool, length_m: f64) -> bool {
    let cand = ampacity_candidates(15, LoadedConductors::Two, 40.0, 1, BreakerUse::Industrial).unwrap();
    assert_eq!(cand[0].mm2, 2.5);
    let spec = CableSelectSpec {
        supply,
        phase_demand_a: [0.0; 3],
        feeder_length_m: 0.0,
        incomer_length_m: 0.0,
        incomer_drop_pct: 0.0,
        feeder_candidates: ampacity_candidates(15, LoadedConductors::Three, 40.0, 1, BreakerUse::Industrial).unwrap(),
        branches: vec![BranchCableSpec { category: FIRE, feeds_lights, ib_a: 14.0, voltage_v: 220.0, three_phase: false, length_m, candidates: vec![cand[0]] }],
    };
    select_panel_cables(&spec).ok
}

#[test]
fn w4b_fire_lighting_boundaries() {
    let per_m = branch_drop_pct(14.0, 1.0, 2.5, 220.0, false);
    for (supply, lit, other) in [(LV, 3.0, 5.0), (HV, 6.0, 8.0)] {
        let at = |pct: f64| pct / per_m; // length giving that drop (all below 100 m)
        assert!(at(other) < 100.0);
        // fire lighting: passes at its limit, fails just above
        assert!(one_branch(supply, true, at(lit) * (1.0 - 1e-6)), "{supply:?} at 3/6 %");
        assert!(!one_branch(supply, true, at(lit) * (1.0 + 1e-4)), "{supply:?} over 3/6 %");
        // between the two limits: fire lighting fails, the other fire load passes
        let mid = at((lit + other) / 2.0);
        assert!(!one_branch(supply, true, mid), "{supply:?} fire lighting mid");
        assert!(one_branch(supply, false, mid), "{supply:?} fire other mid");
        // the other fire load keeps 5 / 8 %
        assert!(one_branch(supply, false, at(other) * (1.0 - 1e-6)));
        assert!(!one_branch(supply, false, at(other) * (1.0 + 1e-4)));
    }
}

/// size_panel: the same circuit as fire lighting gets a thicker cable than as another
/// fire load when 2.5 mm2 is between 3 % and 5 %.
#[test]
fn w4b_size_panel_fire_lighting_upsizes() {
    let per_m = branch_drop_pct(11.78, 1.0, 2.5, 220.0, false);
    let len = 4.0 / per_m;
    let mk = |feeds_lights: bool| PanelSpec {
        supply: LV,
        feeder_length_m: 0.0,
        incomer_length_m: 0.0,
        incomer_drop_pct: 0.0,
        ambient_c: 30.0,
        breaker_use: BreakerUse::Industrial,
        phase_start: 0,
        feeder_tray_cables_incl_self: 1,
        circuits: vec![CircuitSpec { name: "F".into(), category: FIRE, power_w: 11.78 * 220.0 * 0.95, voltage_v: 220.0, pf: 0.95, three_phase: false, demand_factor: 1.0, length_m: len, tray_circuits_incl_self: 1, feeds_lights }],
    };
    let lit = size_panel(&mk(true)).unwrap();
    let oth = size_panel(&mk(false)).unwrap();
    let (bl, bo) = (&lit.branches[0], &oth.branches[0]);
    close(bl.limit_pct, 3.0, 1e-12, "lighting limit");
    close(bo.limit_pct, 5.0, 1e-12, "other limit");
    assert!(bl.ok && bo.ok);
    assert!(bl.total_drop_pct.unwrap() <= 3.0 + 1e-9);
    assert!(bl.cable.unwrap().total_mm2() > bo.cable.unwrap().total_mm2(), "{:?} vs {:?}", bl.cable, bo.cable);
    assert_eq!(bl.leakage, LeakageProtection::AlarmReview);
}

/// Whole project: the fire lighting row reads 3 % (6 % under hv) with demand 1.00, its
/// own circuit and `누전경보 대체 검토`; the fire pump keeps 5 % (8 %).
#[test]
fn w4b_project_rows() {
    let mut p = Project::blank();
    p.add(0, Kind::Panel { p: p2(0.0, 0.0), w: 800.0, d: 300.0, h: 1800.0, rot: 0.0, name: "EP-1".into() });
    p.add(0, Kind::Equip { p: p2(1_000.0, 2_000.0), w: 1000.0, d: 1000.0, h: 1600.0, rot: 0.0, et: EquipType::Pump, name: "소화펌프".into() });
    p.add(0, Kind::Light { p: p2(1_000.0, 3_000.0), w: 600.0, d: 600.0, z: 2700.0, rot: 0.0 });
    p.elements.last_mut().unwrap().mark = "FIRE".into();
    p.add(0, Kind::Light { p: p2(2_000.0, 3_000.0), w: 600.0, d: 600.0, z: 2700.0, rot: 0.0 });
    for (mode, lit, other) in [(None, 3.0, 5.0), (Some(HV), 6.0, 8.0)] {
        let r = evaluate_kec_project(&p, mode);
        let row = |n: &str| r.panels.iter().flat_map(|x| &x.branches).find(|b| b.circuit_name == n).unwrap_or_else(|| panic!("{n}"));
        let fl = row("Fire Lighting 1EA");
        assert_eq!((fl.category, fl.demand_factor), (FIRE, 1.0));
        close(fl.selection.allowed_drop_pct as f64, lit, 1e-6, "fire lighting row");
        assert!(fl.selection.notes.iter().any(|n| n == LEAKAGE_ALARM_REVIEW));
        close(row("Lighting 1EA").selection.allowed_drop_pct as f64, lit, 1e-6, "lighting row");
        close(row("소화펌프").selection.allowed_drop_pct as f64, other, 1e-6, "fire pump row");
    }
}
