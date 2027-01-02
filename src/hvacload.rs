//! Room-level HVAC heating/cooling load estimation (preliminary room heat balance),
//! embodied carbon LCA (A1-A3, kgCO2e), mechanical equipment law checklist,
//! and TAB balancing sheet CSV export.
//!
//! Pure Rust, wasm32-compatible, no external crates or filesystem I/O.

use crate::model::{DuctSys, EquipType, Kind, PipeSys, Project, P2};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
mod loads;
pub use loads::*;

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

pub const CARBON_BASIS_NOTE: &str = "출처 미확인, 설비만, 제출용 아님. 간이 추정: 덕트/배관/트레이는 치수와 길이로 질량, 장비/분전반/조명/디퓨저/헤드는 크기 미반영, 유형별 고정 질량 가정. 수평·수직·입상 포함, 보온재는 25 mm 가정, 여기에 고정 배출계수를 곱함 (제품 EPD 아님)";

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
    /// See [`CARBON_BASIS_NOTE`].
    #[serde(default)]
    pub basis_note: String,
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
const DENSITY_INSULATION_KG_M3: f32 = 50.0;

// Material factors, kgCO2e per kg. Source and edition are unknown.
pub fn carbon_factors()->Vec<(&'static str,f32,&'static str,&'static str,&'static str)>{
    [("아연도강판",EF_GI_DUCT),("탄소강관",EF_CARBON_STEEL_PIPE),("스테인리스",EF_STS_PIPE),("동관",EF_COPPER_PIPE),("PVC",EF_PVC_PIPE),("트레이",EF_CABLE_TRAY),("보온재",EF_INSULATION)].into_iter().map(|(m,v)|(m,v,"출처 미확인","판본 미확인","kgCO2e/kg")).collect()
}
const EF_GI_DUCT: f32 = 2.65;
const EF_CARBON_STEEL_PIPE: f32 = 1.95;
const EF_STS_PIPE: f32 = 6.15;
const EF_COPPER_PIPE: f32 = 3.81;
const EF_PVC_PIPE: f32 = 2.56;
const EF_CABLE_TRAY: f32 = 2.60;
const EF_INSULATION: f32 = 1.55;

