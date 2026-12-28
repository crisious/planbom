//! KEC 232.3.9 panelboard load calculation, breaker/cable sizing, and CSV schedule export.
//!
//! Pure Rust implementation with no external C/PDF crates or `std::fs` calls,
//! suitable for both desktop and `wasm32` targets.

use crate::model::{Element, EquipType, Kind, Project};
use std::collections::BTreeMap;
use std::fmt::Write as _;

/// Electrical supply mode determining KEC 232.3.9 voltage-drop limits.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum KecSupplyMode {
    LowVoltage,
    HighVoltageSubstation,
}

/// Load category used for demand factors, voltage-drop limits, and ELCB selection.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum KecLoadCategory {
    Lighting,
    PowerOutlet,
    HvacMotor,
    FireEmergency,
}

impl KecLoadCategory {
    /// Default KEC demand factor for this load category.
    pub fn demand_factor(self) -> f32 {
        match self {
            KecLoadCategory::Lighting => 0.70,
            KecLoadCategory::PowerOutlet => 0.50,
            KecLoadCategory::HvacMotor => 0.80,
            KecLoadCategory::FireEmergency => 1.00,
        }
    }

    pub fn code(self) -> &'static str {
        match self {
            KecLoadCategory::Lighting => "LTG",
            KecLoadCategory::PowerOutlet => "PWR",
            KecLoadCategory::HvacMotor => "HVAC",
            KecLoadCategory::FireEmergency => "FIRE",
        }
    }
}

/// Selected breaker and CV cable sizing result for a feeder or branch circuit.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct BreakerSelection {
    pub design_current_a: f32,
    pub at_a: u16,
    pub af_a: u16,
    pub breaker_kind: String,
    pub elcb_sensitivity_ma: Option<u16>,
    pub short_circuit_ka: u16,
    pub cable_mm2: f32,
    pub allowable_iz_a: f32,
    pub voltage_drop_pct: f32,
    pub allowed_drop_pct: f32,
    pub protection_coord_ok: bool,
    pub kec_ok: bool,
}

/// One branch circuit row inside a panelboard schedule.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct KecBranchRow {
    pub circuit_no: usize,
    pub category: KecLoadCategory,
    pub circuit_name: String,
    pub connected_w: f32,
    pub demand_factor: f32,
    pub demand_w: f32,
    pub voltage_v: f32,
    pub three_phase: bool,
    pub pf: f32,
    pub length_m: f32,
    pub selection: BreakerSelection,
}

/// Aggregated panelboard schedule including feeder voltage drop and main breaker.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct KecPanelSchedule {
    pub panel_id: u64,
    pub panel_tag: String,
    pub level: usize,
    pub level_name: String,
    pub total_connected_kw: f32,
    pub total_demand_kw: f32,
    pub feeder_length_m: f32,
    pub feeder_drop_pct: f32,
    pub max_total_drop_pct: f32,
    pub main_breaker: BreakerSelection,
    pub branches: Vec<KecBranchRow>,
    pub all_kec_ok: bool,
}

/// Project-wide KEC panelboard load calculation report.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct KecProjectReport {
    pub supply_mode: KecSupplyMode,
    pub panels: Vec<KecPanelSchedule>,
    pub total_connected_kw: f32,
    pub total_demand_kw: f32,
    pub violation_count: usize,
    pub all_kec_ok: bool,
}

/// Standard CV cable table (30C basis): (cable_mm2, allowable_iz_a, max_at_a, standard_af_a).
const CV_CABLE_TABLE: &[(f32, f32, u16, u16)] = &[
    (2.5, 21.0, 20, 50),
    (4.0, 28.0, 25, 50),
    (6.0, 36.0, 30, 50),
    (10.0, 50.0, 40, 50),
    (16.0, 68.0, 60, 100),
    (25.0, 89.0, 75, 100),
    (35.0, 110.0, 100, 100),
    (50.0, 134.0, 125, 225),
    (70.0, 171.0, 150, 225),
    (95.0, 207.0, 200, 225),
    (120.0, 239.0, 225, 250),
];

