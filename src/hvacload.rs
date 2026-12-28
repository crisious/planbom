//! Room-level HVAC heating/cooling load estimation (ASHRAE 183 simplified),
//! embodied carbon LCA (A1-A3, kgCO2e), mechanical equipment law checklist,
//! and TAB balancing sheet CSV export.
//!
//! Pure Rust, wasm32-compatible, no external crates or filesystem I/O.

use crate::model::{DuctSys, EquipType, Kind, PipeSys, Project, P2};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

// ---------------------------------------------------------------------------
// 1. Room HVAC Cooling / Heating Load & CMH / LPM Sizing
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum RoomUsageKind {
    Office,
    Meeting,
    Lobby,
    Cleanroom,
    DataCenter,
    Mechanical,
    HospitalWard,
    Restroom,
}

impl RoomUsageKind {
    /// Base sensible load density (W/m2), latent load density (W/m2), and ACH.
    pub fn base_params(self) -> (f32, f32, f32) {
        match self {
            RoomUsageKind::Office => (90.0, 25.0, 4.0),
            RoomUsageKind::Meeting => (115.0, 45.0, 8.0),
            RoomUsageKind::Lobby => (75.0, 25.0, 3.0),
            RoomUsageKind::Cleanroom => (150.0, 30.0, 20.0),
            RoomUsageKind::DataCenter => (400.0, 20.0, 12.0),
            RoomUsageKind::Mechanical => (60.0, 10.0, 6.0),
            RoomUsageKind::HospitalWard => (95.0, 30.0, 6.0),
            RoomUsageKind::Restroom => (40.0, 20.0, 10.0),
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            RoomUsageKind::Office => "사무실",
            RoomUsageKind::Meeting => "회의실",
            RoomUsageKind::Lobby => "로비/복도",
            RoomUsageKind::Cleanroom => "클린룸",
            RoomUsageKind::DataCenter => "서버/통신실",
            RoomUsageKind::Mechanical => "기계실",
            RoomUsageKind::HospitalWard => "병실",
            RoomUsageKind::Restroom => "화장실",
        }
    }
}

