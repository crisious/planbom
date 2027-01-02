//! Korean 3-way unit rate estimating engine (재료비/노무비/경비 일위대가),
//! coupled ancillary takeoffs (insulation, painting, sleeves, fire sealant),
//! indirect cost summary sheet (갑지 원가계산서), and PPS C3R XML / CSV export.
//! Pure Rust: 100% compatible with both desktop and `wasm32` (no `std::fs`).

use crate::autoroute;
use crate::i18n::t;
use crate::model::{Kind, Project};
use crate::theme;
use eframe::egui;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// 3-way unit rate (재료비, 노무비, 경비) aligned with Korean Standard Poomsem (표준품셈).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct UnitRate3 {
    pub code: String,
    pub category: String,
    pub name: String,
    pub spec: String,
    pub unit: String,
    pub mat_unit: f64,
    pub lab_unit: f64,
    pub exp_unit: f64,
}

impl UnitRate3 {
    pub fn total_unit(&self) -> f64 {
        self.mat_unit + self.lab_unit + self.exp_unit
    }
}

/// Surcharge configuration for labor and material waste factors.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SurchargeConfig {
    /// Elevation threshold in mm above which high-work labor surcharge applies (default 3600mm).
    pub high_elev_mm: f32,
    /// Labor surcharge rate for high-elevation work (e.g. 0.12 = +12%).
    pub high_elev_lab_rate: f64,
    /// Labor surcharge rate for narrow/pit work (e.g. 0.10 = +10%).
    pub tight_space_lab_rate: f64,
    /// Labor surcharge rate for remodel/night work (e.g. 0.0 = 0%, 0.25 = +25%).
    pub night_remodel_lab_rate: f64,
    /// Material waste/loss rate for piping (default 0.03 = 3%).
    pub pipe_mat_loss_rate: f64,
    /// Material waste/loss rate for sheet-metal ducts (default 0.12 = 12%).
    pub duct_mat_loss_rate: f64,
}

impl Default for SurchargeConfig {
    fn default() -> Self {
        Self {
            high_elev_mm: 3600.0,
            high_elev_lab_rate: 0.12,
            tight_space_lab_rate: 0.0,
            night_remodel_lab_rate: 0.0,
            pipe_mat_loss_rate: 0.03,
            duct_mat_loss_rate: 0.12,
        }
    }
}

impl SurchargeConfig {
    /// Combined labor surcharge multiplier for an element at elevation `z_mm`.
    pub fn labor_multiplier(&self, z_mm: f32) -> f64 {
        let mut add = self.tight_space_lab_rate + self.night_remodel_lab_rate;
        if z_mm >= self.high_elev_mm {
            add += self.high_elev_lab_rate;
        }
        1.0 + add.max(0.0)
    }
}

/// Indirect cost rates for the Korean cost summary sheet (원가계산서 갑지).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct IndirectRates {
    /// 간접노무비율 (applied to 직접노무비).
    pub indirect_labor_rate: f64,
    /// 산재/고용보험료율 (applied to 노무비 합계).
    pub insurance_rate: f64,
    /// 산업안전보건관리비율 (applied to 재료비+직접노무비).
    pub safety_rate: f64,
    /// 환경보전비율 (applied to 순공사원가 직비).
    pub env_rate: f64,
    /// 일반관리비율 (applied to 순공사원가).
    pub general_mgmt_rate: f64,
    /// 이윤율 (applied to 노무비+경비+일반관리비).
    pub profit_rate: f64,
    /// 부가가치세율 (default 0.10 = 10%).
    pub vat_rate: f64,
}

impl Default for IndirectRates {
    fn default() -> Self {
        Self {
            indirect_labor_rate: 0.145,
            insurance_rate: 0.048,
            safety_rate: 0.021,
            env_rate: 0.005,
            general_mgmt_rate: 0.06,
            profit_rate: 0.12,
            vat_rate: 0.10,
        }
    }
}

/// Top-level configuration for Korean estimating.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct EstimateConfig {
    pub surcharge: SurchargeConfig,
    pub indirect: IndirectRates,
    /// Default insulation thickness in mm for pipes and ducts.
    pub insul_t_mm: f32,
    /// Include coupled pipe/duct painting cost.
    pub include_painting: bool,
    /// Include wall-penetration sleeve and fire-sealant cost.
    pub include_sleeves: bool,
}

impl Default for EstimateConfig {
    fn default() -> Self {
        Self {
            surcharge: SurchargeConfig::default(),
            indirect: IndirectRates::default(),
            insul_t_mm: 25.0,
            include_painting: true,
            include_sleeves: true,
        }
    }
}

/// One detailed line item in the bill of quantities (을지 세부 내역서).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct EstimateLine {
    pub code: String,
    pub category: String,
    pub name: String,
    pub spec: String,
    pub unit: String,
    pub qty: f64,
    pub mat_unit: f64,
    pub lab_unit: f64,
    pub exp_unit: f64,
    pub mat_amt: f64,
    pub lab_amt: f64,
    pub exp_amt: f64,
    pub total_amt: f64,
    pub basis: String,
}

// Keep the model unit until the unit rate has been applied. For example,
// 1_001_000 mm² × 11_500 / 1_000_000 is exactly 11_511.5 won, whereas
// first converting the area to 1.001 m² puts the product below the half.
enum BillQuantity {
    InBillUnits(f64),
    SquareMm(f64),
}
impl From<f64> for BillQuantity {
    fn from(value: f64) -> Self { Self::InBillUnits(value) }
}

// Products of measured lengths may include pi or non-integral dimensions.
// Sum small terms first, in a reproducible order, retaining their residual.
fn finish_sum(mut terms: Vec<f64>) -> f64 {
    terms.sort_unstable_by(f64::total_cmp);
    let (mut sum, mut residual) = (0., 0.);
    for term in terms {
        let next = sum + term;
        residual += if sum >= term { (sum - next) + term } else { (term - next) + sum };
        sum = next;
    }
    sum + residual
}

impl EstimateLine {
    #[allow(clippy::too_many_arguments)]
    fn new(
        code: impl Into<String>,
        category: impl Into<String>,
        name: impl Into<String>,
        spec: impl Into<String>,
        unit: impl Into<String>,
        qty: impl Into<BillQuantity>,
        mat_unit: f64,
        lab_unit: f64,
        exp_unit: f64,
        lab_mult: f64,
        basis: impl Into<String>,
    ) -> Self {
        let (raw, scale) = match qty.into() {
            BillQuantity::InBillUnits(q) => (q.max(0.), 1.),
            BillQuantity::SquareMm(q) => (q.max(0.), 1_000_000.),
        };
        let q = raw / scale;
        let amount = |unit: f64| (raw * unit / scale).round();
        let lu = (lab_unit * lab_mult).round();
        let mat_amt = amount(mat_unit);
        let lab_amt = amount(lu);
        let exp_amt = amount(exp_unit);
        let total_amt = mat_amt + lab_amt + exp_amt;
        Self {
            code: code.into(),
            category: category.into(),
            name: name.into(),
            spec: spec.into(),
            unit: unit.into(),
            qty: q,
            mat_unit,
            lab_unit: lu,
            exp_unit,
            mat_amt,
            lab_amt,
            exp_amt,
            total_amt,
            basis: basis.into(),
        }
    }
}

/// Indirect cost summary sheet (갑지 원가계산서).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct CostSummarySheet {
    pub direct_material: f64,
    pub direct_labor: f64,
    pub direct_expense: f64,
    pub indirect_labor: f64,
    pub insurance: f64,
    pub safety_mgmt: f64,
    pub env_preservation: f64,
    pub net_construction_cost: f64,
    pub general_mgmt: f64,
    pub profit: f64,
    pub supply_price: f64,
    pub vat: f64,
    pub grand_total: f64,
}

impl CostSummarySheet {
    pub fn from_direct(mat: f64, lab: f64, exp: f64, r: &IndirectRates) -> Self {
        let indirect_labor = (lab * r.indirect_labor_rate).round();
        let labor_sum = lab + indirect_labor;
        let insurance = (labor_sum * r.insurance_rate).round();
        let safety_mgmt = ((mat + lab) * r.safety_rate).round();
        let direct_sum = mat + lab + exp;
        let env_preservation = (direct_sum * r.env_rate).round();
        let net_construction_cost =
            mat + labor_sum + exp + insurance + safety_mgmt + env_preservation;
        let general_mgmt = (net_construction_cost * r.general_mgmt_rate).round();
        let profit = ((labor_sum + exp + insurance + safety_mgmt + env_preservation + general_mgmt)
            * r.profit_rate)
            .round();
        let supply_price = net_construction_cost + general_mgmt + profit;
        let vat = (supply_price * r.vat_rate).round();
        let grand_total = supply_price + vat;
        Self {
            direct_material: mat,
            direct_labor: lab,
            direct_expense: exp,
            indirect_labor,
            insurance,
            safety_mgmt,
            env_preservation,
            net_construction_cost,
            general_mgmt,
            profit,
            supply_price,
            vat,
            grand_total,
        }
    }
}

/// Complete output of the Korean estimating engine.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct KoreanEstimate {
    #[serde(default)]
    pub basis:Vec<String>,
    pub lines: Vec<EstimateLine>,
    pub summary: CostSummarySheet,
    pub sleeve_count: usize,
    pub high_elev_elements: usize,
    pub insul_area_m2: f64,
    pub insul_vol_m3: f64,
    pub paint_area_m2: f64,
}

fn pipe_unit_rate(dia_mm: f32) -> UnitRate3 {
    let (mat, lab, exp, spec) = if dia_mm <= 32.0 {
        (6500.0, 9800.0, 1200.0, format!("{}A", dia_mm.round() as i32))
    } else if dia_mm <= 65.0 {
        (12800.0, 14500.0, 1800.0, format!("{}A", dia_mm.round() as i32))
    } else if dia_mm <= 100.0 {
        (24500.0, 22000.0, 2900.0, format!("{}A", dia_mm.round() as i32))
    } else {
        (41000.0, 32500.0, 4500.0, format!("{}A", dia_mm.round() as i32))
    };
    UnitRate3 {
        code: format!("M-P-{:03}", dia_mm.round() as i32),
        category: "배관공사".into(),
        name: "강관 배관 설치".into(),
        spec,
        unit: "m".into(),
        mat_unit: mat,
        lab_unit: lab,
        exp_unit: exp,
    }
}

/// Compute Korean 3-way estimate, ancillary work, and cost summary sheet from `proj`.
pub fn compute_korean_estimate(proj: &Project, cfg: &EstimateConfig) -> KoreanEstimate {
    estimate_with_risers(proj, cfg, proj)
}