fn allowed_voltage_drop_pct(supply: KecSupplyMode, category: KecLoadCategory, length_m: f32) -> f32 {
    let base = match (supply, category) {
        (KecSupplyMode::LowVoltage, KecLoadCategory::Lighting) => 3.0,
        (KecSupplyMode::LowVoltage, _) => 5.0,
        (KecSupplyMode::HighVoltageSubstation, KecLoadCategory::Lighting) => 6.0,
        (KecSupplyMode::HighVoltageSubstation, _) => 8.0,
    };
    let bonus = if length_m > 100.0 {
        ((length_m - 100.0) * 0.005).min(0.5)
    } else {
        0.0
    };
    base + bonus
}

fn calc_branch_drop_pct(current_a: f32, length_m: f32, cable_mm2: f32, voltage_v: f32, three_phase: bool) -> f32 {
    if voltage_v <= 0.0 || cable_mm2 <= 0.0 || length_m <= 0.0 || current_a <= 0.0 {
        return 0.0;
    }
    let k = if three_phase { 30.8 } else { 35.6 };
    let e = k * length_m * current_a / (1000.0 * cable_mm2);
    (e / voltage_v) * 100.0
}

/// Low-voltage helper for selecting a breaker and CV cable per KEC 232.3.9.
pub fn select_kec_breaker(
    power_w: f32,
    voltage_v: f32,
    pf: f32,
    length_m: f32,
    three_phase: bool,
    is_lighting: bool,
) -> BreakerSelection {
    let category = if is_lighting {
        KecLoadCategory::Lighting
    } else if three_phase {
        KecLoadCategory::HvacMotor
    } else {
        KecLoadCategory::PowerOutlet
    };
    select_kec_breaker_with_supply(
        power_w,
        voltage_v,
        pf,
        length_m,
        three_phase,
        category,
        KecSupplyMode::LowVoltage,
        0.0,
    )
}

/// Select a breaker (`MCCB`/`ELCB`) and CV cable satisfying both protection coordination
/// (`I_b <= I_n <= I_z`) and KEC 232.3.9 cumulative voltage-drop limits.
#[allow(clippy::too_many_arguments)]
pub fn select_kec_breaker_with_supply(
    power_w: f32,
    voltage_v: f32,
    pf: f32,
    length_m: f32,
    three_phase: bool,
    category: KecLoadCategory,
    supply: KecSupplyMode,
    upstream_feeder_drop_pct: f32,
) -> BreakerSelection {
    let p_w = power_w.max(0.0);
    let v = voltage_v.max(1.0);
    let pf_clamped = pf.clamp(0.1, 1.0);
    let len_m = length_m.max(0.0);
    let upstream = upstream_feeder_drop_pct.max(0.0);

    let design_current_a = if three_phase {
        p_w / (3.0_f32.sqrt() * v * pf_clamped)
    } else {
        p_w / (v * pf_clamped)
    };

    // 1. Choose smallest breaker + cable satisfying I_b <= I_n <= I_z
    let mut breaker_idx = CV_CABLE_TABLE.len() - 1;
    for (idx, &(_, iz_a, max_at_a, _)) in CV_CABLE_TABLE.iter().enumerate() {
        if design_current_a <= max_at_a as f32 && (max_at_a as f32) <= iz_a {
            breaker_idx = idx;
            break;
        }
    }

    let (_, _, at_a, af_a) = CV_CABLE_TABLE[breaker_idx];
    let allowed_drop_pct = allowed_voltage_drop_pct(supply, category, len_m);

    // 2. If cumulative voltage drop exceeds limit, upgrade cable_mm2 only
    let mut cable_idx = breaker_idx;
    let mut total_drop_pct =
        upstream + calc_branch_drop_pct(design_current_a, len_m, CV_CABLE_TABLE[cable_idx].0, v, three_phase);
    while total_drop_pct > allowed_drop_pct + 1e-4 && cable_idx + 1 < CV_CABLE_TABLE.len() {
        cable_idx += 1;
        total_drop_pct =
            upstream + calc_branch_drop_pct(design_current_a, len_m, CV_CABLE_TABLE[cable_idx].0, v, three_phase);
    }

    let (cable_mm2, allowable_iz_a, _, _) = CV_CABLE_TABLE[cable_idx];

    // 3. Breaker type & ELCB sensitivity
    let use_elcb = category != KecLoadCategory::FireEmergency
        && (category == KecLoadCategory::PowerOutlet || (!three_phase && at_a <= 30));
    let (breaker_kind, elcb_sensitivity_ma) = if use_elcb {
        ("ELCB".to_string(), Some(30))
    } else {
        ("MCCB".to_string(), None)
    };

    // 4. Short-circuit breaking capacity (kA)
    let short_circuit_ka = if af_a <= 50 {
        10
    } else if af_a <= 100 {
        18
    } else {
        25
    };

    let protection_coord_ok =
        design_current_a <= at_a as f32 + 1e-4 && (at_a as f32) <= allowable_iz_a + 1e-4;
    let kec_ok = protection_coord_ok && total_drop_pct <= allowed_drop_pct + 1e-4;

    BreakerSelection {
        design_current_a,
        at_a,
        af_a,
        breaker_kind,
        elcb_sensitivity_ma,
        short_circuit_ka,
        cable_mm2,
        allowable_iz_a,
        voltage_drop_pct: total_drop_pct,
        allowed_drop_pct,
        protection_coord_ok,
        kec_ok,
    }
}