/// Compute A1-A3 embodied carbon breakdown across MEP elements.
pub fn compute_embodied_carbon(proj: &Project) -> EmbodiedCarbonReport {
    let mut rows = Vec::new();
    let mut omitted = Vec::new();
    let mut hvac_co2e_kg = 0.0_f32;
    let mut piping_co2e_kg = 0.0_f32;
    let mut electrical_co2e_kg = 0.0_f32;
    let mut fire_co2e_kg = 0.0_f32;
    let mut insulation_co2e_kg = 0.0_f32;

    use crate::mepnet::{self, RunClass};
    // Horizontal elements and implied connections use the same material and
    // mass rules. Charge each link once, to its parent or lower landing.
    let mut section = |id: u64, l: usize, class: RunClass, w: f32, h: f32, len: f32| {
        let props = crate::mepdim::sys_props(class, crate::engineering::enabled(proj, l, "fire_insulation"));
        let m = len / 1000.;
        let t = 0.025;
        let (trade, label, kg, ef, ins) = match class {
            RunClass::Duct(sys) => {
                let sides = (w + h) * 0.001;
                (
                    "HVAC",
                    format!("아연도강판 덕트 ({})", sys.name()),
                    2. * sides * m * crate::autoroute::gauge_for_side(w.max(h)) * 0.001 * DENSITY_STEEL_KG_M3,
                    EF_GI_DUCT,
                    2. * (sides + 2. * t) * t * m,
                )
            }
            RunClass::Pipe(sys) => {
                let Some(d) = crate::mepdim::pipe_dim(props.pipe.unwrap(), w) else {
                    omitted.push(id);
                    return;
                };
                let (factor, label) = match sys {
                    PipeSys::Fire => (EF_CARBON_STEEL_PIPE, "소방 탄소강관 (SPP)"),
                    PipeSys::Sanitary => (EF_PVC_PIPE, "오배수 PVC VG2 (출처 약함)"),
                    PipeSys::HotWater => (EF_COPPER_PIPE, "급탕 동관"),
                    PipeSys::ColdWater => (EF_STS_PIPE, "급수 JIS G 3448 Su"),
                    _ => (EF_CARBON_STEEL_PIPE, "냉온수 탄소강관 (SPP)"),
                };
                (
                    if sys == PipeSys::Fire { "Fire" } else { "Piping" },
                    label.into(),
                    d.kg_m * m,
                    factor,
                    std::f32::consts::PI * t * (d.od / 1000. + t) * m,
                )
            }
            RunClass::Tray(_) => (
                "Electrical",
                "아연도 케이블 트레이".into(),
                (w + 2. * h) * 0.001 * m * 0.002 * DENSITY_STEEL_KG_M3,
                EF_CABLE_TRAY,
                0.,
            ),
        };
        match trade {
            "Fire" => fire_co2e_kg += kg * ef,
            "Piping" => piping_co2e_kg += kg * ef,
            "Electrical" => electrical_co2e_kg += kg * ef,
            _ => hvac_co2e_kg += kg * ef,
        }
        rows.push(ElementCarbonRow {
            element_id: id,
            level: l,
            trade: trade.into(),
            material_label: label,
            mass_kg: kg,
            factor_kgco2e_per_kg: ef,
            co2e_kg: kg * ef,
        });
        if props.insulated {
            let kg = ins * DENSITY_INSULATION_KG_M3;
            insulation_co2e_kg += kg * EF_INSULATION;
            rows.push(ElementCarbonRow {
                element_id: id,
                level: l,
                trade: "Insulation".into(),
                material_label: "보온재".into(),
                mass_kg: kg,
                factor_kgco2e_per_kg: EF_INSULATION,
                co2e_kg: kg * EF_INSULATION,
            });
        }
    };
    for x in proj.elements.iter().filter_map(mepnet::run_of) {
        section(x.id, x.level, x.class, x.w, x.h, x.len())
    }
    for x in mepnet::vertical_links(proj) {
        section(x.run, x.level, x.class, x.w, x.h, x.len_mm())
    }
    for x in mepnet::riser_links(proj) {
        section(x.lower, x.lower_level, x.class, x.w, x.h, x.len_mm)
    }
    for e in &proj.elements {
        match &e.kind {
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

    let total_co2e_kg = hvac_co2e_kg + piping_co2e_kg + electrical_co2e_kg + fire_co2e_kg + insulation_co2e_kg;
    let total_tco2e = total_co2e_kg / 1000.0;

    EmbodiedCarbonReport {
        basis_note: format!(
            "{} {} {}",
            CARBON_BASIS_NOTE,
            crate::mepdim::BASIS,
            if omitted.is_empty() {
                String::new()
            } else {
                format!("규격표에 없음, 제외 ID {omitted:?}")
            }
        ),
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

/// State of one Mechanical Equipment Law checklist item.
///
/// There is no "met" state: the checks look at what the model contains, which
/// cannot show that the law is satisfied. The best an item can be is
/// `NeedsReview` (content exists, a person must confirm it) or `FormOnly`
/// (a blank record for site entry was produced).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MechLawCheckStatus {
    /// What the item needs is not in the model.
    Missing,
    /// The model has the content, but compliance cannot be judged from the drawing.
    NeedsReview,
    /// Only a blank form for site measurements exists; nothing was measured.
    FormOnly,
    /// The item does not apply to this model.
    NotApplicable,
}

impl MechLawCheckStatus {
    pub fn label_ko(self) -> &'static str {
        match self {
            MechLawCheckStatus::Missing => "미작성",
            MechLawCheckStatus::NeedsReview => "확인 필요",
            MechLawCheckStatus::FormOnly => "양식만 작성 (미측정)",
            MechLawCheckStatus::NotApplicable => "해당 없음",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MechLawCheckRow {
    pub stage: String,
    pub item: String,
    pub status: MechLawCheckStatus,
    pub detail: String,
}

/// Pipe systems listed in the TAB water-balancing form.
fn is_tab_hydronic(sys: PipeSys) -> bool {
    matches!(
        sys,
        PipeSys::HwSupply | PipeSys::HwReturn | PipeSys::ColdWater | PipeSys::HotWater
    )
}

/// Evaluate simplified Mechanical Equipment Law (제15조/제16조/제21조) checks.
pub fn evaluate_mech_law_checks(proj: &Project) -> Vec<MechLawCheckRow> {
    use MechLawCheckStatus as S;
    let load_summary = summarize_hvac_loads(proj);
    let real_rooms = load_summary.rooms.len();

    let count = |f: &dyn Fn(&Kind) -> bool| proj.elements.iter().filter(|e| f(&e.kind)).count();
    let duct_count = count(&|k| matches!(k, Kind::Duct { .. }));
    let pipe_count = count(&|k| matches!(k, Kind::Pipe { .. }));
    let hydronic_pipe_count = count(&|k| matches!(k, Kind::Pipe { sys, .. } if is_tab_hydronic(*sys)));
    let terminal_count = count(&|k| matches!(k, Kind::Terminal { .. }));
    let equip_count = count(&|k| matches!(k, Kind::Equip { .. }));

    let mut checks = Vec::new();
    checks.push(MechLawCheckRow {
        stage: "착공전 확인".to_string(),
        item: "실별 냉난방 열부하 산정서 포함 여부".to_string(),
        status: if real_rooms == 0 { S::Missing } else { S::NeedsReview },
        detail: if real_rooms == 0 {
            format!("Room 요소 없음 - {}", load_summary.assumption_note())
        } else {
            format!(
                "실 {}개 간이 W/m2 산정 (용도를 알 수 없어 오피스로 계산 {}개), 냉방 {:.1} kW, 난방 {:.1} kW - 산정서로 쓰려면 설계자 확인 필요",
                real_rooms,
                load_summary.office_assumed_rooms,
                load_summary.total_cooling_kw,
                load_summary.total_heating_kw
            )
        },
    });
    checks.push(MechLawCheckRow {
        stage: "착공전 확인".to_string(),
        item: "덕트/배관 규격 및 계통 구성 적정성".to_string(),
        status: if duct_count == 0 && pipe_count == 0 { S::Missing } else { S::NeedsReview },
        detail: format!(
            "덕트 {}본, 배관 {}본 - 풍속, 정압, 양정은 이 점검에서 계산하지 않음",
            duct_count, pipe_count
        ),
    });
    let nfpc = crate::nfpc::evaluate_project_nfpc103(proj, crate::nfpc::recorded_pressure(proj));
    checks.push(MechLawCheckRow {
        stage: "착공전 확인".to_string(),
        item: "소방 배관 수리계산 대상 확인".to_string(),
        status: match nfpc.status {
            crate::nfpc::NfpcStatus::NotApplicable => S::NotApplicable,
            crate::nfpc::NfpcStatus::NotEvaluable if nfpc.fire_pipe_count == 0 => S::Missing,
            crate::nfpc::NfpcStatus::Fail | crate::nfpc::NfpcStatus::NotEvaluable | crate::nfpc::NfpcStatus::Preliminary => S::NeedsReview,
        },
        detail: format!("NFPC 103 {}", nfpc.summary_line()),
    });
    checks.push(MechLawCheckRow {
        stage: "사용전 검사".to_string(),
        item: "주요 기계장비 및 배관 물량 매핑".to_string(),
        status: if equip_count > 0 && (duct_count > 0 || pipe_count > 0) { S::NeedsReview } else { S::Missing },
        detail: format!(
            "장비 {}대, 덕트 {}본, 배관 {}본 - 물량만 집계, 설치 상태는 현장 확인 필요",
            equip_count, duct_count, pipe_count
        ),
    });
    checks.push(MechLawCheckRow {
        stage: "TAB 시운전".to_string(),
        item: "공기분배계통 풍량 밸런싱 기록표".to_string(),
        status: if terminal_count > 0 || duct_count > 0 { S::FormOnly } else { S::Missing },
        detail: format!(
            "디퓨저/그릴 {}개, 덕트 {}본 기입용 양식 (측정값 없음, +-10% 기준)",
            terminal_count, duct_count
        ),
    });
    checks.push(MechLawCheckRow {
        stage: "TAB 시운전".to_string(),
        item: "물분배계통 수량 밸런싱 기록표".to_string(),
        status: if hydronic_pipe_count > 0 { S::FormOnly } else { S::Missing },
        detail: if real_rooms == 0 { load_summary.assumption_note() } else {format!(
            "냉온수/급수 배관 {}본 기입용 양식 (측정값 없음, +-10% 기준), 간이 부하 기준 냉수유량 {:.1} LPM ({})",
            hydronic_pipe_count,
            load_summary.total_chw_lpm,
            load_summary.assumption_note()
        )},
    });

    checks
}

// Match the ownership rule in room_airflow_rows, including shared edges.
fn tab_room(rooms: &[&crate::model::Element], level: usize, p: P2) -> (Option<u64>, String) {
    for e in rooms {
        if e.level != level { continue; }
        if let Kind::Room { a, b, name, .. } = &e.kind {
            if loads::room_contains(*a,*b,p) {
                return (Some(e.id), if name.trim().is_empty() {format!("실-{}",e.id)}else{name.clone()});
            }
        }
    }
    (None,"공용".to_string())
}

/// Remark that opens every TAB row: the file is a blank record for site entry.
pub const TAB_FORM_NOTE: &str = "현장 기입용 양식 - 측정값 미기입";
/// Verdict cell of every TAB row until measurements are entered.
pub const TAB_NOT_MEASURED: &str = "미측정";

/// Export the TAB balancing record as a UTF-8 CSV string (with U+FEFF, stage 5 O12).
///
/// This is a form: only the design value is filled in. The measured columns and
/// the deviation stay empty and the verdict reads `미측정`, because nothing has
/// been measured. The remark says where each design value came from.
pub fn export_tab_balancing_csv(proj: &Project) -> String {
    tab_sheet(proj).0
}

pub fn tab_sheet(proj: &Project) -> (String, Vec<String>) {
    let mut pumps = Vec::new();
    // stage 5 O12: written by csv_file (U+FEFF, csv_text cells)
    const HEAD: [&str; 12] = ["계통명", "장비_디퓨저ID", "층", "실명", "항목", "단위", "설계값", "1차측정값", "조정후측정값", "편차_pct", "판정", "비고"];
    let mut out: Vec<Vec<String>> = Vec::new();

    use crate::model::EquipType::*;
    let rooms = room_airflow_rows(proj);
    let mut owners:Vec<_>=proj.elements.iter().filter(|e|matches!(e.kind,Kind::Room{..})).collect();
    owners.sort_unstable_by_key(|e|e.id);
    let flows=crate::airflow::design_flow(proj);
    for e in &proj.elements {
        let (sys,p,prefix)=match e.kind{
            Kind::Terminal{sys,p,..}=>(sys.name(),p,"T"),
            Kind::Duct{sys,a,b,..}=>(sys.name(),(a+b)*0.5,"D"),
            Kind::Pipe{sys,a,b,..} if is_tab_hydronic(sys)=>(sys.name(),(a+b)*0.5,"P"),
            Kind::Equip{et:et@(Ahu|Pump|Fcu),p,..}=>(et.name(),p,"E"),
            _=>continue,
        };
        let (room_id,room)=tab_room(&owners,e.level,p);
        let level=proj.levels.get(e.level).map(|l|l.name.clone()).unwrap_or_else(||format!("{}층",e.level+1));
        let mut row=|item:&str,unit:&str,value:Option<f32>,basis:&str|{
            let text=value.filter(|q|q.is_finite()&&*q>0.).map(|q|format!("{q:.1}")).unwrap_or_default();
            let mut note=format!("{TAB_FORM_NOTE} / ");
            if text.is_empty() && matches!(unit,"CMH"|"LPM"){note.push_str("유량 없음 ");}
            note.push_str(basis);
            if matches!(e.kind,Kind::Terminal{sys:DuctSys::Supply,..}){
                if let Some(r)=rooms.iter().find(|r|Some(r.room_id)==room_id) {
                    note.push_str(&format!(" / 실 필요 {:.1} 설치 {:.1} 차이 {:+.1} 외기 {:.1} CMH",r.supply_cmh,r.installed_cmh,r.difference_cmh,r.outdoor_cmh));
                }
            }
            out.push(vec![sys.to_string(),format!("{prefix}-{}",e.id),level.clone(),room.clone(),item.to_string(),unit.to_string(),text,String::new(),String::new(),String::new(),TAB_NOT_MEASURED.to_string(),note]);
        };
        let flow=flows.get(&e.id);
        let mut basis=flow.map(|f|f.source.to_owned()).unwrap_or_default();
        if let Some(s)=flow.and_then(|f|f.conflict.as_ref()){basis.push_str(&format!(" / 경고 {s}"));}
        let q=flow.map(|f|f.value);
        match e.kind {
            Kind::Terminal{flow,..}=>row("풍량","CMH",Some(flow),"모델의 디퓨저 풍량"),
            Kind::Duct{..}=>row("풍량","CMH",q,&basis),
            Kind::Pipe{..}=>row("수량","LPM",q,&basis),
            Kind::Equip{et,..}=>{
                if et==Pump {
                    let reason=if q.is_some() {basis.as_str()} else {
                        flows.holds.get(&e.id).copied().unwrap_or("연결 배관 없음")
                    };
                    row("수량","LPM",q,reason);
                    let display=q.map(|v|format!("{v:.1} L/min")).unwrap_or_else(||"공란".into());
                    pumps.push((e.id,format!("펌프 E-{} 설계 {display} / {reason} / {TAB_NOT_MEASURED}",e.id)));
                    row("양정","mAq",None,"현장 기입");
                }else{
                    if et==Fcu {
                        let tag=crate::mepeng::note_val_unit(&e.note,"Q").filter(|v|v.1=="CMH").map(|v|v.0);
                        row("풍량","CMH",tag,"Q 태그");
                    }else{row("풍량","CMH",q,&basis);}
                    let water=crate::mepeng::water_lpm(&e.note,"CHW").or_else(||{
                        if et==Fcu {crate::mepeng::pipe_q_lpm(&e.note).filter(|q|!q.1)} else {None}
                    });
                    row("수량","LPM",water.map(|v|v.0),if et==Fcu {"CHW 또는 Q 태그"}else{"CHW 태그"});
                    row("정압","Pa",None,"현장 기입");
                }
                row("회전수","rpm",None,"현장 기입");
                row("전류","A",None,"현장 기입");
            }
            _=>{}
        }
    }
    pumps.sort_unstable_by_key(|v|v.0);
    (crate::model::csv_file(&HEAD,&out),pumps.into_iter().map(|v|v.1).collect())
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
        assert_eq!(infer_room_usage_known("대회의실"), Some(RoomUsageKind::Meeting));
        assert_eq!(infer_room_usage_known("Server Room"), Some(RoomUsageKind::DataCenter));
        assert_eq!(infer_room_usage_known("클린룸 A"), Some(RoomUsageKind::Cleanroom));
        assert_eq!(infer_room_usage_known("기계실"), Some(RoomUsageKind::Mechanical));
        assert_eq!(infer_room_usage_known("화장실"), Some(RoomUsageKind::Restroom));
        assert_eq!(infer_room_usage_known("1층 로비"), Some(RoomUsageKind::Lobby));
        assert_eq!(infer_room_usage_known("일반 사무실"), Some(RoomUsageKind::Office));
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
        assert!(fallback_loads.is_empty());
        assert_eq!(summarize_hvac_loads(&empty_proj).levels_without_rooms.len(),2);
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
                sys: crate::model::TraySys::Power,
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
        assert_eq!(checks.len(), 6);
        assert!(checks.iter().any(|c| c.stage == "착공전 확인"));
        // No rooms: the load item is missing, not met (the old code passed it on an invented 100 m2 office).
        assert_eq!(checks[0].status, MechLawCheckStatus::Missing);
        assert!(checks[0].detail.contains("실 없음"), "{}", checks[0].detail);
        // No ducts or pipes: the sizing item is missing (a terminal alone is not a duct system).
        assert_eq!(checks[1].status, MechLawCheckStatus::Missing);
        // No sprinkler heads: not applicable.
        assert_eq!(checks[2].status, MechLawCheckStatus::NotApplicable);
        // Air TAB is a blank form; water TAB has no pipes (the old code passed it on total_chw_lpm > 0).
        assert_eq!(checks[4].status, MechLawCheckStatus::FormOnly);
        assert_eq!(checks[5].status, MechLawCheckStatus::Missing);
        let v = serde_json::to_value(&checks).unwrap();
        assert!(!v.to_string().contains("passed"));

        let csv = export_tab_balancing_csv(&proj);
        assert!(csv.starts_with("\u{feff}계통명,장비_디퓨저ID,층,실명,항목,단위,설계값,1차측정값,조정후측정값,편차_pct,판정,비고\n"));
        assert!(csv.contains("CMH"));
        assert!(!csv.contains("합격"), "{csv}");
        assert!(!csv.contains("재조정"), "{csv}");
        let row: Vec<&str> = csv.lines().nth(1).unwrap().split(',').collect();
        assert_eq!(row.len(), 12, "{row:?}");
        assert_eq!(row[6], "450.0");
        assert_eq!(&row[7..10], &["", "", ""], "measured values and deviation must stay empty");
        assert_eq!(row[10], "미측정");
        assert!(row[11].starts_with("현장 기입용 양식"), "{}", row[11]);
    }

    #[test]
    fn tab_unknown_flows_are_blank_and_never_pass() {
        let mut proj = Project::blank();
        proj.add(0, Kind::Duct { a: p2(0.0, 0.0), b: p2(5000.0, 0.0), w: 500.0, h: 300.0, z: 3000.0, sys: DuctSys::Supply });
        proj.add(0, Kind::Pipe { a: p2(0.0, 0.0), b: p2(4000.0, 0.0), dia: 80.0, z: 2800.0, sys: PipeSys::HwSupply });
        proj.add(0, Kind::Terminal { p: p2(1000.0, 1000.0), size: 600.0, flow: 0.0, z: 2800.0, sys: DuctSys::Supply });
        let csv = export_tab_balancing_csv(&proj);
        let rows: Vec<Vec<&str>> = csv.lines().skip(1).map(|l| l.split(',').collect()).collect();
        assert_eq!(rows.len(), 3);
        for r in &rows {
            assert_eq!(&r[7..11], &["", "", "", "미측정"], "{r:?}");
        }
        for prefix in ["T-","D-","P-"] {
            let r=rows.iter().find(|r|r[1].starts_with(prefix)).unwrap();
            assert_eq!(r[6],"");
            assert!(r[11].contains("유량 없음"),"{r:?}");
        }
        let checks = evaluate_mech_law_checks(&proj);
        assert_eq!(checks[1].status, MechLawCheckStatus::NeedsReview);
        assert!(checks[1].detail.contains("계산하지 않음"));
        assert_eq!(checks[5].status, MechLawCheckStatus::FormOnly);

        let empty=export_tab_balancing_csv(&Project::blank());
        assert_eq!(empty.lines().count(),1);
        let blank_checks=evaluate_mech_law_checks(&Project::blank());
        let water=blank_checks.iter().find(|r|r.item.contains("물분배")).unwrap();
        assert!(water.detail.contains("실 없음")&&!water.detail.contains("100 m2"),"{}",water.detail);

        // Neither a small section nor a normal one implies flow.
        let mut small = Project::blank();
        small.add(0, Kind::Pipe { a: p2(0.0, 0.0), b: p2(4000.0, 0.0), dia: 15.0, z: 2800.0, sys: PipeSys::ColdWater });
        small.add(0, Kind::Pipe { a: p2(0.0, 0.0), b: p2(4000.0, 0.0), dia: 50.0, z: 2800.0, sys: PipeSys::ColdWater });
        small.add(0, Kind::Duct { a: p2(0.0, 0.0), b: p2(5000.0, 0.0), w: 50.0, h: 50.0, z: 3000.0, sys: DuctSys::Supply });
        small.add(0, Kind::Duct { a: p2(0.0, 0.0), b: p2(5000.0, 0.0), w: 500.0, h: 300.0, z: 3000.0, sys: DuctSys::Supply });
        let csv = export_tab_balancing_csv(&small);
        let rows: Vec<&str> = csv.lines().skip(1).collect();
        assert_eq!(rows.len(),4);
        assert!(rows.iter().all(|l|l.contains("유량 없음") && l.split(',').nth(6)==Some("")),"{csv}");
    }

    #[test]
    fn rooms_with_unknown_usage_are_counted_as_office_assumptions() {
        let mut proj = Project::blank();
        proj.add(0, Kind::Room { a: p2(0.0, 0.0), b: p2(8000.0, 6000.0), name: "RM-S1".into(), num: String::new() });
        proj.add(0, Kind::Room { a: p2(8000.0, 0.0), b: p2(16000.0, 6000.0), name: "대회의실".into(), num: String::new() });
        proj.add(0, Kind::Room { a: p2(0.0, 6000.0), b: p2(8000.0, 12000.0), name: "일반 사무실".into(), num: String::new() });
        let s = summarize_hvac_loads(&proj);
        assert_eq!(s.rooms.len(), 3);
        assert_eq!(s.office_assumed_rooms, 1);
        assert_eq!(s.levels_without_rooms.len(), 1);
        assert!(s.rooms.iter().find(|r| r.room_name == "RM-S1").unwrap().usage_assumed_office);
        assert_eq!(infer_room_usage_known("RM-S1"), None);
        assert_eq!(infer_room_usage_known("RM-S1").unwrap_or(RoomUsageKind::Office), RoomUsageKind::Office);

        let blank = summarize_hvac_loads(&Project::blank());
        assert_eq!(blank.levels_without_rooms.len(), 2);
        assert_eq!(blank.office_assumed_rooms, 0);
    }
}