/// A partial budget owns exactly the links starting on its storeys.
/// Resolve links before slicing. Slicing first drops cross-budget pairs
/// and can introduce new pairings when a landing has been filtered out.
pub(crate) fn estimate_with_risers(proj: &Project, cfg: &EstimateConfig, building: &Project) -> KoreanEstimate {
    estimate_for_runs(proj, cfg, building, &building.run_table)
}

/// During draft scoring the current run is not yet installed in the project.
/// Prefer that row, retaining previously recorded choices on the other floors.
pub(crate) fn estimate_for_runs(proj: &Project, cfg: &EstimateConfig, building: &Project, runs: &crate::runtable::RunTable) -> KoreanEstimate {
    let fab=crate::fabspool::quantities(building,runs);
    estimate_resolved(proj, cfg, building, runs, &fab,
        &crate::mepnet::vertical_links(proj), &crate::mepnet::riser_links(building))
}
pub(crate) fn estimate_resolved(proj:&Project,cfg:&EstimateConfig,building:&Project,runs:&crate::runtable::RunTable,graph_bill:&crate::fabspool::FabSpoolReport,
    vertical: &[crate::mepnet::VerticalLink], risers: &[crate::mepnet::RiserLink],
) -> KoreanEstimate {
    let mut lines: Vec<EstimateLine> = Vec::new();

    let mut wall_area_mm2 = 0.0f64;
    let mut col_vol_m3 = 0.0f64;
    let mut door_cnt = 0usize;
    let mut win_cnt = 0usize;

    let mut duct_weight_by_gauge: BTreeMap<String, (f64, f64)> = BTreeMap::new(); // (kg, weighted_z_sum)
    let mut duct_flanges = 0usize;
    let mut duct_hangers = 0usize;

    let mut pipe_by_dia: BTreeMap<i32, (f64, f64)> = BTreeMap::new(); // (len_mm, weighted_z_sum)

    let mut tray_len_mm = 0.0f64;
    let mut tray_z_sum = 0.0f64;
    // 4C W2: communication trays are billed on their own line
    let mut comm_len_mm = 0.0f64;
    let mut comm_z_sum = 0.0f64;
    let mut equip_cnt = 0usize;
    let mut terminal_cnt = 0usize;
    let mut light_cnt = 0usize;
    let mut sprinkler_cnt = 0usize;
    let mut panel_cnt = 0usize;
    let mut high_elev_elements = 0usize;

    // Horizontal segments, fixture drops and risers share the same physical
    // units. Do not round each segment or its displayed SI conversion.
    let t = cfg.insul_t_mm.max(0.) as f64;
    let (mut areas, mut volumes, mut paint, mut fire) = (vec![], vec![], vec![], vec![]);
    use crate::mepnet::RunClass;
    let mut add_finish = |level: usize, class, w: f32, h: f32, length: f32| {
        let props = crate::mepdim::sys_props(class, crate::mepdim::selected(building, runs, level, "fire_insulation"));
        let mm = length as f64;
        match class {
            RunClass::Duct(_) if props.insulated => {
                let sides = w as f64 + h as f64;
                areas.push(2. * (sides + 4. * t) * mm);
                volumes.push(2. * (sides + 2. * t) * t * mm);
            }
            RunClass::Pipe(sys) => {
                let Some(dim) = crate::mepdim::for_system(sys, w) else { return };
                let dia = dim.od as f64;
                let pi = std::f64::consts::PI;
                if props.painted { paint.push(pi * dia * mm); }
                if !props.insulated { return; }
                let area = pi * (dia + 2. * t) * mm;
                if sys == crate::model::PipeSys::Fire { fire.push(area); }
                areas.push(area);
                volumes.push(pi * t * (dia + t) * mm);
            }
            _ => {}
        }
    };
    for e in &proj.elements {
        match &e.kind {
            Kind::Wall { a, b, h, .. } => {
                wall_area_mm2 += a.dist(*b) as f64 * *h as f64;
            }
            Kind::Column { w, d, h, .. } => {
                col_vol_m3 += (*w as f64 / 1000.0) * (*d as f64 / 1000.0) * (*h as f64 / 1000.0);
            }
            Kind::Door { .. } => door_cnt += 1,
            Kind::Window { .. } => win_cnt += 1,
            Kind::Duct { a, b, w, h, z, sys } => {
                let len_mm = a.dist(*b);
                let spec = autoroute::duct_sheet_metal_spec(*w, *h, len_mm);
                let gauge = format!("{:.1}T", spec.thickness_mm);
                let entry = duct_weight_by_gauge.entry(gauge).or_insert((0.0, 0.0));
                entry.0 += spec.weight_kg as f64;
                entry.1 += spec.weight_kg as f64 * (*z as f64);
                duct_flanges += spec.flanges;
                duct_hangers += spec.hangers;
                if *z >= cfg.surcharge.high_elev_mm {
                    high_elev_elements += 1;
                }
                add_finish(e.level, RunClass::Duct(*sys), *w, *h, len_mm);
            }
            Kind::Pipe { a, b, dia, z, sys } => {
                let len_mm = a.dist(*b);
                let key = dia.round() as i32;
                let entry = pipe_by_dia.entry(key).or_insert((0.0, 0.0));
                entry.0 += len_mm as f64;
                entry.1 += len_mm as f64 * (*z as f64);
                if *z >= cfg.surcharge.high_elev_mm {
                    high_elev_elements += 1;
                }
                add_finish(e.level, RunClass::Pipe(*sys), *dia, *dia, len_mm);
            }
            Kind::Tray { a, b, z, sys, .. } => {
                let len_mm = a.dist(*b) as f64;
                if sys.is_power() {
                    tray_len_mm += len_mm;
                    tray_z_sum += len_mm * (*z as f64);
                } else {
                    comm_len_mm += len_mm;
                    comm_z_sum += len_mm * (*z as f64);
                }
                if *z >= cfg.surcharge.high_elev_mm {
                    high_elev_elements += 1;
                }
            }
            Kind::Equip { .. } => equip_cnt += 1,
            Kind::Terminal { z, .. } => {
                terminal_cnt += 1;
                if *z >= cfg.surcharge.high_elev_mm {
                    high_elev_elements += 1;
                }
            }
            Kind::Light { z, .. } => {
                light_cnt += 1;
                if *z >= cfg.surcharge.high_elev_mm {
                    high_elev_elements += 1;
                }
            }
            Kind::Sprinkler { z, .. } => {
                sprinkler_cnt += 1;
                if *z >= cfg.surcharge.high_elev_mm {
                    high_elev_elements += 1;
                }
            }
            Kind::Panel { .. } => panel_cnt += 1,
            _ => {}
        }
    }

    // 1. Architecture
    if wall_area_mm2 > 0.0 {
        lines.push(EstimateLine::new(
            "A-W-001", "건축공사", "벽체 마감 및 조적", "표준 벽체", "m2",
            BillQuantity::SquareMm(wall_area_mm2), 32000.0, 28000.0, 3500.0, 1.0, "벽체 길이x높이 모델 산출",
        ));
    }
    if col_vol_m3 > 0.0 {
        lines.push(EstimateLine::new(
            "A-C-001", "건축공사", "철근콘크리트 기둥", "구조 기둥", "m3",
            col_vol_m3, 145000.0, 68000.0, 18000.0, 1.0, "기둥 단면x높이 모델 산출",
        ));
    }
    if door_cnt > 0 {
        lines.push(EstimateLine::new(
            "A-D-001", "건축공사", "방화/일반 문 설치", "표준 문", "EA",
            door_cnt as f64, 280000.0, 95000.0, 12000.0, 1.0, "도면 수량 집계",
        ));
    }
    if win_cnt > 0 {
        lines.push(EstimateLine::new(
            "A-WN-001", "건축공사", "알루미늄 창호 설치", "표준 창", "EA",
            win_cnt as f64, 210000.0, 72000.0, 9000.0, 1.0, "도면 수량 집계",
        ));
    }

    // 2. Duct sheet metal (uses autoroute::duct_sheet_metal_spec + configured loss factor)
    let duct_loss_adj = (1.0 + cfg.surcharge.duct_mat_loss_rate) / autoroute::SEAM_LOSS_FACTOR as f64;
    for (gauge, (kg, z_sum)) in duct_weight_by_gauge {
        let avg_z = if kg > 0.0 { (z_sum / kg) as f32 } else { 0.0 };
        let lab_mult = cfg.surcharge.labor_multiplier(avg_z);
        let adj_kg = kg * duct_loss_adj;
        lines.push(EstimateLine::new(
            format!("M-D-{gauge}"),
            "덕트공사",
            "아연도강판 덕트 제작/설치",
            gauge,
            "kg",
            adj_kg,
            2400.0,
            5200.0,
            650.0,
            lab_mult,
            format!("판금 할증 {:.0}%, 평균고도 {:.0}mm", cfg.surcharge.duct_mat_loss_rate * 100.0, avg_z),
        ));
    }
    if duct_flanges > 0 {
        lines.push(EstimateLine::new(
            "M-D-FLG", "덕트공사", "덕트 플랜지 접합재", "TDC/앵글", "EA",
            duct_flanges as f64, 8500.0, 4200.0, 500.0, 1.0, "1.2m 간격 자동 산출",
        ));
    }
    if duct_hangers > 0 {
        lines.push(EstimateLine::new(
            "M-D-HNG", "덕트공사", "덕트 지지 행거", "전산볼트/찬넬", "EA",
            duct_hangers as f64, 6200.0, 8800.0, 600.0, 1.0, "2.0m 간격 자동 산출",
        ));
    }

    // 3. Piping + fittings
    let pipe_loss_mult = 1.0 + cfg.surcharge.pipe_mat_loss_rate.max(0.0);
    for (dia, (len_mm, z_sum)) in pipe_by_dia {
        let rate = pipe_unit_rate(dia as f32);
        let avg_z = if len_mm > 0.0 { (z_sum / len_mm) as f32 } else { 0.0 };
        let lab_mult = cfg.surcharge.labor_multiplier(avg_z);
        lines.push(EstimateLine::new(
            rate.code,
            rate.category,
            rate.name,
            rate.spec,
            rate.unit,
            len_mm / 1000. * pipe_loss_mult,
            rate.mat_unit,
            rate.lab_unit,
            rate.exp_unit,
            lab_mult,
            format!("배관 할증 {:.0}%, 평균고도 {:.0}mm", cfg.surcharge.pipe_mat_loss_rate * 100.0, avg_z),
        ));
    }
    // 4. Tray, Equipment, Terminals, Lights, Sprinklers, Panels
    if tray_len_mm > 0.0 {
        let avg_z = (tray_z_sum / tray_len_mm) as f32;
        lines.push(EstimateLine::new(
            "E-T-001", "전기공사", "케이블 트레이 설치", "표준 사다리형", "m",
            tray_len_mm / 1000., 22000.0, 18500.0, 2100.0, cfg.surcharge.labor_multiplier(avg_z),
            format!("평균고도 {:.0}mm", avg_z),
        ));
    }
    if comm_len_mm > 0.0 {
        let avg_z = (comm_z_sum / comm_len_mm) as f32;
        lines.push(EstimateLine::new(
            "E-T-002", "전기공사", "통신 케이블 트레이 설치", "표준 사다리형", "m",
            comm_len_mm / 1000., 22000.0, 18500.0, 2100.0, cfg.surcharge.labor_multiplier(avg_z),
            format!("평균고도 {:.0}mm", avg_z),
        ));
    }
    if equip_cnt > 0 {
        lines.push(EstimateLine::new(
            "M-EQ-001", "기계장비", "공조/기계장비 설치", "표준 장비", "EA",
            equip_cnt as f64, 1850000.0, 420000.0, 110000.0, 1.0, "도면 수량 집계",
        ));
    }
    if terminal_cnt > 0 {
        lines.push(EstimateLine::new(
            "M-AT-001", "기계장비", "디퓨저/그릴 설치", "공기 터미널", "EA",
            terminal_cnt as f64, 48000.0, 26000.0, 2200.0, 1.0, "도면 수량 집계",
        ));
    }
    if light_cnt > 0 {
        lines.push(EstimateLine::new(
            "E-L-001", "전기공사", "LED 조명기구 설치", "표준 조명", "EA",
            light_cnt as f64, 65000.0, 28000.0, 2500.0, 1.0, "도면 수량 집계",
        ));
    }
    if sprinkler_cnt > 0 {
        lines.push(EstimateLine::new(
            "F-SP-001", "소방공사", "스프링클러 헤드 설치", "상향/하향", "EA",
            sprinkler_cnt as f64, 14500.0, 18000.0, 1500.0, 1.0, "도면 수량 집계",
        ));
    }
    if panel_cnt > 0 {
        lines.push(EstimateLine::new(
            "E-PN-001", "전기공사", "분전반/전기장비 설치", "표준 반", "EA",
            panel_cnt as f64, 920000.0, 280000.0, 45000.0, 1.0, "도면 수량 집계",
        ));
    }

    // 5. Coupled ancillary work: Insulation + Cladding + Painting
    for l in vertical {
        add_finish(l.level, l.class, l.w, l.h, l.len_mm());
    }
    let owned = risers.iter().filter(|l| std::ptr::eq(proj, building) || proj.get(l.lower).is_some());
    for l in owned.clone() {
        add_finish(l.lower_level, l.class, l.w, l.h, l.len_mm);
    }
    let area_mm2 = finish_sum(areas);
    let total_insul_area = area_mm2 / 1e6;
    let total_insul_vol = finish_sum(volumes) / 1e9;
    let fire_area = finish_sum(fire) / 1e6;
    let paint_mm2 = finish_sum(paint);
    let pipe_paint_area_m2 = paint_mm2 / 1e6;
    if total_insul_area > 0.0 {
        lines.push(EstimateLine::new(
            "M-IN-001",
            "보온공사",
            "배관/덕트 보온재 시공",
            format!("두께 {:.0}mm", cfg.insul_t_mm),
            "m2",
            BillQuantity::SquareMm(area_mm2),
            11500.0,
            14200.0,
            1100.0,
            1.0,
            format!("수평, 수직, 입상 외피 면적(체적 {:.2}m3), 소화관 선택 보온 {fire_area:.5} m2", total_insul_vol),
        ));
        lines.push(EstimateLine::new(
            "M-IN-CLD",
            "보온공사",
            "보온 외장 마감(밴드/테이프)",
            "매직테이프/알루미늄",
            "m2",
            BillQuantity::SquareMm(area_mm2),
            4200.0,
            3800.0,
            300.0,
            1.0,
            "보온 면적 연동",
        ));
    }

    if cfg.include_painting && pipe_paint_area_m2 > 0.0 {
        lines.push(EstimateLine::new(
            "M-PT-001",
            "도장공사",
            "강관 방청/마감 도장",
            "조합페인트 2회",
            "m2",
            BillQuantity::SquareMm(paint_mm2),
            3800.0,
            9600.0,
            700.0,
            1.0,
            "탄소강관 수평, 수직, 입상 외표면적",
        ));
    }

    // 6. Wall x Linear MEP 2D segment intersection -> sleeves & fire sealant
    let mut sleeve_count = 0usize;
    if cfg.include_sleeves {
        sleeve_count = crate::mepeng::wall_sleeves(proj, 50.0).iter().filter(|g| {
            runs.row(g.op.level).or_else(|| building.run_table.row(g.op.level)).is_none_or(|r| r.include_sleeves)
        }).count();
        if sleeve_count > 0 {
            lines.push(EstimateLine::new(
                "M-SL-001",
                "부대공사",
                "벽체 관통 슬리브 설치",
                "강관/방수 슬리브",
                "EA",
                sleeve_count as f64,
                18500.0,
                24000.0,
                2200.0,
                1.0,
                "같은 층·벽·계통, 평면 거리와 단면 높이 틈 각 50 mm 이내는 1개 (AUTO_SLEEVES와 같은 셈)",
            ));
            lines.push(EstimateLine::new(
                "F-FS-001",
                "부대공사",
                "방화구획 실란트 마감",
                "내화 실란트",
                "EA",
                sleeve_count as f64,
                12000.0,
                16500.0,
                1400.0,
                1.0,
                "관통 슬리브 수량 연동",
            ));
        }
    }

    // Per-floor shares are selected after the complete graph and the risers
    // are resolved. Joining a sliced model first creates phantom fittings.
    let scope = (!std::ptr::eq(proj, building)).then(|| proj.elements.iter().map(|e| e.level).collect());
    let partial = scope.as_ref().map(|levels| graph_bill.share(levels));
    let fab = partial.as_ref().unwrap_or(graph_bill);
    for ((code, label), n) in [("M-FB-P", "배관"), ("M-FB-D", "덕트"), ("M-FB-T", "트레이")]
        .into_iter()
        .zip(fab.fitting_counts)
    {
        // 4C W2: the communication tray fittings get their own line below
        let n = if code == "M-FB-T" { n - fab.comm_tray_fittings } else { n };
        if n > 0 {
            lines.push(EstimateLine::new(
                code,
                "제작공사",
                format!("{label} 이음쇠"),
                "엘보/티/크로스/레듀서",
                "EA",
                n as f64,
                18500.,
                22000.,
                1800.,
                1.,
                "연결 마디 최저 ID 스풀 1회, 이경 티 가지 레듀서 제외. 예시 단가",
            ))
        }
    }
    if fab.comm_tray_fittings > 0 {
        lines.push(EstimateLine::new(
            "M-FB-TC",
            "제작공사",
            "통신 트레이 이음쇠",
            "엘보/티/크로스/레듀서",
            "EA",
            fab.comm_tray_fittings as f64,
            18500.,
            22000.,
            1800.,
            1.,
            "연결 마디 최저 ID 스풀 1회, 이경 티 가지 레듀서 제외. 예시 단가",
        ))
    }
    if fab.fire_dampers_fd > 0 {
        lines.push(EstimateLine::new(
            "F-FD-001",
            "소방공사",
            "방화댐퍼(FD) 설치",
            "방화구획 관통",
            "EA",
            fab.fire_dampers_fd as f64,
            95000.,
            48000.,
            4500.,
            1.,
            &fab.damper_note,
        ))
    }
    use crate::fabspool::{NONFIRE, SEISMIC_LONGITUDINAL_NOTE, SEISMIC_TRANSVERSE_NOTE};
    let nf = format!(
        "{NONFIRE}, {}구간 중 선택 {}구간",
        fab.nonfire_runs,
        fab.brace_runs.iter().filter(|b| b.nonfire && b.selected).count()
    );
    for (code, label, n, mat, lab, exp, desc) in [
        (
            "M-SB-T01",
            "소방 횡방향",
            fab.seismic_braces_transverse,
            42000.,
            38000.,
            3200.,
            SEISMIC_TRANSVERSE_NOTE,
        ),
        (
            "M-SB-L01",
            "소방 종방향",
            fab.seismic_braces_longitudinal,
            48000.,
            41000.,
            3500.,
            SEISMIC_LONGITUDINAL_NOTE,
        ),
        (
            "M-SB-V01",
            "소방 4방향",
            fab.four_way,
            90000.,
            79000.,
            6700.,
            "소방시설의 내진설계 기준 제11조, 1 m 초과 8 m 간격, 예비",
        ),
        (
            "M-NS-T01",
            "비소방 횡방향",
            fab.nonfire_transverse,
            42000.,
            38000.,
            3200.,
            nf.as_str(),
        ),
        (
            "M-NS-L01",
            "비소방 종방향",
            fab.nonfire_longitudinal,
            48000.,
            41000.,
            3500.,
            nf.as_str(),
        ),
    ] {
        if n > 0 || code == "M-NS-T01" && fab.nonfire_runs > 0 {
            lines.push(EstimateLine::new(
                code,
                "내진공사",
                format!("{label} 내진 버팀대"),
                desc,
                "EA",
                n as f64,
                mat,
                lab,
                exp,
                1.,
                format!("{desc}. 예시 단가"),
            ))
        }
    }
    // 8. Vertical links (heights between runs and the fixtures under them): not model
    //    elements, priced like the horizontal rows of the same size (loss and surcharge)
    let heights: BTreeMap<_, _> = proj.elements.iter().filter_map(crate::mepnet::run_of).map(|r| (r.id, r.z)).collect();
    lines.extend(link_lines(cfg, false, vertical.iter().map(|l| (l.class, l.w, l.h, l.len_mm(), heights[&l.run]))));
    // The riser is the rise between the two landings, independent of both
    // drawn stubs and the within-storey drops. Work height is floor-relative.
    lines.extend(link_lines(cfg, true, owned.map(|l| {
        let upper = building.get(l.upper).and_then(crate::mepnet::run_of).expect("riser upper landing");
        (l.class, l.w, l.h, l.len_mm, upper.base)
    })));

    let direct_mat: f64 = lines.iter().map(|l| l.mat_amt).sum();
    let direct_lab: f64 = lines.iter().map(|l| l.lab_amt).sum();
    let direct_exp: f64 = lines.iter().map(|l| l.exp_amt).sum();
    let summary = CostSummarySheet::from_direct(direct_mat, direct_lab, direct_exp, &cfg.indirect);

    let i=&cfg.indirect;
    let c=&cfg.surcharge;
    let pct=|n:f64|format!("{:.4}",n*100.).trim_end_matches('0').trim_end_matches('.').to_string();
    let basis=vec![
        "프로그램 내장 예시 단가. 표준품셈이나 실제 견적가가 아님.".into(),
        format!("간접노무비 {}%, 보험료 {}%, 안전관리비 {}%, 환경보전비 {}%, 일반관리비 {}%, 이윤 {}%, 부가세 {}%",
            pct(i.indirect_labor_rate),pct(i.insurance_rate),pct(i.safety_rate),pct(i.env_rate),pct(i.general_mgmt_rate),pct(i.profit_rate),pct(i.vat_rate)),
        format!("고소 할증 {}% ({} mm 이상), 협소 {}%, 야간 {}%, 덕트 할증 {}%, 배관 할증 {}%",
            pct(c.high_elev_lab_rate),c.high_elev_mm,pct(c.tight_space_lab_rate),pct(c.night_remodel_lab_rate),pct(c.duct_mat_loss_rate),pct(c.pipe_mat_loss_rate)),
        fab.damper_note.clone(),nf,
        format!("소화관 보온 선택 면적 {fire_area:.5} m2. 미선택 시 제외. 도장은 탄소강관만. 소방 내진 횡 {} 종 {} 4방향 {} 예비. 가지배관 고정장치 미산출, 행거 예외·설계하중·허용하중·지진분리장치 미검토.",fab.seismic_braces_transverse,fab.seismic_braces_longitudinal,fab.four_way),
        crate::mepdim::BASIS.into(),
    ];
    KoreanEstimate {
        basis,
        lines,
        summary,
        sleeve_count,
        high_elev_elements,
        insul_area_m2: total_insul_area,
        insul_vol_m3: total_insul_vol,
        paint_area_m2: if cfg.include_painting { pipe_paint_area_m2 } else { 0.0 },
    }
}