fn equip_load_spec(et: EquipType) -> (KecLoadCategory, f32, bool, f32) {
    match et {
        EquipType::Chiller => (KecLoadCategory::HvacMotor, 15_000.0, true, 0.85),
        EquipType::Ahu => (KecLoadCategory::HvacMotor, 5_500.0, true, 0.85),
        EquipType::Pump => (KecLoadCategory::HvacMotor, 2_200.0, true, 0.85),
        EquipType::Fan => (KecLoadCategory::HvacMotor, 1_500.0, true, 0.85),
        EquipType::Fcu => (KecLoadCategory::HvacMotor, 400.0, false, 0.85),
        EquipType::Custom(_) => (KecLoadCategory::PowerOutlet, 1_000.0, false, 0.90),
    }
}

/// Evaluate all panelboards across the project using `Panel`, `Light`, `Equip`, and `Tray` elements.
/// Levels with loads but no explicit `Panel` receive a virtual floor panelboard (e.g. `LP-1F`).
pub fn evaluate_kec_panels(proj: &Project, supply_mode: KecSupplyMode) -> KecProjectReport {
    let mut by_level: BTreeMap<usize, Vec<&Element>> = BTreeMap::new();
    for e in &proj.elements {
        if matches!(
            e.kind,
            Kind::Panel { .. } | Kind::Light { .. } | Kind::Equip { .. } | Kind::Tray { .. }
        ) {
            by_level.entry(e.level).or_default().push(e);
        }
    }

    let mut panels: Vec<KecPanelSchedule> = Vec::new();
    let mut total_connected_kw = 0.0_f32;
    let mut total_demand_kw = 0.0_f32;
    let mut violation_count = 0usize;

    for (level, elems) in by_level {
        let level_name = proj
            .levels
            .get(level)
            .map(|l| l.name.clone())
            .unwrap_or_else(|| format!("{}F", level + 1));

        let mut panel_id = 0_u64;
        let mut panel_tag = String::new();
        let mut light_count = 0usize;
        let mut tray_len_m = 0.0_f32;
        let mut equip_items: Vec<(&EquipType, &str)> = Vec::new();

        for e in &elems {
            match &e.kind {
                Kind::Panel { name, .. } => {
                    if panel_id == 0 {
                        panel_id = e.id;
                        panel_tag = if name.trim().is_empty() {
                            format!("LP-{}", level_name)
                        } else {
                            name.trim().to_string()
                        };
                    }
                }
                Kind::Light { .. } => {
                    light_count += 1;
                }
                Kind::Tray { a, b, .. } => {
                    tray_len_m += a.dist(*b) / 1000.0;
                }
                Kind::Equip { et, name, .. } => {
                    equip_items.push((et, name.as_str()));
                }
                _ => {}
            }
        }

        if light_count == 0 && equip_items.is_empty() && panel_id == 0 {
            continue;
        }

        if panel_id == 0 {
            panel_id = 10_000 + level as u64;
            panel_tag = format!("LP-{}F", level + 1);
        }

        // Estimate feeder length from floor level elevation + horizontal tray run
        let elev_m = proj
            .levels
            .get(level)
            .map(|l| l.elev / 1000.0)
            .unwrap_or(level as f32 * 3.6);
        let feeder_length_m = (10.0 + elev_m.max(0.0) + tray_len_m * 0.25).clamp(10.0, 120.0);

        // First collect raw branch definitions
        let mut raw_branches: Vec<(KecLoadCategory, String, f32, f32, bool, f32, f32)> = Vec::new();

        if light_count > 0 {
            let connected_w = light_count as f32 * 40.0;
            let branch_len_m = (18.0 + tray_len_m * 0.15).clamp(15.0, 60.0);
            raw_branches.push((
                KecLoadCategory::Lighting,
                format!("Lighting {}EA", light_count),
                connected_w,
                220.0,
                false,
                0.95,
                branch_len_m,
            ));
        }

        // Standard floor power outlet branch when a panel exists
        if panel_id < 10_000 || light_count > 0 || !equip_items.is_empty() {
            raw_branches.push((
                KecLoadCategory::PowerOutlet,
                "Power Outlets".to_string(),
                2_400.0,
                220.0,
                false,
                0.90,
                22.0,
            ));
        }

        for (et, name) in equip_items {
            let (cat, watts, three_phase, pf) = equip_load_spec(*et);
            let voltage_v = if three_phase { 380.0 } else { 220.0 };
            let cname = if name.trim().is_empty() {
                et.prefix().to_string()
            } else {
                name.trim().to_string()
            };
            raw_branches.push((cat, cname, watts, voltage_v, three_phase, pf, 25.0));
        }

        // Compute panel totals for main feeder sizing
        let panel_connected_w: f32 = raw_branches.iter().map(|b| b.2).sum();
        let panel_demand_w: f32 = raw_branches
            .iter()
            .map(|b| b.2 * b.0.demand_factor())
            .sum();

        let main_breaker = select_kec_breaker_with_supply(
            panel_demand_w,
            380.0,
            0.85,
            feeder_length_m,
            true,
            KecLoadCategory::HvacMotor,
            supply_mode,
            0.0,
        );
        let feeder_drop_pct = main_breaker.voltage_drop_pct;

        let mut branches: Vec<KecBranchRow> = Vec::with_capacity(raw_branches.len());
        let mut max_total_drop_pct = feeder_drop_pct;
        let mut panel_ok = main_breaker.kec_ok;

        for (idx, (cat, name, conn_w, voltage_v, three_phase, pf, len_m)) in
            raw_branches.into_iter().enumerate()
        {
            let df = cat.demand_factor();
            let demand_w = conn_w * df;
            let sel = select_kec_breaker_with_supply(
                conn_w,
                voltage_v,
                pf,
                len_m,
                three_phase,
                cat,
                supply_mode,
                feeder_drop_pct,
            );
            if sel.voltage_drop_pct > max_total_drop_pct {
                max_total_drop_pct = sel.voltage_drop_pct;
            }
            if !sel.kec_ok {
                panel_ok = false;
                violation_count += 1;
            }
            branches.push(KecBranchRow {
                circuit_no: idx + 1,
                category: cat,
                circuit_name: name,
                connected_w: conn_w,
                demand_factor: df,
                demand_w,
                voltage_v,
                three_phase,
                pf,
                length_m: len_m,
                selection: sel,
            });
        }

        if !main_breaker.kec_ok {
            violation_count += 1;
        }

        let conn_kw = panel_connected_w / 1000.0;
        let dem_kw = panel_demand_w / 1000.0;
        total_connected_kw += conn_kw;
        total_demand_kw += dem_kw;

        panels.push(KecPanelSchedule {
            panel_id,
            panel_tag,
            level,
            level_name,
            total_connected_kw: conn_kw,
            total_demand_kw: dem_kw,
            feeder_length_m,
            feeder_drop_pct,
            max_total_drop_pct,
            main_breaker,
            branches,
            all_kec_ok: panel_ok,
        });
    }

    let all_kec_ok = violation_count == 0;
    KecProjectReport {
        supply_mode,
        panels,
        total_connected_kw,
        total_demand_kw,
        violation_count,
        all_kec_ok,
    }
}

