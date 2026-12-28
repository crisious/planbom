//! Korean 3-way unit rate estimating engine (재료비/노무비/경비 일위대가),
//! coupled ancillary takeoffs (insulation, painting, sleeves, fire sealant),
//! indirect cost summary sheet (갑지 원가계산서), and PPS C3R XML / CSV export.
//! Pure Rust: 100% compatible with both desktop and `wasm32` (no `std::fs`).

use crate::autoroute;
use crate::i18n::t;
use crate::model::{seg_intersect, Kind, Project, P2};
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

impl EstimateLine {
    #[allow(clippy::too_many_arguments)]
    fn new(
        code: impl Into<String>,
        category: impl Into<String>,
        name: impl Into<String>,
        spec: impl Into<String>,
        unit: impl Into<String>,
        qty: f64,
        mat_unit: f64,
        lab_unit: f64,
        exp_unit: f64,
        lab_mult: f64,
        basis: impl Into<String>,
    ) -> Self {
        let q = qty.max(0.0);
        let lu = (lab_unit * lab_mult).round();
        let mat_amt = (q * mat_unit).round();
        let lab_amt = (q * lu).round();
        let exp_amt = (q * exp_unit).round();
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
    let mut lines: Vec<EstimateLine> = Vec::new();
    let mut wall_segs: Vec<(P2, P2)> = Vec::new();
    let mut mep_segs: Vec<(P2, P2, f32, &str)> = Vec::new();

    let mut wall_area_m2 = 0.0f64;
    let mut col_vol_m3 = 0.0f64;
    let mut door_cnt = 0usize;
    let mut win_cnt = 0usize;

    let mut duct_weight_by_gauge: BTreeMap<String, (f64, f64)> = BTreeMap::new(); // (kg, weighted_z_sum)
    let mut duct_flanges = 0usize;
    let mut duct_hangers = 0usize;
    let mut duct_insul_area_m2 = 0.0f64;
    let mut duct_insul_vol_m3 = 0.0f64;

    let mut pipe_by_dia: BTreeMap<i32, (f64, f64)> = BTreeMap::new(); // (len_m, weighted_z_sum)
    let mut pipe_insul_area_m2 = 0.0f64;
    let mut pipe_insul_vol_m3 = 0.0f64;
    let mut pipe_paint_area_m2 = 0.0f64;
    let mut pipe_elbows_est = 0usize;

    let mut tray_len_m = 0.0f64;
    let mut tray_z_sum = 0.0f64;
    let mut equip_cnt = 0usize;
    let mut terminal_cnt = 0usize;
    let mut light_cnt = 0usize;
    let mut sprinkler_cnt = 0usize;
    let mut panel_cnt = 0usize;
    let mut high_elev_elements = 0usize;

    let insul_t_m = cfg.insul_t_mm.max(0.0) as f64 / 1000.0;

    for e in &proj.elements {
        match &e.kind {
            Kind::Wall { a, b, h, .. } => {
                let len_m = a.dist(*b) as f64 / 1000.0;
                wall_area_m2 += len_m * (*h as f64 / 1000.0);
                wall_segs.push((*a, *b));
            }
            Kind::Column { w, d, h, .. } => {
                col_vol_m3 += (*w as f64 / 1000.0) * (*d as f64 / 1000.0) * (*h as f64 / 1000.0);
            }
            Kind::Door { .. } => door_cnt += 1,
            Kind::Window { .. } => win_cnt += 1,
            Kind::Duct { a, b, w, h, z, .. } => {
                let len_mm = a.dist(*b);
                let len_m = len_mm as f64 / 1000.0;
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
                let wm = *w as f64 / 1000.0;
                let hm = *h as f64 / 1000.0;
                let outer_perim = 2.0 * (wm + hm + 2.0 * insul_t_m);
                let mid_perim = 2.0 * (wm + hm + insul_t_m);
                duct_insul_area_m2 += outer_perim * len_m;
                duct_insul_vol_m3 += mid_perim * insul_t_m * len_m;
                mep_segs.push((*a, *b, *z, "덕트"));
            }
            Kind::Pipe { a, b, dia, z, .. } => {
                let len_m = a.dist(*b) as f64 / 1000.0;
                let key = dia.round() as i32;
                let entry = pipe_by_dia.entry(key).or_insert((0.0, 0.0));
                entry.0 += len_m;
                entry.1 += len_m * (*z as f64);
                pipe_elbows_est += ((len_m / 6.0).ceil() as usize).max(1);
                if *z >= cfg.surcharge.high_elev_mm {
                    high_elev_elements += 1;
                }
                let d_m = *dia as f64 / 1000.0;
                let outer_d = d_m + 2.0 * insul_t_m;
                pipe_insul_area_m2 += std::f64::consts::PI * outer_d * len_m;
                pipe_insul_vol_m3 +=
                    std::f64::consts::PI * (outer_d * outer_d - d_m * d_m) * 0.25 * len_m;
                pipe_paint_area_m2 += std::f64::consts::PI * d_m * len_m;
                mep_segs.push((*a, *b, *z, "배관"));
            }
            Kind::Tray { a, b, z, .. } => {
                let len_m = a.dist(*b) as f64 / 1000.0;
                tray_len_m += len_m;
                tray_z_sum += len_m * (*z as f64);
                if *z >= cfg.surcharge.high_elev_mm {
                    high_elev_elements += 1;
                }
                mep_segs.push((*a, *b, *z, "트레이"));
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
    if wall_area_m2 > 0.0 {
        lines.push(EstimateLine::new(
            "A-W-001", "건축공사", "벽체 마감 및 조적", "표준 벽체", "m2",
            wall_area_m2, 32000.0, 28000.0, 3500.0, 1.0, "벽체 길이x높이 실측",
        ));
    }
    if col_vol_m3 > 0.0 {
        lines.push(EstimateLine::new(
            "A-C-001", "건축공사", "철근콘크리트 기둥", "구조 기둥", "m3",
            col_vol_m3, 145000.0, 68000.0, 18000.0, 1.0, "기둥 단면x높이 실측",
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
    for (dia, (len_m, z_sum)) in pipe_by_dia {
        let rate = pipe_unit_rate(dia as f32);
        let avg_z = if len_m > 0.0 { (z_sum / len_m) as f32 } else { 0.0 };
        let lab_mult = cfg.surcharge.labor_multiplier(avg_z);
        lines.push(EstimateLine::new(
            rate.code,
            rate.category,
            rate.name,
            rate.spec,
            rate.unit,
            len_m * pipe_loss_mult,
            rate.mat_unit,
            rate.lab_unit,
            rate.exp_unit,
            lab_mult,
            format!("배관 할증 {:.0}%, 평균고도 {:.0}mm", cfg.surcharge.pipe_mat_loss_rate * 100.0, avg_z),
        ));
    }
    if pipe_elbows_est > 0 {
        lines.push(EstimateLine::new(
            "M-P-FIT", "배관공사", "배관 엘보/티 부속", "추정 부속", "EA",
            pipe_elbows_est as f64, 4800.0, 6500.0, 500.0, 1.0, "배관 연장 기반 자동 추정",
        ));
    }

    // 4. Tray, Equipment, Terminals, Lights, Sprinklers, Panels
    if tray_len_m > 0.0 {
        let avg_z = (tray_z_sum / tray_len_m) as f32;
        lines.push(EstimateLine::new(
            "E-T-001", "전기공사", "케이블 트레이 설치", "표준 사다리형", "m",
            tray_len_m, 22000.0, 18500.0, 2100.0, cfg.surcharge.labor_multiplier(avg_z),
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
    let total_insul_area = duct_insul_area_m2 + pipe_insul_area_m2;
    let total_insul_vol = duct_insul_vol_m3 + pipe_insul_vol_m3;
    if total_insul_area > 0.0 {
        lines.push(EstimateLine::new(
            "M-IN-001",
            "보온공사",
            "배관/덕트 보온재 시공",
            format!("두께 {:.0}mm", cfg.insul_t_mm),
            "m2",
            total_insul_area,
            11500.0,
            14200.0,
            1100.0,
            1.0,
            format!("외피 면적 기준(체적 {:.2}m3)", total_insul_vol),
        ));
        lines.push(EstimateLine::new(
            "M-IN-CLD",
            "보온공사",
            "보온 외장 마감(밴드/테이프)",
            "매직테이프/알루미늄",
            "m2",
            total_insul_area,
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
            pipe_paint_area_m2,
            3800.0,
            9600.0,
            700.0,
            1.0,
            "배관 외표면적 자동 산출",
        ));
    }

    // 6. Wall x Linear MEP 2D segment intersection -> sleeves & fire sealant
    let mut sleeve_count = 0usize;
    if cfg.include_sleeves {
        for (wa, wb) in &wall_segs {
            for (ma, mb, _z, _kind) in &mep_segs {
                if seg_intersect(*wa, *wb, *ma, *mb).is_some() {
                    sleeve_count += 1;
                }
            }
        }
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
                "벽체-선형설비 교차 실측",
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

    // 7. Fabrication spool fittings, NFPC fire dampers (FD), and KDS 41 17 00 seismic braces
    let fab = crate::fabspool::analyze_fab_spools(proj);
    if fab.fittings_count > 0 {
        lines.push(EstimateLine::new(
            "M-FB-FIT",
            "제작공사",
            "패브리케이션 피팅(엘보/티/레듀서)",
            "토폴로지 자동인식",
            "EA",
            fab.fittings_count as f64,
            18500.0,
            22000.0,
            1800.0,
            1.0,
            "스풀 연결 토폴로지 분석",
        ));
    }
    if fab.fire_dampers_fd > 0 {
        lines.push(EstimateLine::new(
            "F-FD-001",
            "소방공사",
            "방화댐퍼(FD) 설치",
            "NFPC 벽체관통",
            "EA",
            fab.fire_dampers_fd as f64,
            95000.0,
            48000.0,
            4500.0,
            1.0,
            "방화구획/벽체-덕트 교차 실측",
        ));
    }
    if fab.seismic_braces_transverse > 0 {
        lines.push(EstimateLine::new(
            "M-SB-T01",
            "내진공사",
            "횡방향 내진 버팀대",
            "KDS 41 17 00 (12m)",
            "EA",
            fab.seismic_braces_transverse as f64,
            42000.0,
            38000.0,
            3200.0,
            1.0,
            "KDS 12,000mm 간격 자동 산출",
        ));
    }
    if fab.seismic_braces_longitudinal > 0 {
        lines.push(EstimateLine::new(
            "M-SB-L01",
            "내진공사",
            "종방향 내진 버팀대",
            "KDS 41 17 00 (24m)",
            "EA",
            fab.seismic_braces_longitudinal as f64,
            48000.0,
            41000.0,
            3500.0,
            1.0,
            "KDS 24,000mm 간격 자동 산출",
        ));
    }

    let direct_mat: f64 = lines.iter().map(|l| l.mat_amt).sum();
    let direct_lab: f64 = lines.iter().map(|l| l.lab_amt).sum();
    let direct_exp: f64 = lines.iter().map(|l| l.exp_amt).sum();
    let summary = CostSummarySheet::from_direct(direct_mat, direct_lab, direct_exp, &cfg.indirect);

    KoreanEstimate {
        lines,
        summary,
        sleeve_count,
        high_elev_elements,
        insul_area_m2: total_insul_area,
        insul_vol_m3: total_insul_vol,
        paint_area_m2: if cfg.include_painting { pipe_paint_area_m2 } else { 0.0 },
    }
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
pub fn export_estimate_csv(est: &KoreanEstimate) -> String {
    let mut out = String::new();
    let s = &est.summary;
    out.push_str("[갑지 원가계산서]\n");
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
            "{},{},{},{},{},{:.3},{:.0},{:.0},{:.0},{:.0},{:.0},{:.0},{:.0},\"{}\"\n",
            l.code,
            l.category,
            l.name,
            l.spec,
            l.unit,
            l.qty,
            l.mat_unit,
            l.mat_amt,
            l.lab_unit,
            l.lab_amt,
            l.exp_unit,
            l.exp_amt,
            l.total_amt,
            l.basis.replace('"', "'")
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
            // Controls row
            ui.horizontal_wrapped(|ui| {
                ui.label(t("고소 할증(mm):", "High Elev(mm):"));
                ui.add(egui::Slider::new(&mut ui_state.config.surcharge.high_elev_mm, 2400.0..=6000.0));
                ui.label(t("보온 두께(mm):", "Insul(mm):"));
                ui.add(egui::Slider::new(&mut ui_state.config.insul_t_mm, 0.0..=75.0));
                ui.checkbox(&mut ui_state.config.include_painting, t("도장 포함", "Painting"));
                ui.checkbox(&mut ui_state.config.include_sleeves, t("슬리브/방화 포함", "Sleeves/Fire"));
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
                    ui_state.last_status = t("CSV 생성 완료", "CSV generated").to_string();
                    action = Some(KEstimateAction::ExportCsv(csv));
                }
                if ui.button(t("C3R XML 내보내기", "Export C3R XML")).clicked() {
                    let xml = export_c3r_xml(&est, "bom-like Project");
                    ui_state.last_status = t("C3R XML 생성 완료", "C3R XML generated").to_string();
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

    let mut level_set: BTreeSet<usize> = BTreeSet::new();
    for e in &proj.elements {
        level_set.insert(e.level);
    }
    if level_set.is_empty() {
        return Schedule4DReport {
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
    let mut prev_level_finish: [f32; 5] = [0.0; 5];
    let mut total_person_days = 0.0f32;
    let mut total_spools = 0usize;

    for &lvl in &level_set {
        let level_name = proj
            .levels
            .get(lvl)
            .map(|l| l.name.clone())
            .unwrap_or_else(|| format!("L{}", lvl + 1));
        let counts = level_trade_counts.get(&lvl).copied().unwrap_or([0; 5]);
        let sp_counts = level_trade_spools.get(&lvl).copied().unwrap_or([0; 5]);

        let mut prev_task_id: Option<String> = None;
        let mut prev_task_finish: f32 = 0.0;

        for (ti, &(code, label, crew_size, base_lead)) in trade_defs.iter().enumerate() {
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
            let direct_cost_krw = (total_direct_cost * share).round() as i64;

            let task_id = format!("L{}-{}", lvl + 1, code);
            tasks.push(ScheduleTask4D {
                task_id: task_id.clone(),
                level: lvl,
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

/// Export the 4D schedule report as UTF-8 (no-BOM) CSV.
pub fn export_4d_schedule_csv(report: &Schedule4DReport) -> String {
    let mut out = String::new();
    out.push_str(
        "task_id,level,level_name,trade_code,trade_label,person_days,crew_size,duration_days,start_day,finish_day,spool_count,procurement_lead_days,order_by_day,predecessor,direct_cost_krw\n",
    );
    for t in &report.tasks {
        let pred = t.predecessor.as_deref().unwrap_or("");
        out.push_str(&format!(
            "{},{},{},{},{},{:.1},{},{:.1},{:.1},{:.1},{},{},{:.1},{},{}\n",
            t.task_id,
            t.level,
            t.level_name,
            t.trade_code,
            t.trade_label,
            t.person_days,
            t.crew_size,
            t.duration_days,
            t.start_day,
            t.finish_day,
            t.spool_count,
            t.procurement_lead_days,
            t.order_by_day,
            pred,
            t.direct_cost_krw
        ));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{p2, DuctSys, Element, PipeSys, WallType};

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
        let proj = sample_project();
        let est = compute_korean_estimate(&proj, &EstimateConfig::default());
        assert_eq!(est.sleeve_count, 2); // duct + pipe cross the wall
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

        let est = compute_korean_estimate(&proj, &EstimateConfig::default());
        assert!(est.lines.iter().any(|l| l.code == "M-FB-FIT"));
        assert!(est.lines.iter().any(|l| l.code == "F-FD-001"));
        assert!(est.lines.iter().any(|l| l.code == "M-SB-T01"));
        assert!(est.lines.iter().any(|l| l.code == "M-SB-L01"));

        let xml = export_c3r_xml(&est, "스풀연동 테스트");
        assert!(xml.contains("M-FB-FIT"));
        assert!(xml.contains("F-FD-001"));
        assert!(xml.contains("M-SB-T01"));
        assert!(xml.contains("M-SB-L01"));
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
        assert!(r2.tasks.iter().any(|t| t.level == 0));
        assert!(r2.tasks.iter().any(|t| t.level == 1));
        assert!(r2.total_duration_days >= r1.total_duration_days);
        for task in &r2.tasks {
            assert!(task.finish_day >= task.start_day);
        }

        let csv = export_4d_schedule_csv(&r2);
        let mut lines = csv.lines();
        assert_eq!(
            lines.next().unwrap_or(""),
            "task_id,level,level_name,trade_code,trade_label,person_days,crew_size,duration_days,start_day,finish_day,spool_count,procurement_lead_days,order_by_day,predecessor,direct_cost_krw"
        );
        assert_eq!(lines.count(), r2.tasks.len());
    }
}