/// Basis text of the vertical link rows.
pub const VERTICAL_LINK_NOTE: &str = "높이 차로 계산한 수직 구간, 모델 요소 아님";

/// Separate batches for within-storey and between-storey links. Apply the
/// existing rates, loss and labour rules once to each system and section.
fn link_lines(cfg: &EstimateConfig, riser: bool,
    links: impl Iterator<Item = (crate::mepnet::RunClass, f32, f32, f32, f32)>,
) -> Vec<EstimateLine> {
    let (prefix, label, basis_note) = if riser {
        ("RS", "층간 입상", "두 끝의 작은 단면, 상단 층 기준, 보온·도장과 그래프 피팅 별도 합산, 전용 지지·관통 미산정")
    } else {
        ("VL", "수직 구간", VERTICAL_LINK_NOTE)
    };
    use crate::mepnet::RunClass;
    // deliverables-4: the same loss and labour surcharge as the horizontal rows; the
    // VL work height follows the supporting run, not the fixture or the duct underside.
    let mut ducts: BTreeMap<(crate::model::DuctSys, String, bool), (f64, f64)> = BTreeMap::new();
    let mut pipes: BTreeMap<(crate::model::PipeSys, i32, bool), (f64, f64)> = BTreeMap::new();
    let mut trays: BTreeMap<(crate::model::TraySys, String, bool), (f64, f64)> = BTreeMap::new();
    for (class, w, h, len, top) in links {
        // Keep different work rates apart even for the same size.
        let high = !riser && top >= cfg.surcharge.high_elev_mm;
        let z = top as f64;
        match class {
            RunClass::Duct(sys) => {
                let spec = autoroute::duct_sheet_metal_spec(w, h, len);
                let e = ducts.entry((sys, format!("{:.1}T", spec.thickness_mm), high)).or_insert((0.0, 0.0));
                e.0 += spec.weight_kg as f64;
                e.1 += spec.weight_kg as f64 * z;
            }
            RunClass::Pipe(sys) => {
                let e = pipes.entry((sys, w.round() as i32, high)).or_insert((0.0, 0.0));
                e.0 += len as f64;
                e.1 += len as f64 * z;
            }
            RunClass::Tray(sys) => {
                let e = trays.entry((sys, format!("{:.0}x{:.0}", w, h), high)).or_insert((0.0, 0.0));
                e.0 += len as f64;
                e.1 += len as f64 * z;
            }
        }
    }
    let avg = |(q, zq): (f64, f64)| if q > 0.0 { (zq / q) as f32 } else { 0.0 };
    let duct_loss_adj = (1.0 + cfg.surcharge.duct_mat_loss_rate) / autoroute::SEAM_LOSS_FACTOR as f64;
    let pipe_loss_mult = 1.0 + cfg.surcharge.pipe_mat_loss_rate.max(0.0);
    let mut out = Vec::new();
    for ((sys, gauge, _), v) in ducts {
        let z = avg(v);
        let basis = format!("{basis_note}, 판금 할증 {:.0}%, 평균고도 {z:.0}mm", cfg.surcharge.duct_mat_loss_rate * 100.0);
        out.push(EstimateLine::new(if riser { format!("M-D-RS-{sys:?}-{gauge}") } else { format!("M-D-VL-{gauge}") }, "덕트공사", format!("{label} 덕트 ({})", sys.name()), gauge, "kg", v.0 * duct_loss_adj, 2400.0, 5200.0, 650.0, cfg.surcharge.labor_multiplier(z), basis));
    }
    for ((sys, dia, _), v) in pipes {
        let metres = v.0 / 1000.;
        let rate = pipe_unit_rate(dia as f32);
        let z = avg(v);
        let raw = if riser { format!(", 실연장 {:.3}m", metres) } else { String::new() };
        let basis = format!("{basis_note}{raw}, 배관 할증 {:.0}%, 평균고도 {z:.0}mm", cfg.surcharge.pipe_mat_loss_rate * 100.0);
        out.push(EstimateLine::new(if riser { format!("{}-RS-{sys:?}", rate.code) } else { format!("{}-VL", rate.code) }, rate.category, format!("{label} 배관 ({})", sys.name()), rate.spec, rate.unit, metres * pipe_loss_mult, rate.mat_unit, rate.lab_unit, rate.exp_unit, cfg.surcharge.labor_multiplier(z), basis));
    }
    for ((sys, spec, _), v) in trays {
        let z = avg(v);
        let (code, name) = if sys.is_power() { (format!("E-T-{prefix}-{spec}"), format!("{label} 케이블 트레이")) } else { (format!("E-T-{prefix}-C-{spec}"), format!("{label} 통신 케이블 트레이")) };
        out.push(EstimateLine::new(code, "전기공사", name, spec, "m", v.0 / 1000., 22000.0, 18500.0, 2100.0, cfg.surcharge.labor_multiplier(z), format!("{basis_note}, 평균고도 {z:.0}mm")));
    }
    out
}

fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// Export PPS-compatible C3R XML string (조달청 공사원가호환규격 스타일).
pub fn export_c3r_xml(est: &KoreanEstimate, project_name: &str) -> String {
    let mut out = String::new();
    out.push_str("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n");
    out.push_str("<C3R version=\"1.0\">\n");
    out.push_str(&format!(
        "  <ProjectHeader name=\"{}\" currency=\"KRW\" lines=\"{}\" />\n",
        xml_escape(project_name),
        est.lines.len()
    ));
    let s = &est.summary;
    out.push_str(&format!("  <Basis>자체 형식, 조달청 배포 규격과 대조하지 않음. {}</Basis>\n",xml_escape(&est.basis.join(" / "))));
    out.push_str("  <CostSummary>\n");
    out.push_str(&format!("    <DirectMaterial>{:.0}</DirectMaterial>\n", s.direct_material));
    out.push_str(&format!("    <DirectLabor>{:.0}</DirectLabor>\n", s.direct_labor));
    out.push_str(&format!("    <DirectExpense>{:.0}</DirectExpense>\n", s.direct_expense));
    out.push_str(&format!("    <IndirectLabor>{:.0}</IndirectLabor>\n", s.indirect_labor));
    out.push_str(&format!("    <Insurance>{:.0}</Insurance>\n", s.insurance));
    out.push_str(&format!("    <SafetyMgmt>{:.0}</SafetyMgmt>\n", s.safety_mgmt));
    out.push_str(&format!("    <EnvPreservation>{:.0}</EnvPreservation>\n", s.env_preservation));
    out.push_str(&format!("    <NetConstructionCost>{:.0}</NetConstructionCost>\n", s.net_construction_cost));
    out.push_str(&format!("    <GeneralMgmt>{:.0}</GeneralMgmt>\n", s.general_mgmt));
    out.push_str(&format!("    <Profit>{:.0}</Profit>\n", s.profit));
    out.push_str(&format!("    <SupplyPrice>{:.0}</SupplyPrice>\n", s.supply_price));
    out.push_str(&format!("    <VAT>{:.0}</VAT>\n", s.vat));
    out.push_str(&format!("    <GrandTotal>{:.0}</GrandTotal>\n", s.grand_total));
    out.push_str("  </CostSummary>\n");
    out.push_str("  <UnitRateLines>\n");
    for l in &est.lines {
        out.push_str(&format!(
            "    <Line code=\"{}\" category=\"{}\" name=\"{}\" spec=\"{}\" unit=\"{}\" qty=\"{:.3}\" matUnit=\"{:.0}\" labUnit=\"{:.0}\" expUnit=\"{:.0}\" matAmt=\"{:.0}\" labAmt=\"{:.0}\" expAmt=\"{:.0}\" totalAmt=\"{:.0}\" basis=\"{}\" />\n",
            xml_escape(&l.code),
            xml_escape(&l.category),
            xml_escape(&l.name),
            xml_escape(&l.spec),
            xml_escape(&l.unit),
            l.qty,
            l.mat_unit,
            l.lab_unit,
            l.exp_unit,
            l.mat_amt,
            l.lab_amt,
            l.exp_amt,
            l.total_amt,
            xml_escape(&l.basis)
        ));
    }
    out.push_str("  </UnitRateLines>\n");
    out.push_str("</C3R>\n");
    out
}

/// Export UTF-8 CSV containing the summary sheet (갑지) and detailed lines (을지).
/// Stage 5 O12: the sections are formatted here and the file is written by `csv_file`.
pub fn export_estimate_csv(est: &KoreanEstimate) -> String {
    let body = estimate_csv_body(est);
    let mut rec = crate::model::csv_records(&body);
    let head = rec.remove(0);
    crate::model::csv_file(&head.iter().map(String::as_str).collect::<Vec<_>>(), &rec)
}