/// Export the KEC panelboard schedule as a UTF-8 (No-BOM) CSV string.
pub fn export_kec_panel_schedule_csv(report: &KecProjectReport) -> String {
    let mut out = String::from(
        "PanelTag,Level,CircuitNo,Category,CircuitName,ConnectedW,DemandFactor,DemandW,VoltageV,Phase,PF,LengthM,CurrentA,Breaker,AT,AF,ELCB_mA,SC_kA,CableMM2,IzA,DropPct,AllowedDropPct,KEC_OK\n",
    );
    for panel in &report.panels {
        let mb = &panel.main_breaker;
        let _ = writeln!(
            out,
            "{},{},0,MAIN,Main Feeder,{:.1},1.00,{:.1},380,3P,0.85,{:.1},{:.2},{},{},{},{},{},{:.1},{:.1},{:.2},{:.2},{}",
            panel.panel_tag,
            panel.level_name,
            panel.total_connected_kw * 1000.0,
            panel.total_demand_kw * 1000.0,
            panel.feeder_length_m,
            mb.design_current_a,
            mb.breaker_kind,
            mb.at_a,
            mb.af_a,
            mb.elcb_sensitivity_ma.map(|v| v.to_string()).unwrap_or_default(),
            mb.short_circuit_ka,
            mb.cable_mm2,
            mb.allowable_iz_a,
            mb.voltage_drop_pct,
            mb.allowed_drop_pct,
            if mb.kec_ok { "OK" } else { "NG" },
        );
        for br in &panel.branches {
            let s = &br.selection;
            let _ = writeln!(
                out,
                "{},{},{},{},{},{:.1},{:.2},{:.1},{:.0},{},{:.2},{:.1},{:.2},{},{},{},{},{},{:.1},{:.1},{:.2},{:.2},{}",
                panel.panel_tag,
                panel.level_name,
                br.circuit_no,
                br.category.code(),
                br.circuit_name,
                br.connected_w,
                br.demand_factor,
                br.demand_w,
                br.voltage_v,
                if br.three_phase { "3P" } else { "1P" },
                br.pf,
                br.length_m,
                s.design_current_a,
                s.breaker_kind,
                s.at_a,
                s.af_a,
                s.elcb_sensitivity_ma.map(|v| v.to_string()).unwrap_or_default(),
                s.short_circuit_ka,
                s.cable_mm2,
                s.allowable_iz_a,
                s.voltage_drop_pct,
                s.allowed_drop_pct,
                if s.kec_ok { "OK" } else { "NG" },
            );
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::p2;

    #[test]
    fn single_phase_lighting_and_power_outlet_select_elcb() {
        let ltg = select_kec_breaker(1200.0, 220.0, 0.95, 20.0, false, true);
        assert_eq!(ltg.breaker_kind, "ELCB");
        assert_eq!(ltg.elcb_sensitivity_ma, Some(30));
        assert!(ltg.protection_coord_ok);
        assert!(ltg.kec_ok);
        assert!(ltg.allowed_drop_pct <= 3.01);

        let pwr = select_kec_breaker(2400.0, 220.0, 0.90, 25.0, false, false);
        assert_eq!(pwr.breaker_kind, "ELCB");
        assert_eq!(pwr.elcb_sensitivity_ma, Some(30));
        assert!(pwr.protection_coord_ok);
        assert!(pwr.kec_ok);
    }

    #[test]
    fn three_phase_hvac_motor_selects_mccb() {
        let m = select_kec_breaker_with_supply(
            15_000.0,
            380.0,
            0.85,
            30.0,
            true,
            KecLoadCategory::HvacMotor,
            KecSupplyMode::LowVoltage,
            0.0,
        );
        assert_eq!(m.breaker_kind, "MCCB");
        assert_eq!(m.elcb_sensitivity_ma, None);
        assert!(m.design_current_a > 20.0);
        assert!(m.at_a >= 30);
        assert!(m.protection_coord_ok);
        assert!(m.kec_ok);
    }

    #[test]
    fn long_run_120m_upgrades_cable_and_applies_kec_allowance_bonus() {
        let short_run = select_kec_breaker_with_supply(
            2_000.0,
            220.0,
            0.95,
            15.0,
            false,
            KecLoadCategory::Lighting,
            KecSupplyMode::LowVoltage,
            0.0,
        );
        let long_run = select_kec_breaker_with_supply(
            2_000.0,
            220.0,
            0.95,
            120.0,
            false,
            KecLoadCategory::Lighting,
            KecSupplyMode::LowVoltage,
            0.0,
        );
        // 120m -> +20 * 0.005 = +0.10% over base 3.0%
        assert!((long_run.allowed_drop_pct - 3.1).abs() < 1e-3);
        assert!(long_run.cable_mm2 > short_run.cable_mm2);
        assert!(long_run.protection_coord_ok);
    }

    #[test]
    fn evaluate_kec_panels_and_csv_export() {
        let mut proj = Project::blank();
        proj.add(0, Kind::Light { p: p2(1000.0, 1000.0), w: 600.0, d: 600.0, z: 2700.0, rot: 0.0 });
        proj.add(0, Kind::Light { p: p2(3000.0, 1000.0), w: 600.0, d: 600.0, z: 2700.0, rot: 0.0 });
        proj.add(0, Kind::Equip {
            p: p2(2000.0, 2000.0),
            w: 1200.0,
            d: 600.0,
            h: 300.0,
            rot: 0.0,
            et: EquipType::Fcu,
            name: "FCU-1".into(),
        });
        proj.add(1, Kind::Panel {
            p: p2(500.0, 500.0),
            w: 800.0,
            d: 300.0,
            h: 1800.0,
            rot: 0.0,
            name: "LP-2F-A".into(),
        });
        proj.add(1, Kind::Light { p: p2(2000.0, 2000.0), w: 600.0, d: 600.0, z: 2700.0, rot: 0.0 });

        let report = evaluate_kec_panels(&proj, KecSupplyMode::LowVoltage);
        assert_eq!(report.panels.len(), 2);
        assert_eq!(report.panels[0].panel_tag, "LP-1F");
        assert_eq!(report.panels[1].panel_tag, "LP-2F-A");
        assert!(report.total_demand_kw > 0.0);

        let csv = export_kec_panel_schedule_csv(&report);
        assert!(!csv.starts_with('\u{feff}'));
        assert!(csv.contains("PanelTag,Level,CircuitNo,Category"));
        assert!(csv.contains("LP-1F"));
        assert!(csv.contains("LP-2F-A"));
    }
}