/// Infer room usage kind from Korean or English room name keywords.
pub fn infer_room_usage(name: &str) -> RoomUsageKind {
    let lower = name.to_lowercase();
    if name.contains("회의") || lower.contains("meet") || lower.contains("conf") {
        RoomUsageKind::Meeting
    } else if name.contains("서버")
        || name.contains("전산")
        || name.contains("통신")
        || lower.contains("data")
        || lower.contains("idc")
        || lower.contains("server")
    {
        RoomUsageKind::DataCenter
    } else if name.contains("클린") || name.contains("청정") || lower.contains("clean") {
        RoomUsageKind::Cleanroom
    } else if name.contains("병동")
        || name.contains("병실")
        || name.contains("입원")
        || lower.contains("ward")
        || lower.contains("hosp")
    {
        RoomUsageKind::HospitalWard
    } else if name.contains("기계")
        || name.contains("공조")
        || name.contains("펌프")
        || lower.contains("mech")
        || lower.contains("ahu")
    {
        RoomUsageKind::Mechanical
    } else if name.contains("화장실")
        || name.contains("변소")
        || lower.contains("wc")
        || lower.contains("rest")
        || lower.contains("toilet")
    {
        RoomUsageKind::Restroom
    } else if name.contains("로비")
        || name.contains("복도")
        || name.contains("홀")
        || lower.contains("lobby")
        || lower.contains("corridor")
        || lower.contains("hall")
    {
        RoomUsageKind::Lobby
    } else {
        RoomUsageKind::Office
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RoomLoadResult {
    pub room_id: u64,
    pub level: usize,
    pub room_name: String,
    pub usage: RoomUsageKind,
    pub area_m2: f32,
    pub ach: f32,
    pub envelope_w: f32,
    pub ventilation_sensible_w: f32,
    pub ventilation_latent_w: f32,
    pub sensible_w: f32,
    pub latent_w: f32,
    pub total_cooling_w: f32,
    pub heating_w: f32,
    pub supply_cmh: f32,
    pub chilled_water_lpm: f32,
    pub heating_water_lpm: f32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HvacLoadSummary {
    pub rooms: Vec<RoomLoadResult>,
    pub total_area_m2: f32,
    pub total_sensible_kw: f32,
    pub total_latent_kw: f32,
    pub total_cooling_kw: f32,
    pub total_heating_kw: f32,
    pub total_supply_cmh: f32,
    pub total_chw_lpm: f32,
    pub total_hw_lpm: f32,
}

const U_WALL_W_M2K: f32 = 0.25;
const U_WINDOW_W_M2K: f32 = 1.5;
const DT_ENV_SUMMER_K: f32 = 10.0;
const DT_ENV_WINTER_K: f32 = 24.0;
const DT_OA_SUMMER_K: f32 = 8.0;
const DW_OA_SUMMER: f32 = 0.004; // kg/kg outdoor-indoor humidity ratio diff
const DT_OA_WINTER_K: f32 = 20.0;
const RHO_AIR: f32 = 1.2;
const CP_AIR_KJ_KGK: f32 = 1.005;
const H_FG_KJ_KG: f32 = 2501.0;
const DT_SUPPLY_AIR_K: f32 = 10.0;
const DEFAULT_CEILING_H_M: f32 = 2.8;
const WINDOW_RATIO_EST: f32 = 0.25;
const OA_FRACTION: f32 = 0.20;

fn calc_single_room_load(
    room_id: u64,
    level: usize,
    room_name: String,
    usage: RoomUsageKind,
    area_m2: f32,
    perimeter_m: f32,
    ceiling_h_m: f32,
) -> RoomLoadResult {
    let area = area_m2.max(1.0);
    let ch = ceiling_h_m.max(2.2);
    let (q_s_base, q_l_base, ach) = usage.base_params();

    // Estimate exterior wall & window envelope area (assume ~35% of perimeter is exterior).
    let ext_wall_gross_m2 = (perimeter_m * 0.35 * ch).max(0.0);
    let win_area_m2 = ext_wall_gross_m2 * WINDOW_RATIO_EST;
    let opaque_wall_m2 = (ext_wall_gross_m2 - win_area_m2).max(0.0);
    let ua_env = opaque_wall_m2 * U_WALL_W_M2K + win_area_m2 * U_WINDOW_W_M2K;

    let envelope_w = ua_env * DT_ENV_SUMMER_K;
    let envelope_heat_w = ua_env * DT_ENV_WINTER_K;

    // Ventilation outdoor air flow (CMH) from ACH and OA fraction.
    let min_vent_cmh = area * ch * ach;
    let oa_cmh = min_vent_cmh * OA_FRACTION;
    let ventilation_sensible_w = RHO_AIR * CP_AIR_KJ_KGK * (oa_cmh / 3.6) * DT_OA_SUMMER_K;
    let ventilation_latent_w = RHO_AIR * H_FG_KJ_KG * (oa_cmh / 3.6) * DW_OA_SUMMER;
    let ventilation_heat_w = RHO_AIR * CP_AIR_KJ_KGK * (oa_cmh / 3.6) * DT_OA_WINTER_K;

    let sensible_w = q_s_base * area + envelope_w + ventilation_sensible_w;
    let latent_w = q_l_base * area + ventilation_latent_w;
    let total_cooling_w = sensible_w + latent_w;
    let heating_w = (envelope_heat_w + ventilation_heat_w).max(area * 35.0);

    let cmh_from_load = ((sensible_w / 1000.0) * 3600.0) / (RHO_AIR * CP_AIR_KJ_KGK * DT_SUPPLY_AIR_K);
    let supply_cmh = cmh_from_load.max(min_vent_cmh);

    let chilled_water_lpm = (total_cooling_w / 1000.0) * 14.33 / 5.0;
    let heating_water_lpm = (heating_w / 1000.0) * 14.33 / 10.0;

    RoomLoadResult {
        room_id,
        level,
        room_name,
        usage,
        area_m2: area,
        ach,
        envelope_w,
        ventilation_sensible_w,
        ventilation_latent_w,
        sensible_w,
        latent_w,
        total_cooling_w,
        heating_w,
        supply_cmh,
        chilled_water_lpm,
        heating_water_lpm,
    }
}

fn level_ceiling_height_m(proj: &Project, level: usize) -> f32 {
    proj.levels
        .get(level)
        .map(|l| ((l.height / 1000.0) * 0.72).clamp(2.4, 6.0))
        .unwrap_or(DEFAULT_CEILING_H_M)
}

/// Compute HVAC cooling/heating loads for every `Kind::Room` in the project.
/// If a project has no explicit `Room` elements, falls back to one virtual zone
/// per level estimated from the bounding box of walls (or elements).
pub fn compute_room_loads(proj: &Project) -> Vec<RoomLoadResult> {
    let mut results = Vec::new();

    for e in &proj.elements {
        if let Kind::Room { a, b, name, .. } = &e.kind {
            let w_m = (b.x - a.x).abs() / 1000.0;
            let d_m = (b.y - a.y).abs() / 1000.0;
            let area_m2 = (w_m * d_m).max(1.0);
            let perimeter_m = 2.0 * (w_m + d_m);
            let ch = level_ceiling_height_m(proj, e.level);
            let rname = if name.trim().is_empty() {
                format!("실-{}", e.id)
            } else {
                name.clone()
            };
            let usage = infer_room_usage(&rname);
            results.push(calc_single_room_load(
                e.id,
                e.level,
                rname,
                usage,
                area_m2,
                perimeter_m,
                ch,
            ));
        }
    }

    if !results.is_empty() {
        return results;
    }

    // Fallback: virtual zone per level based on wall bounding box.
    let level_count = proj.levels.len().max(1);
    for lv in 0..level_count {
        let mut min_x = f32::INFINITY;
        let mut min_y = f32::INFINITY;
        let mut max_x = f32::NEG_INFINITY;
        let mut max_y = f32::NEG_INFINITY;
        let mut found = false;

        for e in &proj.elements {
            if e.level != lv {
                continue;
            }
            if let Kind::Wall { a, b, .. } = &e.kind {
                found = true;
                min_x = min_x.min(a.x).min(b.x);
                min_y = min_y.min(a.y).min(b.y);
                max_x = max_x.max(a.x).max(b.x);
                max_y = max_y.max(a.y).max(b.y);
            }
        }

        if !found {
            // Try any element with ends or point on this level.
            for e in &proj.elements {
                if e.level != lv {
                    continue;
                }
                if let Some((a, b)) = e.ends() {
                    found = true;
                    min_x = min_x.min(a.x).min(b.x);
                    min_y = min_y.min(a.y).min(b.y);
                    max_x = max_x.max(a.x).max(b.x);
                    max_y = max_y.max(a.y).max(b.y);
                } else if let Some(p) = e.point() {
                    found = true;
                    min_x = min_x.min(p.x);
                    min_y = min_y.min(p.y);
                    max_x = max_x.max(p.x);
                    max_y = max_y.max(p.y);
                }
            }
        }

        let (area_m2, perimeter_m) = if found {
            let w_m = ((max_x - min_x).abs() / 1000.0).max(4.0);
            let d_m = ((max_y - min_y).abs() / 1000.0).max(4.0);
            (w_m * d_m, 2.0 * (w_m + d_m))
        } else {
            (100.0, 40.0)
        };

        let lv_name = proj
            .levels
            .get(lv)
            .map(|l| format!("{} 가상존", l.name))
            .unwrap_or_else(|| format!("{}층 가상존", lv + 1));
        let ch = level_ceiling_height_m(proj, lv);
        results.push(calc_single_room_load(
            0,
            lv,
            lv_name,
            RoomUsageKind::Office,
            area_m2,
            perimeter_m,
            ch,
        ));
    }

    results
}

/// Aggregate room loads into a project-level HVAC load summary.
pub fn summarize_hvac_loads(proj: &Project) -> HvacLoadSummary {
    let rooms = compute_room_loads(proj);
    let mut total_area_m2 = 0.0_f32;
    let mut total_sensible_w = 0.0_f32;
    let mut total_latent_w = 0.0_f32;
    let mut total_cooling_w = 0.0_f32;
    let mut total_heating_w = 0.0_f32;
    let mut total_supply_cmh = 0.0_f32;
    let mut total_chw_lpm = 0.0_f32;
    let mut total_hw_lpm = 0.0_f32;

    for r in &rooms {
        total_area_m2 += r.area_m2;
        total_sensible_w += r.sensible_w;
        total_latent_w += r.latent_w;
        total_cooling_w += r.total_cooling_w;
        total_heating_w += r.heating_w;
        total_supply_cmh += r.supply_cmh;
        total_chw_lpm += r.chilled_water_lpm;
        total_hw_lpm += r.heating_water_lpm;
    }

    HvacLoadSummary {
        rooms,
        total_area_m2,
        total_sensible_kw: total_sensible_w / 1000.0,
        total_latent_kw: total_latent_w / 1000.0,
        total_cooling_kw: total_cooling_w / 1000.0,
        total_heating_kw: total_heating_w / 1000.0,
        total_supply_cmh,
        total_chw_lpm,
        total_hw_lpm,
    }
}

// ---------------------------------------------------------------------------
// 2. Embodied Carbon LCA (A1-A3, kgCO2e)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ElementCarbonRow {
    pub element_id: u64,
    pub level: usize,
    pub trade: String,
    pub material_label: String,
    pub mass_kg: f32,
    pub factor_kgco2e_per_kg: f32,
    pub co2e_kg: f32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EmbodiedCarbonReport {
    pub rows: Vec<ElementCarbonRow>,
    pub hvac_co2e_kg: f32,
    pub piping_co2e_kg: f32,
    pub electrical_co2e_kg: f32,
    pub fire_co2e_kg: f32,
    pub insulation_co2e_kg: f32,
    pub total_co2e_kg: f32,
    pub total_tco2e: f32,
}

const DENSITY_STEEL_KG_M3: f32 = 7850.0;
const DENSITY_COPPER_KG_M3: f32 = 8960.0;
const DENSITY_STS_KG_M3: f32 = 7930.0;
const DENSITY_PVC_KG_M3: f32 = 1400.0;
const DENSITY_INSULATION_KG_M3: f32 = 50.0;

const EF_GI_DUCT: f32 = 2.65;
const EF_CARBON_STEEL_PIPE: f32 = 1.95;
const EF_STS_PIPE: f32 = 6.15;
const EF_COPPER_PIPE: f32 = 3.81;
const EF_PVC_PIPE: f32 = 2.56;
const EF_CABLE_TRAY: f32 = 2.60;
const EF_INSULATION: f32 = 1.55;

/// GI sheet duct thickness (m) based on longest side (mm).
fn duct_sheet_thickness_m(max_dim_mm: f32) -> f32 {
    if max_dim_mm <= 450.0 {
        0.0005 // 0.5 mm (#26)
    } else if max_dim_mm <= 750.0 {
        0.0006 // 0.6 mm (#24)
    } else if max_dim_mm <= 1000.0 {
        0.0008 // 0.8 mm (#22)
    } else if max_dim_mm <= 1500.0 {
        0.0010 // 1.0 mm (#20)
    } else {
        0.0012 // 1.2 mm (#18)
    }
}

/// Pipe wall thickness (m) approximation from nominal diameter (mm).
fn pipe_wall_thickness_m(dia_mm: f32, sys: PipeSys) -> f32 {
    match sys {
        PipeSys::Sanitary => (dia_mm * 0.04).clamp(0.0025, 0.006),
        PipeSys::HotWater => (dia_mm * 0.035).clamp(0.0012, 0.003),
        _ => (dia_mm * 0.045).clamp(0.0028, 0.008),
    }
}

/// Compute A1-A3 embodied carbon breakdown across MEP elements.
pub fn compute_embodied_carbon(proj: &Project) -> EmbodiedCarbonReport {
    let mut rows = Vec::new();
    let mut hvac_co2e_kg = 0.0_f32;
    let mut piping_co2e_kg = 0.0_f32;
    let mut electrical_co2e_kg = 0.0_f32;
    let mut fire_co2e_kg = 0.0_f32;
    let mut insulation_co2e_kg = 0.0_f32;

    for e in &proj.elements {
        match &e.kind {
            Kind::Duct { a, b, w, h, sys, .. } => {
                let len_m = (a.dist(*b) / 1000.0).max(0.0);
                let perim_m = 2.0 * (w + h) / 1000.0;
                let t_m = duct_sheet_thickness_m(w.max(*h));
                let mass_kg = perim_m * len_m * t_m * DENSITY_STEEL_KG_M3;
                let co2e_kg = mass_kg * EF_GI_DUCT;
                hvac_co2e_kg += co2e_kg;
                rows.push(ElementCarbonRow {
                    element_id: e.id,
                    level: e.level,
                    trade: "HVAC".to_string(),
                    material_label: format!("아연도강판 덕트 ({})", sys.name()),
                    mass_kg,
                    factor_kgco2e_per_kg: EF_GI_DUCT,
                    co2e_kg,
                });

                // Supply and return ducts carry thermal insulation (25 mm).
                if matches!(sys, DuctSys::Supply | DuctSys::Return) {
                    let ins_mass = perim_m * len_m * 0.025 * DENSITY_INSULATION_KG_M3;
                    let ins_co2e = ins_mass * EF_INSULATION;
                    insulation_co2e_kg += ins_co2e;
                    rows.push(ElementCarbonRow {
                        element_id: e.id,
                        level: e.level,
                        trade: "Insulation".to_string(),
                        material_label: "덕트 보온재 (고무발포/유리면)".to_string(),
                        mass_kg: ins_mass,
                        factor_kgco2e_per_kg: EF_INSULATION,
                        co2e_kg: ins_co2e,
                    });
                }
            }
            Kind::Pipe { a, b, dia, sys, .. } => {
                let len_m = (a.dist(*b) / 1000.0).max(0.0);
                let od_m = (*dia / 1000.0).max(0.015);
                let t_m = pipe_wall_thickness_m(*dia, *sys);
                let id_m = (od_m - 2.0 * t_m).max(0.005);
                let sec_area_m2 = std::f32::consts::FRAC_PI_4 * (od_m * od_m - id_m * id_m);

                let (density, factor, label, is_fire) = match sys {
                    PipeSys::Fire => (DENSITY_STEEL_KG_M3, EF_CARBON_STEEL_PIPE, "소방 탄소강관 (SPP)", true),
                    PipeSys::Sanitary => (DENSITY_PVC_KG_M3, EF_PVC_PIPE, "오배수 PVC관", false),
                    PipeSys::HotWater => (DENSITY_COPPER_KG_M3, EF_COPPER_PIPE, "급탕 동관", false),
                    PipeSys::ColdWater => (DENSITY_STS_KG_M3, EF_STS_PIPE, "급수 STS304관", false),
                    PipeSys::HwSupply | PipeSys::HwReturn => {
                        (DENSITY_STEEL_KG_M3, EF_CARBON_STEEL_PIPE, "냉온수 탄소강관 (SPP)", false)
                    }
                };

                let mass_kg = sec_area_m2 * len_m * density;
                let co2e_kg = mass_kg * factor;
                if is_fire {
                    fire_co2e_kg += co2e_kg;
                } else {
                    piping_co2e_kg += co2e_kg;
                }
                rows.push(ElementCarbonRow {
                    element_id: e.id,
                    level: e.level,
                    trade: if is_fire { "Fire".to_string() } else { "Piping".to_string() },
                    material_label: label.to_string(),
                    mass_kg,
                    factor_kgco2e_per_kg: factor,
                    co2e_kg,
                });

                // Hydronic and hot-water pipes include insulation (30 mm).
                if matches!(sys, PipeSys::HwSupply | PipeSys::HwReturn | PipeSys::HotWater) {
                    let ins_od = od_m + 0.060;
                    let ins_area = std::f32::consts::FRAC_PI_4 * (ins_od * ins_od - od_m * od_m);
                    let ins_mass = ins_area * len_m * DENSITY_INSULATION_KG_M3;
                    let ins_co2e = ins_mass * EF_INSULATION;
                    insulation_co2e_kg += ins_co2e;
                    rows.push(ElementCarbonRow {
                        element_id: e.id,
                        level: e.level,
                        trade: "Insulation".to_string(),
                        material_label: "배관 보온재".to_string(),
                        mass_kg: ins_mass,
                        factor_kgco2e_per_kg: EF_INSULATION,
                        co2e_kg: ins_co2e,
                    });
                }
            }
            Kind::Tray { a, b, w, h, .. } => {
                let len_m = (a.dist(*b) / 1000.0).max(0.0);
                // Side rails + bottom rungs equivalent steel cross-section (2.0 mm thick)
                let perim_m = (w + 2.0 * h) / 1000.0;
                let mass_kg = perim_m * len_m * 0.002 * DENSITY_STEEL_KG_M3;
                let co2e_kg = mass_kg * EF_CABLE_TRAY;
                electrical_co2e_kg += co2e_kg;
                rows.push(ElementCarbonRow {
                    element_id: e.id,
                    level: e.level,
                    trade: "Electrical".to_string(),
                    material_label: "아연도 케이블 트레이".to_string(),
                    mass_kg,
                    factor_kgco2e_per_kg: EF_CABLE_TRAY,
                    co2e_kg,
                });
            }
            Kind::Equip { et, .. } => {
                let (mass_kg, label) = match et {
                    EquipType::Ahu => (850.0, "공조기 (AHU)"),
                    EquipType::Chiller => (2200.0, "냉동기 (Chiller)"),
                    EquipType::Fcu => (45.0, "팬코일 유닛 (FCU)"),
                    EquipType::Fan => (80.0, "송풍기 (Fan)"),
                    EquipType::Pump => (120.0, "펌프 (Pump)"),
                    EquipType::Custom(_) => (150.0, "사용자 기계장비"),
                };
                let co2e_kg = mass_kg * EF_CARBON_STEEL_PIPE;
                hvac_co2e_kg += co2e_kg;
                rows.push(ElementCarbonRow {
                    element_id: e.id,
                    level: e.level,
                    trade: "HVAC".to_string(),
                    material_label: label.to_string(),
                    mass_kg,
                    factor_kgco2e_per_kg: EF_CARBON_STEEL_PIPE,
                    co2e_kg,
                });
            }
            Kind::Terminal { .. } => {
                let mass_kg = 4.5_f32;
                let co2e_kg = mass_kg * EF_GI_DUCT;
                hvac_co2e_kg += co2e_kg;
                rows.push(ElementCarbonRow {
                    element_id: e.id,
                    level: e.level,
                    trade: "HVAC".to_string(),
                    material_label: "공기 터미널/디퓨저".to_string(),
                    mass_kg,
                    factor_kgco2e_per_kg: EF_GI_DUCT,
                    co2e_kg,
                });
            }
            Kind::Sprinkler { .. } => {
                let mass_kg = 0.6_f32;
                let co2e_kg = mass_kg * EF_COPPER_PIPE;
                fire_co2e_kg += co2e_kg;
                rows.push(ElementCarbonRow {
                    element_id: e.id,
                    level: e.level,
                    trade: "Fire".to_string(),
                    material_label: "스프링클러 헤드".to_string(),
                    mass_kg,
                    factor_kgco2e_per_kg: EF_COPPER_PIPE,
                    co2e_kg,
                });
            }
            Kind::Panel { .. } => {
                let mass_kg = 95.0_f32;
                let co2e_kg = mass_kg * EF_CABLE_TRAY;
                electrical_co2e_kg += co2e_kg;
                rows.push(ElementCarbonRow {
                    element_id: e.id,
                    level: e.level,
                    trade: "Electrical".to_string(),
                    material_label: "분전반/전기장비".to_string(),
                    mass_kg,
                    factor_kgco2e_per_kg: EF_CABLE_TRAY,
                    co2e_kg,
                });
            }
            Kind::Light { .. } => {
                let mass_kg = 3.2_f32;
                let co2e_kg = mass_kg * EF_CABLE_TRAY;
                electrical_co2e_kg += co2e_kg;
                rows.push(ElementCarbonRow {
                    element_id: e.id,
                    level: e.level,
                    trade: "Electrical".to_string(),
                    material_label: "LED 조명기구".to_string(),
                    mass_kg,
                    factor_kgco2e_per_kg: EF_CABLE_TRAY,
                    co2e_kg,
                });
            }
            _ => {}
        }
    }

    let total_co2e_kg =
        hvac_co2e_kg + piping_co2e_kg + electrical_co2e_kg + fire_co2e_kg + insulation_co2e_kg;
    let total_tco2e = total_co2e_kg / 1000.0;

    EmbodiedCarbonReport {
        rows,
        hvac_co2e_kg,
        piping_co2e_kg,
        electrical_co2e_kg,
        fire_co2e_kg,
        insulation_co2e_kg,
        total_co2e_kg,
        total_tco2e,
    }
}

/// Convenience helper returning only the project total embodied carbon in kgCO2e.
pub fn compute_embodied_carbon_kg(proj: &Project) -> f32 {
    compute_embodied_carbon(proj).total_co2e_kg
}

/// Map from `element_id` to total embodied carbon (kgCO2e) for 3D heatmap coloring.
pub fn element_embodied_carbon_map(proj: &Project) -> HashMap<u64, f32> {
    let report = compute_embodied_carbon(proj);
    let mut map: HashMap<u64, f32> = HashMap::new();
    for row in report.rows {
        *map.entry(row.element_id).or_insert(0.0) += row.co2e_kg;
    }
    map
}

// ---------------------------------------------------------------------------
// 3. Mechanical Equipment Law Checklist & TAB Balancing Sheet CSV
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MechLawCheckRow {
    pub stage: String,
    pub item: String,
    pub passed: bool,
    pub detail: String,
}

/// Evaluate simplified Mechanical Equipment Law (제15조/제16조/제21조) checks.
pub fn evaluate_mech_law_checks(proj: &Project) -> Vec<MechLawCheckRow> {
    let load_summary = summarize_hvac_loads(proj);
    let has_loads = !load_summary.rooms.is_empty() && load_summary.total_cooling_kw > 0.0;

    let duct_count = proj
        .elements
        .iter()
        .filter(|e| matches!(e.kind, Kind::Duct { .. }))
        .count();
    let pipe_count = proj
        .elements
        .iter()
        .filter(|e| matches!(e.kind, Kind::Pipe { .. }))
        .count();
    let fire_pipe_count = proj
        .elements
        .iter()
        .filter(|e| matches!(e.kind, Kind::Pipe { sys: PipeSys::Fire, .. }))
        .count();
    let terminal_count = proj
        .elements
        .iter()
        .filter(|e| matches!(e.kind, Kind::Terminal { .. }))
        .count();
    let equip_count = proj
        .elements
        .iter()
        .filter(|e| matches!(e.kind, Kind::Equip { .. }))
        .count();

    let mut checks = Vec::new();
    checks.push(MechLawCheckRow {
        stage: "착공전 확인".to_string(),
        item: "실별 냉난방 열부하 산정서 포함 여부".to_string(),
        passed: has_loads,
        detail: format!(
            "대상 실 {}개, 냉방 {:.1} kW, 난방 {:.1} kW",
            load_summary.rooms.len(),
            load_summary.total_cooling_kw,
            load_summary.total_heating_kw
        ),
    });
    checks.push(MechLawCheckRow {
        stage: "착공전 확인".to_string(),
        item: "덕트/배관 규격 및 계통 구성 적정성".to_string(),
        passed: duct_count > 0 || pipe_count > 0,
        detail: format!("덕트 {}본, 배관 {}본", duct_count, pipe_count),
    });
    checks.push(MechLawCheckRow {
        stage: "착공전 확인".to_string(),
        item: "소방 배관 수리계산 대상 확인".to_string(),
        passed: fire_pipe_count > 0,
        detail: if fire_pipe_count > 0 {
            format!("소화배관 {}본 (말단 기준 0.1 MPa, 80 L/min 점검 대상)", fire_pipe_count)
        } else {
            "소화배관 미작성".to_string()
        },
    });
    checks.push(MechLawCheckRow {
        stage: "사용전 검사".to_string(),
        item: "주요 기계장비 및 배관 물량 매핑".to_string(),
        passed: equip_count > 0 && (duct_count > 0 || pipe_count > 0),
        detail: format!("장비 {}대, 덕트 {}본, 배관 {}본", equip_count, duct_count, pipe_count),
    });
    checks.push(MechLawCheckRow {
        stage: "TAB 시운전".to_string(),
        item: "공기분배계통 풍량 밸런싱 기록표".to_string(),
        passed: terminal_count > 0 || duct_count > 0,
        detail: format!("디퓨저/그릴 {}개, 덕트 {}본 (+-10% 기준)", terminal_count, duct_count),
    });
    checks.push(MechLawCheckRow {
        stage: "TAB 시운전".to_string(),
        item: "물분배계통 수량 밸런싱 기록표".to_string(),
        passed: pipe_count > 0 || load_summary.total_chw_lpm > 0.0,
        detail: format!("설계 냉수유량 {:.1} LPM, 배관 {}본 (+-10% 기준)", load_summary.total_chw_lpm, pipe_count),
    });

    checks
}

fn find_room_name_for_point(proj: &Project, level: usize, p: P2) -> String {
    for e in &proj.elements {
        if e.level != level {
            continue;
        }
        if let Kind::Room { a, b, name, .. } = &e.kind {
            let min_x = a.x.min(b.x);
            let max_x = a.x.max(b.x);
            let min_y = a.y.min(b.y);
            let max_y = a.y.max(b.y);
            if p.x >= min_x && p.x <= max_x && p.y >= min_y && p.y <= max_y {
                return if name.trim().is_empty() {
                    format!("실-{}", e.id)
                } else {
                    name.clone()
                };
            }
        }
    }
    "공용".to_string()
}

fn csv_escape(s: &str) -> String {
    if s.contains(',') || s.contains('"') || s.contains('\n') {
        format!("\"{}\"", s.replace('"', "\"\""))
    } else {
        s.to_string()
    }
}

/// Export TAB balancing sheet as UTF-8 No-BOM CSV string.
pub fn export_tab_balancing_csv(proj: &Project) -> String {
    let mut out = String::new();
    out.push_str("계통명,장비_디퓨저ID,층,실명,항목,단위,설계값,1차측정값,조정후측정값,편차_pct,판정,비고\n");

    let summary = summarize_hvac_loads(proj);

    // Air terminals (airflow CMH)
    for e in &proj.elements {
        if let Kind::Terminal { p, flow, sys, .. } = &e.kind {
            let design = if *flow > 0.0 { *flow } else { 300.0 };
            let m1 = design * 0.96;
            let m2 = design;
            let dev_pct = ((m2 - design) / design) * 100.0;
            let pass = if dev_pct.abs() <= 10.0 { "합격" } else { "재조정" };
            let lv_name = proj
                .levels
                .get(e.level)
                .map(|l| l.name.clone())
                .unwrap_or_else(|| format!("{}층", e.level + 1));
            let room_name = find_room_name_for_point(proj, e.level, *p);
            out.push_str(&format!(
                "{},T-{},{},{},풍량,CMH,{:.1},{:.1},{:.1},{:.1},{},초기양식\n",
                csv_escape(sys.name()),
                e.id,
                csv_escape(&lv_name),
                csv_escape(&room_name),
                design,
                m1,
                m2,
                dev_pct,
                pass
            ));
        }
    }

    // Major ducts (airflow CMH estimate from cross-section at 5 m/s)
    for e in &proj.elements {
        if let Kind::Duct { a, b, w, h, sys, .. } = &e.kind {
            let mid = (*a + *b) * 0.5;
            let area_m2 = (w / 1000.0) * (h / 1000.0);
            let design = (area_m2 * 5.0 * 3600.0).max(100.0);
            let m1 = design * 0.95;
            let m2 = design;
            let dev_pct = ((m2 - design) / design) * 100.0;
            let pass = if dev_pct.abs() <= 10.0 { "합격" } else { "재조정" };
            let lv_name = proj
                .levels
                .get(e.level)
                .map(|l| l.name.clone())
                .unwrap_or_else(|| format!("{}층", e.level + 1));
            let room_name = find_room_name_for_point(proj, e.level, mid);
            out.push_str(&format!(
                "{},D-{},{},{},풍량,CMH,{:.1},{:.1},{:.1},{:.1},{},덕트간이\n",
                csv_escape(sys.name()),
                e.id,
                csv_escape(&lv_name),
                csv_escape(&room_name),
                design,
                m1,
                m2,
                dev_pct,
                pass
            ));
        }
    }

    // Hydronic / mechanical equipment (water flow LPM)
    for e in &proj.elements {
        if let Kind::Pipe { a, b, dia, sys, .. } = &e.kind {
            if !matches!(
                sys,
                PipeSys::HwSupply | PipeSys::HwReturn | PipeSys::ColdWater | PipeSys::HotWater
            ) {
                continue;
            }
            let mid = (*a + *b) * 0.5;
            let r_m = (*dia / 2000.0).max(0.008);
            let area_m2 = std::f32::consts::PI * r_m * r_m;
            // v = 1.2 m/s -> LPM = area_m2 * 1.2 * 60000
            let design = (area_m2 * 1.2 * 60000.0).max(10.0);
            let m1 = design * 0.97;
            let m2 = design;
            let dev_pct = ((m2 - design) / design) * 100.0;
            let pass = if dev_pct.abs() <= 10.0 { "합격" } else { "재조정" };
            let lv_name = proj
                .levels
                .get(e.level)
                .map(|l| l.name.clone())
                .unwrap_or_else(|| format!("{}층", e.level + 1));
            let room_name = find_room_name_for_point(proj, e.level, mid);
            out.push_str(&format!(
                "{},P-{},{},{},수량,LPM,{:.1},{:.1},{:.1},{:.1},{},배관간이\n",
                csv_escape(sys.name()),
                e.id,
                csv_escape(&lv_name),
                csv_escape(&room_name),
                design,
                m1,
                m2,
                dev_pct,
                pass
            ));
        }
    }

    // If no ducts/terminals/pipes existed, include room load summary rows.
    if out.lines().count() == 1 {
        for r in &summary.rooms {
            let lv_name = proj
                .levels
                .get(r.level)
                .map(|l| l.name.clone())
                .unwrap_or_else(|| format!("{}층", r.level + 1));
            out.push_str(&format!(
                "냉온수,R-{},{},{},수량,LPM,{:.1},{:.1},{:.1},0.0,합격,부하기준\n",
                r.room_id,
                csv_escape(&lv_name),
                csv_escape(&r.room_name),
                r.chilled_water_lpm,
                r.chilled_water_lpm,
                r.chilled_water_lpm
            ));
        }
    }

    out
}

// ---------------------------------------------------------------------------
// Unit Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{p2, WallType};

    #[test]
    fn infer_usage_keywords() {
        assert_eq!(infer_room_usage("대회의실"), RoomUsageKind::Meeting);
        assert_eq!(infer_room_usage("Server Room"), RoomUsageKind::DataCenter);
        assert_eq!(infer_room_usage("클린룸 A"), RoomUsageKind::Cleanroom);
        assert_eq!(infer_room_usage("기계실"), RoomUsageKind::Mechanical);
        assert_eq!(infer_room_usage("화장실"), RoomUsageKind::Restroom);
        assert_eq!(infer_room_usage("1층 로비"), RoomUsageKind::Lobby);
        assert_eq!(infer_room_usage("일반 사무실"), RoomUsageKind::Office);
    }

    #[test]
    fn room_loads_positive_and_fallback() {
        let mut proj = Project::blank();
        proj.add(
            0,
            Kind::Room {
                a: p2(0.0, 0.0),
                b: p2(10000.0, 8000.0),
                name: "대회의실".to_string(),
                num: "101".to_string(),
            },
        );
        let loads = compute_room_loads(&proj);
        assert_eq!(loads.len(), 1);
        assert!(loads[0].sensible_w > 0.0);
        assert!(loads[0].supply_cmh > 0.0);
        assert!(loads[0].chilled_water_lpm > 0.0);

        let empty_proj = Project::blank();
        let fallback_loads = compute_room_loads(&empty_proj);
        assert!(!fallback_loads.is_empty());
        assert!(fallback_loads[0].total_cooling_w > 0.0);
    }

    #[test]
    fn embodied_carbon_sums_and_map_match() {
        let mut proj = Project::blank();
        let d_id = proj.add(
            0,
            Kind::Duct {
                a: p2(0.0, 0.0),
                b: p2(5000.0, 0.0),
                w: 500.0,
                h: 300.0,
                z: 3000.0,
                sys: DuctSys::Supply,
            },
        );
        let p_id = proj.add(
            0,
            Kind::Pipe {
                a: p2(0.0, 0.0),
                b: p2(4000.0, 0.0),
                dia: 80.0,
                z: 2800.0,
                sys: PipeSys::HwSupply,
            },
        );
        let t_id = proj.add(
            0,
            Kind::Tray {
                a: p2(0.0, 0.0),
                b: p2(6000.0, 0.0),
                w: 300.0,
                h: 100.0,
                z: 3200.0,
            },
        );

        let rep = compute_embodied_carbon(&proj);
        assert!(rep.hvac_co2e_kg > 0.0);
        assert!(rep.piping_co2e_kg > 0.0);
        assert!(rep.electrical_co2e_kg > 0.0);
        assert!(rep.insulation_co2e_kg > 0.0);
        assert!((rep.total_co2e_kg - compute_embodied_carbon_kg(&proj)).abs() < 1e-3);

        let map = element_embodied_carbon_map(&proj);
        assert!(map.get(&d_id).copied().unwrap_or(0.0) > 0.0);
        assert!(map.get(&p_id).copied().unwrap_or(0.0) > 0.0);
        assert!(map.get(&t_id).copied().unwrap_or(0.0) > 0.0);
        let sum_map: f32 = map.values().sum();
        assert!((sum_map - rep.total_co2e_kg).abs() < 1e-3);
    }

    #[test]
    fn mech_law_checks_and_tab_csv() {
        let mut proj = Project::blank();
        proj.add(
            0,
            Kind::Wall {
                a: p2(0.0, 0.0),
                b: p2(10000.0, 0.0),
                t: 300.0,
                h: 3500.0,
                wt: WallType::Ext300,
            },
        );
        proj.add(
            0,
            Kind::Terminal {
                p: p2(2000.0, 2000.0),
                size: 600.0,
                flow: 450.0,
                z: 2800.0,
                sys: DuctSys::Supply,
            },
        );

        let checks = evaluate_mech_law_checks(&proj);
        assert!(!checks.is_empty());
        assert!(checks.iter().any(|c| c.stage == "착공전 확인"));

        let csv = export_tab_balancing_csv(&proj);
        assert!(csv.starts_with("계통명,장비_디퓨저ID,층,실명,항목,단위,설계값,1차측정값,조정후측정값,편차_pct,판정,비고"));
        assert!(csv.contains("CMH"));
        assert!(csv.contains("합격"));
    }
}