pub(crate) fn estimate_csv_body(est: &KoreanEstimate) -> String {
    use crate::model::csv_text;
    let mut out = String::new();
    let s = &est.summary;
    out.push_str("[갑지 원가계산서]\n");
    out.push_str(&format!("계산 근거,{}\n",csv_text(&est.basis.join(" / "))));
    out.push_str("항목,금액(원)\n");
    out.push_str(&format!("직접재료비,{:.0}\n", s.direct_material));
    out.push_str(&format!("직접노무비,{:.0}\n", s.direct_labor));
    out.push_str(&format!("직접경비,{:.0}\n", s.direct_expense));
    out.push_str(&format!("간접노무비,{:.0}\n", s.indirect_labor));
    out.push_str(&format!("산재/고용보험료,{:.0}\n", s.insurance));
    out.push_str(&format!("산업안전보건관리비,{:.0}\n", s.safety_mgmt));
    out.push_str(&format!("환경보전비,{:.0}\n", s.env_preservation));
    out.push_str(&format!("순공사원가,{:.0}\n", s.net_construction_cost));
    out.push_str(&format!("일반관리비,{:.0}\n", s.general_mgmt));
    out.push_str(&format!("이윤,{:.0}\n", s.profit));
    out.push_str(&format!("공급가액,{:.0}\n", s.supply_price));
    out.push_str(&format!("부가가치세,{:.0}\n", s.vat));
    out.push_str(&format!("총공사비,{:.0}\n\n", s.grand_total));

    out.push_str("[을지 세부내역서]\n");
    out.push_str("코드,공종,품명,규격,단위,수량,재료비단가,재료비금액,노무비단가,노무비금액,경비단가,경비금액,합계금액,산출근거\n");
    for l in &est.lines {
        out.push_str(&format!(
            "{},{},{},{},{},{:.3},{:.0},{:.0},{:.0},{:.0},{:.0},{:.0},{:.0},{}\n",
            csv_text(&l.code),
            csv_text(&l.category),
            csv_text(&l.name),
            csv_text(&l.spec),
            csv_text(&l.unit),
            l.qty,
            l.mat_unit,
            l.mat_amt,
            l.lab_unit,
            l.lab_amt,
            l.exp_unit,
            l.exp_amt,
            l.total_amt,
            csv_text(&l.basis)
        ));
    }
    out
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KEstimateTab {
    Detail,
    Summary,
}

#[derive(Clone, Debug, PartialEq)]
pub enum KEstimateAction {
    ExportCsv(String),
    ExportC3rXml(String),
}

pub struct KEstimateUi {
    pub open: bool,
    pub tab: KEstimateTab,
    pub config: EstimateConfig,
    pub last_status: String,
}

impl Default for KEstimateUi {
    fn default() -> Self {
        Self {
            open: false,
            tab: KEstimateTab::Detail,
            config: EstimateConfig::default(),
            last_status: String::new(),
        }
    }
}

fn fmt_won(v: f64) -> String {
    let n = v.round() as i64;
    let s = n.abs().to_string();
    let mut out = String::new();
    for (i, ch) in s.chars().rev().enumerate() {
        if i > 0 && i % 3 == 0 {
            out.push(',');
        }
        out.push(ch);
    }
    if n < 0 {
        out.push('-');
    }
    out.chars().rev().collect()
}

/// Show the interactive Korean estimating window.
pub fn show_window(
    ctx: &egui::Context,
    proj: &Project,
    ui_state: &mut KEstimateUi,
) -> Option<KEstimateAction> {
    if !ui_state.open {
        return None;
    }
    let mut action = None;
    let mut open = ui_state.open;
    let est = compute_korean_estimate(proj, &ui_state.config);

    egui::Window::new(t("한국형 3분할 적산 / 원가계산서", "Korean 3-Way Estimate / Cost Sheet"))
        .open(&mut open)
        .default_size([860.0, 560.0])
        .show(ctx, |ui| {
            for s in &est.basis { ui.label(s); }
            // Controls row
            ui.horizontal_wrapped(|ui| {
                ui.label(t("고소 할증(mm):", "High Elev(mm):"));
                ui.add(egui::Slider::new(&mut ui_state.config.surcharge.high_elev_mm, 2400.0..=6000.0));
                ui.label(t("보온 두께(mm):", "Insul(mm):"));
                ui.add(egui::Slider::new(&mut ui_state.config.insul_t_mm, 0.0..=75.0));
                ui.checkbox(&mut ui_state.config.include_painting, t("도장 포함", "Painting"));
                ui.checkbox(&mut ui_state.config.include_sleeves, t("슬리브/방화 포함", "Sleeves/Fire"));
                if ui_state.config.include_sleeves && proj.run_table.rows.iter().any(|r| !r.include_sleeves) {
                    ui.label(t("브리프에서 뺀 층은 제외", "Except floors excluded in the brief"));
                }
            });
            ui.horizontal(|ui| {
                ui.label(t("고소 노무할증(%):", "High Labor(%):"));
                let mut hi_pct = ui_state.config.surcharge.high_elev_lab_rate * 100.0;
                if ui.add(egui::Slider::new(&mut hi_pct, 0.0..=30.0)).changed() {
                    ui_state.config.surcharge.high_elev_lab_rate = hi_pct / 100.0;
                }
                ui.label(t("배관 자재할증(%):", "Pipe Loss(%):"));
                let mut p_pct = ui_state.config.surcharge.pipe_mat_loss_rate * 100.0;
                if ui.add(egui::Slider::new(&mut p_pct, 0.0..=15.0)).changed() {
                    ui_state.config.surcharge.pipe_mat_loss_rate = p_pct / 100.0;
                }
                ui.label(t("덕트 자재할증(%):", "Duct Loss(%):"));
                let mut d_pct = ui_state.config.surcharge.duct_mat_loss_rate * 100.0;
                if ui.add(egui::Slider::new(&mut d_pct, 0.0..=25.0)).changed() {
                    ui_state.config.surcharge.duct_mat_loss_rate = d_pct / 100.0;
                }
            });
            ui.separator();

            // Tabs and export buttons
            ui.horizontal(|ui| {
                ui.selectable_value(&mut ui_state.tab, KEstimateTab::Detail, t("을지 (세부 내역서)", "Detail BOQ"));
                ui.selectable_value(&mut ui_state.tab, KEstimateTab::Summary, t("갑지 (원가계산서)", "Cost Summary"));
                ui.separator();
                if ui.button(t("CSV 내보내기", "Export CSV")).clicked() {
                    let csv = export_estimate_csv(&est);
                    action = Some(KEstimateAction::ExportCsv(csv));
                }
                if ui.button(t("C3R XML 내보내기", "Export C3R XML")).clicked() {
                    let xml = export_c3r_xml(&est, &proj.name);
                    action = Some(KEstimateAction::ExportC3rXml(xml));
                }
                if !ui_state.last_status.is_empty() {
                    ui.colored_label(theme::TEXT_DIM, &ui_state.last_status);
                }
            });
            ui.separator();

            match ui_state.tab {
                KEstimateTab::Detail => {
                    egui::ScrollArea::both().show(ui, |ui| {
                        egui::Grid::new("kest_detail_grid")
                            .striped(true)
                            .spacing([8.0, 3.0])
                            .show(ui, |ui| {
                                for h in [
                                    t("공종", "Category"),
                                    t("품명", "Item"),
                                    t("규격", "Spec"),
                                    t("단위", "Unit"),
                                    t("수량", "Qty"),
                                    t("재료비", "Mat"),
                                    t("노무비", "Lab"),
                                    t("경비", "Exp"),
                                    t("합계(원)", "Total"),
                                ] {
                                    ui.label(egui::RichText::new(h).font(theme::bold_font(11.5)));
                                }
                                ui.end_row();

                                for l in &est.lines {
                                    ui.label(&l.category);
                                    ui.label(&l.name);
                                    ui.label(&l.spec);
                                    ui.label(&l.unit);
                                    ui.label(format!("{:.2}", l.qty));
                                    ui.label(fmt_won(l.mat_amt));
                                    ui.label(fmt_won(l.lab_amt));
                                    ui.label(fmt_won(l.exp_amt));
                                    ui.label(fmt_won(l.total_amt));
                                    ui.end_row();
                                }
                            });
                    });
                }
                KEstimateTab::Summary => {
                    let s = &est.summary;
                    egui::Grid::new("kest_summary_grid")
                        .striped(true)
                        .spacing([20.0, 4.0])
                        .show(ui, |ui| {
                            let rows = [
                                (t("직접재료비", "Direct Material"), s.direct_material),
                                (t("직접노무비", "Direct Labor"), s.direct_labor),
                                (t("직접경비", "Direct Expense"), s.direct_expense),
                                (t("간접노무비", "Indirect Labor"), s.indirect_labor),
                                (t("산재/고용보험료", "Insurance"), s.insurance),
                                (t("산업안전보건관리비", "Safety Mgmt"), s.safety_mgmt),
                                (t("환경보전비", "Env Preservation"), s.env_preservation),
                                (t("순공사원가", "Net Construction Cost"), s.net_construction_cost),
                                (t("일반관리비", "General Mgmt"), s.general_mgmt),
                                (t("이윤", "Profit"), s.profit),
                                (t("공급가액", "Supply Price"), s.supply_price),
                                (t("부가가치세 (10%)", "VAT (10%)"), s.vat),
                                (t("총 공사비", "Grand Total"), s.grand_total),
                            ];
                            for (label, val) in rows {
                                ui.label(egui::RichText::new(label).font(theme::bold_font(12.0)));
                                ui.label(format!("{} 원", fmt_won(val)));
                                ui.end_row();
                            }
                        });
                    ui.separator();
                    ui.label(format!(
                        "{}: {} EA / {}: {:.2} m2 / {}: {:.2} m2",
                        t("관통 슬리브", "Sleeves"),
                        est.sleeve_count,
                        t("보온 면적", "Insulation"),
                        est.insul_area_m2,
                        t("도장 면적", "Painting"),
                        est.paint_area_m2
                    ));
                }
            }
        });

    ui_state.open = open;
    action
}

// ---------------------------------------------------------------------------
// Phase 5: 4D Construction Schedule & Spool Procurement Engine
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct ScheduleTask4D {
    pub task_id: String,
    pub level: usize,
    /// 2g 2.3: the storey's place by floor height (0: the lowest), what the CSV's
    /// `level` column gives (never the place in the list).
    #[serde(default)]
    pub order: usize,
    pub level_name: String,
    pub trade_code: String,
    pub trade_label: String,
    pub person_days: f32,
    pub crew_size: u32,
    pub duration_days: f32,
    pub start_day: f32,
    pub finish_day: f32,
    pub spool_count: usize,
    pub procurement_lead_days: u32,
    pub order_by_day: f32,
    pub predecessor: Option<String>,
    pub direct_cost_krw: i64,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct Schedule4DReport {
    #[serde(default)]
    pub basis:Vec<String>,
    pub tasks: Vec<ScheduleTask4D>,
    pub total_duration_days: f32,
    pub total_person_days: f32,
    pub peak_crew_size: u32,
    pub total_spools: usize,
}

fn round_half_day(v: f32) -> f32 {
    ((v * 2.0).round() * 0.5).max(0.5)
}

/// Build a level-by-level, trade-by-trade 4D schedule linked to labor person-days
/// and fabrication spool procurement lead times.
pub fn build_4d_schedule(
    proj: &Project,
    est: &KoreanEstimate,
    spools: &crate::fabspool::FabSpoolReport,
) -> Schedule4DReport {
    use std::collections::BTreeSet;

    const STD_LABOR_RATE_KRW: f64 = 240_000.0;
    let basis=vec!["일당 240,000원, 조 인원과 조달 일수는 고정값, 공종별 노무비는 요소 개수 비율로 나눔".into()];

    let mut level_set: BTreeSet<usize> = BTreeSet::new();
    for e in &proj.elements {
        level_set.insert(e.level);
    }
    if level_set.is_empty() {
        return Schedule4DReport {
            basis,
            tasks: Vec::new(),
            total_duration_days: 0.0,
            total_person_days: 0.0,
            peak_crew_size: 0,
            total_spools: 0,
        };
    }

    // Trade weights and element counts per level:
    // [0] BWO/sleeve, [1] duct spools, [2] pipe spools, [3] cable tray, [4] fire/seismic/TAB
    let mut level_trade_counts: BTreeMap<usize, [usize; 5]> = BTreeMap::new();
    let mut level_trade_spools: BTreeMap<usize, [usize; 5]> = BTreeMap::new();
    for &lvl in &level_set {
        level_trade_counts.insert(lvl, [0; 5]);
        level_trade_spools.insert(lvl, [0; 5]);
    }

    for e in &proj.elements {
        let counts = level_trade_counts.entry(e.level).or_insert([0; 5]);
        match &e.kind {
            Kind::Wall { .. } | Kind::Column { .. } => counts[0] += 1,
            Kind::Duct { .. } => counts[1] += 1,
            Kind::Pipe { .. } => counts[2] += 1,
            Kind::Tray { .. } | Kind::Light { .. } | Kind::Panel { .. } => counts[3] += 1,
            Kind::Sprinkler { .. } | Kind::Equip { .. } | Kind::Terminal { .. } => counts[4] += 1,
            _ => counts[0] += 1,
        }
    }

    for p in &spools.pieces {
        let sp = level_trade_spools.entry(p.level).or_insert([0; 5]);
        let qty = p.qty.round().max(1.0) as usize;
        if p.kind.contains("덕트") {
            sp[1] += qty;
        } else if p.kind.contains("배관") {
            sp[2] += qty;
        } else if p.kind.contains("방화") || p.kind.contains("내진") {
            sp[4] += qty;
        }
    }

    let total_elems: usize = level_trade_counts
        .values()
        .map(|arr| arr.iter().sum::<usize>())
        .sum::<usize>()
        .max(1);

    let total_direct_labor = est.summary.direct_labor.max(0.0);
    let total_direct_cost =
        (est.summary.direct_material + est.summary.direct_labor + est.summary.direct_expense)
            .max(0.0);

    let trade_defs: [(&str, &str, u32, u32); 5] = [
        ("T1-BWO", "1. BWO/슬리브 먹매김", 2, 0),
        ("T2-DCT", "2. 공조 덕트 스풀 설치", 4, 7),
        ("T3-PIP", "3. 기계/위생 배관 스풀 설치", 4, 10),
        ("T4-TR", "4. 전기 케이블 트레이 포설", 3, 5),
        ("T5-FSP", "5. 소방/내진 버팀대 및 시운전(TAB)", 3, 14),
    ];

    let mut tasks: Vec<ScheduleTask4D> = Vec::new();
    let (mut assigned_count, mut assigned_cost) = (0usize, 0i64);
    let mut names = std::collections::BTreeSet::new();
    let mut prev_level_finish: [f32; 5] = [0.0; 5];
    let mut total_person_days = 0.0f32;
    let mut total_spools = 0usize;

    // 2e 1.1: storey after storey from the bottom up, by floor height
    let order: Vec<usize> = proj.levels_by_height().into_iter().filter(|l| level_set.contains(l)).chain(level_set.iter().copied().filter(|&l| l >= proj.levels.len())).collect();
    for &lvl in &order {
        let level_name = proj
            .levels
            .get(lvl)
            .map(|l| l.name.clone())
            .unwrap_or_else(|| format!("L{}", lvl + 1));
        let base = level_name.split_whitespace().collect::<String>();
        let mut key = base.clone();
        let mut serial = 1;
        while !names.insert(key.clone()) {
            serial += 1;
            key = format!("{base}#{serial}");
        }
        let counts = level_trade_counts.get(&lvl).copied().unwrap_or([0; 5]);
        let sp_counts = level_trade_spools.get(&lvl).copied().unwrap_or([0; 5]);

        let mut prev_task_id: Option<String> = None;
        let mut prev_task_finish: f32 = 0.0;

        for (ti, &(code, label, crew_size, base_lead)) in trade_defs.iter().enumerate() {
            // T1 also carries the share of walls, columns and rooms. Keep the
            // share when sleeves are out, without scheduling excluded work.
            let (code, label) = match (ti, proj.run_table.row(lvl)) {
                (0, Some(row)) if !row.include_sleeves => ("T1-ARC", "1. 건축·기타"),
                (3, Some(row)) if !row.include_tray => ("T4-EL", "4. 조명·분전반"),
                _ => (code, label),
            };
            let elem_cnt = counts[ti];
            let spool_cnt = sp_counts[ti];
            if elem_cnt == 0 && spool_cnt == 0 {
                continue;
            }

            let share = (elem_cnt as f64) / (total_elems as f64);
            let trade_labor_krw = total_direct_labor * share;
            let raw_pd = (trade_labor_krw / STD_LABOR_RATE_KRW) as f32;
            let person_days = round_half_day(raw_pd);
            let duration_days = round_half_day(person_days / crew_size.max(1) as f32);

            let start_day = prev_task_finish.max(prev_level_finish[ti]);
            let finish_day = start_day + duration_days;

            let procurement_lead_days = if spool_cnt > 0 { base_lead } else { 0 };
            let order_by_day = (start_day - procurement_lead_days as f32).max(0.0);
            // Round cumulative shares so the last won in the 4D CSV agrees
            // with the sum of material, labour and expenses on the estimate.
            assigned_count += elem_cnt;
            let cumulative = (total_direct_cost * (assigned_count as f64 / total_elems as f64)).round() as i64;
            let direct_cost_krw = cumulative - assigned_cost;
            assigned_cost = cumulative;

            // 2g 2.3: by the storey's name (`B1-T1-BWO`), not its place in the list
            let task_id = format!("{key}-{code}");
            tasks.push(ScheduleTask4D {
                task_id: task_id.clone(),
                level: lvl,
                order: proj.levels_by_height().iter().position(|&x| x == lvl).unwrap_or(lvl),
                level_name: level_name.clone(),
                trade_code: code.to_string(),
                trade_label: label.to_string(),
                person_days,
                crew_size,
                duration_days,
                start_day,
                finish_day,
                spool_count: spool_cnt,
                procurement_lead_days,
                order_by_day,
                predecessor: prev_task_id.clone(),
                direct_cost_krw,
            });

            total_person_days += person_days;
            total_spools += spool_cnt;
            prev_level_finish[ti] = finish_day;
            prev_task_finish = finish_day;
            prev_task_id = Some(task_id);
        }
    }

    let total_duration_days = tasks
        .iter()
        .map(|t| t.finish_day)
        .fold(0.0f32, f32::max);

    let max_day = total_duration_days.ceil() as i32;
    let mut peak_crew_size = 0u32;
    for d in 0..max_day {
        let day_f = d as f32 + 0.25;
        let crew: u32 = tasks
            .iter()
            .filter(|t| t.start_day <= day_f && day_f < t.finish_day)
            .map(|t| t.crew_size)
            .sum();
        if crew > peak_crew_size {
            peak_crew_size = crew;
        }
    }

    Schedule4DReport {
        basis,
        tasks,
        total_duration_days,
        total_person_days,
        peak_crew_size,
        total_spools,
    }
}

/// Convenience wrapper that builds the 4D schedule using default estimate config
/// and `crate::fabspool::analyze_fab_spools(proj)`.
pub fn build_project_4d_schedule(proj: &Project) -> Schedule4DReport {
    let est = compute_korean_estimate(proj, &EstimateConfig::default());
    let spools = crate::fabspool::analyze_fab_spools(proj);
    build_4d_schedule(proj, &est, &spools)
}

/// Export the 4D schedule report as UTF-8 CSV (with U+FEFF, stage 5 O12).
pub fn export_4d_schedule_csv(report: &Schedule4DReport) -> String {
    const HEAD: [&str; 16] = ["task_id", "level", "level_name", "trade_code", "trade_label", "person_days", "crew_size", "duration_days", "start_day", "finish_day", "spool_count", "procurement_lead_days", "order_by_day", "predecessor", "direct_cost_krw", "basis"];
    let basis = report.basis.join(" / ");
    let rows: Vec<Vec<String>> = report
        .tasks
        .iter()
        .map(|t| {
            vec![
                t.task_id.clone(),
                t.order.to_string(),
                t.level_name.clone(),
                t.trade_code.clone(),
                t.trade_label.clone(),
                format!("{:.1}", t.person_days),
                t.crew_size.to_string(),
                format!("{:.1}", t.duration_days),
                format!("{:.1}", t.start_day),
                format!("{:.1}", t.finish_day),
                t.spool_count.to_string(),
                t.procurement_lead_days.to_string(),
                format!("{:.1}", t.order_by_day),
                t.predecessor.clone().unwrap_or_default(),
                t.direct_cost_krw.to_string(),
                basis.clone(),
            ]
        })
        .collect();
    crate::model::csv_file(&HEAD, &rows)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{p2, DuctSys, Element, PipeSys, WallType};

    #[test]
    fn order4b_finish_prices_once_after_summing_all_drops() {
        use crate::model::EquipType;
        let mut p = Project::blank();
        let a = p2(2000., 2200.);
        let b = p2(1875., 2200.);
        p.add(0, Kind::Equip { p: a, w: 2600., d: 1250., h: 1600., rot: 0., et: EquipType::Ahu, name: "A".into() });
        let mut duct = |a, b, w, h| p.add(0, Kind::Duct { a, b, w, h, z: 3300., sys: DuctSys::Supply });
        duct(a, b, 400., 300.);
        duct(p2(2413., 2200.), p2(5500., 2200.), 1000., 400.);
        duct(b, p2(1875., 10400.), 400., 300.);
        let mut reference = None;
        for i in 0..4 {
            for j in 1..4 {
                for k in 2..4 {
                    let mut model = p.clone();
                    model.elements.swap(0, i);
                    model.elements.swap(1, j);
                    model.elements.swap(2, k);
                    let bill = compute_korean_estimate(&model, &EstimateConfig::default());
                    // 1600*(125+8200+1550) + 3000*(3087+1500) = 29,561,000 mm².
                    let row = bill.lines.iter().find(|r| r.code == "M-IN-001").unwrap();
                    assert_eq!(row.mat_amt, 339952.); // 339951.50
                    assert_eq!(row.qty, 29.561);
                    assert_eq!(*reference.get_or_insert_with(|| bill.summary.clone()), bill.summary);
                }
            }
        }
    }

    #[test]
    fn order4b_half_won_preserves_the_adjacent_lengths() {
        let l = 1001_f32.to_bits();
        for (bits, expected) in [(l - 1, 11511.), (l, 11512.), (l + 1, 11512.)] {
            let mut p = Project::blank();
            p.add(0, Kind::Duct { a: p2(0., 0.), b: p2(f32::from_bits(bits), 0.), w: 200., h: 200., z: 3000., sys: DuctSys::Supply });
            let bill = compute_korean_estimate(&p, &EstimateConfig::default());
            let row = bill.lines.iter().find(|r| r.code == "M-IN-001").unwrap();
            assert_eq!(row.mat_amt, expected, "{bits}");
        }
    }

    #[test]
    fn order4b_raw_areas_are_converted_after_accumulating() {
        let mut p = Project::blank();
        for x in [1001.,1002.,1003.] {
            p.add(0, Kind::Wall { a:p2(0.,0.), b:p2(x,0.), h:3000., t:200., wt:WallType::Int200 });
        }
        for _ in 0..2 {
            let bill = compute_korean_estimate(&p, &EstimateConfig::default());
            assert_eq!(bill.lines.iter().find(|l|l.code=="A-W-001").unwrap().qty, 9.018);
            p.elements.reverse();
        }
    }

    /// deliverables-7: two 5 m pipes meeting on the wall centre line x = 6000 pass through
    /// one hole: one sleeve in the estimate, one marker from AUTO_SLEEVES. A pipe of
    /// another system at the same spot needs its own.
    #[test]
    fn a_pipe_split_on_the_wall_is_one_sleeve() {
        let mut p = Project::blank();
        p.add(0, Kind::Wall { a: p2(6000.0, -3000.0), b: p2(6000.0, 3000.0), t: 200.0, h: 4000.0, wt: WallType::Int200 });
        p.add(0, Kind::Pipe { a: p2(1000.0, 0.0), b: p2(6000.0, 0.0), dia: 50.0, z: 2800.0, sys: PipeSys::HwSupply });
        p.add(0, Kind::Pipe { a: p2(6000.0, 0.0), b: p2(11000.0, 0.0), dia: 50.0, z: 2800.0, sys: PipeSys::HwSupply });
        let est = compute_korean_estimate(&p, &EstimateConfig::default());
        assert_eq!(est.sleeve_count, 1);
        let sl = est.lines.iter().find(|l| l.code == "M-SL-001").expect("sleeve row");
        assert_eq!(sl.qty, 1.0);
        assert_eq!(est.lines.iter().find(|l| l.code == "F-FS-001").expect("sealant row").qty, 1.0);
        let mut q = p.clone();
        let msg = crate::autobim::macro_auto_sleeves(&mut q, None).expect("auto sleeves");
        let markers = q.elements.iter().filter(|e| e.note.starts_with("BWO wall=")).count();
        assert_eq!(markers, est.sleeve_count, "{msg}");
        // a return pipe through the same spot is another sleeve
        p.add(0, Kind::Pipe { a: p2(1000.0, 20.0), b: p2(11000.0, 20.0), dia: 50.0, z: 2800.0, sys: PipeSys::HwReturn });
        assert_eq!(compute_korean_estimate(&p, &EstimateConfig::default()).sleeve_count, 2);
    }

    #[test]
    fn riser_takeoff_uses_the_connected_section_once() {
        let mut p = Project::blank();
        p.levels = (0..3).map(|i| crate::model::Level { name: format!("{}F", i+1), elev: i as f32 * 3900., height: 3900. }).collect();
        for (level, dia) in [80., 65., 50.].into_iter().enumerate() {
            let id = p.add(level, Kind::Pipe { a: p2(0.,0.), b: p2(200.,0.), dia, z: 2800., sys: PipeSys::HwSupply });
            p.get_mut(id).unwrap().note = "RISER 1F->3F HW-S OUT=200,0 END=B".into();
        }
        assert_eq!(crate::mepnet::riser_links(&p).len(), 2);
        for _ in 0..2 {
            p.elements.reverse();
            let est = compute_korean_estimate(&p, &EstimateConfig::default());
            let rows: Vec<_> = est.lines.iter().filter(|r| r.code.contains("-RS-")).collect();
            assert_eq!(rows.len(), 2);
            for spec in ["50A","65A"] {
                let row = rows.iter().find(|r| r.spec == spec).unwrap();
                assert!((row.qty - 3.9 * 1.03).abs() < 1e-6);
                assert_eq!(row.lab_unit, 14500.);
            }
            let total = est.lines.iter().filter(|r| r.code.starts_with("M-P-") && r.unit == "m").map(|r| r.qty).sum::<f64>();
            assert!((total - (0.6 + 7.8)*1.03).abs() < 1e-6);
        }
        let joins = crate::model::compute_joins(&p);
        for (scope, metres) in [(None, 8.4), (Some(0), 4.1), (Some(1), 4.1), (Some(2), 0.2)] {
            let take = crate::aibom::takeoff(&p, &joins, scope, false, false);
            let total = take.pipes.iter().map(|r| r.len_m).sum::<f64>();
            assert!((total - metres).abs() < 1e-5);
            for kind in [crate::schedule::Sched::Pipes, crate::schedule::Sched::Bom] {
                let table = crate::schedule::build(kind, &p, &joins, scope);
                let qty = table.rows.iter().filter_map(|r| r.price.as_ref()).filter(|(k,_)| k.starts_with("pipe:")).map(|(_, q)| q).sum::<f64>();
                assert!((qty - metres).abs() < 1e-5, "scope {scope:?}: {qty}");
            }
        }
        // A per-floor budget never loses a rise or charges both landings.
        for (level, rises) in [(0, 1), (1, 1), (2, 0)] {
            let mut floor = p.clone();
            floor.elements.retain(|e| e.level == level);
            let bill = estimate_with_risers(&floor, &EstimateConfig::default(), &p);
            let rows = bill.lines.iter().filter(|l| l.code.contains("-RS-")).collect::<Vec<_>>();
            assert_eq!(rows.len(), rises);
            assert!((rows.iter().map(|l| l.qty).sum::<f64>() - rises as f64 * 4.017).abs() < 1e-6);
        }
        p.elements.retain(|e| e.level != 1);
        assert!(compute_korean_estimate(&p, &EstimateConfig::default()).lines.iter().all(|r| !r.code.contains("-RS-")));
    }

    #[test]
    fn sleeve_estimate_includes_vertical_finish_once() {
        let mut p = Project::blank();
        p.add(0, Kind::Pipe {a: p2(0., 0.), b: p2(4000., 0.), dia: 50., z: 3700., sys: PipeSys::Fire});
        p.add(0, Kind::Sprinkler { p: p2(2000., 0.), z: 2700.});
        p.add(0, Kind::Duct {a: p2(0., 2000.), b: p2(3000., 2000.), w: 500., h: 200., z: 3600., sys: DuctSys::Supply});
        p.add(0, Kind::Duct {a: p2(3000., 2000.), b: p2(5000., 2000.), w: 300., h: 200., z: 3100., sys: DuctSys::Supply});
        let base=compute_korean_estimate(&p,&EstimateConfig::default());
        assert!((base.paint_area_m2-std::f64::consts::PI*0.276).abs()<1e-9);
        let mut row:crate::runtable::Row=serde_json::from_str("{}").unwrap();
        row.engineering.0.insert("fire_insulation".into(),true.into());
        p.run_table.rows.push(row);
        for t in [0., 0.025, 0.05] {
            let pi = std::f64::consts::PI;
            let cfg = EstimateConfig { insul_t_mm: (t*1000.) as f32, ..Default::default() };
            let e = compute_korean_estimate(&p, &cfg);
            let duct = 3.*2.*(0.5+2.*t+0.2+2.*t)+2.5*2.*(0.3+2.*t+0.2+2.*t);
            let pipe = pi*((0.0605+2.*t)*4.+(0.034+2.*t));
            let vol = ((0.5+2.*t)*(0.2+2.*t)-0.1)*3.+((0.3+2.*t)*(0.2+2.*t)-0.06)*2.5+pi*t*((0.0605+t)*4.+0.034+t);
            assert!((e.insul_area_m2-duct-pipe).abs()<1e-9);
            assert!((e.insul_vol_m3-vol).abs()<1e-9);
            assert!((e.paint_area_m2-pi*0.276).abs()<1e-9);
            for code in ["M-IN-001", "M-IN-CLD"] {
                let line = e.lines.iter().find(|l|l.code == code).unwrap();
                assert!((line.qty-duct-pipe).abs()<1e-9);
            }
            let off = compute_korean_estimate(&p, &EstimateConfig { include_painting: false, ..cfg});
            assert_eq!(off.insul_area_m2, e.insul_area_m2);
            assert_eq!(off.paint_area_m2, 0.);
        }
    }

    #[test]
    fn sleeve_vertical_rates_follow_each_host_even_across_threshold() {
        let mut p = Project::blank();
        for (y, z) in [(0., 3600.), (3000., 3599.)] {
            p.add(0, Kind::Duct {a: p2(0., y), b: p2(3000., y), w: 400., h: 200., z, sys: DuctSys::Supply});
            p.add(0, Kind::Duct {a: p2(3000., y), b: p2(5000., y), w: 300., h: 200., z: 3000., sys: DuctSys::Supply});
        }
        let bill = compute_korean_estimate(&p, &EstimateConfig::default());
        let rates: Vec<_> = bill.lines.iter().filter(|r|r.code.starts_with("M-D-VL-")).map(|r|r.lab_unit).collect();
        assert_eq!(rates, [5200., 5824.]);
    }

    /// deliverables-4: a vertical link row is priced like the horizontal row: 3% pipe
    /// loss and the +12% labour above 3600 mm. A DN50 fire pipe at z 3700 with a head
    /// at z 2700 under it gives a DN25 drop; DN25 labour 9,800 x 1.12 = 10,976 won.
    #[test]
    fn vertical_link_rows_take_the_same_loss_and_surcharge() {
        let mut p = Project::blank();
        p.add(0, Kind::Pipe { a: p2(0.0, 0.0), b: p2(4000.0, 0.0), dia: 50.0, z: 3700.0, sys: PipeSys::Fire });
        p.add(0, Kind::Sprinkler { p: p2(2000.0, 0.0), z: 2700.0 });
        let links = crate::mepnet::vertical_links(&p);
        assert_eq!(links.len(), 1, "{links:?}");
        let len_m = links[0].len_mm() as f64 / 1000.0;
        assert!(len_m > 0.5, "{len_m}");
        let est = compute_korean_estimate(&p, &EstimateConfig::default());
        let vl = est.lines.iter().find(|l| l.code.ends_with("-VL")).expect("vertical row");
        assert_eq!(vl.spec, "25A");
        assert!((vl.qty - len_m * 1.03).abs() < 1e-6, "{} vs {}", vl.qty, len_m * 1.03);
        assert_eq!(vl.lab_unit, 10_976.0);
        assert!(vl.basis.contains("배관 할증 3%") && vl.basis.contains(VERTICAL_LINK_NOTE), "{}", vl.basis);
        // the horizontal DN50 row at the same height has the same surcharge
        let h = est.lines.iter().find(|l| l.spec == "50A" && !l.code.ends_with("-VL")).expect("horizontal row");
        // DN50 labour 14,500 x 1.12 = 16,240 won
        assert!((h.qty - 4.0 * 1.03).abs() < 1e-6 && h.lab_unit == 16_240.0, "{} {}", h.qty, h.lab_unit);
    }

    fn sample_project() -> Project {
        let mut proj = Project::blank();
        let id1 = proj.new_id();
        proj.elements.push(Element {
            id: id1,
            level: 0,
            kind: Kind::Wall {
                a: p2(5000.0, 0.0),
                b: p2(5000.0, 6000.0),
                t: 200.0,
                h: 3200.0,
                wt: WallType::Int200,
            },
            mark: String::new(),
            note: String::new(),
        });
        let id2 = proj.new_id();
        proj.elements.push(Element {
            id: id2,
            level: 0,
            kind: Kind::Duct {
                a: p2(1000.0, 3000.0),
                b: p2(9000.0, 3000.0),
                w: 600.0,
                h: 400.0,
                z: 4000.0, // above 3600mm -> high elevation surcharge
                sys: DuctSys::Supply,
            },
            mark: String::new(),
            note: String::new(),
        });
        let id3 = proj.new_id();
        proj.elements.push(Element {
            id: id3,
            level: 0,
            kind: Kind::Pipe {
                a: p2(1000.0, 4000.0),
                b: p2(9000.0, 4000.0),
                dia: 50.0,
                z: 3800.0,
                sys: PipeSys::HwSupply,
            },
            mark: String::new(),
            note: String::new(),
        });
        proj
    }

    #[test]
    fn three_way_totals_and_summary_integrity() {
        let proj = sample_project();
        let est = compute_korean_estimate(&proj, &EstimateConfig::default());
        assert!(!est.lines.is_empty());
        for l in &est.lines {
            assert!((l.total_amt - (l.mat_amt + l.lab_amt + l.exp_amt)).abs() < 1e-3);
        }
        let direct_sum = est.summary.direct_material + est.summary.direct_labor + est.summary.direct_expense;
        assert!(direct_sum > 0.0);
        assert!(est.summary.net_construction_cost >= direct_sum);
        assert!(est.summary.supply_price >= est.summary.net_construction_cost);
        assert!((est.summary.grand_total - (est.summary.supply_price + est.summary.vat)).abs() < 1e-3);
    }

    #[test]
    fn high_elevation_surcharge_increases_labor() {
        let proj = sample_project();
        let mut cfg_low = EstimateConfig::default();
        cfg_low.surcharge.high_elev_lab_rate = 0.0;
        let mut cfg_high = EstimateConfig::default();
        cfg_high.surcharge.high_elev_lab_rate = 0.15;

        let e_low = compute_korean_estimate(&proj, &cfg_low);
        let e_high = compute_korean_estimate(&proj, &cfg_high);
        assert!(e_high.summary.direct_labor > e_low.summary.direct_labor);
        assert_eq!(e_high.high_elev_elements, 2);
    }

    #[test]
    fn insulation_painting_and_sleeves_auto_computed() {
        let mut proj = sample_project();
        // the duct (z 4000) and pipe (z 3800) pass over the 3200 mm wall: no sleeve, as
        // AUTO_SLEEVES finds (deliverables-7; the old count took the plan crossing only)
        assert_eq!(compute_korean_estimate(&proj, &EstimateConfig::default()).sleeve_count, 0);
        if let Kind::Wall { h, .. } = &mut proj.elements[0].kind {
            *h = 4500.0;
        }
        let est = compute_korean_estimate(&proj, &EstimateConfig::default());
        assert_eq!(est.sleeve_count, 2); // duct + pipe cross the full-height wall
        assert!(est.insul_area_m2 > 0.0);
        assert!(est.insul_vol_m3 > 0.0);
        assert!(est.paint_area_m2 > 0.0);
    }

    #[test]
    fn exports_c3r_xml_and_csv() {
        let proj = sample_project();
        let est = compute_korean_estimate(&proj, &EstimateConfig::default());
        let xml = export_c3r_xml(&est, "테스트 현장");
        assert!(xml.contains("<C3R"));
        assert!(xml.contains("<CostSummary>"));
        assert!(xml.contains("<UnitRateLines>"));
        assert!(xml.contains("</C3R>"));

        let csv = export_estimate_csv(&est);
        assert!(csv.contains("[갑지 원가계산서]"));
        assert!(csv.contains("[을지 세부내역서]"));
        assert!(csv.contains("총공사비"));
    }

    #[test]
    fn includes_fabspool_fittings_fd_and_seismic_in_estimate_and_c3r() {
        let mut proj = sample_project();
        let id4 = proj.new_id();
        proj.elements.push(Element {
            id: id4,
            level: 0,
            kind: Kind::Duct {
                a: p2(9000.0, 3000.0),
                b: p2(9000.0, 6000.0),
                w: 600.0,
                h: 400.0,
                z: 4000.0,
                sys: DuctSys::Supply,
            },
            mark: String::new(),
            note: String::new(),
        });

        let mut row:crate::runtable::Row=serde_json::from_str("{}").unwrap();
        row.engineering.0.insert("seismic_nonfire".into(),true.into());proj.run_table.rows.push(row);
        proj.elements[0].note="FIRE_WALL=1".into();
        if let Kind::Wall{h,..}=&mut proj.elements[0].kind{*h=4500.}
        let est = compute_korean_estimate(&proj, &EstimateConfig::default());
        assert!(est.lines.iter().any(|l| l.code == "M-FB-D"));
        assert!(est.lines.iter().any(|l| l.code == "F-FD-001"));
        assert!(est.lines.iter().any(|l| l.code == "M-NS-T01"));
        assert!(est.lines.iter().any(|l| l.code == "M-NS-L01"));

        let xml = export_c3r_xml(&est, "스풀연동 테스트");
        assert!(xml.contains("M-FB-D"));
        assert!(xml.contains("F-FD-001"));
        assert!(xml.contains("M-NS-T01"));
        assert!(xml.contains("M-NS-L01"));
    }

    #[test]
    fn builds_single_and_multilevel_4d_schedule_and_csv() {
        let single = sample_project();
        let r1 = build_project_4d_schedule(&single);
        assert!(!r1.tasks.is_empty());
        assert!(r1.total_duration_days > 0.0);
        assert!(r1.total_person_days > 0.0);
        assert!(r1.peak_crew_size > 0);
        for task in &r1.tasks {
            assert!(task.finish_day >= task.start_day);
            assert!(task.order_by_day >= 0.0);
        }

        let mut multi = sample_project();
        let id_l2_duct = multi.new_id();
        multi.elements.push(Element {
            id: id_l2_duct,
            level: 1,
            kind: Kind::Duct {
                a: p2(1000.0, 3000.0),
                b: p2(7000.0, 3000.0),
                w: 500.0,
                h: 300.0,
                z: 3000.0,
                sys: DuctSys::Supply,
            },
            mark: String::new(),
            note: String::new(),
        });
        let id_l2_pipe = multi.new_id();
        multi.elements.push(Element {
            id: id_l2_pipe,
            level: 1,
            kind: Kind::Pipe {
                a: p2(1000.0, 4500.0),
                b: p2(9000.0, 4500.0),
                dia: 50.0,
                z: 3000.0,
                sys: PipeSys::HwSupply,
            },
            mark: String::new(),
            note: String::new(),
        });

        let r2 = build_project_4d_schedule(&multi);
        let costs = compute_korean_estimate(&multi, &EstimateConfig::default()).summary;
        assert_eq!(r2.tasks.iter().map(|t| t.direct_cost_krw).sum::<i64>(),
                   (costs.direct_material + costs.direct_labor + costs.direct_expense) as i64);
        assert!(r2.tasks.iter().any(|t| t.level == 0));
        assert!(r2.tasks.iter().any(|t| t.level == 1));
        assert!(r2.total_duration_days >= r1.total_duration_days);
        for task in &r2.tasks {
            assert!(task.finish_day >= task.start_day);
        }

        let csv = export_4d_schedule_csv(&r2);
        let mut lines = csv.strip_prefix('\u{feff}').expect("stage 5 O12: U+FEFF first").lines();
        assert_eq!(
            lines.next().unwrap_or(""),
            "task_id,level,level_name,trade_code,trade_label,person_days,crew_size,duration_days,start_day,finish_day,spool_count,procurement_lead_days,order_by_day,predecessor,direct_cost_krw,basis"
        );
        assert_eq!(lines.count(), r2.tasks.len());
    }

    #[test]
    fn model_quantities_are_not_called_measured() {
        let mut proj = sample_project();
        proj.add(0, Kind::Column { p: p2(1000.0, 1000.0), w: 500.0, d: 500.0, h: 3000.0 });
        let est = compute_korean_estimate(&proj, &EstimateConfig::default());
        let csv = export_estimate_csv(&est);
        let xml = export_c3r_xml(&est, "T");
        assert!(csv.contains("모델 산출"), "{csv}");
        assert!(!csv.contains("실측") && !xml.contains("실측"), "model quantities are not site measurements");
    }
}
