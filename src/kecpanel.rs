//! KEC 232.3.9 panelboard load calculation, breaker/cable sizing, and CSV schedule export.
//!
//! Pure Rust implementation with no external C/PDF crates or `std::fs` calls,
//! suitable for both desktop and `wasm32` targets.

use crate::model::{Element, EquipType, Kind, Project, P2};
use std::collections::{BTreeMap, BTreeSet};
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
    /// Where `short_circuit_ka` came from. Always a frame-size default today:
    /// no transformer or fault-level calculation is made.
    pub short_circuit_basis: String,
    pub cable_mm2: f32,
    pub allowable_iz_a: f32,
    pub voltage_drop_pct: f32,
    pub allowed_drop_pct: f32,
    /// Breaker and cable coordinate for the current from the assumed load, power
    /// factor and demand factor; serialized under a name that says so.
    #[serde(rename = "protection_coord_ok_on_assumed_values")]
    pub protection_coord_ok: bool,
    /// Within the KEC limits for the assumed load, length and kA (not for the
    /// real installation); serialized under a name that says so.
    #[serde(rename = "kec_ok_on_assumed_values")]
    pub kec_ok: bool,
    /// 4C W3: parallel cables of `cable_mm2` each (1 = a single cable).
    #[serde(default = "one_run")]
    pub cable_runs: u8,
    /// 4C W3: the current is above 800AT (`OUT_OF_RANGE`); `at_a` and `af_a` are 0.
    #[serde(default)]
    pub out_of_range: bool,
    /// 4C W3: phase the circuit is on (`L1`, `L2`, `L3`, `3P`; empty for the old selection).
    #[serde(default)]
    pub phase: String,
    /// 4C W3: installation method of the ampacity table (`E`, assumed).
    #[serde(default)]
    pub install_method: String,
    /// 4C W3: ambient temperature for Kt (assumed 40 C), Kt and Kg used for `allowable_iz_a`.
    #[serde(default)]
    pub ambient_c: f32,
    #[serde(default)]
    pub kt: f32,
    #[serde(default)]
    pub kg: f32,
    /// 4C W3: conventional tripping current I2 = k x In.
    #[serde(default)]
    pub i2_a: Option<f32>,
    /// 4C W3: notes of this circuit (`OUT_OF_RANGE`, the placement review notice).
    #[serde(default)]
    pub notes: Vec<String>,
    /// 4C W4 rule E10: calculated short-circuit current at this breaker, kA;
    /// `None` = [`SC_NOT_CALCULATED`]. Kept apart from `short_circuit_ka` (the product Icu
    /// default).
    #[serde(default)]
    pub isc_ka: Option<f32>,
    /// 4C W4: [`ISC_TR_ONLY`], [`ISC_WITH_CABLE`] or [`ISC_WITH_ASSUMED_LENGTH`].
    #[serde(default)]
    pub isc_basis: String,
    /// 4C W4: `SC_NOT_CALCULATED`, `OK_ASSUMED` or `NG_ASSUMED`.
    #[serde(default)]
    pub sc_check: String,
}

fn one_run() -> u8 {
    1
}

impl BreakerSelection {
    /// AT text for CSV and SLD: the rating or `OUT_OF_RANGE` (never a made-up AT).
    pub fn at_text(&self) -> String {
        if self.out_of_range { OUT_OF_RANGE.to_string() } else { self.at_a.to_string() }
    }
    /// AF text, blank when out of range.
    pub fn af_text(&self) -> String {
        if self.out_of_range { String::new() } else { self.af_a.to_string() }
    }
    /// Cable text: `2.5` or `2x150` for parallel cables; blank without a cable.
    pub fn cable_text(&self) -> String {
        if self.cable_mm2 <= 0.0 {
            String::new()
        } else if self.cable_runs > 1 {
            format!("{}x{}", self.cable_runs, self.cable_mm2)
        } else {
            format!("{:.1}", self.cable_mm2)
        }
    }
}

/// Result of the KEC check. Every calculated value rests on assumed loads,
/// lengths, power factors and kA, so the value itself says "assumed".
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum KecCheckStatus {
    /// No panel, light or equipment in the model: nothing to check.
    NotApplicable,
    /// No violation for the assumed values.
    OkOnAssumedValues,
    /// At least one violation for the assumed values.
    NgOnAssumedValues,
}

impl KecCheckStatus {
    fn from_violations(violations: usize) -> Self {
        if violations == 0 {
            KecCheckStatus::OkOnAssumedValues
        } else {
            KecCheckStatus::NgOnAssumedValues
        }
    }

    /// Same text as the JSON value.
    pub fn name(self) -> &'static str {
        match self {
            KecCheckStatus::NotApplicable => "not_applicable",
            KecCheckStatus::OkOnAssumedValues => "ok_on_assumed_values",
            KecCheckStatus::NgOnAssumedValues => "ng_on_assumed_values",
        }
    }

    /// Short ASCII code for CSV cells and the SLD (never a bare "OK").
    pub fn code(self) -> &'static str {
        match self {
            KecCheckStatus::NotApplicable => "N/A",
            KecCheckStatus::OkOnAssumedValues => "OK_ASSUMED",
            KecCheckStatus::NgOnAssumedValues => "NG_ASSUMED",
        }
    }
}

/// CSV cell for one breaker result: says that the check used assumed values.
fn breaker_check_code(ok: bool) -> &'static str {
    if ok { "OK_ASSUMED" } else { "NG_ASSUMED" }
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
    /// Where `connected_w` came from (see [`LOAD_ASSUMED_LIGHT`] and siblings).
    pub load_basis: String,
    /// Where `length_m` came from.
    pub length_basis: String,
    /// 4C W4: where voltage, phase and power factor came from (`TAG`, `PARTLY_TAG`,
    /// [`PF_DF_V_ASSUMED`]).
    #[serde(default)]
    pub elec_basis: String,
    pub selection: BreakerSelection,
    /// 4C W6 rule E13: the model elements (power trays) the circuit is traced on; empty
    /// when its length is estimated. Not written out.
    #[serde(skip)]
    pub tray_ids: Vec<u64>,
    /// 4C W6b: the demand factor is from the run record (or the fixed 1.00 of a fire
    /// load), not assumed. Not written out.
    #[serde(skip)]
    pub demand_factor_given: bool,
}

/// Aggregated panelboard schedule including feeder voltage drop and main breaker.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct KecPanelSchedule {
    /// The model panel; `None` for a virtual one (4C W3: never a number that could be a
    /// real element id).
    pub panel_id: Option<u64>,
    pub panel_tag: String,
    pub level: usize,
    pub level_name: String,
    /// `true` when the model has no Panel on this level and one was invented.
    pub virtual_panel: bool,
    pub total_connected_kw: f32,
    pub total_demand_kw: f32,
    pub feeder_length_m: f32,
    /// Where `feeder_length_m` came from.
    pub feeder_length_basis: String,
    pub feeder_drop_pct: f32,
    pub max_total_drop_pct: f32,
    pub main_breaker: BreakerSelection,
    pub branches: Vec<KecBranchRow>,
    pub kec_status: KecCheckStatus,
    /// 4C W3: demand / connected (rule E10 MAIN row); `None` when nothing is connected.
    #[serde(default)]
    pub main_demand_factor: Option<f32>,
    /// 4C W3: no circuit at all (`NO_LOAD`).
    #[serde(default)]
    pub no_load: bool,
    /// 4C W3: notes of [`size_panel`] (`NO_LOAD`, `OUT_OF_RANGE`, ...).
    #[serde(default)]
    pub notes: Vec<String>,
    /// 4C W6 rule E13: the trays the feeder from the MDB is traced on. Not written out.
    #[serde(skip)]
    pub feeder_tray_ids: Vec<u64>,
    /// 4C W6b: a model panel without a name (`panel_tag` is then `LP-<level>`, the form
    /// of a virtual panel). Not written out.
    #[serde(skip)]
    pub unnamed: bool,
}

/// Project-wide KEC panelboard load calculation report.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct KecProjectReport {
    pub supply_mode: KecSupplyMode,
    pub panels: Vec<KecPanelSchedule>,
    pub total_connected_kw: f32,
    pub total_demand_kw: f32,
    pub violation_count: usize,
    /// `not_applicable` for a model with nothing electrical; otherwise the result
    /// for the assumed values.
    pub kec_status: KecCheckStatus,
    /// Every value taken as an assumption instead of from the model.
    pub assumptions: Vec<String>,
    /// 4C W3: notices that are neither a violation nor a deduction (the placement
    /// review of long parallel runs).
    #[serde(default)]
    pub notices: Vec<String>,
    /// 4C W3: rounds of the parallel / grouping iteration, and whether it settled.
    #[serde(default)]
    pub kg_rounds: usize,
    #[serde(default)]
    pub kg_settled: bool,
    /// 4C W4 rule E7: the building incomer; `None` with no panel.
    #[serde(default)]
    pub incomer: Option<IncomerSelection>,
    /// 4C W4: items to confirm (incomer above 800AT): neither a violation nor a deduction.
    #[serde(default)]
    pub confirm_items: Vec<String>,
    /// 4C W4: run-record values that cannot be used (counted as violations).
    #[serde(default)]
    pub input_errors: Vec<String>,
    /// 4C W4 rule E9: loads taken (or, with `EM=0`, not taken) as fire loads, and why.
    #[serde(default)]
    pub fire_loads: Vec<String>,
    /// 4C W4: tags that are written but cannot be used.
    #[serde(default)]
    pub tag_problems: Vec<String>,
    /// 4C W4: transformer secondary short-circuit current, kA; `None` = [`SC_NOT_CALCULATED`].
    #[serde(default)]
    pub isc_ka: Option<f32>,
}

/// The building incomer of the report (rule E7, owner decision on question 1).
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct IncomerSelection {
    /// Sum of the panels' phase demand currents, per phase.
    pub phase_demand_a: [f32; 3],
    /// Largest phase.
    pub ib_a: f32,
    /// Largest panel main AT (the incomer is at least this).
    pub min_at_a: u16,
    /// `None` = above 800AT ([`OUT_OF_RANGE`]).
    pub at_a: Option<u16>,
    pub af_a: Option<u16>,
    pub cable_mm2: Option<f32>,
    pub cable_runs: u8,
    pub iz_a: Option<f32>,
    /// `None` = [`INCOMER_LENGTH_NOT_GIVEN`].
    pub length_m: Option<f32>,
    /// `None` without a length or without a cable.
    pub drop_pct: Option<f32>,
    /// Product default by frame size (원문 대조 전).
    pub icu_ka: Option<u16>,
    /// Fault level at the incomer breaker; `None` = [`SC_NOT_CALCULATED`].
    pub isc_ka: Option<f32>,
    /// [`ISC_TR_ONLY`] (no incomer length) or [`ISC_WITH_CABLE`].
    #[serde(default)]
    pub isc_basis: String,
    /// `SC_NOT_CALCULATED`, `OK_ASSUMED` or `NG_ASSUMED`.
    pub sc_check: String,
    pub supply_mode: KecSupplyMode,
    /// 800AT or less and the breaker, cable or breaking capacity fails: [`KEC_INCOMER_NG`].
    pub violation: bool,
    /// Above 800AT: [`SUPPLY_CONFIRM`] (lv) or [`TR_SECONDARY_CONFIRM`] (hv) with the current.
    pub confirm: Option<String>,
    pub notes: Vec<String>,
}

impl IncomerSelection {
    pub fn out_of_range(&self) -> bool {
        self.at_a.is_none()
    }
    /// AT text: the rating or `OUT_OF_RANGE` (never a made-up AT).
    pub fn at_text(&self) -> String {
        self.at_a.map_or(OUT_OF_RANGE.to_string(), |a| a.to_string())
    }
    pub fn af_text(&self) -> String {
        self.af_a.map(|a| a.to_string()).unwrap_or_default()
    }
    /// `185` or `2x150`; blank without a cable.
    pub fn cable_text(&self) -> String {
        match self.cable_mm2 {
            None => String::new(),
            Some(m) if self.cable_runs > 1 => format!("{}x{}", self.cable_runs, m),
            Some(m) => format!("{m}"),
        }
    }
}

/// The report's incomer from [`size_incomer`]: above 800AT an item to confirm; at
/// 800AT or less a violation when no cable is chosen or the breaking capacity is below Isc.
/// `tr_x`: transformer reactance (`None` without data); `incomer_r`: the incomer cable
/// resistance when its length is given (else 0: the transformer secondary value).
fn incomer_selection(inc: &IncomerSizing, supply: KecSupplyMode, tr_x: Option<f64>, incomer_r: f64) -> IncomerSelection {
    let at = inc.at.at();
    let icu = inc.af.map(default_icu_ka);
    // 4C W4c: under hv the incomer breaker is the transformer secondary main breaker,
    // judged at the secondary value (R = 0); under lv at the end of the incomer cable
    let r = if supply == KecSupplyMode::HighVoltageSubstation { 0.0 } else { incomer_r };
    let fc = fault_cell(tr_x, inc.af, r, false);
    let mut notes = inc.notes.clone();
    if tr_x.is_none() {
        notes.push(SC_NOT_CALCULATED.to_string());
    }
    notes.extend(fc.note.clone());
    if fc.thin_margin {
        notes.push(SC_THIN_MARGIN.to_string());
    }
    let (isc_ka, isc_basis, sc_check) = (fc.isc_ka, fc.basis, fc.check);
    let violation = at.is_some() && (inc.cable.is_none() || sc_check == "NG_ASSUMED");
    if violation {
        notes.push(KEC_INCOMER_NG.to_string());
    }
    // 4C W4c: a current that rounds to 800.0 A is written as just above 800 A
    let over = if (inc.ib_a * 10.0).round() / 10.0 <= 800.0 { format!("인입 {:.3} A가 800 A를 조금 넘음", inc.ib_a) } else { format!("인입 {:.1} A가 800AT를 넘음", inc.ib_a) };
    let confirm = at.is_none().then(|| match supply {
        KecSupplyMode::LowVoltage => format!("{SUPPLY_CONFIRM}: {over} (고압 수전이나 인입 나누기 검토)"),
        KecSupplyMode::HighVoltageSubstation => format!("{TR_SECONDARY_CONFIRM}: {over}"),
    });
    IncomerSelection {
        phase_demand_a: inc.phase_demand_a.map(|v| v as f32),
        ib_a: inc.ib_a as f32,
        min_at_a: 0,
        at_a: at,
        af_a: inc.af,
        cable_mm2: inc.cable.map(|c| c.mm2 as f32),
        cable_runs: inc.cable.map_or(1, |c| c.runs),
        iz_a: inc.cable.map(|c| c.iz_a as f32),
        length_m: inc.length_m.map(|v| v as f32),
        drop_pct: inc.drop_pct.map(|v| v as f32),
        icu_ka: icu,
        isc_ka,
        isc_basis,
        sc_check,
        supply_mode: supply,
        violation,
        confirm,
        notes,
    }
}

/// Panel exists in the model.
pub const PANEL_FROM_MODEL: &str = "MODEL";
/// No panel on that level in the model; this one was invented for the schedule.
pub const PANEL_VIRTUAL: &str = "VIRTUAL";
/// Lighting load: a fixed 40 W per light (no rating in the model).
pub const LOAD_ASSUMED_LIGHT: &str = "ASSUMED_40W_PER_LIGHT";
/// Outlet circuit: the model has no outlets; one fixed 2,400 W circuit per panel.
pub const LOAD_ASSUMED_OUTLET: &str = "ASSUMED_FIXED_2400W_NO_OUTLETS_IN_MODEL";
/// Equipment load: a fixed value per equipment type (no rated kW in the model).
pub const LOAD_ASSUMED_EQUIP: &str = "ASSUMED_TYPE_DEFAULT";
/// Main feeder load: the sum of the (assumed) branch loads.
pub const LOAD_SUM_OF_BRANCHES: &str = "SUM_OF_ASSUMED_BRANCHES";
/// 4C W3: branch length traced along the power trays plus both verticals.
pub const LENGTH_TRAY_TRACED: &str = "TRAY_TRACED";
/// 4C W3: branch length |dx| + |dy| plus both verticals (no tray path to the panel).
pub const LENGTH_MANHATTAN: &str = "MANHATTAN_ESTIMATED";
/// 4C W3 rule E6: feeder traced along the trays from the `ROLE=MDB` panel.
pub const FEEDER_MDB_TRACED: &str = "MDB_TRACED";
/// 4C W3 rule E6: feeder |dx| + |dy| + storey height difference from the `ROLE=MDB` panel.
pub const FEEDER_MDB_MANHATTAN: &str = "MDB_MANHATTAN";
/// 4C W3 rule E6: no `ROLE=MDB` panel: 10 m plus the level elevation (assumed).
pub const FEEDER_ASSUMED_10M: &str = "ASSUMED_10M_PLUS_ELEV";
/// 4C W3 notice (W1d review 4): not a violation and no deduction.
pub const REVIEW_PLACEMENT: &str = "분전반 위치나 승압 재검토";
/// 4C W3: the parallel / grouping iteration did not settle within its rounds: the cables
/// of the last sizing would give larger counts than they were sized with (4C W3b: no
/// longer called the safe side).
pub const KG_NOT_SETTLED: &str = "KG_ITERATION_NOT_SETTLED";
/// Circuit length is a fixed constant.
pub const LENGTH_ASSUMED_FIXED: &str = "ASSUMED_FIXED";
/// Power factor, demand factor, voltage and phase: fixed by load category or type.
pub const PF_DF_V_ASSUMED: &str = "ASSUMED_BY_CATEGORY";
/// 4C W4 rule E9: voltage, phase and power factor all from the `V`, `PH`, `PF` tags.
pub const PF_DF_V_FROM_TAG: &str = "TAG";
/// 4C W4: some of `V`, `PH`, `PF` from tags, the rest assumed by type.
pub const PF_DF_V_PARTLY_TAG: &str = "PARTLY_TAG";
/// 4C W4 rule E9: load from the `KW` tag (equipment) or the `W` tags of every light.
pub const LOAD_FROM_TAG: &str = "TAG";
/// 4C W4: lighting circuit where only some lights have a `W` tag (the rest 40 W).
pub const LOAD_PARTLY_TAG: &str = "PARTLY_TAG_REST_40W";
/// 4C W4 notice: the breaker passes only with the feeder cable taken off, and the feeder
/// length is assumed or estimated. Neither a violation nor a deduction.
pub const SC_ASSUMED_FEEDER: &str = "단락전류는 가정한 간선 길이로 계산";
/// 4C W4: basis of the fault level at a breaker: the transformer alone.
pub const ISC_TR_ONLY: &str = "TR_ONLY";
/// 4C W4: transformer plus the incomer and / or feeder cable.
pub const ISC_WITH_CABLE: &str = "WITH_CABLE";
/// 4C W4: as `WITH_CABLE`, with an assumed or estimated feeder length.
pub const ISC_WITH_ASSUMED_LENGTH: &str = "WITH_ASSUMED_LENGTH";
/// 4C W4 (owner decision, question 1): incomer above 800AT under low-voltage supply.
pub const SUPPLY_CONFIRM: &str = "수전 방식 확인";
/// 4C W4 (coordinator default): incomer above 800AT under high-voltage supply.
pub const TR_SECONDARY_CONFIRM: &str = "변압기 2차 주차단기 선정 확인";
/// 4C W4: violation of an incomer of 800AT or less that fails the criteria.
pub const KEC_INCOMER_NG: &str = "KEC_INCOMER_NG";
/// Breaking capacity looked up from the frame size, not a short-circuit calculation.
pub const SC_DEFAULT_BY_FRAME: &str = "DEFAULT_BY_AF";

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

/// Run-record values of the KEC check (4C W4). Every output reads them through
/// [`kec_settings`]; the defaults are the assumptions of decision 2.12.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct KecInputs {
    /// The assumed outlet circuit of every panel, W (0: no outlet circuit).
    pub outlet_w: f64,
    /// Ambient temperature for Kt, C (assumed).
    pub ambient_c: f64,
    /// Demand factors: lighting, outlets (and untyped equipment), power (motors).
    pub lighting_df: f64,
    pub outlet_df: f64,
    pub power_df: f64,
    /// Incomer length, m (`None`: [`INCOMER_LENGTH_NOT_GIVEN`]).
    pub incomer_length_m: Option<f64>,
    /// Transformer kVA and %Z; Isc only when both are given.
    pub transformer_kva: Option<f64>,
    pub transformer_z_pct: Option<f64>,
    /// 4C W6b: lighting, outlets and power demand factors written in the run record (the
    /// SLD marks a demand total `*` when one of its factors is assumed).
    pub df_given: [bool; 3],
}

impl Default for KecInputs {
    fn default() -> Self {
        KecInputs {
            outlet_w: 2_400.0,
            ambient_c: 40.0,
            lighting_df: KecLoadCategory::Lighting.demand_factor() as f64,
            outlet_df: KecLoadCategory::PowerOutlet.demand_factor() as f64,
            power_df: KecLoadCategory::HvacMotor.demand_factor() as f64,
            incomer_length_m: None,
            transformer_kva: None,
            transformer_z_pct: None,
            df_given: [false; 3],
        }
    }
}

impl KecInputs {
    /// Demand factor of a category (fire and emergency loads always 1.00).
    pub fn demand_factor(&self, c: KecLoadCategory) -> f64 {
        match c {
            KecLoadCategory::Lighting => self.lighting_df,
            KecLoadCategory::PowerOutlet => self.outlet_df,
            KecLoadCategory::HvacMotor => self.power_df,
            KecLoadCategory::FireEmergency => 1.0,
        }
    }
    /// 4C W6b: is the demand factor of `c` from the run record (fire and emergency: the
    /// fixed 1.00 of the rule, not an assumption)?
    pub fn demand_factor_given(&self, c: KecLoadCategory) -> bool {
        match c {
            KecLoadCategory::Lighting => self.df_given[0],
            KecLoadCategory::PowerOutlet => self.df_given[1],
            KecLoadCategory::HvacMotor => self.df_given[2],
            KecLoadCategory::FireEmergency => true,
        }
    }
}

/// The KEC settings of a project: the supply mode and the inputs of the run record,
/// with every input error (a value out of range, not a number, or two storeys of the
/// record giving different building values).
#[derive(Debug, Clone, PartialEq)]
pub struct KecSettings {
    pub supply_mode: KecSupplyMode,
    /// `true` when `supply_mode` was written in the run record.
    pub supply_given: bool,
    pub inputs: KecInputs,
    pub errors: Vec<String>,
    /// 4C W4c: run-record keys that are not read (a notice, not an error): an unknown key
    /// starting with supply / transformer / incomer / demand / ambient, and a transformer
    /// value given without the other one.
    pub warnings: Vec<String>,
}

/// The run-record keys of the KEC check.
pub const KEC_RUN_KEYS: [&str; 5] = ["supply_mode", "demand_factors", "incomer_length_m", "transformer_kva", "transformer_z_pct"];
/// Prefixes of run-record keys that look like KEC keys (4C W4c).
pub const KEC_RUN_PREFIXES: [&str; 5] = ["supply", "transformer", "incomer", "demand", "ambient"];
/// 4C W4c: notice head of a run-record value that is not read.
pub const RUN_KEY_IGNORED: &str = "실행 기록 값 무시";
/// The fields read inside `demand_factors` (4C W4d: also named when written at the top).
pub const KEC_DF_FIELDS: [&str; 5] = ["lighting", "outlets", "power", "ambient_c", "outlet_w"];

/// `lv` / `hv` (also the long names); anything else is an error.
pub fn parse_supply_mode(s: &str) -> Result<KecSupplyMode, String> {
    match s {
        "lv" | "low_voltage" => Ok(KecSupplyMode::LowVoltage),
        "hv" | "high_voltage" => Ok(KecSupplyMode::HighVoltageSubstation),
        _ => Err(format!("supply_mode '{s}' 확인 필요 (lv 또는 hv)")),
    }
}

impl KecSupplyMode {
    /// `lv` / `hv`, the run-record value.
    pub fn key(self) -> &'static str {
        match self {
            KecSupplyMode::LowVoltage => "lv",
            KecSupplyMode::HighVoltageSubstation => "hv",
        }
    }
}

/// 4C W4e: a run-record key as shown in a notice: spaces kept, tabs, line breaks and other
/// blank or control characters escaped (`\t`, `\u{a0}`) so a screen font shows them.
fn shown_key(k: &str) -> String {
    k.chars().map(|c| if c == ' ' || !(c.is_whitespace() || c.is_control()) { c.to_string() } else { c.escape_default().to_string() }).collect()
}

/// Read the KEC settings from the run record (`run_table.rows[*].engineering`).
/// The keys are building values: the storeys that give one must agree.
pub fn kec_settings(proj: &Project) -> KecSettings {
    use serde_json::Value;
    let mut errors = Vec::new();
    // one building value of `key` (and of `field` inside an object)
    let value = |key: &str, field: Option<&str>, errors: &mut Vec<String>| -> Option<Value> {
        let mut found: Option<(usize, Value)> = None;
        for row in &proj.run_table.rows {
            let Some(v) = row.engineering.0.get(key) else { continue };
            let v = match field {
                Some(f) => match v.get(f) {
                    Some(x) => x.clone(),
                    None => continue,
                },
                None => v.clone(),
            };
            match &found {
                None => found = Some((row.level, v)),
                Some((l, w)) if *w != v => {
                    let name = field.map_or(key.to_string(), |f| format!("{key}.{f}"));
                    let msg = format!("'{name}' 값이 층마다 다름 ({} {w}, {} {v}) 확인 필요", proj.level_name(*l), proj.level_name(row.level));
                    if !errors.contains(&msg) {
                        errors.push(msg);
                    }
                }
                _ => {}
            }
        }
        found.map(|x| x.1)
    };
    let number = |key: &str, field: Option<&str>, lo: f64, hi: f64, errors: &mut Vec<String>| -> Option<f64> {
        let v = value(key, field, errors)?;
        let name = field.map_or(key.to_string(), |f| format!("{key}.{f}"));
        match v.as_f64() {
            Some(x) if x.is_finite() && x >= lo && x <= hi => Some(x),
            _ => {
                errors.push(format!("'{name}' 값 {v} 확인 필요 ({lo}~{hi})"));
                None
            }
        }
    };
    let mut inputs = KecInputs::default();
    let (supply_mode, supply_given) = match value("supply_mode", None, &mut errors) {
        None => (KecSupplyMode::LowVoltage, false),
        Some(v) => match v.as_str().map(parse_supply_mode) {
            Some(Ok(m)) => (m, true),
            _ => {
                errors.push(format!("'supply_mode' 값 {v} 확인 필요 (lv 또는 hv)"));
                (KecSupplyMode::LowVoltage, false)
            }
        },
    };
    if let Some(v) = value("demand_factors", None, &mut errors) {
        if let Some(o) = v.as_object() {
            for k in o.keys() {
                if !KEC_DF_FIELDS.contains(&k.as_str()) {
                    // 4C W4d: another case of a field is named (still an input error)
                    match KEC_DF_FIELDS.iter().find(|f| f.eq_ignore_ascii_case(k)) {
                        Some(right) => errors.push(format!("'demand_factors.{k}' 모르는 키 (대문자와 소문자가 다름: '{right}'로 적어야 함)")),
                        None => errors.push(format!("'demand_factors.{k}' 모르는 키 (읽는 키: {})", KEC_DF_FIELDS.join(", "))),
                    }
                }
            }
        } else {
            errors.push(format!("'demand_factors' 값 {v} 확인 필요 (객체)"));
        }
    }
    let df = |f: &str, errors: &mut Vec<String>| number("demand_factors", Some(f), 0.0, 1.0, errors);
    if let Some(x) = df("lighting", &mut errors) {
        inputs.lighting_df = x;
        inputs.df_given[0] = true;
    }
    if let Some(x) = df("outlets", &mut errors) {
        inputs.outlet_df = x;
        inputs.df_given[1] = true;
    }
    if let Some(x) = df("power", &mut errors) {
        inputs.power_df = x;
        inputs.df_given[2] = true;
    }
    // the Kt table ends at 60 C (the brief schema allows up to 80: above 60 is an error here)
    if let Some(x) = number("demand_factors", Some("ambient_c"), 10.0, 60.0, &mut errors) {
        inputs.ambient_c = x;
    }
    if let Some(x) = number("demand_factors", Some("outlet_w"), 0.0, 1_000_000.0, &mut errors) {
        inputs.outlet_w = x;
    }
    // 4C W4c: storeys with different demand_factors are one error (the object), not one
    // more per field
    if errors.iter().any(|e| e.starts_with("'demand_factors' 값이 층마다 다름")) {
        errors.retain(|e| !(e.starts_with("'demand_factors.") && e.contains("층마다 다름")));
    }
    inputs.incomer_length_m = number("incomer_length_m", None, 0.001, 100_000.0, &mut errors);
    inputs.transformer_kva = number("transformer_kva", None, 0.001, 1_000_000.0, &mut errors);
    inputs.transformer_z_pct = number("transformer_z_pct", None, 0.001, 100.0, &mut errors);
    // 4C W4c: keys that look like KEC keys but are not read, and half the transformer
    let mut warnings: Vec<String> = Vec::new();
    for row in &proj.run_table.rows {
        for k in row.engineering.0.keys() {
            if KEC_RUN_KEYS.contains(&k.as_str()) {
                continue;
            }
            // 4C W4d (review M1, L3): compared without case; a known key in another case
            // and a demand_factors field written at the top are named (not read).
            // 4C W4e (review C1): and without spaces or tabs before and after it. The key
            // is shown as written, with a tab as \t, so the spaces can be seen.
            let trimmed = k.trim();
            let low = trimmed.to_lowercase();
            let spaced = trimmed.len() != k.len();
            let shown = shown_key(k);
            let msg = if let Some(right) = KEC_RUN_KEYS.iter().find(|r| **r == low) {
                let why = match (spaced, trimmed != low) {
                    (true, true) => "앞뒤 빈칸이 있고 대문자와 소문자가 다름",
                    (true, false) => "앞뒤 빈칸이 있음",
                    _ => "대문자와 소문자가 다름",
                };
                Some(format!("{RUN_KEY_IGNORED}: '{shown}'는 {why}, 무시 ('{right}'로 적어야 함)"))
            } else if let Some(field) = KEC_DF_FIELDS.iter().find(|f| **f == low) {
                let sp = if spaced { "앞뒤 빈칸이 있고 " } else { "" };
                Some(format!("{RUN_KEY_IGNORED}: '{shown}'는 {sp}demand_factors 안에 적어야 함, 무시 (\"demand_factors\": {{\"{field}\": ..}})"))
            } else if KEC_RUN_PREFIXES.iter().any(|p| low.starts_with(p)) {
                Some(format!("{RUN_KEY_IGNORED}: '{shown}'는 모르는 키 (읽는 키: {})", KEC_RUN_KEYS.join(", ")))
            } else {
                None
            };
            if let Some(msg) = msg {
                if !warnings.contains(&msg) {
                    warnings.push(msg);
                }
            }
        }
    }
    let given = |k: &str| proj.run_table.rows.iter().any(|r| r.engineering.0.contains_key(k));
    for (have, miss) in [("transformer_kva", "transformer_z_pct"), ("transformer_z_pct", "transformer_kva")] {
        if given(have) && !given(miss) {
            warnings.push(format!("{RUN_KEY_IGNORED}: {have}만 있고 {miss}가 없어 단락전류를 계산하지 않음 ({miss}를 적어야 함)"));
        }
    }
    KecSettings { supply_mode, supply_given, inputs, errors, warnings }
}

/// Equipment and light tags of rule E9 (`KW`, `V`, `PH`, `PF`, `W`, `EM`). A tag that
/// is written but cannot be used (not a number, out of range, written twice, wrong
/// unit) is never dropped silently: it is in `problems`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct LoadTags {
    pub kw: Option<f64>,
    pub v: Option<f64>,
    pub ph: Option<u8>,
    pub pf: Option<f64>,
    pub w: Option<f64>,
    pub em: Option<bool>,
    pub problems: Vec<String>,
}

/// Upper bounds of the load tags (input sanity, not KEC values).
const TAG_MAX_KW: f64 = 10_000.0;
const TAG_V_RANGE: (f64, f64) = (100.0, 1_000.0);
const TAG_MAX_W: f64 = 100_000.0;

pub fn load_tags(e: &Element) -> LoadTags {
    let keys: &[&str] = match e.kind {
        Kind::Equip { .. } => &["KW", "V", "PH", "PF", "EM"],
        Kind::Light { .. } => &["W", "EM"],
        _ => &[],
    };
    let mut t = LoadTags::default();
    for &key in keys {
        let written: Vec<&str> = e.note.split_whitespace().filter_map(|tok| tok.split_once('=')).filter(|(k, _)| *k == key).map(|(_, v)| v).collect();
        // `KW= 5` (nothing after the equals sign) is told by [`ignored_elec_tags`]
        if written.is_empty() || written == [""] {
            continue;
        }
        let shown = format!("#{} {key}={}", e.id, written.join(","));
        if written.len() > 1 {
            t.problems.push(format!("{shown}: 두 번 적음, 무시"));
            continue;
        }
        // 4C W4c: the number read as f64 (an f32 made 800 A 800.00003 A)
        let x = crate::engineering::tag(&e.kind, &e.note, key).and_then(|_| note_val_f64(&e.note, key));
        let Some(x) = x else {
            t.problems.push(format!("{shown}: 읽을 수 없거나 범위 밖, 무시"));
            continue;
        };
        let bad = |t: &mut LoadTags, why: &str| t.problems.push(format!("{shown}: {why}, 무시"));
        match key {
            "KW" if x <= TAG_MAX_KW => t.kw = Some(x),
            "KW" => bad(&mut t, "10000 kW 초과"),
            "V" if (TAG_V_RANGE.0..=TAG_V_RANGE.1).contains(&x) => t.v = Some(x),
            "V" => bad(&mut t, "100~1000 V 밖"),
            "PH" => t.ph = Some(x as u8),
            "PF" => t.pf = Some(x),
            "W" if x <= TAG_MAX_W => t.w = Some(x),
            "W" => bad(&mut t, "100000 W 초과"),
            "EM" => t.em = Some(x == 1.0),
            _ => {}
        }
    }
    t.problems.extend(ignored_elec_tags(e));
    t
}

/// `KEY=<number><unit>` as f64 (the rule of [`crate::mepeng::note_val_unit`]).
pub fn note_val_f64(note: &str, key: &str) -> Option<f64> {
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
        crate::mepeng::tag_units(key).iter().find(|u| u.eq_ignore_ascii_case(rest))?;
        num.parse::<f64>().ok().filter(|x| x.is_finite())
    })
}

/// The electrical tag names of rules E6 and E9 (4C W4c: only these are looked at).
pub const ELEC_TAG_NAMES: [&str; 7] = ["KW", "V", "PH", "PF", "W", "EM", "ROLE"];

/// 4C W4c: electrical tags that are written but never read, each with the right way to
/// write it (a notice; the value is not taken): lower case (`kw=5`), a space at the
/// equals sign (`KW = 5`), a tag that this kind does not use (equipment `W=`, light
/// `KW=` / `PH=`, panel `KW=` / `EM=`) and `ROLE=mdb`. Other tags and plain words
/// are not looked at.
pub fn ignored_elec_tags(e: &Element) -> Vec<String> {
    let (used, kind): (&[&str], &str) = match e.kind {
        Kind::Equip { .. } => (&["KW", "V", "PH", "PF", "EM"], "기기"),
        Kind::Light { .. } => (&["W", "EM"], "조명"),
        Kind::Panel { .. } => (&["ROLE"], "분전반"),
        _ => return Vec::new(),
    };
    let is_name = |k: &str| ELEC_TAG_NAMES.iter().any(|n| n.eq_ignore_ascii_case(k));
    // 4C W4d (review M2): a tag the kind does not use is told so first, in any case and
    // spacing; only a tag the kind uses is told how to write it (the advice must work)
    let unused = || format!("{kind}에는 쓰지 않는 태그, 무시 ({kind}: {})", used.iter().map(|u| format!("{u}=")).collect::<Vec<_>>().join(" "));
    // the value as it must be written (`ROLE=MDB` in capitals)
    let fix = |up: &str, v: &str| if up == "ROLE" && v.eq_ignore_ascii_case("MDB") { "MDB".to_string() } else { v.to_string() };
    let toks: Vec<&str> = e.note.split_whitespace().collect();
    let mut out = Vec::new();
    for (i, tok) in toks.iter().enumerate() {
        let Some((k, v)) = tok.split_once('=') else { continue };
        if k.is_empty() {
            // `KW = 5` or `KW =5`: the name is the token before
            if let Some(prev) = i.checked_sub(1).map(|j| toks[j]).filter(|p| is_name(p)) {
                let up = prev.to_ascii_uppercase();
                let why = if !used.contains(&up.as_str()) {
                    unused()
                } else {
                    let val = if v.is_empty() { toks.get(i + 1).copied().unwrap_or("") } else { v };
                    format!("등호 옆 빈칸, 무시 ({up}={}처럼 붙여 씀)", fix(&up, val))
                };
                out.push(format!("#{} {prev} {tok}: {why}", e.id));
            }
            continue;
        }
        if !is_name(k) {
            continue;
        }
        let up = k.to_ascii_uppercase();
        let why = if !used.contains(&up.as_str()) {
            unused()
        } else if k != up {
            match (v.is_empty(), toks.get(i + 1)) {
                (false, _) => format!("태그 이름은 대문자, 무시 ({up}={}처럼 씀)", fix(&up, v)),
                (true, Some(val)) => format!("태그 이름은 대문자, 등호 옆 빈칸, 무시 ({up}={}처럼 붙여 씀)", fix(&up, val)),
                (true, None) => format!("태그 이름은 대문자, 값이 없음, 무시 ({up}=값처럼 씀)"),
            }
        } else if v.is_empty() {
            match toks.get(i + 1) {
                Some(val) => format!("등호 옆 빈칸, 무시 ({k}={}처럼 붙여 씀)", fix(&up, val)),
                None => "값이 없음, 무시".to_string(),
            }
        } else if k == "ROLE" && v != "MDB" && v.eq_ignore_ascii_case("MDB") {
            "대문자로 ROLE=MDB라고 적어야 MDB로 봄, 무시".to_string()
        } else {
            continue;
        };
        out.push(format!("#{} {tok}: {why}", e.id));
    }
    out
}

/// Rule E9 words that make a load a fire or emergency load (name or mark), 4C W4c:
/// Latin words whole (a run of Latin letters, cut at digits, symbols and Hangul; any
/// case), two-word Latin phrases in sequence, and Hangul words. `소화기` (an extinguisher,
/// not an electrical load) is taken out before the Hangul words are looked for.
/// 4C W4d (review L1): `SPRINKLERS`, `EMERGENCY LIGHTING`, `EXIT LIGHTING` added. `FP` stays
/// a fire word; names written together (`FirePump`) are still not whole words.
pub const FIRE_LATIN_WORDS: [&str; 4] = ["FIRE", "FP", "SPRINKLER", "SPRINKLERS"];
pub const FIRE_LATIN_PHRASES: [(&str, &str); 5] = [("EMERGENCY", "LIGHT"), ("EMERGENCY", "LIGHTING"), ("EXIT", "LIGHT"), ("EXIT", "LIGHTING"), ("EXIT", "SIGN")];
pub const FIRE_HANGUL_WORDS: [&str; 8] = ["소화", "소방", "제연", "배연", "스프링클러", "유도등", "비상조명", "비상등"];
/// Not fire words, taken out first: a fire extinguisher (`소화기`) is not an electrical
/// load, a sewage digester (`소화조`, 4C W4d) is not a fire system.
pub const NOT_FIRE_HANGUL: [&str; 2] = ["소화기", "소화조"];
/// 4C W4c notice (no deduction, no violation): loads taken as fire loads by a word of
/// the name or mark only, to be confirmed with `EM=1` or `EM=0`.
pub const FIRE_BY_NAME_CONFIRM: &str = "이름으로 잡은 소방 부하 확인";

/// The words of [`fire_word`] as one list (for the assumption sentence).
pub fn fire_words_text() -> String {
    let mut w: Vec<String> = FIRE_LATIN_WORDS.iter().map(|s| s.to_string()).collect();
    w.extend(FIRE_LATIN_PHRASES.iter().map(|(a, b)| format!("{a} {b}")));
    w.extend(FIRE_HANGUL_WORDS.iter().map(|s| s.to_string()));
    format!("{} (Latin as whole words, not {})", w.join("/"), NOT_FIRE_HANGUL.join("/"))
}

/// The first fire word in `text`: Latin words and phrases first, then Hangul.
pub fn fire_word(text: &str) -> Option<String> {
    // 4C W4d (review L1): full-width Latin letters, digits and symbols (U+FF01..U+FF5E) and
    // the full-width space (U+3000) are read as their half-width forms, for this only
    let text: String = text
        .chars()
        .map(|c| match c {
            '\u{FF01}'..='\u{FF5E}' => char::from_u32(c as u32 - 0xFEE0).unwrap_or(c),
            '\u{3000}' => ' ',
            _ => c,
        })
        .collect();
    let up = text.to_uppercase();
    let words: Vec<&str> = up.split(|c: char| !c.is_ascii_alphabetic()).filter(|w| !w.is_empty()).collect();
    if let Some(w) = words.iter().find(|w| FIRE_LATIN_WORDS.contains(w)) {
        return Some(w.to_string());
    }
    for pair in words.windows(2) {
        if let Some((a, b)) = FIRE_LATIN_PHRASES.iter().find(|(a, b)| pair[0] == *a && pair[1] == *b) {
            return Some(format!("{a} {b}"));
        }
    }
    let rest = NOT_FIRE_HANGUL.iter().fold(text.clone(), |t, w| t.replace(w, " "));
    FIRE_HANGUL_WORDS.iter().find(|w| rest.contains(*w)).map(|w| w.to_string())
}

/// Fire / emergency load (rule E9): the `EM` tag decides when written (`EM=0` is not
/// fire even with a fire word); otherwise a fire word in the name or mark.
pub fn is_fire_load(tags: &LoadTags, name: &str, mark: &str) -> bool {
    tags.em.unwrap_or_else(|| fire_word(name).or_else(|| fire_word(mark)).is_some())
}

/// Watts of one light (assumed).
pub const LIGHT_W: f64 = 40.0;
/// Fixed outlet circuit length, m (assumed).
pub const OUTLET_LENGTH_M: f64 = 22.0;
/// Top of a virtual panel above its floor, mm (assumed).
pub const VIRTUAL_PANEL_TOP_MM: f32 = 1_800.0;
/// Rounds of the parallel / grouping iteration (then [`KG_NOT_SETTLED`]).
pub const KG_MAX_ROUNDS: usize = 12;

/// Where a schedule's loads are fed from.
#[derive(Debug, Clone)]
struct PanelPlace {
    id: Option<u64>,
    tag: String,
    level: usize,
    p: P2,
    /// Top above the floor, mm.
    top: f32,
    mdb: bool,
    /// 4C W6b: a model panel without a name (its tag is the virtual form `LP-<level>`).
    unnamed: bool,
}

/// One load and its assigned length.
#[derive(Debug, Clone)]
struct LoadAt {
    id: u64,
    length_m: f64,
    traced: bool,
    pieces: Vec<usize>,
}

/// The circuits of one schedule before sizing.
#[derive(Debug, Clone)]
struct PanelCircuits {
    place: PanelPlace,
    circuits: Vec<CircuitSpec>,
    /// Per circuit: load basis, length basis, tray pieces, PF/DF/V basis (4C W4).
    meta: Vec<(&'static str, &'static str, Vec<usize>, &'static str)>,
    feeder_length_m: f64,
    feeder_basis: &'static str,
    feeder_pieces: Vec<usize>,
    /// The feeder's own grouping count (4C W3b): cables on its busiest piece incl. itself.
    feeder_n: usize,
}

fn zone_of(note: &str) -> Option<&str> {
    let mut it = note.split_whitespace().filter_map(|t| t.strip_prefix("ZONE="));
    let z = it.next()?;
    if it.next().is_some() || z.is_empty() {
        return None;
    }
    Some(z)
}

fn manhattan_mm(a: P2, b: P2) -> f32 {
    (a.x - b.x).abs() + (a.y - b.y).abs()
}

/// Rule E1 assignment of one load with no tray path: a same-floor panel with the same
/// `ZONE=`, else any same-floor panel; nearest by |dx| + |dy|, equal: the smaller id.
fn nearest_panel<'a>(places: &[&'a PanelPlace], p: P2, zone: Option<&str>, zones: &BTreeMap<u64, &str>) -> Option<&'a PanelPlace> {
    let pick = |c: &mut dyn Iterator<Item = &'a PanelPlace>| -> Option<&'a PanelPlace> {
        c.min_by(|a, b| {
            let (da, db) = (manhattan_mm(a.p, p), manhattan_mm(b.p, p));
            // 1 mm tie: a moved or turned model keeps the same choice
            if (da - db).abs() <= 1.0 { a.id.cmp(&b.id) } else { da.total_cmp(&db) }
        })
    };
    if let Some(z) = zone {
        if let Some(found) = pick(&mut places.iter().copied().filter(|pl| pl.id.and_then(|i| zones.get(&i)).is_some_and(|pz| *pz == z))) {
            return Some(found);
        }
    }
    pick(&mut places.iter().copied())
}

/// 4C W3 notice (not a violation, no deduction): a cable of 4 or more runs, or a
/// parallel set whose ampacity is 3 or more times its breaker, asks to review the panel
/// position or a higher voltage ([`REVIEW_PLACEMENT`]).
pub fn needs_placement_review(c: &CableChoice, at: Option<u16>) -> bool {
    c.runs >= 4 || (c.runs >= 2 && at.is_some_and(|a| c.iz_a / a as f64 >= 3.0 - DROP_EPS))
}

/// Evaluate all panelboards (4C W3, rules E1 to E6 with the W1 sizing): loads are fed
/// by the panel they reach along the power trays (same level), else a same-floor panel
/// with the same `ZONE=`, else the nearest same-floor panel by |dx| + |dy|; a level
/// with loads and no panel gets one virtual panel. Every real panel has one assumed
/// outlet circuit. Circuits are sized together by [`size_panel`].
///
/// 4C W4: the other inputs (demand factors, incomer length, transformer) come from the
/// run record as in [`evaluate_kec_project`]; only the supply mode is given here.
pub fn evaluate_kec_panels(proj: &Project, supply_mode: KecSupplyMode) -> KecProjectReport {
    evaluate_kec_project(proj, Some(supply_mode))
}

/// 4C W4 rule E12: the KEC report of a project with the run record's settings
/// ([`kec_settings`]). `supply` overrides the run record's `supply_mode` for this call
/// only (PlanScript `KECPANEL supply=`, the MCP argument). Input errors are violations.
pub fn evaluate_kec_project(proj: &Project, supply: Option<KecSupplyMode>) -> KecProjectReport {
    let st = kec_settings(proj);
    let mut rep = evaluate_kec_panels_with(proj, supply.unwrap_or(st.supply_mode), &st.inputs);
    rep.notices.extend(st.warnings.iter().cloned());
    if !st.errors.is_empty() {
        rep.violation_count += st.errors.len();
        rep.kec_status = KecCheckStatus::NgOnAssumedValues;
        rep.assumptions.push(format!("Run-record values that cannot be used (defaults used, counted as violations): {}.", st.errors.join("; ")));
        rep.input_errors = st.errors;
    }
    rep
}

/// [`evaluate_kec_panels`] with explicit inputs.
pub fn evaluate_kec_panels_with(proj: &Project, supply_mode: KecSupplyMode, inputs: &KecInputs) -> KecProjectReport {
    evaluate_kec_panels_rounds(proj, supply_mode, inputs, KG_MAX_ROUNDS)
}

/// [`evaluate_kec_panels_with`] with the most rounds of the parallel / grouping iteration
/// (4C W4c: [`KG_MAX_ROUNDS`] everywhere but in the test that stops it early).
pub(crate) fn evaluate_kec_panels_rounds(proj: &Project, supply_mode: KecSupplyMode, inputs: &KecInputs, max_rounds: usize) -> KecProjectReport {
    let level_name = |l: usize| proj.levels.get(l).map(|x| x.name.clone()).unwrap_or_else(|| format!("{}F", l + 1));
    let elev_m = |l: usize| proj.levels.get(l).map(|x| x.elev / 1000.0).unwrap_or(l as f32 * 3.6).max(0.0) as f64;
    // panels of the model by level, id order
    let mut places: Vec<PanelPlace> = Vec::new();
    let mut zones: BTreeMap<u64, &str> = BTreeMap::new();
    let mut loads_by_level: BTreeMap<usize, Vec<&Element>> = BTreeMap::new();
    for e in &proj.elements {
        match &e.kind {
            Kind::Panel { p, h, name, .. } => {
                let tag = if name.trim().is_empty() { format!("LP-{}", level_name(e.level)) } else { name.trim().to_string() };
                let mdb = crate::engineering::tag(&e.kind, &e.note, "ROLE") == Some("MDB");
                places.push(PanelPlace { id: Some(e.id), tag, level: e.level, p: *p, top: *h, mdb, unnamed: name.trim().is_empty() });
                if let Some(z) = zone_of(&e.note) {
                    zones.insert(e.id, z);
                }
            }
            Kind::Light { .. } | Kind::Equip { .. } => loads_by_level.entry(e.level).or_default().push(e),
            _ => {}
        }
    }
    places.sort_by_key(|p| (p.level, p.id));
    // 4C W4 rule E9: tags of every load (id order) and the loads taken as fire loads
    let mut light_info: BTreeMap<u64, (Option<f64>, bool)> = BTreeMap::new();
    let mut tag_problems: Vec<String> = Vec::new();
    let mut fire_loads: Vec<String> = Vec::new();
    // 4C W4c: loads that are fire loads by a word only (no EM tag): load text per id
    let mut fire_by_word: BTreeMap<u64, String> = BTreeMap::new();
    let mut tagged_n = 0usize;
    {
        let mut all: Vec<&Element> = loads_by_level.values().flatten().copied().collect();
        all.sort_by_key(|e| e.id);
        for e in proj.elements.iter().filter(|e| matches!(e.kind, Kind::Panel { .. })) {
            tag_problems.extend(ignored_elec_tags(e));
        }
        for e in all {
            let t = load_tags(e);
            tag_problems.extend(t.problems.iter().cloned());
            if t.kw.is_some() || t.w.is_some() || t.v.is_some() || t.ph.is_some() || t.pf.is_some() {
                tagged_n += 1;
            }
            let name = match &e.kind {
                Kind::Equip { name, .. } => name.trim(),
                _ => "",
            };
            let shown = if name.is_empty() { format!("#{}", e.id) } else { format!("#{} {name}", e.id) };
            let word = fire_word(name).map(|w| (w, "이름")).or_else(|| fire_word(&e.mark).map(|w| (w, "마크")));
            let fire = is_fire_load(&t, name, &e.mark);
            match (t.em, word) {
                (Some(true), _) => fire_loads.push(format!("{shown}: EM=1")),
                (Some(false), Some((w, at))) => fire_loads.push(format!("{shown}: EM=0이라 소방 아님 ({at}의 '{w}' 무시)")),
                (None, Some((w, at))) => {
                    fire_loads.push(format!("{shown}: {at}의 '{w}'"));
                    fire_by_word.insert(e.id, format!("{shown} ({at}의 '{w}')"));
                }
                _ => {}
            }
            if matches!(e.kind, Kind::Light { .. }) {
                light_info.insert(e.id, (t.w, fire));
            }
        }
    }
    // E6: the MDB is the lowest-level `ROLE=MDB` panel (equal: smaller id)
    let mdb_place = places.iter().find(|p| p.mdb).cloned();
    let feeds = crate::mepnet::tray_feeds(proj, mdb_place.as_ref().and_then(|m| m.id));
    // highest power tray bottom per level (mm above the floor): the assumed route height
    let mut route_z: BTreeMap<usize, f32> = BTreeMap::new();
    for e in &proj.elements {
        if let Kind::Tray { z, h, sys: crate::model::TraySys::Power, .. } = &e.kind {
            let base = z - h * 0.5;
            let r = route_z.entry(e.level).or_insert(base);
            *r = r.max(base);
        }
    }
    // virtual panels: levels with loads and no model panel, at the centre of their loads
    let levels_with_panel: BTreeSet<usize> = places.iter().map(|p| p.level).collect();
    for (&level, loads) in &loads_by_level {
        if levels_with_panel.contains(&level) {
            continue;
        }
        let (mut lo, mut hi) = (P2 { x: f32::INFINITY, y: f32::INFINITY }, P2 { x: f32::NEG_INFINITY, y: f32::NEG_INFINITY });
        for e in loads {
            if let Kind::Light { p, .. } | Kind::Equip { p, .. } = &e.kind {
                lo = P2 { x: lo.x.min(p.x), y: lo.y.min(p.y) };
                hi = P2 { x: hi.x.max(p.x), y: hi.y.max(p.y) };
            }
        }
        let centre = P2 { x: (lo.x + hi.x) * 0.5, y: (lo.y + hi.y) * 0.5 };
        places.push(PanelPlace { id: None, tag: format!("LP-{}", level_name(level)), level, p: centre, top: VIRTUAL_PANEL_TOP_MM, mdb: false, unnamed: false });
    }
    places.sort_by_key(|p| (p.level, p.id.is_none(), p.id));

    // assign every load
    let mut lights_of: BTreeMap<(usize, Option<u64>), Vec<LoadAt>> = BTreeMap::new();
    let mut equips_of: BTreeMap<(usize, Option<u64>), Vec<(LoadAt, &Element)>> = BTreeMap::new();
    let mut traced_n = 0usize;
    let mut estimated_n = 0usize;
    for (&level, loads) in &loads_by_level {
        let here: Vec<&PanelPlace> = places.iter().filter(|p| p.level == level).collect();
        for e in loads {
            let (p, attach) = match &e.kind {
                Kind::Light { p, z, .. } => (*p, *z),
                Kind::Equip { p, h, .. } => (*p, *h),
                _ => continue,
            };
            let traced = feeds.loads.get(&e.id).filter(|f| here.iter().any(|pl| pl.id == Some(f.panel)));
            let (owner, at) = if let Some(f) = traced {
                traced_n += 1;
                (Some(f.panel), LoadAt { id: e.id, length_m: f.length_m(), traced: true, pieces: f.pieces.clone() })
            } else {
                estimated_n += 1;
                let Some(pl) = nearest_panel(&here, p, zone_of(&e.note), &zones) else { continue };
                let route = route_z.get(&level).copied().unwrap_or(attach.max(pl.top)).max(attach).max(pl.top);
                let len = (manhattan_mm(p, pl.p) + (route - pl.top) + (route - attach)) as f64 * 0.001;
                (pl.id, LoadAt { id: e.id, length_m: len, traced: false, pieces: Vec::new() })
            };
            if matches!(e.kind, Kind::Light { .. }) {
                lights_of.entry((level, owner)).or_default().push(at);
            } else {
                equips_of.entry((level, owner)).or_default().push((at, e));
            }
        }
    }

    // circuits of every schedule
    let mut schedules: Vec<PanelCircuits> = Vec::new();
    let mut fire_confirm: Vec<String> = Vec::new();
    for pl in &places {
        let key = (pl.level, pl.id);
        // 4C W4c: one notice line per panel for its loads that are fire loads by a word only
        let mut ids: Vec<u64> = lights_of.get(&key).into_iter().flatten().map(|l| l.id).chain(equips_of.get(&key).into_iter().flatten().map(|(a, _)| a.id)).collect();
        ids.sort_unstable();
        let words: Vec<&str> = ids.iter().filter_map(|id| fire_by_word.get(id)).map(|x| x.as_str()).collect();
        if !words.is_empty() {
            fire_confirm.push(format!("{FIRE_BY_NAME_CONFIRM}: {} {}: {} - EM=1(소방) 또는 EM=0(소방 아님)으로 확정", level_name(pl.level), pl.tag, words.join(", ")));
        }
        let mut circuits = Vec::new();
        let mut meta = Vec::new();
        if let Some(lights) = lights_of.get(&key) {
            // 4C W4 rule E9: fire / emergency lights get circuits of their own (demand 1.00)
            for fire in [false, true] {
                let mine: Vec<&LoadAt> = lights.iter().filter(|l| light_info.get(&l.id).is_some_and(|i| i.1 == fire)).collect();
                if mine.is_empty() {
                    continue;
                }
                let ll: Vec<LightLoad> = mine.iter().map(|l| LightLoad { id: l.id, distance_m: l.length_m, watts: light_info.get(&l.id).and_then(|i| i.0).unwrap_or(LIGHT_W) }).collect();
                let groups = split_lighting(&ll, 220.0, 0.95).unwrap_or_default();
                let n = groups.len();
                let cat = if fire { KecLoadCategory::FireEmergency } else { KecLoadCategory::Lighting };
                let label = if fire { "Fire Lighting" } else { "Lighting" };
                for (k, g) in groups.into_iter().enumerate() {
                    let members: Vec<&&LoadAt> = g.light_ids.iter().filter_map(|id| mine.iter().find(|l| l.id == *id)).collect();
                    let traced = members.iter().all(|l| l.traced);
                    let tagged = members.iter().filter(|l| light_info.get(&l.id).is_some_and(|i| i.0.is_some())).count();
                    let mut pieces: Vec<usize> = members.iter().flat_map(|l| l.pieces.iter().copied()).collect();
                    pieces.sort_unstable();
                    pieces.dedup();
                    let name = if n == 1 { format!("{label} {}EA", g.light_ids.len()) } else { format!("{label} {} ({}EA)", k + 1, g.light_ids.len()) };
                    circuits.push(CircuitSpec { name, category: cat, power_w: g.watts, voltage_v: 220.0, pf: 0.95, three_phase: false, demand_factor: inputs.demand_factor(cat), length_m: g.far_distance_m, tray_circuits_incl_self: 1, feeds_lights: true });
                    let load = if tagged == 0 { LOAD_ASSUMED_LIGHT } else if tagged == members.len() { LOAD_FROM_TAG } else { LOAD_PARTLY_TAG };
                    meta.push((load, if traced { LENGTH_TRAY_TRACED } else { LENGTH_MANHATTAN }, pieces, PF_DF_V_ASSUMED));
                }
            }
        }
        if inputs.outlet_w > 0.0 {
            circuits.push(CircuitSpec { name: "Power Outlets".to_string(), category: KecLoadCategory::PowerOutlet, power_w: inputs.outlet_w, voltage_v: 220.0, pf: 0.90, three_phase: false, demand_factor: inputs.outlet_df, length_m: OUTLET_LENGTH_M, tray_circuits_incl_self: 1, feeds_lights: false });
            meta.push((LOAD_ASSUMED_OUTLET, "ASSUMED_FIXED_22M", Vec::new(), PF_DF_V_ASSUMED));
        }
        if let Some(equips) = equips_of.get(&key) {
            let mut equips: Vec<&(LoadAt, &Element)> = equips.iter().collect();
            equips.sort_by_key(|(a, _)| a.id);
            for (at, e) in equips {
                let Kind::Equip { et, name, .. } = &e.kind else { continue };
                let (cat0, watts, three0, pf0) = equip_load_spec(*et);
                let t = load_tags(e);
                let fire = is_fire_load(&t, name, &e.mark);
                let cat = if fire { KecLoadCategory::FireEmergency } else { cat0 };
                let three_phase = t.ph.map_or(three0, |p| p == 3);
                let voltage = t.v.unwrap_or(if three_phase { 380.0 } else { 220.0 });
                let pf = t.pf.unwrap_or(pf0 as f64);
                let power = t.kw.map_or(watts as f64, |kw| kw * 1000.0);
                let cname = if name.trim().is_empty() { et.prefix().to_string() } else { name.trim().to_string() };
                circuits.push(CircuitSpec { name: cname, category: cat, power_w: power, voltage_v: voltage, pf, three_phase, demand_factor: inputs.demand_factor(cat), length_m: at.length_m, tray_circuits_incl_self: 1, feeds_lights: false });
                let elec_tags = [t.v.is_some(), t.ph.is_some(), t.pf.is_some()].iter().filter(|x| **x).count();
                let elec = match elec_tags {
                    0 => PF_DF_V_ASSUMED,
                    3 => PF_DF_V_FROM_TAG,
                    _ => PF_DF_V_PARTLY_TAG,
                };
                meta.push((if t.kw.is_some() { LOAD_FROM_TAG } else { LOAD_ASSUMED_EQUIP }, if at.traced { LENGTH_TRAY_TRACED } else { LENGTH_MANHATTAN }, at.pieces.clone(), elec));
            }
        }
        // E6 feeder
        let (feeder_length_m, feeder_basis, feeder_pieces) = match &mdb_place {
            Some(m) if m.id != pl.id && pl.id.is_some() => match pl.id.and_then(|id| feeds.mdb.get(&id)) {
                Some(f) => (f.trace_m + f.drops_m, FEEDER_MDB_TRACED, f.pieces.clone()),
                None => ((manhattan_mm(m.p, pl.p) as f64) * 0.001 + (elev_m(pl.level) - elev_m(m.level)).abs(), FEEDER_MDB_MANHATTAN, Vec::new()),
            },
            _ => (10.0 + elev_m(pl.level), FEEDER_ASSUMED_10M, Vec::new()),
        };
        schedules.push(PanelCircuits { place: pl.clone(), circuits, meta, feeder_length_m, feeder_basis, feeder_pieces, feeder_n: 1 });
    }

    // Parallel cables and the grouping factor (W1d review 3): a tray piece carries every
    // cable of every circuit and feeder routed on it. Counts start at one cable per
    // circuit; after each sizing the parallel runs are counted again and every count
    // keeps the larger of its old and new value (never lowered: the safe side). Stops
    // when a round changes no count; after KG_MAX_ROUNDS the largest counts are kept.
    // 4C W4 rule E7: the incomer adds its length and drop to every total (0 when the
    // length is not given). Phase currents and ATs do not depend on it, so a first round
    // without it gives the incomer, and the rounds run again with it when it has a drop.
    let first: Vec<PanelCircuits> = schedules.clone();
    let (mut sized, mut rounds, mut settled) = kg_rounds(&mut schedules, &feeds, supply_mode, inputs, 0.0, 0.0, max_rounds);
    let incomer_sizing = incomer_of(&sized, inputs);
    if let Some(Ok(inc)) = &incomer_sizing {
        let len = inc.length_m.unwrap_or(0.0);
        let drop = inc.drop_pct.unwrap_or(0.0);
        if len > 0.0 || drop > 0.0 {
            schedules = first;
            (sized, rounds, settled) = kg_rounds(&mut schedules, &feeds, supply_mode, inputs, len, drop, max_rounds);
        }
    }
    // the fault level at every breaker (rule E10 as the coordinator set it): only with
    // transformer kVA and %Z; the transformer as a reactance, the cables up to the breaker
    // as 20 C resistances (the incomer cable when its length is given, the feeder for a
    // panel's breakers; never the branch cable)
    let isc_a = transformer_isc_a(inputs.transformer_kva, inputs.transformer_z_pct, 380.0).ok().flatten();
    let tr_x = match (inputs.transformer_kva, inputs.transformer_z_pct) {
        (Some(k), Some(z)) if isc_a.is_some() => Some(transformer_x_ohm(k, z, 380.0)),
        _ => None,
    };
    let incomer_r = match &incomer_sizing {
        Some(Ok(inc)) => match (inc.length_m, inc.cable) {
            (Some(l), Some(c)) => cable_r_ohm(l, c.total_mm2()),
            _ => 0.0,
        },
        _ => 0.0,
    };
    let mut sc_assumed: Vec<String> = Vec::new();
    // 4C W4c: breakers that pass within 10 % of the fault level, per panel
    let mut thin_margin: Vec<String> = Vec::new();

    // reports
    let mut panels: Vec<KecPanelSchedule> = Vec::new();
    let mut total_connected_kw = 0.0_f32;
    let mut total_demand_kw = 0.0_f32;
    let mut violation_count = 0usize;
    let mut notices: Vec<String> = Vec::new();
    for (s, r) in schedules.iter().zip(sized) {
        let pl = &s.place;
        let r = match r {
            Ok(r) => r,
            Err(e) => {
                // inputs are fixed here, so this cannot happen; never pass silently
                violation_count += 1;
                notices.push(format!("{}: sizing input error {} ({})", pl.tag, e.field, e.reason));
                continue;
            }
        };
        let review = needs_placement_review;
        let mut panel_sc_ng = false;
        let mut panel_sc_assumed = false;
        // fault level at this panel: incomer cable (length given) + feeder cable
        let panel_r = incomer_r + r.feeder.map_or(0.0, |f| cable_r_ohm(s.feeder_length_m, f.total_mm2()));
        let panel_assumed = matches!(s.feeder_basis, FEEDER_ASSUMED_10M | FEEDER_MDB_MANHATTAN);
        let mut branches = Vec::with_capacity(r.branches.len());
        let mut thin_here: Vec<String> = Vec::new();
        for (k, b) in r.branches.iter().enumerate() {
            let c = &s.circuits[k];
            let (load_basis, length_basis, pieces, elec_basis) = &s.meta[k];
            let at = b.at.at();
            let (kind, elcb) = match b.leakage {
                LeakageProtection::Elcb30mA => ("ELCB", Some(30)),
                _ => ("MCCB", None),
            };
            let mut notes = Vec::new();
            if at.is_none() {
                notes.push(OUT_OF_RANGE.to_string());
            }
            if b.leakage == LeakageProtection::AlarmReview {
                notes.push(LEAKAGE_ALARM_REVIEW.to_string());
            }
            if let Some(cb) = b.cable.filter(|cb| review(cb, at)) {
                notes.push(REVIEW_PLACEMENT.to_string());
                notices.push(format!("{} {} {}: {}x{} mm2, Iz/In {:.1} - {}", level_name(pl.level), pl.tag, c.name, cb.runs, cb.mm2, at.map_or(0.0, |a| cb.iz_a / a as f64), REVIEW_PLACEMENT));
            }
            let coord = match (at, b.cable) {
                (Some(a), Some(cb)) => coordination_ok(b.ib_a, a, cb.iz_a, BreakerUse::Industrial),
                _ => false,
            };
            let fc = fault_cell(tr_x, b.af, panel_r, panel_assumed);
            let sc_ng = fc.check == "NG_ASSUMED";
            notes.extend(fc.note.clone());
            if fc.thin_margin {
                notes.push(SC_THIN_MARGIN.to_string());
                thin_here.push(format!("C{}", k + 1));
            }
            if fc.assumed_notice {
                panel_sc_assumed = true;
            }
            if b.advisory_over_lv {
                notes.push(ADVISORY_OVER_LV.to_string());
            }
            let branch_ok = b.ok && !sc_ng;
            if !branch_ok {
                violation_count += 1;
                panel_sc_ng |= sc_ng;
            }
            let sel = BreakerSelection {
                design_current_a: b.ib_a as f32,
                at_a: at.unwrap_or(0),
                af_a: b.af.unwrap_or(0),
                breaker_kind: kind.to_string(),
                elcb_sensitivity_ma: elcb,
                short_circuit_ka: b.af.map_or(0, default_icu_ka),
                short_circuit_basis: SC_DEFAULT_BY_FRAME.to_string(),
                cable_mm2: b.cable.map_or(0.0, |c| c.mm2 as f32),
                allowable_iz_a: b.cable.map_or(0.0, |c| c.iz_a as f32),
                voltage_drop_pct: b.total_drop_pct.or(b.branch_drop_pct).unwrap_or(0.0) as f32,
                allowed_drop_pct: b.limit_pct as f32,
                protection_coord_ok: coord,
                kec_ok: branch_ok,
                cable_runs: b.cable.map_or(1, |c| c.runs),
                out_of_range: at.is_none(),
                phase: b.phase.code().to_string(),
                install_method: "E".to_string(),
                ambient_c: inputs.ambient_c as f32,
                kt: b.cable.map_or(0.0, |c| c.kt as f32),
                kg: b.cable.map_or(0.0, |c| c.kg as f32),
                i2_a: b.i2_a.map(|v| v as f32),
                notes,
                isc_ka: fc.isc_ka,
                isc_basis: fc.basis.clone(),
                sc_check: fc.check,
            };
            branches.push(KecBranchRow {
                circuit_no: k + 1,
                category: c.category,
                circuit_name: c.name.clone(),
                connected_w: c.power_w as f32,
                demand_factor: c.demand_factor as f32,
                demand_w: (c.power_w * c.demand_factor) as f32,
                voltage_v: c.voltage_v as f32,
                three_phase: c.three_phase,
                pf: c.pf as f32,
                length_m: c.length_m as f32,
                load_basis: load_basis.to_string(),
                length_basis: length_basis.to_string(),
                elec_basis: elec_basis.to_string(),
                selection: sel,
                tray_ids: feeds.ids_of(pieces),
                demand_factor_given: inputs.demand_factor_given(c.category),
            });
        }
        let main_at = r.main_at.and_then(|a| a.at());
        let mut main_notes = Vec::new();
        if r.main_at == Some(AtPick::OutOfRange) {
            main_notes.push(OUT_OF_RANGE.to_string());
        }
        if let Some(f) = r.feeder.filter(|f| review(f, main_at)) {
            main_notes.push(REVIEW_PLACEMENT.to_string());
            notices.push(format!("{} {} Main Feeder: {}x{} mm2, Iz/In {:.1} - {}", level_name(pl.level), pl.tag, f.runs, f.mm2, main_at.map_or(0.0, |a| f.iz_a / a as f64), REVIEW_PLACEMENT));
        }
        let main_fc = if r.no_load { FaultCell::default() } else { fault_cell(tr_x, r.main_af, panel_r, panel_assumed) };
        main_notes.extend(main_fc.note.clone());
        if main_fc.thin_margin {
            main_notes.push(SC_THIN_MARGIN.to_string());
            thin_here.insert(0, "MAIN".to_string());
        }
        if !thin_here.is_empty() {
            thin_margin.push(format!("{} {} ({})", level_name(pl.level), pl.tag, thin_here.join(", ")));
        }
        if main_fc.assumed_notice {
            panel_sc_assumed = true;
        }
        if panel_sc_assumed {
            sc_assumed.push(format!("{} {}", level_name(pl.level), pl.tag));
        }
        let feeder_ok = r.no_load || (r.feeder.is_some() && main_at.is_some() && main_fc.check != "NG_ASSUMED");
        if !feeder_ok {
            violation_count += 1;
            panel_sc_ng |= main_fc.check == "NG_ASSUMED";
        }
        let main_coord = match (main_at, r.feeder) {
            (Some(a), Some(f)) => coordination_ok(r.ib_a, a, f.iz_a, BreakerUse::Industrial),
            _ => r.no_load,
        };
        let strictest = r.branches.iter().map(|b| b.limit_pct).fold(f64::INFINITY, f64::min);
        let main = BreakerSelection {
            design_current_a: r.ib_a as f32,
            at_a: main_at.unwrap_or(0),
            af_a: r.main_af.unwrap_or(0),
            breaker_kind: "MCCB".to_string(),
            elcb_sensitivity_ma: None,
            short_circuit_ka: r.main_af.map_or(0, default_icu_ka),
            short_circuit_basis: SC_DEFAULT_BY_FRAME.to_string(),
            cable_mm2: r.feeder.map_or(0.0, |c| c.mm2 as f32),
            allowable_iz_a: r.feeder.map_or(0.0, |c| c.iz_a as f32),
            voltage_drop_pct: r.feeder_drop_pct.unwrap_or(0.0) as f32,
            allowed_drop_pct: if strictest.is_finite() { strictest as f32 } else { 0.0 },
            protection_coord_ok: main_coord,
            kec_ok: feeder_ok,
            cable_runs: r.feeder.map_or(1, |c| c.runs),
            out_of_range: r.main_at == Some(AtPick::OutOfRange),
            phase: "3P".to_string(),
            install_method: "E".to_string(),
            ambient_c: inputs.ambient_c as f32,
            kt: r.feeder.map_or(0.0, |c| c.kt as f32),
            kg: r.feeder.map_or(0.0, |c| c.kg as f32),
            i2_a: r.main_i2_a.map(|v| v as f32),
            notes: main_notes,
            isc_ka: main_fc.isc_ka,
            isc_basis: main_fc.basis,
            sc_check: main_fc.check,
        };
        let max_total = r.branches.iter().filter_map(|b| b.total_drop_pct).fold(r.feeder_drop_pct.unwrap_or(0.0), f64::max);
        let conn_kw = (r.connected_w / 1000.0) as f32;
        let dem_kw = (r.demand_w / 1000.0) as f32;
        total_connected_kw += conn_kw;
        total_demand_kw += dem_kw;
        panels.push(KecPanelSchedule {
            panel_id: pl.id,
            panel_tag: pl.tag.clone(),
            level: pl.level,
            level_name: level_name(pl.level),
            virtual_panel: pl.id.is_none(),
            total_connected_kw: conn_kw,
            total_demand_kw: dem_kw,
            feeder_length_m: s.feeder_length_m as f32,
            feeder_length_basis: s.feeder_basis.to_string(),
            feeder_drop_pct: r.feeder_drop_pct.unwrap_or(0.0) as f32,
            max_total_drop_pct: max_total as f32,
            kec_status: if r.no_load {
                KecCheckStatus::NotApplicable
            } else if r.ok && feeder_ok && !panel_sc_ng {
                KecCheckStatus::OkOnAssumedValues
            } else {
                KecCheckStatus::NgOnAssumedValues
            },
            main_breaker: main,
            branches,
            main_demand_factor: r.main_demand_factor.map(|v| v as f32),
            no_load: r.no_load,
            notes: r.notes.clone(),
            feeder_tray_ids: feeds.ids_of(&s.feeder_pieces),
            unnamed: pl.unnamed,
        });
    }

    if panels.is_empty() {
        return KecProjectReport {
            supply_mode,
            panels,
            total_connected_kw,
            total_demand_kw,
            violation_count,
            kec_status: KecCheckStatus::NotApplicable,
            assumptions: vec!["No panel, light or equipment in the model: nothing was evaluated.".to_string()],
            notices,
            kg_rounds: rounds,
            kg_settled: settled,
            incomer: None,
            confirm_items: Vec::new(),
            input_errors: Vec::new(),
            fire_loads,
            tag_problems,
            isc_ka: None,
        };
    }
    // rule E7 incomer (owner decision: above 800AT is an item to confirm, not a violation)
    let mut confirm_items = Vec::new();
    let incomer = match incomer_sizing {
        Some(Ok(inc)) => {
            let mut sel = incomer_selection(&inc, supply_mode, tr_x, incomer_r);
            sel.min_at_a = panels.iter().filter(|p| !p.no_load && !p.main_breaker.out_of_range).map(|p| p.main_breaker.at_a).max().unwrap_or(0);
            if sel.violation {
                violation_count += 1;
            }
            if let Some(c) = &sel.confirm {
                confirm_items.push(c.clone());
            }
            if sel.notes.iter().any(|n| n == SC_THIN_MARGIN) {
                thin_margin.push("인입".to_string());
            }
            Some(sel)
        }
        Some(Err(e)) => {
            violation_count += 1;
            notices.push(format!("incomer: sizing input error {} ({})", e.field, e.reason));
            None
        }
        None => None,
    };
    if !sc_assumed.is_empty() {
        notices.push(format!("{SC_ASSUMED_FEEDER}: {} (간선 케이블을 넣어야 차단용량이 맞음; 간선 길이가 가정값이나 추정값)", sc_assumed.join(", ")));
    }
    for p in &tag_problems {
        notices.push(format!("태그 확인 필요: {p}"));
    }
    notices.extend(fire_confirm);
    if !thin_margin.is_empty() {
        notices.push(format!("{SC_THIN_MARGIN}: {} (단락전류 식에 전압 계수가 없어 실제보다 최대 약 10% 낮을 수 있음, 감점 없음)", thin_margin.join(", ")));
    }
    let kec_status = KecCheckStatus::from_violations(violation_count);
    let tagged_text = if tagged_n > 0 { format!(" Tags KW/V/PH/PF/W read first ({tagged_n} loads have one; LoadSource and PF_DF_V_Source say TAG).") } else { String::new() };
    let df_text = format!(
        "Demand factors: lighting {:.2}, outlets and other equipment {:.2}, HVAC motors {:.2} ({}); fire and emergency loads 1.00; phases balanced per panel with the first phase turned by panel order.",
        inputs.lighting_df, inputs.outlet_df, inputs.power_df,
        if (inputs.lighting_df, inputs.outlet_df, inputs.power_df) == (KecInputs::default().lighting_df, KecInputs::default().outlet_df, KecInputs::default().power_df) { "assumed" } else { "run record demand_factors" }
    );
    let sc_text = match isc_a {
        None => {
            // 4C W4c: only what is really missing
            let missing = match (inputs.transformer_kva, inputs.transformer_z_pct) {
                (Some(_), None) => "no transformer_z_pct in the run record (transformer_kva only)",
                (None, Some(_)) => "no transformer_kva in the run record (transformer_z_pct only)",
                _ => "no transformer_kva and transformer_z_pct in the run record",
            };
            format!("Breaking capacity (kA) is a product default by breaker frame size (원문 대조 전); {SC_NOT_CALCULATED}: {missing}, so no short-circuit check passes.")
        }
        Some(isc) => {
            let origin_ka = tr_x.map_or(0.0, |x| fault_current_a(380.0, x, incomer_r) / 1000.0);
            format!(
                "Breaking capacity (kA) is a product default by breaker frame size (원문 대조 전); transformer {} kVA, %Z {} at 380 V: {:.2} kA at the secondary. Every breaker is judged at its own place: the transformer as a reactance, the incomer cable (length given) and the feeder as 20 C resistances, no cable reactance; branch cables are not taken off; {} The formula has no voltage factor c, so the current can be up to about 10 % below the real one: a breaker that passes with less than 10 % margin is told ({SC_THIN_MARGIN}). 간선 시작점의 차단기는 판정하지 않음. 그 자리의 단락전류 {origin_ka:.2} kA 이상을 끊을 수 있는 제품이 필요.",
                inputs.transformer_kva.unwrap_or(0.0),
                inputs.transformer_z_pct.unwrap_or(0.0),
                isc / 1000.0,
                if supply_mode == KecSupplyMode::HighVoltageSubstation { "under hv the incomer breaker is the transformer secondary main breaker, judged at the secondary value." } else { "under lv the incomer breaker is judged at the building end of the incomer cable." }
            )
        }
    };
    let incomer_text = match inputs.incomer_length_m {
        Some(l) => format!("Incomer {l} m (run record): its drop is added to every total and its length to every total length."),
        None => format!("{INCOMER_LENGTH_NOT_GIVEN}: no incomer length in the run record; 0 is added to every total and the incomer length and drop are left blank."),
    };
    let mut assumptions = vec![
        format!("Loads are not read from the model (assumed): 40 W per light, one {:.0} W outlet circuit per panel (the model has no outlets), and a fixed load per equipment type (Chiller 15 kW, AHU 5.5 kW, Pump 2.2 kW, Fan 1.5 kW, FCU 0.4 kW, other 1 kW).", inputs.outlet_w),
        format!("Loads go to the panel they reach along the power trays on their level; a load no tray links to a panel goes to a same-floor panel with the same ZONE=, else to the nearest same-floor panel by |dx|+|dy| (equal: smaller id). Traced {traced_n}, estimated {estimated_n}."),
        "Branch lengths: along the power trays plus the verticals at both ends (TRAY_TRACED); without a tray path |dx|+|dy| plus the verticals to the highest power tray bottom of the level (MANHATTAN_ESTIMATED, assumed); outlets 22 m (assumed).".to_string(),
        if mdb_place.is_some() {
            "Feeders from the ROLE=MDB panel: along the trays (MDB_TRACED) or |dx|+|dy| plus the storey height difference (MDB_MANHATTAN); the MDB's own feeder 10 m plus the level elevation (assumed).".to_string()
        } else {
            "Feeders: no ROLE=MDB panel, so 10 m plus the level elevation (ASSUMED_10M_PLUS_ELEV, assumed).".to_string()
        },
        format!("Cables: XLPE copper, installation method E, ambient {:.0} C (assumed), perforated tray grouping factor by the cables on the busiest tray piece of each circuit and of each feeder traced on the trays (MDB_TRACED), parallel cables and those feeders counted; a feeder off the trays (assumed or |dx|+|dy| length) has Kg 1.00. Voltage drops use the coefficients 35.6 / 30.8 / 17.8 (single-phase branch / three-phase branch / 3P4W feeder) of copper at 20 C without cable reactance, so they come out lower than at the real operating temperature (a 90 C XLPE conductor has about 1.275 times the resistance); not corrected here.", inputs.ambient_c),
        sc_text,
        format!("Power factors without a PF tag: lighting 0.95, outlets 0.90, HVAC motors 0.85, other equipment 0.90.{tagged_text}"),
        df_text,
        "Voltage and phase without V / PH tags are assumed by type: lighting, outlets, FCU and other equipment 220 V 1P; chiller, AHU, pump and fan 380 V 3P; feeders 380/220 V 3P4W.".to_string(),
        incomer_text,
        format!("Supply mode {} ({}).", supply_mode.key(), if supply_mode == KecSupplyMode::LowVoltage { "low-voltage limits 3 % lighting, 5 % other" } else { "high-voltage limits 6 % lighting, 8 % other; a branch alone above the low-voltage limit is 권고 초과, not a violation" }),
    ];
    if !fire_loads.is_empty() {
        assumptions.push(format!("Fire and emergency loads (EM tag first, else a word {} in the name or mark): {}.", fire_words_text(), fire_loads.join("; ")));
    }
    let virtual_tags: Vec<&str> = panels.iter().filter(|p| p.virtual_panel).map(|p| p.panel_tag.as_str()).collect();
    if !virtual_tags.is_empty() {
        assumptions.push(format!("Panels not in the model, invented for levels with loads and no panel (placed at the centre of their loads, assumed): {}.", virtual_tags.join(", ")));
    }
    if places.iter().filter(|p| p.mdb).count() > 1 {
        assumptions.push(format!("More than one ROLE=MDB panel: feeders start at {} (lowest level, smaller id).", mdb_place.as_ref().map_or("", |m| m.tag.as_str())));
    }
    if !settled {
        assumptions.push(format!("{KG_NOT_SETTLED}: parallel cables and grouping factors did not settle in {rounds} rounds; the cables of the last sizing give larger counts than they were sized with (check the grouping by hand)."));
    }
    KecProjectReport {
        supply_mode,
        panels,
        total_connected_kw,
        total_demand_kw,
        violation_count,
        kec_status,
        assumptions,
        notices,
        kg_rounds: rounds,
        kg_settled: settled,
        incomer,
        confirm_items,
        input_errors: Vec::new(),
        fire_loads,
        tag_problems,
        isc_ka: isc_a.map(|v| (v / 1000.0) as f32),
    }
}

type Sized = Vec<Result<PanelSizing, SizingError>>;

/// Size every schedule and repeat with the grouping counts until they settle (4C W3).
/// `incomer_len` / `incomer_drop` are added to every total (4C W4, 0 when not given);
/// at most `max_rounds` sizings ([`KG_MAX_ROUNDS`] but in a test).
fn kg_rounds(schedules: &mut [PanelCircuits], feeds: &crate::mepnet::TrayFeeds, supply_mode: KecSupplyMode, inputs: &KecInputs, incomer_len: f64, incomer_drop: f64, max_rounds: usize) -> (Sized, usize, bool) {
    let size = |s: &PanelCircuits, index: usize| -> Result<PanelSizing, SizingError> {
        size_panel(&PanelSpec {
            supply: supply_mode,
            feeder_length_m: s.feeder_length_m,
            incomer_length_m: incomer_len,
            incomer_drop_pct: incomer_drop,
            ambient_c: inputs.ambient_c,
            breaker_use: BreakerUse::Industrial,
            phase_start: index % 3,
            feeder_tray_cables_incl_self: s.feeder_n,
            circuits: s.circuits.clone(),
        })
    };
    let mut sized: Sized = schedules.iter().enumerate().map(|(i, s)| size(s, i)).collect();
    let mut rounds = 1usize;
    let mut settled = false;
    // every sizing is counted again, also the last one (4C W3b: `settled` only when the
    // counts of the cables actually chosen are the counts they were chosen with)
    loop {
        let mut cables = vec![0usize; feeds.pieces];
        for (s, r) in schedules.iter().zip(&sized) {
            let Ok(r) = r else { continue };
            for (k, (_, _, pieces, _)) in s.meta.iter().enumerate() {
                let runs = r.branches.get(k).and_then(|b| b.cable).map_or(1, |c| c.runs as usize);
                for &pc in pieces {
                    cables[pc] += runs;
                }
            }
            let fr = r.feeder.map_or(1, |c| c.runs as usize);
            for &pc in &s.feeder_pieces {
                cables[pc] += fr;
            }
        }
        let mut changed = false;
        for (s, r) in schedules.iter_mut().zip(&sized) {
            let Ok(r) = r else { continue };
            for (k, (_, _, pieces, _)) in s.meta.iter().enumerate() {
                let own = r.branches.get(k).and_then(|b| b.cable).map_or(1, |c| c.runs as usize);
                let n = pieces.iter().map(|&pc| cables[pc] + 1 - own).max().unwrap_or(1).max(1);
                if n > s.circuits[k].tray_circuits_incl_self {
                    s.circuits[k].tray_circuits_incl_self = n;
                    changed = true;
                }
            }
            // 4C W3b: the MDB feeder's own Kg from the pieces it passes (it already
            // counts on the other circuits' pieces above)
            let own = r.feeder.map_or(1, |c| c.runs as usize);
            let n = s.feeder_pieces.iter().map(|&pc| cables[pc] + 1 - own).max().unwrap_or(1).max(1);
            if n > s.feeder_n {
                s.feeder_n = n;
                changed = true;
            }
        }
        if !changed {
            settled = true;
            break;
        }
        if rounds >= max_rounds {
            break;
        }
        rounds += 1;
        sized = schedules.iter().enumerate().map(|(i, s)| size(s, i)).collect();
    }
    (sized, rounds, settled)
}

/// Rule E7: the incomer from every sized panel (phase currents summed per phase; AT at
/// least the largest panel main AT). `None` with no panel.
fn incomer_of(sized: &Sized, inputs: &KecInputs) -> Option<Result<IncomerSizing, SizingError>> {
    let ok: Vec<&PanelSizing> = sized.iter().filter_map(|r| r.as_ref().ok()).collect();
    if ok.is_empty() {
        return None;
    }
    let min_at = ok.iter().filter_map(|r| r.main_at.and_then(|a| a.at())).max().unwrap_or(0) as f64;
    Some(size_incomer(&IncomerSpec {
        panel_phase_demand_a: ok.iter().map(|r| r.phase_demand_a).collect(),
        min_at_a: min_at,
        ambient_c: inputs.ambient_c,
        length_m: inputs.incomer_length_m,
        breaker_use: BreakerUse::Industrial,
    }))
}

/// One-line incomer for the delivery summary, PlanScript and the report (4C W4):
/// `Ib 23.0 A, 30AT/50AF, 6 mm2, INCOMER_LENGTH_NOT_GIVEN, Isc SC_NOT_CALCULATED`.
pub fn incomer_summary(rep: &KecProjectReport) -> String {
    let Some(inc) = &rep.incomer else { return "-".to_string() };
    let breaker = match (inc.at_a, inc.af_a) {
        (Some(at), Some(af)) => format!("{at}AT/{af}AF"),
        _ => OUT_OF_RANGE.to_string(),
    };
    let cable = if inc.cable_mm2.is_some() { format!(", {} mm2", inc.cable_text()) } else { String::new() };
    let len = match (inc.length_m, inc.drop_pct) {
        (Some(l), Some(d)) => format!("{l:.1} m {d:.2}%"),
        (Some(l), None) => format!("{l:.1} m"),
        _ => INCOMER_LENGTH_NOT_GIVEN.to_string(),
    };
    let isc = match inc.isc_ka {
        Some(k) => format!("Isc {k:.2} kA {}", inc.sc_check),
        None => format!("Isc {SC_NOT_CALCULATED}"),
    };
    let ng = if inc.violation { format!(", {KEC_INCOMER_NG}") } else { String::new() };
    format!("Ib {:.1} A, {breaker}{cable}, {len}, {isc}{ng}", inc.ib_a)
}

fn panel_source(panel: &KecPanelSchedule) -> &'static str {
    if panel.virtual_panel {
        PANEL_VIRTUAL
    } else {
        PANEL_FROM_MODEL
    }
}

/// Export the KEC panelboard schedule as a UTF-8 CSV string (with U+FEFF, stage 5 O12).
///
/// The last four columns say where the values came from: whether the panel is in
/// the model, and whether load, length and breaking capacity are assumptions.
pub fn export_kec_panel_schedule_csv(report: &KecProjectReport) -> String {
    // the rows are formatted below; the file is written by csv_file
    let body = kec_panel_schedule_body(report);
    let mut rec = crate::model::csv_records(&body);
    let head = rec.remove(0);
    crate::model::csv_file(&head.iter().map(String::as_str).collect::<Vec<_>>(), &rec)
}

pub(crate) fn kec_panel_schedule_body(report: &KecProjectReport) -> String {
    use crate::model::csv_text;
    // 4C W3: PhaseLine..Notes added before the *Source columns (which stay last)
    let mut out = String::from(
        "PanelTag,Level,CircuitNo,Category,CircuitName,ConnectedW,DemandFactor,DemandW,VoltageV,Phase,PF,LengthM,CurrentA,Breaker,AT,AF,ELCB_mA,SC_kA,CableMM2,IzA,DropPct,AllowedDropPct,KEC_Check,PhaseLine,InstallMethod,AmbientC,Kt,Kg,I2_A,CableRuns,Notes,Isc_kA,Isc_Basis,SC_Check,SupplyMode,PanelSource,LoadSource,LengthSource,SC_Source,PF_DF_V_Source\n",
    );
    // 4C W4: Isc_kA, Isc_Basis, SC_Check, SupplyMode added before the *Source columns
    let mode = report.supply_mode.key();
    let isc = |v: Option<f32>| v.map(|x| format!("{x:.2}")).unwrap_or_default();
    let blank_if = |cond: bool, s: String| if cond { String::new() } else { s };
    for panel in &report.panels {
        let mb = &panel.main_breaker;
        let main_df = panel.main_demand_factor.map(|f| f as f64);
        if panel.no_load {
            // NO_LOAD: nothing to size; every calculated cell is blank
            let _ = writeln!(
                out,
                "{},{},0,MAIN,Main Feeder,0.0,,0.0,380,3P,,{:.1},,,,,,,,,,,{},,,,,,,,{},,,,{},{},{},{},,",
                csv_text(&panel.panel_tag),
                csv_text(&panel.level_name),
                panel.feeder_length_m,
                NO_LOAD,
                NO_LOAD,
                mode,
                csv_text(&panel_source(panel).to_string()),
                csv_text(LOAD_SUM_OF_BRANCHES),
                csv_text(&panel.feeder_length_basis.to_string()),
            );
            continue;
        }
        let _ = writeln!(
            out,
            "{},{},0,MAIN,Main Feeder,{:.1},{},{:.1},380,3P,,{:.1},{:.2},{},{},{},{},{},{},{},{:.2},{:.2},{},{},{},{:.0},{},{},{},{},{},{},{},{},{},{},{},{},{},{}",
            csv_text(&panel.panel_tag),
            csv_text(&panel.level_name),
            panel.total_connected_kw * 1000.0,
            main_demand_factor_text(main_df),
            panel.total_demand_kw * 1000.0,
            panel.feeder_length_m,
            mb.design_current_a,
            csv_text(&mb.breaker_kind.to_string()),
            mb.at_text(),
            mb.af_text(),
            mb.elcb_sensitivity_ma.map(|v| v.to_string()).unwrap_or_default(),
            blank_if(mb.short_circuit_ka == 0, mb.short_circuit_ka.to_string()),
            blank_if(mb.cable_mm2 <= 0.0, format!("{:.1}", mb.cable_mm2)),
            blank_if(mb.cable_mm2 <= 0.0, format!("{:.1}", mb.allowable_iz_a)),
            mb.voltage_drop_pct,
            mb.allowed_drop_pct,
            breaker_check_code(mb.kec_ok),
            csv_text(&mb.phase),
            csv_text(&mb.install_method),
            mb.ambient_c,
            blank_if(mb.cable_mm2 <= 0.0, format!("{:.2}", mb.kt)),
            blank_if(mb.cable_mm2 <= 0.0, format!("{:.2}", mb.kg)),
            mb.i2_a.map(|v| format!("{v:.1}")).unwrap_or_default(),
            mb.cable_runs,
            csv_text(&mb.notes.join(" ")),
            isc(mb.isc_ka),
            csv_text(&mb.isc_basis),
            csv_text(&mb.sc_check),
            mode,
            csv_text(&panel_source(panel).to_string()),
            csv_text(LOAD_SUM_OF_BRANCHES),
            csv_text(&panel.feeder_length_basis.to_string()),
            csv_text(&mb.short_circuit_basis.to_string()),
            csv_text(PF_DF_V_ASSUMED),
        );
        for br in &panel.branches {
            let s = &br.selection;
            let _ = writeln!(
                out,
                "{},{},{},{},{},{:.1},{:.2},{:.1},{:.0},{},{:.2},{:.1},{:.2},{},{},{},{},{},{},{},{:.2},{:.2},{},{},{},{:.0},{},{},{},{},{},{},{},{},{},{},{},{},{},{}",
                csv_text(&panel.panel_tag),
                csv_text(&panel.level_name),
                br.circuit_no,
                br.category.code(),
                csv_text(&br.circuit_name),
                br.connected_w,
                br.demand_factor,
                br.demand_w,
                br.voltage_v,
                if br.three_phase { "3P" } else { "1P" },
                br.pf,
                br.length_m,
                s.design_current_a,
                csv_text(&s.breaker_kind.to_string()),
                s.at_text(),
                s.af_text(),
                s.elcb_sensitivity_ma.map(|v| v.to_string()).unwrap_or_default(),
                blank_if(s.short_circuit_ka == 0, s.short_circuit_ka.to_string()),
                blank_if(s.cable_mm2 <= 0.0, format!("{:.1}", s.cable_mm2)),
                blank_if(s.cable_mm2 <= 0.0, format!("{:.1}", s.allowable_iz_a)),
                s.voltage_drop_pct,
                s.allowed_drop_pct,
                breaker_check_code(s.kec_ok),
                csv_text(&s.phase),
                csv_text(&s.install_method),
                s.ambient_c,
                blank_if(s.cable_mm2 <= 0.0, format!("{:.2}", s.kt)),
                blank_if(s.cable_mm2 <= 0.0, format!("{:.2}", s.kg)),
                s.i2_a.map(|v| format!("{v:.1}")).unwrap_or_default(),
                s.cable_runs,
                csv_text(&s.notes.join(" ")),
                isc(s.isc_ka),
                csv_text(&s.isc_basis),
                csv_text(&s.sc_check),
                mode,
                csv_text(&panel_source(panel).to_string()),
                csv_text(&br.load_basis.to_string()),
                csv_text(&br.length_basis.to_string()),
                csv_text(&s.short_circuit_basis.to_string()),
                csv_text(if br.elec_basis.is_empty() { PF_DF_V_ASSUMED } else { br.elec_basis.as_str() }),
            );
        }
    }
    // 4C W4 rule E7: the building incomer, last; length and drop blank when not given
    if let Some(inc) = &report.incomer {
        let conn: f32 = report.total_connected_kw * 1000.0;
        let dem: f32 = report.total_demand_kw * 1000.0;
        let check = if inc.violation {
            "NG_ASSUMED"
        } else if inc.out_of_range() {
            "CONFIRM"
        } else {
            "OK_ASSUMED"
        };
        let mut notes = inc.notes.clone();
        if let Some(c) = &inc.confirm {
            notes.push(c.clone());
        }
        let _ = writeln!(
            out,
            "INCOMER,,0,INCOMER,Incomer,{:.1},{},{:.1},380,3P,,{},{:.2},{},{},{},,{},{},{},{},,{},3P,E,{:.0},,,,{},{},{},{},{},{},{},{},{},{},{}",
            conn,
            main_demand_factor_text((conn > 0.0).then(|| (dem / conn) as f64)),
            dem,
            inc.length_m.map(|l| format!("{l:.1}")).unwrap_or_default(),
            inc.ib_a,
            // 4C W4c: OUT_OF_RANGE has no breaker: Breaker, SC_kA and SC_Source blank
            if inc.out_of_range() { "" } else { "MCCB" },
            inc.at_text(),
            inc.af_text(),
            inc.icu_ka.map(|k| k.to_string()).unwrap_or_default(),
            inc.cable_text(),
            inc.iz_a.map(|v| format!("{v:.1}")).unwrap_or_default(),
            inc.drop_pct.map(|v| format!("{v:.2}")).unwrap_or_default(),
            check,
            report.panels.first().map_or(40.0, |p| p.main_breaker.ambient_c),
            inc.cable_runs,
            csv_text(&notes.join(" ")),
            isc(inc.isc_ka),
            csv_text(&inc.isc_basis),
            csv_text(&inc.sc_check),
            mode,
            "BUILDING",
            "SUM_OF_PANEL_PHASES",
            if inc.length_m.is_some() { "RUN_RECORD" } else { INCOMER_LENGTH_NOT_GIVEN },
            if inc.af_a.is_none() { "" } else { SC_DEFAULT_BY_FRAME },
            PF_DF_V_ASSUMED,
        );
    }
    out
}

// ---------------------------------------------------------------------------
// 4C W1: pure sizing functions (rules E2, E3, E4, E5, E8, E9 leakage, E10 short circuit).
//
// Every function below takes all of its inputs as arguments and never reads the
// model. W3 connected them to `evaluate_kec_panels`; 4C W4 connected the incomer and
// the short-circuit check and removed the old `CV_CABLE_TABLE` and `select_kec_breaker*`.
//
// Values are f64 so the hand calculations in the rule documents can be checked to
// three decimals. W1b (review pb-4c-w1-review) adds the branch fail reason, blank
// totals without a feeder, parallel cables for the drop, the flat low-voltage
// advisory limit and the below-10 C mark. Voltage-drop coefficients 35.6 / 30.8 / 17.8 are the usual 20 C
// copper short forms without reactance; a 90 C XLPE conductor has about 1.275x the
// resistance, so these drops are not on the safe side (p-s4-elec-check 23).
// ---------------------------------------------------------------------------

/// XLPE copper multi-core cable, installation method E, 30 C ambient:
/// (conductor mm2, Iz with 2 loaded conductors A, Iz with 3 loaded conductors A).
/// Source: IEC 60364-5-52 table B.52.12 read from a manufacturer copy
/// (p-s4-elec-values 14). 원문 대조 전. 1.5 mm2 is left out because indoor wiring
/// needs at least 2.5 mm2 copper (KEC 231.3.1).
pub const XLPE_E_TABLE: &[(f64, f64, f64)] = &[
    (2.5, 36.0, 32.0),
    (4.0, 49.0, 42.0),
    (6.0, 63.0, 54.0),
    (10.0, 86.0, 75.0),
    (16.0, 115.0, 100.0),
    (25.0, 149.0, 127.0),
    (35.0, 185.0, 158.0),
    (50.0, 225.0, 192.0),
    (70.0, 289.0, 246.0),
    (95.0, 352.0, 298.0),
    (120.0, 410.0, 346.0),
    (150.0, 473.0, 399.0),
    (185.0, 542.0, 456.0),
    (240.0, 641.0, 538.0),
    (300.0, 741.0, 621.0),
];

/// Breaker ratings (AT) used for selection, smallest first (rule E5 list).
/// Manufacturer MCCB ratings (p-s4-elec-values 21). 원문 대조 전.
pub const BREAKER_AT_TABLE: &[u16] = &[
    15, 20, 30, 40, 50, 60, 75, 100, 125, 150, 175, 200, 225, 250, 300, 350, 400, 500, 630, 700, 800,
];

/// XLPE ambient temperature factor, table B.52.14 (manufacturer copy,
/// p-s4-elec-values 18): (ambient C, factor). 원문 대조 전.
const XLPE_KT_TABLE: &[(f64, f64)] = &[
    (10.0, 1.15),
    (20.0, 1.08),
    (25.0, 1.04),
    (30.0, 1.00),
    (35.0, 0.96),
    (40.0, 0.91),
    (45.0, 0.87),
    (50.0, 0.82),
    (55.0, 0.76),
    (60.0, 0.71),
];

/// Grouping factor for multi-core cables on a perforated tray, table B.52.17
/// item 4, 1 to 9 circuits (manufacturer copy, p-s4-elec-values 19). 원문 대조 전.
/// Item 2 (unperforated) pairs with method C and is deliberately not used here.
const KG_PERFORATED_TRAY: [f64; 9] = [1.00, 0.88, 0.82, 0.77, 0.75, 0.73, 0.73, 0.72, 0.72];

/// Lights per lighting circuit (design practice, not a KEC value; 가정).
/// `autoroute::tray_cable_area_mm2` uses the same 10; W3 makes it share this constant.
pub const LIGHTS_PER_CIRCUIT: usize = 10;
/// A lighting circuit is loaded to at most this share of [`LIGHTING_CIRCUIT_AT_A`] (가정).
pub const LIGHTING_LOAD_RATIO: f64 = 0.8;
/// Breaker rating the lighting circuit count is based on (가정).
pub const LIGHTING_CIRCUIT_AT_A: f64 = 20.0;
/// Largest number of parallel cables tried when 300 mm2 is not enough.
pub const MAX_PARALLEL_RUNS: u8 = 8;
/// Smallest conductor allowed for each cable of a parallel set (KEC 123 6).
pub const PARALLEL_MIN_MM2: f64 = 50.0;
/// Phase voltage the unbalanced feeder formula is based on (380/220 V system).
pub const FEEDER_PHASE_VOLTAGE_V: f64 = 220.0;

/// Breaker rating above the table (800AT): no AT is printed.
pub const OUT_OF_RANGE: &str = "OUT_OF_RANGE";
/// No transformer kVA and %Z given: short-circuit current not calculated.
pub const SC_NOT_CALCULATED: &str = "SC_NOT_CALCULATED";
/// Incomer length not given: incomer drop not calculated (cell left blank).
pub const INCOMER_LENGTH_NOT_GIVEN: &str = "INCOMER_LENGTH_NOT_GIVEN";
/// Panel with no circuit at all.
pub const NO_LOAD: &str = "NO_LOAD";
/// No feeder/branch cable combination meets every limit; the best one is kept.
pub const NO_PASSING_COMBINATION: &str = "NO_PASSING_COMBINATION";
/// Fire load: leakage alarm instead of a tripping ELCB has to be reviewed.
pub const LEAKAGE_ALARM_REVIEW: &str = "누전경보 대체 검토";
/// High-voltage supply: a branch above the low-voltage limit is advisory only.
pub const ADVISORY_OVER_LV: &str = "권고 초과";
/// Incomer breaker above the table: no incomer cable, so no incomer drop.
pub const INCOMER_CABLE_NOT_SELECTED: &str = "INCOMER_CABLE_NOT_SELECTED";
/// Ambient below 10 C: the 10 C factor (1.15) was used; the table has no colder row.
pub const AMBIENT_BELOW_10C: &str = "AMBIENT_BELOW_10C_KT_OF_10C_USED";

/// Why a branch is not ok (W1b, review F1). Checked in this order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
pub enum BranchFail {
    /// The branch current is above 800AT (`OUT_OF_RANGE`): no breaker, no cable.
    BranchOutOfRange,
    /// No cable carries the branch AT. Cannot happen with the current tables
    /// (8 x 300 mm2 carries 800AT even at 60 C); kept so a table change never reads
    /// as a pass.
    NoCable,
    /// The panel has no feeder (main `OUT_OF_RANGE`): no total drop.
    FeederNotSelected,
    /// Incomer + feeder + branch drop above the limit with every candidate, single
    /// cables and parallel sets up to `max_runs_tried` cables.
    DropOverLimit { max_runs_tried: u8 },
}

/// Whether the incomer drop could be calculated (W1b, review F1).
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
pub enum IncomerDrop {
    Calculated,
    /// [`INCOMER_LENGTH_NOT_GIVEN`].
    LengthNotGiven,
    /// [`INCOMER_CABLE_NOT_SELECTED`] (incomer `OUT_OF_RANGE`).
    CableNotSelected,
    LengthNotGivenAndCableNotSelected,
}

const DROP_EPS: f64 = 1e-9;
const COPPER_EPS: f64 = 1e-6;

/// Bad input to one of the sizing functions (NaN, infinity, negative, out of range).
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct SizingError {
    pub field: String,
    pub reason: &'static str,
}

fn bad(field: &str, reason: &'static str) -> SizingError {
    SizingError { field: field.to_string(), reason }
}

fn check_non_negative(field: &str, v: f64) -> Result<f64, SizingError> {
    if !v.is_finite() {
        Err(bad(field, "not a finite number"))
    } else if v < 0.0 {
        Err(bad(field, "negative"))
    } else {
        Ok(v)
    }
}

fn check_positive(field: &str, v: f64) -> Result<f64, SizingError> {
    let v = check_non_negative(field, v)?;
    if v <= 0.0 {
        Err(bad(field, "must be above zero"))
    } else {
        Ok(v)
    }
}

/// Breaker use: the conventional tripping current I2 differs (KEC table 212.3-2/-4).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub enum BreakerUse {
    /// Industrial MCCB: I2 = 1.30 x In (default).
    #[default]
    Industrial,
    /// Residential MCCB: I2 = 1.45 x In.
    Residential,
}

impl BreakerUse {
    pub fn i2_multiple(self) -> f64 {
        match self {
            BreakerUse::Industrial => 1.30,
            BreakerUse::Residential => 1.45,
        }
    }
}

/// Number of loaded conductors (column of [`XLPE_E_TABLE`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum LoadedConductors {
    Two,
    Three,
}

impl LoadedConductors {
    pub fn for_circuit(three_phase: bool) -> Self {
        if three_phase {
            LoadedConductors::Three
        } else {
            LoadedConductors::Two
        }
    }
}

/// Selected breaker rating, or above the table.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
pub enum AtPick {
    At(u16),
    OutOfRange,
}

impl AtPick {
    pub fn at(self) -> Option<u16> {
        match self {
            AtPick::At(a) => Some(a),
            AtPick::OutOfRange => None,
        }
    }

    /// CSV/SLD text: the rating, or `OUT_OF_RANGE` (never a made-up AT).
    pub fn text(self) -> String {
        match self {
            AtPick::At(a) => format!("{a}"),
            AtPick::OutOfRange => OUT_OF_RANGE.to_string(),
        }
    }
}

/// Smallest breaker rating >= `current_a`. Zero current gets the smallest rating.
pub fn pick_at(current_a: f64) -> Result<AtPick, SizingError> {
    let i = check_non_negative("current_a", current_a)?;
    Ok(BREAKER_AT_TABLE
        .iter()
        .copied()
        .find(|&at| i <= at as f64 + DROP_EPS)
        .map(AtPick::At)
        .unwrap_or(AtPick::OutOfRange))
}

/// Frame size (AF) for a rating, from the manufacturer frames (p-s4-elec-values 21,
/// 원문 대조 전). 125AT goes to 250AF because the N type has no 125AF.
pub fn breaker_af(at: u16) -> Option<u16> {
    match at {
        1..=50 => Some(50),
        51..=100 => Some(100),
        101..=250 => Some(250),
        251..=400 => Some(400),
        401..=800 => Some(800),
        _ => None,
    }
}

/// Breaking capacity kept from the current product default by frame
/// (`SC_DEFAULT_BY_FRAME`, no source). It is never used as proof of a pass.
pub fn default_icu_ka(af: u16) -> u16 {
    if af <= 50 {
        10
    } else if af <= 100 {
        18
    } else {
        25
    }
}

/// XLPE ambient factor Kt. Between table rows the next hotter row is used (safe
/// side); below 10 C the 10 C factor. Above 60 C there is no value: `None`.
pub fn xlpe_kt(ambient_c: f64) -> Option<f64> {
    if !ambient_c.is_finite() {
        return None;
    }
    XLPE_KT_TABLE
        .iter()
        .find(|&&(t, _)| ambient_c <= t + DROP_EPS)
        .map(|&(_, k)| k)
}

/// Grouping factor Kg for `circuits` circuits on one perforated tray. Zero counts
/// as one; above nine the nine-circuit value is kept (no further reduction).
pub fn tray_kg(circuits: usize) -> f64 {
    KG_PERFORATED_TRAY[circuits.clamp(1, 9) - 1]
}

/// One cable choice: `runs` parallel cables of `mm2` each.
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize)]
pub struct CableChoice {
    pub mm2: f64,
    pub runs: u8,
    /// Corrected ampacity of the whole set: runs x table x Kt x Kg.
    pub iz_a: f64,
    pub kt: f64,
    pub kg: f64,
}

impl CableChoice {
    /// Copper cross-section of one phase (all parallel cables together).
    pub fn total_mm2(&self) -> f64 {
        self.mm2 * self.runs as f64
    }
}

fn table_iz(mm2_row: &(f64, f64, f64), loaded: LoadedConductors) -> f64 {
    match loaded {
        LoadedConductors::Two => mm2_row.1,
        LoadedConductors::Three => mm2_row.2,
    }
}

/// Ib <= In <= Iz and I2 = k x In <= 1.45 x Iz (KEC 212.4.1).
pub fn coordination_ok(ib_a: f64, at: u16, iz_a: f64, use_: BreakerUse) -> bool {
    let at = at as f64;
    ib_a <= at + DROP_EPS && at <= iz_a + DROP_EPS && use_.i2_multiple() * at <= 1.45 * iz_a + DROP_EPS
}

/// Every cable that carries breaker `at` (In <= Iz and the I2 rule), thinnest first.
/// Single cables 2.5 to 300 mm2 when one of them is enough. Only when even 300 mm2
/// is too small: the fewest parallel cables (2 to [`MAX_PARALLEL_RUNS`], each at
/// least 50 mm2, same size) that work, every size that works for that count.
/// Each extra parallel cable counts as one more circuit for Kg (assumption: the
/// parallel cables lie on the same tray). `tray_circuits_incl_self`: circuits on
/// the busiest tray including this one (0 or 1 = alone).
pub fn ampacity_candidates(
    at: u16,
    loaded: LoadedConductors,
    ambient_c: f64,
    tray_circuits_incl_self: usize,
    use_: BreakerUse,
) -> Result<Vec<CableChoice>, SizingError> {
    let kt = xlpe_kt(ambient_c).ok_or_else(|| bad("ambient_c", "outside the Kt table (above 60 C or not a number)"))?;
    let fits = |c: &CableChoice| coordination_ok(0.0, at, c.iz_a, use_);
    let kg1 = tray_kg(tray_circuits_incl_self);
    let single: Vec<CableChoice> = XLPE_E_TABLE
        .iter()
        .map(|row| CableChoice { mm2: row.0, runs: 1, iz_a: table_iz(row, loaded) * kt * kg1, kt, kg: kg1 })
        .filter(fits)
        .collect();
    if !single.is_empty() {
        return Ok(single);
    }
    for runs in 2..=MAX_PARALLEL_RUNS {
        let set = parallel_set(runs, loaded, kt, tray_circuits_incl_self, &fits);
        if !set.is_empty() {
            return Ok(set);
        }
    }
    Ok(Vec::new())
}

fn parallel_set(runs: u8, loaded: LoadedConductors, kt: f64, tray_circuits_incl_self: usize, fits: &dyn Fn(&CableChoice) -> bool) -> Vec<CableChoice> {
    let kg = tray_kg(tray_circuits_incl_self.max(1) + runs as usize - 1);
    XLPE_E_TABLE
        .iter()
        .filter(|row| row.0 >= PARALLEL_MIN_MM2)
        .map(|row| CableChoice { mm2: row.0, runs, iz_a: runs as f64 * table_iz(row, loaded) * kt * kg, kt, kg })
        .filter(|c| fits(c))
        .collect()
}

/// Candidates for the drop (W1b, review L1): every single cable and every parallel
/// set of 2 to `max_runs` cables (each at least 50 mm2, same size) that carries
/// breaker `at`, ordered by copper per phase (runs x mm2); equal copper: fewer
/// cables first. Kg as in [`ampacity_candidates`]. [`size_panel`] uses it (with 8) only when
/// [`ampacity_candidates`] gives no passing combination.
pub fn parallel_candidates(
    at: u16,
    loaded: LoadedConductors,
    ambient_c: f64,
    tray_circuits_incl_self: usize,
    use_: BreakerUse,
    max_runs: u8,
) -> Result<Vec<CableChoice>, SizingError> {
    let kt = xlpe_kt(ambient_c).ok_or_else(|| bad("ambient_c", "outside the Kt table (above 60 C or not a number)"))?;
    let fits = |c: &CableChoice| coordination_ok(0.0, at, c.iz_a, use_);
    let kg1 = tray_kg(tray_circuits_incl_self);
    let mut out: Vec<CableChoice> = XLPE_E_TABLE
        .iter()
        .map(|row| CableChoice { mm2: row.0, runs: 1, iz_a: table_iz(row, loaded) * kt * kg1, kt, kg: kg1 })
        .filter(fits)
        .collect();
    for runs in 2..=max_runs.min(MAX_PARALLEL_RUNS) {
        out.extend(parallel_set(runs, loaded, kt, tray_circuits_incl_self, &fits));
    }
    out.sort_by(|a, b| a.total_mm2().total_cmp(&b.total_mm2()).then(a.runs.cmp(&b.runs)));
    Ok(out)
}

/// Branch voltage drop in percent: e = k L I / (1000 A), k = 30.8 three-phase
/// (line voltage) or 35.6 single-phase. Private (review L8): it gives 0 for
/// non-positive inputs, which only the checked callers in this file may rely on.
fn branch_drop_pct(current_a: f64, length_m: f64, total_mm2: f64, voltage_v: f64, three_phase: bool) -> f64 {
    if current_a <= 0.0 || length_m <= 0.0 || total_mm2 <= 0.0 || voltage_v <= 0.0 {
        return 0.0;
    }
    let k = if three_phase { 30.8 } else { 35.6 };
    k * length_m * current_a / (1000.0 * total_mm2) / voltage_v * 100.0
}

/// Feeder (3-phase 4-wire) drop in percent of 220 V for unbalanced phase currents:
/// e = 17.8 L / (1000 A) x (2 Ia - (Ib + Ic) / 2), computed with each phase as Ia and
/// the largest kept (rule E3, derived by the rule author; same neutral size and
/// equal power factors assumed). Balanced gives 17.8 L I / 1000 A, one phase only
/// gives 35.6 L I / 1000 A. Private like [`branch_drop_pct`] (0 for a zero length).
fn feeder_drop_pct(phase_a: [f64; 3], length_m: f64, total_mm2: f64) -> f64 {
    if length_m <= 0.0 || total_mm2 <= 0.0 {
        return 0.0;
    }
    let mut worst: f64 = 0.0;
    for i in 0..3 {
        let others = phase_a[(i + 1) % 3] + phase_a[(i + 2) % 3];
        let e = 17.8 * length_m / (1000.0 * total_mm2) * (2.0 * phase_a[i] - others / 2.0);
        worst = worst.max(e / FEEDER_PHASE_VOLTAGE_V * 100.0);
    }
    worst
}

/// KEC 232.3.9 limit for the whole run from the incomer to the load: base 3/5 %
/// (low-voltage supply) or 6/8 % (high-voltage), plus 0.005 % per metre above
/// 100 m, at most 0.5 % (rule E8: `total_length_m` = incomer + feeder + branch).
pub fn drop_limit_pct(supply: KecSupplyMode, category: KecLoadCategory, total_length_m: f64) -> f64 {
    circuit_drop_limit_pct(supply, uses_lighting_limit(category, false), total_length_m)
}

/// 4C W4b: a circuit feeding lights keeps the lighting limit (3 % / 6 %), also
/// fire / emergency lighting (category FireEmergency, `feeds_lights`).
pub fn uses_lighting_limit(category: KecLoadCategory, feeds_lights: bool) -> bool {
    category == KecLoadCategory::Lighting || feeds_lights
}

/// [`drop_limit_pct`] with the lighting choice made by [`uses_lighting_limit`].
pub fn circuit_drop_limit_pct(supply: KecSupplyMode, lighting: bool, total_length_m: f64) -> f64 {
    drop_base_pct(supply, lighting) + (total_length_m - 100.0).clamp(0.0, 100.0) * 0.005
}

fn drop_base_pct(supply: KecSupplyMode, lighting: bool) -> f64 {
    match supply {
        KecSupplyMode::LowVoltage => {
            if lighting {
                3.0
            } else {
                5.0
            }
        }
        KecSupplyMode::HighVoltageSubstation => {
            if lighting {
                6.0
            } else {
                8.0
            }
        }
    }
}

/// One light for [`split_lighting`].
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct LightLoad {
    pub id: u64,
    /// Tray distance from the panel (or the Manhattan estimate), m.
    pub distance_m: f64,
    pub watts: f64,
}

/// One lighting circuit made by [`split_lighting`].
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct LightingCircuit {
    pub light_ids: Vec<u64>,
    pub watts: f64,
    /// Distance of the farthest light of this circuit (the circuit length uses it).
    pub far_distance_m: f64,
}

/// Rule E2: n = max(ceil(lights / 10), ceil(connected current / (0.8 x 20 A))).
/// Lights are sorted farthest first (equal distance: smaller id first) and cut into
/// n groups of nearly equal count, the front groups one larger.
pub fn split_lighting(lights: &[LightLoad], voltage_v: f64, pf: f64) -> Result<Vec<LightingCircuit>, SizingError> {
    let v = check_positive("voltage_v", voltage_v)?;
    let pf = check_pf(pf)?;
    for l in lights {
        check_non_negative("light.distance_m", l.distance_m)?;
        check_non_negative("light.watts", l.watts)?;
    }
    if lights.is_empty() {
        return Ok(Vec::new());
    }
    let total_w: f64 = lights.iter().map(|l| l.watts).sum();
    let by_count = lights.len().div_ceil(LIGHTS_PER_CIRCUIT);
    let by_current = (total_w / (v * pf) / (LIGHTING_LOAD_RATIO * LIGHTING_CIRCUIT_AT_A) - DROP_EPS).ceil().max(0.0) as usize;
    let n = by_count.max(by_current).min(lights.len()).max(1);
    let mut sorted: Vec<LightLoad> = lights.to_vec();
    sorted.sort_by(|a, b| b.distance_m.total_cmp(&a.distance_m).then(a.id.cmp(&b.id)));
    let base = sorted.len() / n;
    let extra = sorted.len() % n;
    let mut out = Vec::with_capacity(n);
    let mut k = 0;
    for g in 0..n {
        let m = base + usize::from(g < extra);
        let grp = &sorted[k..k + m];
        k += m;
        out.push(LightingCircuit {
            light_ids: grp.iter().map(|l| l.id).collect(),
            watts: grp.iter().map(|l| l.watts).sum(),
            far_distance_m: grp.first().map(|l| l.distance_m).unwrap_or(0.0),
        });
    }
    Ok(out)
}

fn check_pf(pf: f64) -> Result<f64, SizingError> {
    if !pf.is_finite() {
        Err(bad("pf", "not a finite number"))
    } else if pf <= 0.0 || pf > 1.0 {
        Err(bad("pf", "outside 0 < pf <= 1"))
    } else {
        Ok(pf)
    }
}

/// Phase a circuit is connected to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
pub enum PhaseTag {
    L1,
    L2,
    L3,
    ThreePhase,
}

impl PhaseTag {
    pub fn code(self) -> &'static str {
        match self {
            PhaseTag::L1 => "L1",
            PhaseTag::L2 => "L2",
            PhaseTag::L3 => "L3",
            PhaseTag::ThreePhase => "3P",
        }
    }

    fn single(i: usize) -> Self {
        [PhaseTag::L1, PhaseTag::L2, PhaseTag::L3][i % 3]
    }
}

/// Rule E2 phase balance. Three-phase loads add the same demand current to all three
/// phases. Single-phase loads, largest demand current first (equal: input order),
/// go to the phase with the smallest current; on a tie the phase order is L1, L2, L3
/// rotated to begin at `start_phase` (0 = L1). The caller rotates `start_phase` per
/// panel (panel index mod 3) so outlets of many panels do not all land on L1.
pub fn assign_phases(loads: &[(f64, bool)], start_phase: usize) -> (Vec<PhaseTag>, [f64; 3]) {
    let mut phases = [0.0_f64; 3];
    let mut tags = vec![PhaseTag::ThreePhase; loads.len()];
    for &(demand, three) in loads {
        if three {
            for p in phases.iter_mut() {
                *p += demand;
            }
        }
    }
    let mut singles: Vec<usize> = (0..loads.len()).filter(|&i| !loads[i].1).collect();
    singles.sort_by(|&a, &b| loads[b].0.total_cmp(&loads[a].0).then(a.cmp(&b)));
    let order = [start_phase % 3, (start_phase + 1) % 3, (start_phase + 2) % 3];
    for i in singles {
        let mut best = order[0];
        for &p in &order[1..] {
            if phases[p] < phases[best] - DROP_EPS {
                best = p;
            }
        }
        phases[best] += loads[i].0;
        tags[i] = PhaseTag::single(best);
    }
    (tags, phases)
}

/// Leakage protection by category only (rule E9): outlets always a 30 mA ELCB,
/// single-phase lighting and equipment an ELCB whatever the AT, three-phase an MCCB,
/// fire loads a review of a leakage alarm instead of tripping.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
pub enum LeakageProtection {
    Elcb30mA,
    Mccb,
    AlarmReview,
}

impl LeakageProtection {
    pub fn breaker_kind(self) -> &'static str {
        match self {
            LeakageProtection::Elcb30mA => "ELCB",
            LeakageProtection::Mccb | LeakageProtection::AlarmReview => "MCCB",
        }
    }

    pub fn sensitivity_ma(self) -> Option<u16> {
        match self {
            LeakageProtection::Elcb30mA => Some(30),
            _ => None,
        }
    }

    pub fn note(self) -> Option<&'static str> {
        match self {
            LeakageProtection::AlarmReview => Some(LEAKAGE_ALARM_REVIEW),
            _ => None,
        }
    }
}

pub fn leakage_protection(category: KecLoadCategory, three_phase: bool) -> LeakageProtection {
    match category {
        KecLoadCategory::FireEmergency => LeakageProtection::AlarmReview,
        KecLoadCategory::PowerOutlet => LeakageProtection::Elcb30mA,
        _ if three_phase => LeakageProtection::Mccb,
        _ => LeakageProtection::Elcb30mA,
    }
}

/// Rule E10: transformer secondary short-circuit current
/// Isc = kVA / (sqrt3 x V[kV] x %Z / 100), in A. Only when both kVA and %Z are given;
/// otherwise `Ok(None)` (= [`SC_NOT_CALCULATED`]). No voltage factor c (4C W4c: the
/// value can be up to about 10 % below the real one).
pub fn transformer_isc_a(kva: Option<f64>, z_pct: Option<f64>, voltage_v: f64) -> Result<Option<f64>, SizingError> {
    let (Some(kva), Some(z)) = (kva, z_pct) else {
        return Ok(None);
    };
    let kva = check_positive("transformer_kva", kva)?;
    let z = check_positive("transformer_z_pct", z)?;
    let v = check_positive("voltage_v", voltage_v)?;
    Ok(Some(kva * 1000.0 / (3.0_f64.sqrt() * v * z / 100.0)))
}

/// 4C W4 (coordinator default, differs from rule 10): the transformer as a reactance,
/// X = V^2 / S x %Z / 100, in ohm.
pub fn transformer_x_ohm(kva: f64, z_pct: f64, voltage_v: f64) -> f64 {
    voltage_v * voltage_v / (kva * 1000.0) * z_pct / 100.0
}

/// Copper resistance at 20 C for the fault level, ohm mm2 / m (the same as the drop
/// formula; no cable reactance).
pub const COPPER_R20_OHM_MM2_M: f64 = 0.0178;

/// One conductor of a cable set: R = 0.0178 x L / (mm2 x runs), ohm.
pub fn cable_r_ohm(length_m: f64, total_mm2: f64) -> f64 {
    if total_mm2 <= 0.0 || length_m <= 0.0 { 0.0 } else { COPPER_R20_OHM_MM2_M * length_m / total_mm2 }
}

/// Fault level at a place: Isc = V / sqrt3 / sqrt(X^2 + R^2), A. Leaving the cable
/// reactance out, the 20 C resistance and adding X and R at right angles give a larger
/// current, but there is no voltage factor c, so the result can be up to about 10 %
/// lower than the real one (4C W4c: not called the safe side).
pub fn fault_current_a(voltage_v: f64, x_ohm: f64, r_ohm: f64) -> f64 {
    voltage_v / 3.0_f64.sqrt() / (x_ohm * x_ohm + r_ohm * r_ohm).sqrt()
}

/// One breaker's short-circuit cell (4C W4).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct FaultCell {
    /// Fault level at the breaker, kA; `None` without transformer data.
    pub isc_ka: Option<f32>,
    pub basis: String,
    /// `SC_NOT_CALCULATED`, `OK_ASSUMED` or `NG_ASSUMED`.
    pub check: String,
    /// Passes only with the cable taken off and the feeder length is assumed.
    pub assumed_notice: bool,
    /// NG: the breaking capacity it needs.
    pub note: Option<String>,
    /// 4C W4c: passes, but the breaking capacity is below 1.1 x the fault level here
    /// ([`SC_THIN_MARGIN`], the formula has no voltage factor).
    pub thin_margin: bool,
}

/// 4C W4c: `sc_check` of a place with transformer data and no breaker chosen
/// (`OUT_OF_RANGE`).
pub const SC_NO_BREAKER: &str = "NO_BREAKER";
/// 4C W4c notice (no deduction): Icu at least Isc but below 1.1 x Isc.
pub const SC_THIN_MARGIN: &str = "차단용량 여유 10% 미만";
/// 4C W4c: the margin of [`SC_THIN_MARGIN`] (no voltage factor c: up to about 10 % low).
pub const SC_MARGIN_FACTOR: f64 = 1.1;

/// Judge one breaker (coordinator default): Icu at least the transformer secondary
/// value passes; Icu below the fault level at its place fails; in between it passes, with
/// [`SC_ASSUMED_FEEDER`] when the cable length is assumed. Cables and breakers are not
/// chosen again for the fault level.
pub fn fault_cell(tr_x: Option<f64>, af: Option<u16>, r_ohm: f64, length_assumed: bool) -> FaultCell {
    let Some(x) = tr_x else {
        return FaultCell { check: SC_NOT_CALCULATED.to_string(), ..Default::default() };
    };
    let at_tr = fault_current_a(380.0, x, 0.0);
    let here = fault_current_a(380.0, x, r_ohm);
    let basis = if r_ohm <= 0.0 {
        ISC_TR_ONLY
    } else if length_assumed {
        ISC_WITH_ASSUMED_LENGTH
    } else {
        ISC_WITH_CABLE
    };
    let mut cell = FaultCell { isc_ka: Some((here / 1000.0) as f32), basis: basis.to_string(), ..Default::default() };
    let Some(af) = af else {
        cell.check = SC_NO_BREAKER.to_string();
        return cell;
    };
    let icu_a = default_icu_ka(af) as f64 * 1000.0;
    if icu_a + DROP_EPS >= at_tr {
        cell.check = "OK_ASSUMED".to_string();
    } else if icu_a + DROP_EPS >= here {
        cell.check = "OK_ASSUMED".to_string();
        cell.assumed_notice = length_assumed;
        if length_assumed {
            cell.note = Some(SC_ASSUMED_FEEDER.to_string());
        }
    } else {
        cell.check = "NG_ASSUMED".to_string();
        cell.note = Some(format!("SC_NG: Icu {} kA < Isc {:.2} kA, 필요 차단용량 {:.2} kA 이상", default_icu_ka(af), here / 1000.0, here / 1000.0));
    }
    cell.thin_margin = cell.check == "OK_ASSUMED" && icu_a + DROP_EPS < SC_MARGIN_FACTOR * here;
    cell
}

/// Short-circuit check of one breaker.
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize)]
pub enum ShortCircuitCheck {
    /// No transformer data: [`SC_NOT_CALCULATED`]; not a pass.
    NotCalculated,
    Ok { isc_ka: f64 },
    Ng { isc_ka: f64 },
}

pub fn short_circuit_check(icu_ka: f64, isc_a: Option<f64>) -> ShortCircuitCheck {
    match isc_a {
        None => ShortCircuitCheck::NotCalculated,
        Some(isc) => {
            let isc_ka = isc / 1000.0;
            if icu_ka + DROP_EPS >= isc_ka {
                ShortCircuitCheck::Ok { isc_ka }
            } else {
                ShortCircuitCheck::Ng { isc_ka }
            }
        }
    }
}

/// One circuit given to [`size_panel`]. All values come from the caller.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct CircuitSpec {
    pub name: String,
    pub category: KecLoadCategory,
    pub power_w: f64,
    pub voltage_v: f64,
    pub pf: f64,
    pub three_phase: bool,
    pub demand_factor: f64,
    /// Circuit length from the panel to the farthest load, m.
    pub length_m: f64,
    /// Circuits on the busiest tray this circuit passes, INCLUDING this circuit
    /// (Kg). 0 or 1 = alone, 2 = this one and one other. (W1 name: group_circuits.)
    #[serde(alias = "group_circuits")]
    pub tray_circuits_incl_self: usize,
    /// The circuit feeds lights: the lighting drop limit applies even when the
    /// category is FireEmergency (4C W4b, fire lighting).
    #[serde(default)]
    pub feeds_lights: bool,
}

/// One panel given to [`size_panel`].
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct PanelSpec {
    pub supply: KecSupplyMode,
    pub feeder_length_m: f64,
    /// Incomer length, added to every total length (0 when not given).
    #[serde(default)]
    pub incomer_length_m: f64,
    /// Incomer drop, added to every total drop (0 when not given).
    #[serde(default)]
    pub incomer_drop_pct: f64,
    pub ambient_c: f64,
    #[serde(default)]
    pub breaker_use: BreakerUse,
    /// 0 = L1, 1 = L2, 2 = L3 first on ties (panel index mod 3).
    #[serde(default)]
    pub phase_start: usize,
    /// Cables on the busiest tray piece the feeder passes, INCLUDING the feeder itself
    /// (its Kg; 4C W3b). 0 or 1 = alone: a feeder off the trays (assumed length).
    #[serde(default)]
    pub feeder_tray_cables_incl_self: usize,
    pub circuits: Vec<CircuitSpec>,
}

/// Sizing of one branch circuit.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct BranchSizing {
    pub name: String,
    pub category: KecLoadCategory,
    pub phase: PhaseTag,
    /// Connected current (breaker and cable are sized for it).
    pub ib_a: f64,
    /// Connected current x demand factor (phase balance and feeder use it).
    pub demand_a: f64,
    pub at: AtPick,
    pub af: Option<u16>,
    pub i2_a: Option<f64>,
    pub cable: Option<CableChoice>,
    /// The branch's own drop; `None` without a cable.
    pub branch_drop_pct: Option<f64>,
    /// Incomer % + feeder % + branch %; `None` without a feeder or without a cable
    /// (never the branch share alone, review F1).
    pub total_drop_pct: Option<f64>,
    pub total_length_m: f64,
    pub limit_pct: f64,
    pub ok: bool,
    /// High-voltage supply and the branch alone is above the flat low-voltage limit
    /// (3 % lighting, 5 % other, no length allowance: rule 8, review L3).
    pub advisory_over_lv: bool,
    pub leakage: LeakageProtection,
    /// `None` when `ok`.
    pub fail: Option<BranchFail>,
}

/// Sizing of one panel (rules E2 to E5, E8; main demand factor of E10).
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct PanelSizing {
    pub ok: bool,
    pub no_load: bool,
    pub phase_demand_a: [f64; 3],
    /// Largest phase demand current.
    pub ib_a: f64,
    pub main_at: Option<AtPick>,
    pub main_af: Option<u16>,
    pub main_i2_a: Option<f64>,
    pub feeder: Option<CableChoice>,
    pub feeder_drop_pct: Option<f64>,
    pub branches: Vec<BranchSizing>,
    /// sum(mm2 x conductors x length): feeder 4, three-phase branch 3, single 2.
    pub copper_mm2_m: Option<f64>,
    pub connected_w: f64,
    pub demand_w: f64,
    /// demand / connected; `None` when nothing is connected.
    pub main_demand_factor: Option<f64>,
    /// Ambient below 10 C: the 10 C factor was used ([`AMBIENT_BELOW_10C`] in notes).
    pub ambient_below_10c: bool,
    pub notes: Vec<String>,
}

/// One branch for [`select_panel_cables`].
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct BranchCableSpec {
    pub category: KecLoadCategory,
    /// See [`CircuitSpec::feeds_lights`].
    pub feeds_lights: bool,
    pub ib_a: f64,
    pub voltage_v: f64,
    pub three_phase: bool,
    pub length_m: f64,
    /// From [`ampacity_candidates`], thinnest first. Empty = no cable carries the AT.
    pub candidates: Vec<CableChoice>,
}

/// Input of [`select_panel_cables`].
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct CableSelectSpec {
    pub supply: KecSupplyMode,
    pub phase_demand_a: [f64; 3],
    pub feeder_length_m: f64,
    pub incomer_length_m: f64,
    pub incomer_drop_pct: f64,
    /// From [`ampacity_candidates`] for the main AT, thinnest first.
    pub feeder_candidates: Vec<CableChoice>,
    pub branches: Vec<BranchCableSpec>,
}

/// Result of [`select_panel_cables`]: indices into the candidate lists.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct CableSelection {
    /// Every branch within its limit with the chosen cables.
    pub ok: bool,
    pub feeder: Option<usize>,
    pub feeder_drop_pct: Option<f64>,
    /// Chosen candidate per branch (`None` when the branch has no candidate).
    pub branches: Vec<Option<usize>>,
    pub copper_mm2_m: Option<f64>,
}

fn conductors(three_phase: bool) -> f64 {
    if three_phase {
        3.0
    } else {
        2.0
    }
}

/// Rule E4. Every feeder candidate is tried, thinnest first. For a feeder, each
/// branch takes the thinnest cable with (incomer % + feeder % + branch %) within
/// its limit for the total length; a feeder where any branch has none is dropped.
/// Of the rest the least copper wins (feeder 4 conductors, three-phase branch 3,
/// single-phase 2); equal copper keeps the thinner feeder.
///
/// No passing feeder: the feeder with the smallest worst ratio (total % / limit,
/// every branch on its thickest cable) is kept, each branch then on the thinnest
/// cable within that ratio; equal ratio: less copper, then thinner feeder. `ok` is
/// false. A branch without candidates is left out of the ratio and makes `ok` false.
pub fn select_panel_cables(spec: &CableSelectSpec) -> CableSelection {
    let n = spec.branches.len();
    let lims: Vec<f64> = spec
        .branches
        .iter()
        .map(|b| circuit_drop_limit_pct(spec.supply, uses_lighting_limit(b.category, b.feeds_lights), spec.incomer_length_m + spec.feeder_length_m + b.length_m))
        .collect();
    let bdrop = |b: &BranchCableSpec, c: &CableChoice| branch_drop_pct(b.ib_a, b.length_m, c.total_mm2(), b.voltage_v, b.three_phase);
    let copper = |f: &CableChoice, picks: &[Option<usize>]| {
        let mut cu = 4.0 * f.total_mm2() * spec.feeder_length_m;
        for (b, p) in spec.branches.iter().zip(picks) {
            if let Some(i) = p {
                cu += conductors(b.three_phase) * b.candidates[*i].total_mm2() * b.length_m;
            }
        }
        cu
    };
    let fdrop = |f: &CableChoice| spec.incomer_drop_pct + feeder_drop_pct(spec.phase_demand_a, spec.feeder_length_m, f.total_mm2());
    let missing = spec.branches.iter().any(|b| b.candidates.is_empty());

    if spec.feeder_candidates.is_empty() {
        // No feeder carries the main AT: branches on their thinnest cable, drops
        // without the feeder share.
        let picks: Vec<Option<usize>> = spec.branches.iter().map(|b| if b.candidates.is_empty() { None } else { Some(0) }).collect();
        return CableSelection { ok: false, feeder: None, feeder_drop_pct: None, branches: picks, copper_mm2_m: None };
    }

    // 1. Least copper among feeders where every branch passes.
    let mut best: Option<(f64, usize, Vec<Option<usize>>)> = None;
    if !missing {
        for (fi, f) in spec.feeder_candidates.iter().enumerate() {
            let fd = fdrop(f);
            let mut picks = Vec::with_capacity(n);
            for (b, lim) in spec.branches.iter().zip(&lims) {
                match b.candidates.iter().position(|c| fd + bdrop(b, c) <= lim + DROP_EPS) {
                    Some(i) => picks.push(Some(i)),
                    None => break,
                }
            }
            if picks.len() < n {
                continue;
            }
            let cu = copper(f, &picks);
            if best.as_ref().is_none_or(|(bcu, _, _)| cu < bcu - COPPER_EPS) {
                best = Some((cu, fi, picks));
            }
        }
    }
    if let Some((cu, fi, picks)) = best {
        return CableSelection {
            ok: true,
            feeder: Some(fi),
            feeder_drop_pct: Some(fdrop(&spec.feeder_candidates[fi])),
            branches: picks,
            copper_mm2_m: Some(cu),
        };
    }

    // 2. Nothing passes: smallest worst ratio.
    let mut best: Option<(f64, f64, usize, Vec<Option<usize>>)> = None;
    for (fi, f) in spec.feeder_candidates.iter().enumerate() {
        let fd = fdrop(f);
        let mut worst: f64 = 0.0;
        for (b, lim) in spec.branches.iter().zip(&lims) {
            if let Some(c) = b.candidates.last() {
                worst = worst.max((fd + bdrop(b, c)) / lim);
            }
        }
        let picks: Vec<Option<usize>> = spec
            .branches
            .iter()
            .zip(&lims)
            .map(|(b, lim)| b.candidates.iter().position(|c| (fd + bdrop(b, c)) / lim <= worst + DROP_EPS))
            .collect();
        let cu = copper(f, &picks);
        let better = match &best {
            None => true,
            Some((bw, bcu, _, _)) => worst < bw - DROP_EPS || ((worst - bw).abs() <= DROP_EPS && cu < bcu - COPPER_EPS),
        };
        if better {
            best = Some((worst, cu, fi, picks));
        }
    }
    let (_, cu, fi, picks) = best.expect("feeder candidates are not empty");
    CableSelection {
        ok: false,
        feeder: Some(fi),
        feeder_drop_pct: Some(fdrop(&spec.feeder_candidates[fi])),
        branches: picks,
        copper_mm2_m: Some(cu),
    }
}

/// Order of one combination for [`select_fewest_runs`]: cables to lay (runs, a
/// single cable counts 1), copper.
type ParallelKey = (u32, f64);

fn parallel_key_better(a: ParallelKey, b: ParallelKey) -> bool {
    a.0 < b.0 || (a.0 == b.0 && a.1 < b.1 - COPPER_EPS)
}

fn parallel_part(c: &CableChoice, copper: f64) -> ParallelKey {
    (c.runs as u32, copper)
}

/// W1d choice among every passing combination of the candidates (single cables and
/// parallel sets), coordinator rule replacing W1b's "least copper at the first
/// passing run count" and W1c's "fewest parallel circuits first":
/// 1. fewest cables to lay: the runs of the feeder and of every branch added up, a
///    single cable counting 1,
/// 2. least copper (feeder 4 conductors, three-phase branch 3, single-phase 2),
/// 3. still equal: the earlier feeder candidate, the earlier branch candidates.
/// Once the feeder is fixed the branches are independent, so each branch takes its
/// own best candidate in the same order (fewer runs, then copper) and the feeders are
/// compared on the sums. Exact, not a heuristic: the best sum in
/// this lexicographic order is the sum of the per-branch best. `ok` false (and no
/// feeder) when no combination passes.
fn select_fewest_runs(spec: &CableSelectSpec) -> CableSelection {
    let lims: Vec<f64> = spec
        .branches
        .iter()
        .map(|b| circuit_drop_limit_pct(spec.supply, uses_lighting_limit(b.category, b.feeds_lights), spec.incomer_length_m + spec.feeder_length_m + b.length_m))
        .collect();
    let mut best: Option<(ParallelKey, usize, Vec<Option<usize>>, f64)> = None;
    'feeders: for (fi, f) in spec.feeder_candidates.iter().enumerate() {
        let fd = spec.incomer_drop_pct + feeder_drop_pct(spec.phase_demand_a, spec.feeder_length_m, f.total_mm2());
        let mut key = parallel_part(f, 4.0 * f.total_mm2() * spec.feeder_length_m);
        let mut picks = Vec::with_capacity(spec.branches.len());
        for (b, lim) in spec.branches.iter().zip(&lims) {
            let mut bb: Option<(ParallelKey, usize)> = None;
            for (ci, c) in b.candidates.iter().enumerate() {
                if fd + branch_drop_pct(b.ib_a, b.length_m, c.total_mm2(), b.voltage_v, b.three_phase) > lim + DROP_EPS {
                    continue;
                }
                let k = parallel_part(c, conductors(b.three_phase) * c.total_mm2() * b.length_m);
                if bb.is_none_or(|(x, _)| parallel_key_better(k, x)) {
                    bb = Some((k, ci));
                }
            }
            let Some((k, ci)) = bb else {
                continue 'feeders;
            };
            key = (key.0 + k.0, key.1 + k.1);
            picks.push(Some(ci));
        }
        if best.as_ref().is_none_or(|(bk, ..)| parallel_key_better(key, *bk)) {
            best = Some((key, fi, picks, fd));
        }
    }
    match best {
        Some((key, fi, picks, fd)) => CableSelection { ok: true, feeder: Some(fi), feeder_drop_pct: Some(fd), branches: picks, copper_mm2_m: Some(key.1) },
        None => CableSelection { ok: false, feeder: None, feeder_drop_pct: None, branches: vec![None; spec.branches.len()], copper_mm2_m: None },
    }
}

fn circuit_current_a(c: &CircuitSpec) -> f64 {
    if c.three_phase {
        c.power_w / (3.0_f64.sqrt() * c.voltage_v * c.pf)
    } else {
        c.power_w / (c.voltage_v * c.pf)
    }
}

fn check_panel(spec: &PanelSpec) -> Result<(), SizingError> {
    check_non_negative("feeder_length_m", spec.feeder_length_m)?;
    check_non_negative("incomer_length_m", spec.incomer_length_m)?;
    check_non_negative("incomer_drop_pct", spec.incomer_drop_pct)?;
    if xlpe_kt(spec.ambient_c).is_none() {
        return Err(bad("ambient_c", "outside the Kt table (above 60 C or not a number)"));
    }
    for c in &spec.circuits {
        check_non_negative("circuit.power_w", c.power_w)?;
        check_positive("circuit.voltage_v", c.voltage_v)?;
        check_pf(c.pf)?;
        check_non_negative("circuit.demand_factor", c.demand_factor)?;
        if c.demand_factor > 1.0 {
            return Err(bad("circuit.demand_factor", "above 1"));
        }
        check_non_negative("circuit.length_m", c.length_m)?;
    }
    Ok(())
}

/// Rules E2 to E5 and E8 for one panel: currents, phase balance, breakers
/// (main AT >= max(largest phase, largest branch AT)), corrected ampacity and the
/// joint feeder/branch cable choice of [`select_panel_cables`].
///
/// Parallel cables for the drop (W1b review L1, order of W1d): only when the W1
/// candidates of [`ampacity_candidates`] give no passing combination, the choice is
/// made again with [`parallel_candidates`] (up to [`MAX_PARALLEL_RUNS`]) for the
/// feeder and every branch by [`select_fewest_runs`]. When nothing passes, the W1
/// single-cable result is kept and the failing branches say
/// [`BranchFail::DropOverLimit`] with the count tried.
pub fn size_panel(spec: &PanelSpec) -> Result<PanelSizing, SizingError> {
    check_panel(spec)?;
    let mut notes = Vec::new();
    let ambient_below_10c = spec.ambient_c < 10.0;
    if spec.circuits.is_empty() {
        notes.push(NO_LOAD.to_string());
        if ambient_below_10c {
            notes.push(AMBIENT_BELOW_10C.to_string());
        }
        return Ok(PanelSizing {
            ok: true,
            no_load: true,
            phase_demand_a: [0.0; 3],
            ib_a: 0.0,
            main_at: None,
            main_af: None,
            main_i2_a: None,
            feeder: None,
            feeder_drop_pct: None,
            branches: Vec::new(),
            copper_mm2_m: None,
            connected_w: 0.0,
            demand_w: 0.0,
            main_demand_factor: None,
            ambient_below_10c,
            notes,
        });
    }
    let ib: Vec<f64> = spec.circuits.iter().map(circuit_current_a).collect();
    let demand: Vec<f64> = spec.circuits.iter().zip(&ib).map(|(c, i)| i * c.demand_factor).collect();
    let ats: Vec<AtPick> = ib.iter().map(|&i| pick_at(i)).collect::<Result<_, _>>()?;
    let loads: Vec<(f64, bool)> = spec.circuits.iter().zip(&demand).map(|(c, d)| (*d, c.three_phase)).collect();
    let (tags, phases) = assign_phases(&loads, spec.phase_start);
    let ib_main = phases.iter().copied().fold(0.0, f64::max);
    let main_at = if ats.contains(&AtPick::OutOfRange) {
        AtPick::OutOfRange
    } else {
        let largest_branch = ats.iter().filter_map(|a| a.at()).max().unwrap_or(0) as f64;
        pick_at(ib_main.max(largest_branch))?
    };
    // max_runs None = the W1 candidates (ampacity_candidates) and the rule E4 choice
    let select_with = |max_runs: Option<u8>| -> Result<(CableSelectSpec, CableSelection), SizingError> {
        let cands = |at: u16, loaded: LoadedConductors, n: usize| match max_runs {
            None => ampacity_candidates(at, loaded, spec.ambient_c, n, spec.breaker_use),
            Some(r) => parallel_candidates(at, loaded, spec.ambient_c, n, spec.breaker_use, r),
        };
        let feeder_candidates = match main_at {
            AtPick::At(at) => cands(at, LoadedConductors::Three, spec.feeder_tray_cables_incl_self.max(1))?,
            AtPick::OutOfRange => Vec::new(),
        };
        let mut branch_specs = Vec::with_capacity(spec.circuits.len());
        for (k, c) in spec.circuits.iter().enumerate() {
            let candidates = match ats[k] {
                AtPick::At(at) => cands(at, LoadedConductors::for_circuit(c.three_phase), c.tray_circuits_incl_self)?,
                AtPick::OutOfRange => Vec::new(),
            };
            branch_specs.push(BranchCableSpec {
                category: c.category,
                feeds_lights: c.feeds_lights,
                ib_a: ib[k],
                voltage_v: c.voltage_v,
                three_phase: c.three_phase,
                length_m: c.length_m,
                candidates,
            });
        }
        let sel_spec = CableSelectSpec {
            supply: spec.supply,
            phase_demand_a: phases,
            feeder_length_m: spec.feeder_length_m,
            incomer_length_m: spec.incomer_length_m,
            incomer_drop_pct: spec.incomer_drop_pct,
            feeder_candidates,
            branches: branch_specs,
        };
        let sel = if max_runs.is_none() { select_panel_cables(&sel_spec) } else { select_fewest_runs(&sel_spec) };
        Ok((sel_spec, sel))
    };
    let (mut sel_spec, mut sel) = select_with(None)?;
    let mut max_runs_tried = sel_spec
        .feeder_candidates
        .iter()
        .chain(sel_spec.branches.iter().flat_map(|b| b.candidates.iter()))
        .map(|c| c.runs)
        .max()
        .unwrap_or(1);
    let parallel_can_help = !sel.ok && sel.feeder.is_some() && sel_spec.branches.iter().all(|b| !b.candidates.is_empty());
    if parallel_can_help {
        max_runs_tried = max_runs_tried.max(MAX_PARALLEL_RUNS);
        let (s2, r2) = select_with(Some(MAX_PARALLEL_RUNS))?;
        if r2.ok {
            sel_spec = s2;
            sel = r2;
        }
    }
    let feeder = sel.feeder.map(|i| sel_spec.feeder_candidates[i]);
    let mut branches = Vec::with_capacity(spec.circuits.len());
    let mut all_ok = sel.ok && feeder.is_some() && main_at != AtPick::OutOfRange;
    for (k, c) in spec.circuits.iter().enumerate() {
        let b = &sel_spec.branches[k];
        let total_length_m = spec.incomer_length_m + spec.feeder_length_m + c.length_m;
        let lighting = uses_lighting_limit(c.category, c.feeds_lights);
        let limit_pct = circuit_drop_limit_pct(spec.supply, lighting, total_length_m);
        let cable = sel.branches[k].map(|i| b.candidates[i]);
        let own = cable.map(|cb| branch_drop_pct(ib[k], c.length_m, cb.total_mm2(), c.voltage_v, c.three_phase));
        // feeder_drop_pct already holds the incomer share; no feeder -> no total
        let total = sel.feeder_drop_pct.zip(own).map(|(f, d)| f + d);
        let ok = total.is_some_and(|t| t <= limit_pct + DROP_EPS);
        all_ok &= ok;
        let fail = if ok {
            None
        } else if ats[k] == AtPick::OutOfRange {
            Some(BranchFail::BranchOutOfRange)
        } else if cable.is_none() {
            Some(BranchFail::NoCable)
        } else if feeder.is_none() {
            Some(BranchFail::FeederNotSelected)
        } else {
            Some(BranchFail::DropOverLimit { max_runs_tried })
        };
        let advisory_over_lv =
            spec.supply == KecSupplyMode::HighVoltageSubstation && own.is_some_and(|d| d > drop_base_pct(KecSupplyMode::LowVoltage, lighting) + DROP_EPS);
        branches.push(BranchSizing {
            name: c.name.clone(),
            category: c.category,
            phase: tags[k],
            ib_a: ib[k],
            demand_a: demand[k],
            at: ats[k],
            af: ats[k].at().and_then(breaker_af),
            i2_a: ats[k].at().map(|a| spec.breaker_use.i2_multiple() * a as f64),
            cable,
            branch_drop_pct: own,
            total_drop_pct: total,
            total_length_m,
            limit_pct,
            ok,
            advisory_over_lv,
            leakage: leakage_protection(c.category, c.three_phase),
            fail,
        });
    }
    if main_at == AtPick::OutOfRange || ats.contains(&AtPick::OutOfRange) {
        notes.push(OUT_OF_RANGE.to_string());
    }
    if !all_ok && feeder.is_some() && !sel.ok {
        notes.push(NO_PASSING_COMBINATION.to_string());
    }
    if branches.iter().any(|b| b.advisory_over_lv) {
        notes.push(ADVISORY_OVER_LV.to_string());
    }
    if branches.iter().any(|b| b.leakage == LeakageProtection::AlarmReview) {
        notes.push(LEAKAGE_ALARM_REVIEW.to_string());
    }
    if ambient_below_10c {
        notes.push(AMBIENT_BELOW_10C.to_string());
    }
    let connected_w: f64 = spec.circuits.iter().map(|c| c.power_w).sum();
    let demand_w: f64 = spec.circuits.iter().map(|c| c.power_w * c.demand_factor).sum();
    Ok(PanelSizing {
        ok: all_ok,
        no_load: false,
        phase_demand_a: phases,
        ib_a: ib_main,
        main_at: Some(main_at),
        main_af: main_at.at().and_then(breaker_af),
        main_i2_a: main_at.at().map(|a| spec.breaker_use.i2_multiple() * a as f64),
        feeder,
        feeder_drop_pct: sel.feeder_drop_pct,
        branches,
        copper_mm2_m: sel.copper_mm2_m,
        connected_w,
        demand_w,
        main_demand_factor: (connected_w > 0.0).then(|| demand_w / connected_w),
        ambient_below_10c,
        notes,
    })
}

/// Rule E10: MAIN row demand factor text, two decimals; blank when nothing is connected.
pub fn main_demand_factor_text(factor: Option<f64>) -> String {
    factor.map(|f| format!("{f:.2}")).unwrap_or_default()
}

/// Input of [`size_incomer`] (rule E7).
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct IncomerSpec {
    /// Phase demand currents of every panel (from [`size_panel`]).
    pub panel_phase_demand_a: Vec<[f64; 3]>,
    /// The incomer AT is at least this (largest panel main AT).
    pub min_at_a: f64,
    pub ambient_c: f64,
    /// Incomer length, `None` when the run record does not give it.
    pub length_m: Option<f64>,
    #[serde(default)]
    pub breaker_use: BreakerUse,
}

/// Incomer breaker and cable (rule E7). W1 only reports `OUT_OF_RANGE`; whether
/// that is a violation or an item to confirm is decided later (owner question 1).
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct IncomerSizing {
    /// Sum of the panels' phase currents, per phase.
    pub phase_demand_a: [f64; 3],
    pub ib_a: f64,
    pub at: AtPick,
    pub af: Option<u16>,
    pub cable: Option<CableChoice>,
    /// `None` when the length is not given ([`INCOMER_LENGTH_NOT_GIVEN`]) or no cable
    /// ([`INCOMER_CABLE_NOT_SELECTED`]); `drop_status` says which.
    pub drop_pct: Option<f64>,
    pub length_m: Option<f64>,
    pub drop_status: IncomerDrop,
    /// Ambient below 10 C: the 10 C factor was used ([`AMBIENT_BELOW_10C`] in notes).
    pub ambient_below_10c: bool,
    pub notes: Vec<String>,
}

pub fn size_incomer(spec: &IncomerSpec) -> Result<IncomerSizing, SizingError> {
    check_non_negative("min_at_a", spec.min_at_a)?;
    if xlpe_kt(spec.ambient_c).is_none() {
        return Err(bad("ambient_c", "outside the Kt table (above 60 C or not a number)"));
    }
    let length_m = match spec.length_m {
        Some(l) => Some(check_non_negative("length_m", l)?),
        None => None,
    };
    let mut phases = [0.0_f64; 3];
    for p in &spec.panel_phase_demand_a {
        for i in 0..3 {
            phases[i] += check_non_negative("panel_phase_demand_a", p[i])?;
        }
    }
    let ib_a = phases.iter().copied().fold(0.0, f64::max);
    let at = pick_at(ib_a.max(spec.min_at_a))?;
    let cable = match at {
        AtPick::At(a) => ampacity_candidates(a, LoadedConductors::Three, spec.ambient_c, 1, spec.breaker_use)?.first().copied(),
        AtPick::OutOfRange => None,
    };
    let mut notes = Vec::new();
    if at == AtPick::OutOfRange {
        notes.push(OUT_OF_RANGE.to_string());
    }
    if length_m.is_none() {
        notes.push(INCOMER_LENGTH_NOT_GIVEN.to_string());
    }
    if cable.is_none() {
        notes.push(INCOMER_CABLE_NOT_SELECTED.to_string());
    }
    let ambient_below_10c = spec.ambient_c < 10.0;
    if ambient_below_10c {
        notes.push(AMBIENT_BELOW_10C.to_string());
    }
    let (drop_pct, drop_status) = match (length_m, cable) {
        (Some(l), Some(c)) => (Some(feeder_drop_pct(phases, l, c.total_mm2())), IncomerDrop::Calculated),
        (None, Some(_)) => (None, IncomerDrop::LengthNotGiven),
        (Some(_), None) => (None, IncomerDrop::CableNotSelected),
        (None, None) => (None, IncomerDrop::LengthNotGivenAndCableNotSelected),
    };
    Ok(IncomerSizing { phase_demand_a: phases, ib_a, at, af: at.at().and_then(breaker_af), cable, drop_pct, length_m, drop_status, ambient_below_10c, notes })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::p2;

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
        // 2g 2.3: a virtual panel is named by its storey
        assert_eq!(report.panels[0].panel_tag, "LP-1층");
        assert_eq!(report.panels[1].panel_tag, "LP-2F-A");
        assert!(report.total_demand_kw > 0.0);

        let csv = export_kec_panel_schedule_csv(&report);
        // stage 5 O12: a person opens it in a spreadsheet, so it says it is UTF-8
        assert!(csv.starts_with('\u{feff}'));
        assert!(csv.contains("PanelTag,Level,CircuitNo,Category"));
        assert!(csv.contains("LP-1층"));
        assert!(csv.contains("LP-2F-A"));
    }

    #[test]
    fn schedule_marks_virtual_panels_and_assumed_values() {
        let mut proj = Project::blank();
        proj.add(0, Kind::Equip {
            p: p2(2000.0, 2000.0),
            w: 3000.0,
            d: 1500.0,
            h: 2000.0,
            rot: 0.0,
            et: EquipType::Chiller,
            name: "CH-1".into(),
        });
        proj.add(1, Kind::Panel { p: p2(500.0, 500.0), w: 800.0, d: 300.0, h: 1800.0, rot: 0.0, name: "EP-2".into() });
        proj.add(1, Kind::Light { p: p2(2000.0, 2000.0), w: 600.0, d: 600.0, z: 2700.0, rot: 0.0 });
        let report = evaluate_kec_panels(&proj, KecSupplyMode::LowVoltage);
        assert!(report.panels[0].virtual_panel, "level 1 has no Panel element");
        assert!(!report.panels[1].virtual_panel);
        assert!(report.assumptions.iter().any(|a| a.contains("LP-1층")), "{:?}", report.assumptions);
        assert!(report.assumptions.iter().any(|a| a.contains("short-circuit")));

        let csv = export_kec_panel_schedule_csv(&report);
        let header: Vec<&str> = csv.trim_start_matches('\u{feff}').lines().next().unwrap().split(',').collect();
        assert_eq!(header[0], "PanelTag");
        assert_eq!(&header[header.len() - 5..], &["PanelSource", "LoadSource", "LengthSource", "SC_Source", "PF_DF_V_Source"]);
        let check_col = header.iter().position(|h| *h == "KEC_Check").expect("KEC_Check column");
        let rows: Vec<Vec<&str>> = csv.lines().skip(1).map(|l| l.split(',').collect()).collect();
        assert!(rows.iter().all(|r| r.len() == header.len()));
        let chiller = rows.iter().find(|r| r[4] == "CH-1").unwrap();
        assert_eq!(chiller[0], "LP-1층");
        assert_eq!(chiller[5], "15000.0");
        // 4C W3: no tray, so |dx|+|dy| from the virtual panel (was ASSUMED_FIXED_25M)
        assert_eq!(&chiller[header.len() - 5..], &["VIRTUAL", LOAD_ASSUMED_EQUIP, LENGTH_MANHATTAN, SC_DEFAULT_BY_FRAME, PF_DF_V_ASSUMED]);
        let outlets = rows.iter().find(|r| r[0] == "EP-2" && r[4] == "Power Outlets").unwrap();
        assert_eq!(outlets[header.len() - 5], "MODEL");
        assert_eq!(outlets[header.len() - 4], LOAD_ASSUMED_OUTLET);
        let main = rows.iter().find(|r| r[0] == "LP-1층" && r[3] == "MAIN").unwrap();
        assert_eq!(main[header.len() - 4], LOAD_SUM_OF_BRANCHES);
        assert_eq!(main[header.len() - 2], SC_DEFAULT_BY_FRAME);
        // 4C W3 rule E6: no ROLE=MDB panel (was ESTIMATED_10M_PLUS_ELEV_PLUS_TRAY)
        assert_eq!(main[header.len() - 3], FEEDER_ASSUMED_10M, "feeder length is assumed, not from the model");
        let light = rows.iter().find(|r| r[0] == "EP-2" && r[3] == "LTG").expect("lighting row");
        assert_eq!(light[header.len() - 4], LOAD_ASSUMED_LIGHT);
        // 4C W3: no tray path (was ESTIMATED_FROM_TRAY_LENGTH)
        assert_eq!(light[header.len() - 3], LENGTH_MANHATTAN);
        assert_eq!(light[header.len() - 1], PF_DF_V_ASSUMED);
        for r in &rows {
            assert_ne!(r[header.len() - 4], "MODEL", "no load is read from the model: {r:?}");
            assert_ne!(r[header.len() - 3], "MODEL", "no length is read from the model: {r:?}");
        }
        // No bare OK/NG: every check cell says the values were assumed.
        for r in &rows {
            assert!(r[check_col] == "OK_ASSUMED" || r[check_col] == "NG_ASSUMED", "{r:?}");
        }
        let v = serde_json::to_value(&report).unwrap();
        let js = v.to_string();
        assert!(v.get("all_kec_ok").is_none() && !js.contains("\"all_kec_ok\""), "{js}");
        assert!(!js.contains("\"kec_ok\""), "breaker flag must say it is on assumed values");
        assert!(js.contains("\"kec_ok_on_assumed_values\""));
        assert!(!js.contains("\"protection_coord_ok\""), "coordination flag must say it is on assumed values");
        assert!(js.contains("\"protection_coord_ok_on_assumed_values\""));
        assert!(matches!(v["kec_status"].as_str(), Some("ok_on_assumed_values" | "ng_on_assumed_values")), "{}", v["kec_status"]);
        for word in ["Power factor", "Demand factor", "Voltage and phase"] {
            assert!(report.assumptions.iter().any(|a| a.contains(word)), "{word} missing: {:?}", report.assumptions);
        }
    }

    #[test]
    fn empty_model_is_not_applicable() {
        let report = evaluate_kec_panels(&Project::blank(), KecSupplyMode::LowVoltage);
        assert!(report.panels.is_empty());
        assert_eq!(report.kec_status, KecCheckStatus::NotApplicable);
        let v = serde_json::to_value(&report).unwrap();
        assert_eq!(v["kec_status"], "not_applicable");
        assert!(!v.to_string().contains("ok_on_assumed"));
    }

    /// 4C W3 (decision 2.12): one assumed outlet circuit per model panel. Before W3 it was
    /// once per floor on the lowest-ID panel (connected 2.440 kW, demand 1.228 kW).
    #[test]
    fn panel_outlet_is_once_per_panel_even_when_lowest_id_has_no_lights() {
        for first in [9999, 10000, 11000] {
            for lit in [0, 1] {
                let mut p = Project::blank();
                p.next_id = first;
                for (i, x) in [0., 6000.].into_iter().enumerate() {
                    p.add(0, Kind::Panel { p: p2(x, 0.), w: 400., d: 300., h: 1800., rot: 0., name: format!("P{i}") });
                    p.add(0, Kind::Tray { a: p2(x, 0.), b: p2(x, 3000.), w: 200., h: 100., z: 3200., sys: crate::model::TraySys::Power });
                }
                p.add(0, Kind::Light { p: p2(lit as f32 * 6000., 3000.), w: 600., d: 600., z: 2700., rot: 0. });
                for _ in 0..2 {
                    p.elements.reverse();
                    let rep = evaluate_kec_panels(&p, KecSupplyMode::LowVoltage);
                    assert_eq!(rep.panels.len(), 2);
                    assert!((rep.total_connected_kw - 4.840).abs() < 1e-5);
                    assert!((rep.total_demand_kw - 2.428).abs() < 1e-5);
                    for (i, panel) in rep.panels.iter().enumerate() {
                        assert_eq!(panel.panel_id, Some(first + 2 * i as u64));
                        assert!(!panel.virtual_panel);
                        let count = |cat| panel.branches.iter().filter(|b| b.category == cat).count();
                        assert_eq!(count(KecLoadCategory::PowerOutlet), 1);
                        assert_eq!(count(KecLoadCategory::Lighting), usize::from(i == lit));
                        let demand = 1200. + if i == lit { 28. } else { 0. };
                        assert!((panel.branches.iter().map(|b| b.demand_w).sum::<f32>() - demand).abs() < 1e-3);
                        assert_eq!(panel.feeder_length_m, 10.0);
                        for b in panel.branches.iter().filter(|b| b.category == KecLoadCategory::Lighting) {
                            // trace 3.0 m + panel vertical 3,150 - 1,800 + light vertical 3,150 - 2,700
                            assert!((b.length_m - 4.8).abs() < 1e-4, "{}", b.length_m);
                            assert_eq!(b.length_basis, LENGTH_TRAY_TRACED);
                        }
                    }
                    let csv = export_kec_panel_schedule_csv(&rep);
                    assert_eq!(csv.matches(",PWR,").count(), 2);
                    assert_eq!(csv.matches(",LTG,").count(), 1);
                    assert_eq!(csv.matches(",MAIN,").count(), 2);
                    assert_eq!(csv.matches(",MODEL,").count(), 5);
                }
            }
        }
    }

    /// 4C W3 rule E1: a load no tray links goes to the nearest panel; with a bridge tray
    /// the trace decides. Before W3 both cases fell back to one panel ("not scheduled").
    #[test]
    fn panel_ambiguous_or_unattached_loads_are_counted_once_and_disclosed() {
        let mut p = Project::blank();
        p.next_id = 10000;
        for x in [0., 6000.] {
            p.add(0, Kind::Panel { p: p2(x, 0.), w: 400., d: 300., h: 1800., rot: 0., name: format!("P{x}") });
            p.add(0, Kind::Tray { a: p2(x, 0.), b: p2(x, 3000.), w: 200., h: 100., z: 3200., sys: crate::model::TraySys::Power });
        }
        let light = p.add(0, Kind::Light { p: p2(12000., 3000.), w: 600., d: 600., z: 2700., rot: 0. });
        for bridge in [false, true] {
            if bridge {
                if let Kind::Light { p: at, .. } = &mut p.get_mut(light).unwrap().kind { at.x = 6000.; }
                p.add(0, Kind::Tray { a: p2(0., 1500.), b: p2(6000., 1500.), w: 200., h: 100., z: 3200., sys: crate::model::TraySys::Power });
            }
            for _ in 0..2 {
                p.elements.reverse();
                let rep = evaluate_kec_panels(&p, KecSupplyMode::LowVoltage);
                assert_eq!(rep.panels.len(), 2);
                assert!(rep.assumptions.iter().all(|s| !s.contains("not scheduled") && !s.contains("first panel")));
                let lit: Vec<&str> = rep.panels.iter().filter(|x| x.branches.iter().any(|b| b.category == KecLoadCategory::Lighting)).map(|x| x.panel_tag.as_str()).collect();
                assert_eq!(lit, vec!["P6000"]);
                let basis = &rep.panels[1].branches[0].length_basis;
                assert_eq!(basis, if bridge { LENGTH_TRAY_TRACED } else { LENGTH_MANHATTAN });
                assert!((rep.total_demand_kw - 2.428).abs() < 1e-5);
            }
        }
    }

    /// 4C W3: each panel keeps its own loads, with or without a bridge tray (before W3 the
    /// bridge made the floor one schedule, feeder 13 m). Feeders are 10 m + elevation
    /// (no ROLE=MDB; before W3 10 + elevation + 0.25 x tray length = 10.75 m).
    #[test]
    fn panel_split_requires_a_unique_connected_tray_for_each_load() {
        let mut p = Project::blank();
        let mut sources = Vec::new();
        for x in [0., 6000.] {
            sources.push(Some(p.add(0, Kind::Panel { p: p2(x, 0.), w: 400., d: 300., h: 1800., rot: 0., name: format!("P{x}") })));
            p.add(0, Kind::Tray { a: p2(x, 0.), b: p2(x, 3000.), w: 200., h: 100., z: 3200., sys: crate::model::TraySys::Power });
            p.add(0, Kind::Light { p: p2(x, 3000.), w: 600., d: 600., z: 2700., rot: 0. });
        }
        for bridge in [false, true] {
            if bridge {
                p.add(0, Kind::Tray { a: p2(0., 1500.), b: p2(6000., 1500.), w: 200., h: 100., z: 3200., sys: crate::model::TraySys::Power });
            }
            for _ in 0..2 {
                p.elements.reverse();
                let report = evaluate_kec_panels(&p, KecSupplyMode::LowVoltage);
                assert_eq!(report.panels.iter().map(|s| s.panel_id).collect::<Vec<_>>(), sources);
                assert_eq!(report.panels[0].branches.len(), 2);
                assert_eq!(report.panels[1].branches.len(), 2);
                assert!((report.total_connected_kw - 4.88).abs() < 1e-5);
                for s in &report.panels {
                    assert_eq!(s.feeder_length_m, 10.);
                    assert!((s.branches[0].length_m - 4.8).abs() < 1e-4);
                }
            }
        }
    }

    /// 4C W3: every panel of a level is scheduled (before W3 only EP-1, LP-1 "not
    /// scheduled"); the light with no tray goes to the nearer by |dx|+|dy| (LP-1).
    #[test]
    fn extra_panels_on_a_level_are_scheduled() {
        let mut proj = Project::blank();
        proj.add(0, Kind::Panel { p: p2(500.0, 500.0), w: 800.0, d: 300.0, h: 1800.0, rot: 0.0, name: "EP-1".into() });
        proj.add(0, Kind::Panel { p: p2(900.0, 500.0), w: 800.0, d: 300.0, h: 1800.0, rot: 0.0, name: "LP-1".into() });
        proj.add(0, Kind::Light { p: p2(2000.0, 2000.0), w: 600.0, d: 600.0, z: 2700.0, rot: 0.0 });
        let report = evaluate_kec_panels(&proj, KecSupplyMode::LowVoltage);
        assert_eq!(report.panels.len(), 2);
        assert!(report.assumptions.iter().all(|a| !a.contains("not scheduled")), "{:?}", report.assumptions);
        let lit: Vec<&str> = report.panels.iter().filter(|x| x.branches.iter().any(|b| b.category == KecLoadCategory::Lighting)).map(|x| x.panel_tag.as_str()).collect();
        assert_eq!(lit, vec!["LP-1"]);
    }
}

/// 4C W1 tests. Expected values come from p-s4-elec-tests.txt (hand_calc) and
/// p-s4-elec-values.txt, not from this implementation. Where the corrected rules
/// give a different value than the document, the comment says why
/// (pb-4c-prep plan.ko.md 1.3 and 2.1).
#[cfg(test)]
mod w1_tests {
    use super::*;

    const LTG: KecLoadCategory = KecLoadCategory::Lighting;
    const PWR: KecLoadCategory = KecLoadCategory::PowerOutlet;
    const HVAC: KecLoadCategory = KecLoadCategory::HvacMotor;
    const FIRE: KecLoadCategory = KecLoadCategory::FireEmergency;
    const LV: KecSupplyMode = KecSupplyMode::LowVoltage;
    const HV: KecSupplyMode = KecSupplyMode::HighVoltageSubstation;

    fn near(got: f64, want: f64, tol: f64, what: &str) {
        assert!((got - want).abs() <= tol, "{what}: got {got}, want {want} +- {tol}");
    }

    fn circuit(name: &str, category: KecLoadCategory, power_w: f64, three_phase: bool, pf: f64, length_m: f64, group: usize) -> CircuitSpec {
        CircuitSpec {
            name: name.to_string(),
            category,
            power_w,
            voltage_v: if three_phase { 380.0 } else { 220.0 },
            pf,
            three_phase,
            // decision 2.12 defaults (가정): 0.70 / 0.50 / 0.80, fire 1.00
            demand_factor: match category {
                KecLoadCategory::Lighting => 0.70,
                KecLoadCategory::PowerOutlet => 0.50,
                KecLoadCategory::HvacMotor => 0.80,
                KecLoadCategory::FireEmergency => 1.00,
            },
            length_m,
            tray_circuits_incl_self: group,
            feeds_lights: false,
        }
    }

    /// Lights 40 W with the farthest at `far_m`, the rest 0.5 m closer each, as the
    /// research inputs give only the farthest light.
    fn lights(count: usize, far_m: f64) -> Vec<LightLoad> {
        (0..count).map(|i| LightLoad { id: 1000 + i as u64, distance_m: far_m - 0.5 * i as f64, watts: 40.0 }).collect()
    }

    /// Research panel: lights (circuit length = far + 1.8 + 0.8), one 2,400 W outlet
    /// at 22 m, optional AHU 5.5 kW. Kg counts the non-outlet circuits (default of
    /// questions.ko.md); the outlet runs alone.
    fn research_panel(n_lights: usize, far_light_m: f64, ahu_len_m: Option<f64>, feeder_m: f64) -> (PanelSpec, Vec<LightingCircuit>) {
        let groups = split_lighting(&lights(n_lights, far_light_m), 220.0, 0.95).unwrap();
        let on_tray = groups.len() + usize::from(ahu_len_m.is_some());
        let mut circuits: Vec<CircuitSpec> = groups
            .iter()
            .enumerate()
            .map(|(i, g)| circuit(&format!("LTG{}", i + 1), LTG, g.watts, false, 0.95, g.far_distance_m + 1.8 + 0.8, on_tray))
            .collect();
        circuits.push(circuit("PWR", PWR, 2400.0, false, 0.90, 22.0, 1));
        if let Some(l) = ahu_len_m {
            circuits.push(circuit("AHU", HVAC, 5500.0, true, 0.85, l, on_tray));
        }
        let spec = PanelSpec {
            supply: LV,
            feeder_length_m: feeder_m,
            incomer_length_m: 0.0,
            incomer_drop_pct: 0.0,
            ambient_c: 40.0,
            breaker_use: BreakerUse::Industrial,
            phase_start: 0,
            feeder_tray_cables_incl_self: 1,
            circuits,
        };
        (spec, groups)
    }

    fn branch<'a>(p: &'a PanelSizing, name: &str) -> &'a BranchSizing {
        p.branches.iter().find(|b| b.name == name).unwrap_or_else(|| panic!("no branch {name}"))
    }

    fn counts(groups: &[LightingCircuit]) -> Vec<usize> {
        groups.iter().map(|g| g.light_ids.len()).collect()
    }

    // ---- research tests 2, 3, 5, 6 with their original inputs ----

    #[test]
    fn t02_ep101_original_inputs() {
        let (spec, groups) = research_panel(25, 25.31, Some(13.03 + 1.8 + 2.0), 10.0);
        assert_eq!(counts(&groups), vec![9, 8, 8]);
        let p = size_panel(&spec).unwrap();
        near(p.phase_demand_a[0], 13.926, 0.002, "L1");
        near(p.phase_demand_a[1], 9.071, 0.002, "L2");
        near(p.phase_demand_a[2], 10.009, 0.002, "L3");
        // The document says main 20AT: that is the old table whose smallest rating
        // was 20. With the rule E5 list (15AT first) max(13.93 A, largest branch
        // 15AT) gives 15AT.
        assert_eq!(p.main_at, Some(AtPick::At(15)));
        assert_eq!(p.feeder.unwrap().mm2, 2.5);
        near(p.feeder_drop_pct.unwrap(), 0.593, 0.001, "feeder %");
        near(branch(&p, "LTG1").total_drop_pct.unwrap(), 0.904, 0.001, "lighting total");
        near(branch(&p, "PWR").total_drop_pct.unwrap(), 2.319, 0.001, "outlet total");
        near(branch(&p, "AHU").total_drop_pct.unwrap(), 1.129, 0.001, "AHU total");
        assert!(p.ok);
        assert_eq!(branch(&p, "PWR").phase, PhaseTag::L1);
        assert_eq!(branch(&p, "LTG1").phase, PhaseTag::L2);
        assert_eq!(branch(&p, "LTG2").phase, PhaseTag::L3);
        assert_eq!(branch(&p, "LTG3").phase, PhaseTag::L3);
        assert_eq!(branch(&p, "AHU").phase, PhaseTag::ThreePhase);
    }

    #[test]
    fn t03_ep102_original_inputs() {
        let (spec, groups) = research_panel(11, 18.52, Some(13.17 + 1.8 + 2.0), 10.0);
        assert_eq!(counts(&groups), vec![6, 5]);
        let p = size_panel(&spec).unwrap();
        near(p.phase_demand_a[0], 13.926, 0.002, "L1");
        near(p.phase_demand_a[1], 8.669, 0.002, "L2");
        near(p.phase_demand_a[2], 8.535, 0.002, "L3");
        near(p.feeder_drop_pct.unwrap(), 0.623, 0.001, "feeder %");
        near(branch(&p, "LTG1").total_drop_pct.unwrap(), 0.780, 0.001, "lighting total");
        near(branch(&p, "PWR").total_drop_pct.unwrap(), 2.349, 0.001, "outlet total");
        near(branch(&p, "AHU").total_drop_pct.unwrap(), 1.164, 0.001, "AHU total");
        assert!(p.ok);
    }

    #[test]
    fn t05_top_floor_original_inputs() {
        let (spec, groups) = research_panel(21, 27.62, Some(11.93 + 1.8 + 2.0), 64.6);
        assert_eq!(counts(&groups), vec![7, 7, 7]);
        let p = size_panel(&spec).unwrap();
        near(p.phase_demand_a[1], 9.741, 0.002, "L2");
        near(p.phase_demand_a[2], 8.803, 0.002, "L3");
        // 2.5 mm2 gives 3.88 % on the feeder alone: 4 mm2.
        assert_eq!(p.feeder.unwrap().mm2, 4.0);
        near(p.feeder_drop_pct.unwrap(), 2.428, 0.001, "feeder %");
        near(branch(&p, "LTG1").total_drop_pct.unwrap(), 2.690, 0.001, "lighting total");
        // total length 64.6 + 30.22 = 94.8 m < 100: no allowance
        near(branch(&p, "LTG1").limit_pct, 3.0, 1e-9, "limit");
        assert!(p.ok);
    }

    #[test]
    fn t06_ep105_original_inputs() {
        let (spec, groups) = research_panel(34, 43.79, Some(20.0), 10.0);
        assert_eq!(counts(&groups), vec![9, 9, 8, 8]);
        let p = size_panel(&spec).unwrap();
        near(p.phase_demand_a[1], 10.143, 0.002, "L2");
        near(p.phase_demand_a[2], 10.143, 0.002, "L3");
        near(p.feeder_drop_pct.unwrap(), 0.573, 0.001, "feeder %");
        near(branch(&p, "LTG1").total_drop_pct.unwrap(), 1.090, 0.001, "lighting total");
    }

    // ---- research test 7: joint feeder and branch choice ----

    #[test]
    fn t07_feeder_and_branch_chosen_together() {
        let fc = ampacity_candidates(20, LoadedConductors::Three, 40.0, 1, BreakerUse::Industrial).unwrap();
        let bc = ampacity_candidates(15, LoadedConductors::Two, 40.0, 1, BreakerUse::Industrial).unwrap();
        assert_eq!(fc[0].mm2, 2.5);
        let spec = CableSelectSpec {
            supply: LV,
            phase_demand_a: [19.68; 3],
            feeder_length_m: 48.09,
            incomer_length_m: 0.0,
            incomer_drop_pct: 0.0,
            feeder_candidates: fc.clone(),
            branches: vec![BranchCableSpec { category: LTG, feeds_lights: false, ib_a: 6.89, voltage_v: 220.0, three_phase: false, length_m: 40.85, candidates: bc.clone() }],
        };
        let s = select_panel_cables(&spec);
        assert!(s.ok);
        assert_eq!(fc[s.feeder.unwrap()].mm2, 4.0);
        assert_eq!(bc[s.branches[0].unwrap()].mm2, 6.0);
        // The document's 2.68 % used 30.8/380 for the balanced feeder; rule E3's
        // 17.8/220 gives 1.914 + 0.759 = 2.673 %. Same choice.
        let total = s.feeder_drop_pct.unwrap() + branch_drop_pct(6.89, 40.85, 6.0, 220.0, false);
        near(total, 2.673, 0.001, "total %");
        near(s.copper_mm2_m.unwrap(), 1259.6, 0.1, "copper");
    }

    #[test]
    fn cable_choice_limit_uses_total_length() {
        // No feeder current (feeder drop 0), feeder 80 m + branch 40 m = 120 m ->
        // lighting limit 3.10 %. 11.78 A on 2.5 mm2: 35.6 x 40 x 11.78 / 2500 / 220 =
        // 3.050 %: passes 3.10 but not 3.00, so 2.5 mm2 only with the whole length.
        let spec = CableSelectSpec {
            supply: LV,
            phase_demand_a: [0.0; 3],
            feeder_length_m: 80.0,
            incomer_length_m: 0.0,
            incomer_drop_pct: 0.0,
            feeder_candidates: ampacity_candidates(15, LoadedConductors::Three, 40.0, 1, BreakerUse::Industrial).unwrap(),
            branches: vec![BranchCableSpec {
                category: LTG,
                feeds_lights: false,
                ib_a: 11.78,
                voltage_v: 220.0,
                three_phase: false,
                length_m: 40.0,
                candidates: ampacity_candidates(15, LoadedConductors::Two, 40.0, 1, BreakerUse::Industrial).unwrap(),
            }],
        };
        let s = select_panel_cables(&spec);
        assert!(s.ok);
        near(branch_drop_pct(11.78, 40.0, 2.5, 220.0, false), 3.050, 0.001, "drop");
        assert_eq!(spec.branches[0].candidates[s.branches[0].unwrap()].mm2, 2.5);
    }

    // ---- research test 8: main breaker >= largest branch ----

    #[test]
    fn t08_main_breaker_not_below_largest_branch() {
        let spec = PanelSpec {
            supply: LV,
            feeder_length_m: 10.0,
            incomer_length_m: 0.0,
            incomer_drop_pct: 0.0,
            ambient_c: 40.0,
            breaker_use: BreakerUse::Industrial,
            phase_start: 0,
            feeder_tray_cables_incl_self: 1,
            circuits: vec![circuit("CH", HVAC, 15_000.0, true, 0.85, 25.0, 1), circuit("PWR", PWR, 2400.0, false, 0.90, 22.0, 1)],
        };
        let p = size_panel(&spec).unwrap();
        near(branch(&p, "CH").ib_a, 26.81, 0.005, "chiller current");
        assert_eq!(branch(&p, "CH").at, AtPick::At(30));
        near(p.phase_demand_a[0], 27.51, 0.005, "L1");
        assert_eq!(p.main_at, Some(AtPick::At(30)));
        assert_eq!(main_demand_factor_text(p.main_demand_factor), "0.76");
        // 2.5 mm2 three-core at 40 C carries 32 x 0.91 = 29.1 A < 30AT.
        assert_eq!(branch(&p, "CH").cable.unwrap().mm2, 4.0);
    }

    #[test]
    fn main_at_follows_largest_branch_when_phase_current_is_lower() {
        // In test 8 both rules give 30AT, so this case separates them: one 3,500 W
        // outlet, 3500/198 = 17.68 A -> 20AT; demand 8.84 A alone would give 15AT.
        let mut spec = research_panel(1, 5.0, None, 10.0).0;
        spec.circuits = vec![circuit("PWR", PWR, 3500.0, false, 0.90, 10.0, 1)];
        let p = size_panel(&spec).unwrap();
        near(p.ib_a, 8.838, 0.001, "phase current");
        assert_eq!(p.branches[0].at, AtPick::At(20));
        assert_eq!(p.main_at, Some(AtPick::At(20)));
    }

    // ---- research test 9: 200 lights ----

    #[test]
    fn t09_two_hundred_lights_split_and_balanced() {
        let groups = split_lighting(&lights(200, 120.0), 220.0, 0.95).unwrap();
        assert_eq!(groups.len(), 20);
        assert!(groups.iter().all(|g| g.light_ids.len() == 10));
        let mut loads: Vec<(f64, bool)> = groups.iter().map(|g| (g.watts / (220.0 * 0.95) * 0.70, false)).collect();
        near(groups[0].watts / (220.0 * 0.95), 1.914, 0.001, "circuit current");
        loads.insert(0, (2400.0 / (220.0 * 0.90) * 0.50, false));
        let (tags, ph) = assign_phases(&loads, 0);
        near(ph[0], 11.42, 0.005, "L1");
        near(ph[1], 10.72, 0.005, "L2");
        near(ph[2], 10.72, 0.005, "L3");
        assert_eq!(tags[0], PhaseTag::L1);
        assert_eq!(tags.iter().filter(|t| **t == PhaseTag::L1).count(), 5);
    }

    // ---- research test 10: allowance on the whole length ----

    #[test]
    fn t10_allowance_uses_total_length() {
        near(drop_limit_pct(LV, LTG, 80.0 + 40.0), 3.10, 1e-9, "120 m");
        near(drop_limit_pct(LV, LTG, 200.0), 3.50, 1e-9, "200 m");
        near(drop_limit_pct(LV, LTG, 260.0), 3.50, 1e-9, "260 m capped");
        near(drop_limit_pct(LV, PWR, 50.0), 5.0, 1e-9, "other");
        near(drop_limit_pct(HV, LTG, 50.0), 6.0, 1e-9, "hv lighting");
        near(drop_limit_pct(HV, HVAC, 50.0), 8.0, 1e-9, "hv other");
        // In size_panel the branch limit is taken on incomer + feeder + branch.
        let spec = PanelSpec {
            supply: LV,
            feeder_length_m: 80.0,
            incomer_length_m: 0.0,
            incomer_drop_pct: 0.0,
            ambient_c: 40.0,
            breaker_use: BreakerUse::Industrial,
            phase_start: 0,
            feeder_tray_cables_incl_self: 1,
            circuits: vec![circuit("LTG1", LTG, 400.0, false, 0.95, 40.0, 1)],
        };
        near(branch(&size_panel(&spec).unwrap(), "LTG1").limit_pct, 3.10, 1e-9, "panel limit");
    }

    // ---- research test 11: ampacity corrections ----

    #[test]
    fn t11_ampacity_with_ambient_and_grouping() {
        let iz = 32.0 * xlpe_kt(40.0).unwrap() * tray_kg(8);
        near(iz, 20.97, 0.005, "Iz");
        assert!(coordination_ok(20.0, 20, iz, BreakerUse::Industrial));
        near(BreakerUse::Industrial.i2_multiple() * 20.0, 26.0, 1e-9, "I2");
        assert!(26.0 <= 1.45 * iz);
        let c = ampacity_candidates(20, LoadedConductors::Three, 40.0, 8, BreakerUse::Industrial).unwrap();
        assert_eq!(c[0].mm2, 2.5);
        near(c[0].iz_a, 20.97, 0.005, "candidate Iz");
    }

    // ---- research tests 12 and 13: incomer ----

    fn incomer_for_kw(kw: f64, ambient_c: f64) -> IncomerSizing {
        let i = kw * 1000.0 / (3.0_f64.sqrt() * 380.0 * 0.85);
        size_incomer(&IncomerSpec { panel_phase_demand_a: vec![[i; 3]], min_at_a: 0.0, ambient_c, length_m: None, breaker_use: BreakerUse::Industrial }).unwrap()
    }

    #[test]
    fn t12_incomer_above_225at() {
        let s = incomer_for_kw(200.0, 30.0);
        near(s.ib_a, 357.5, 0.05, "Ib");
        assert_eq!(s.at, AtPick::At(400));
        // 150 mm2 399 A < 400 fails; 185 mm2 456 A
        assert_eq!(s.cable.unwrap().mm2, 185.0);
        assert_eq!(s.cable.unwrap().runs, 1);
        let s40 = incomer_for_kw(200.0, 40.0);
        assert_eq!(s40.cable.unwrap().mm2, 185.0);
        near(s40.cable.unwrap().iz_a, 415.0, 0.5, "185 mm2 at 40 C");
        // no length: no made-up drop
        assert_eq!(s.drop_pct, None);
        assert!(s.notes.iter().any(|n| n == INCOMER_LENGTH_NOT_GIVEN));
    }

    #[test]
    fn t13_incomer_out_of_range() {
        let s = incomer_for_kw(500.0, 30.0);
        near(s.ib_a, 893.7, 0.05, "Ib");
        assert_eq!(s.at, AtPick::OutOfRange);
        assert_eq!(s.at.text(), "OUT_OF_RANGE");
        assert_eq!(s.cable, None);
        assert!(s.notes.iter().any(|n| n == OUT_OF_RANGE));
    }

    #[test]
    fn incomer_sums_phases_and_takes_drop_when_length_given() {
        let s = size_incomer(&IncomerSpec {
            panel_phase_demand_a: vec![[10.0, 5.0, 5.0], [5.0, 10.0, 5.0]],
            min_at_a: 30.0,
            ambient_c: 40.0,
            length_m: Some(20.0),
            breaker_use: BreakerUse::Industrial,
        })
        .unwrap();
        assert_eq!(s.phase_demand_a, [15.0, 15.0, 10.0]);
        // max(15 A, largest panel 30AT) -> 30AT; 2.5 mm2 29.1 A < 30 -> 4 mm2
        assert_eq!(s.at, AtPick::At(30));
        assert_eq!(s.cable.unwrap().mm2, 4.0);
        // 17.8 x 20 / 4000 x (2 x 15 - 25/2) = 1.5575 V -> 0.708 %
        near(s.drop_pct.unwrap(), 0.708, 0.001, "incomer %");
    }

    // ---- research test 15: short circuit ----

    #[test]
    fn t15_short_circuit_current() {
        let isc = transformer_isc_a(Some(500.0), Some(5.0), 380.0).unwrap().unwrap();
        near(isc, 15193.0, 1.0, "Isc");
        assert_eq!(transformer_isc_a(None, Some(5.0), 380.0).unwrap(), None);
        assert_eq!(transformer_isc_a(Some(500.0), None, 380.0).unwrap(), None);
        assert_eq!(short_circuit_check(25.0, None), ShortCircuitCheck::NotCalculated);
        assert!(matches!(short_circuit_check(18.0, Some(isc)), ShortCircuitCheck::Ok { .. }));
        assert!(matches!(short_circuit_check(10.0, Some(isc)), ShortCircuitCheck::Ng { .. }));
        assert!(transformer_isc_a(Some(f64::NAN), Some(5.0), 380.0).is_err());
        assert!(transformer_isc_a(Some(500.0), Some(0.0), 380.0).is_err());
    }

    // ---- research test 19: leakage protection does not depend on AT ----

    #[test]
    fn t19_leakage_protection_by_category_only() {
        let spec = PanelSpec {
            supply: LV,
            feeder_length_m: 5.0,
            incomer_length_m: 0.0,
            incomer_drop_pct: 0.0,
            ambient_c: 40.0,
            breaker_use: BreakerUse::Industrial,
            phase_start: 0,
            feeder_tray_cables_incl_self: 1,
            circuits: vec![
                // 11 kW / 209 = 52.6 A -> 60AT single-phase lighting
                circuit("LTG60", LTG, 11_000.0, false, 0.95, 10.0, 1),
                // 7.5 kW / 198 = 37.9 A -> 40AT outlet
                circuit("PWR40", PWR, 7_500.0, false, 0.90, 10.0, 1),
                circuit("FP-1", FIRE, 7_500.0, true, 0.85, 10.0, 1),
                circuit("AHU", HVAC, 5_500.0, true, 0.85, 10.0, 1),
            ],
        };
        let p = size_panel(&spec).unwrap();
        assert_eq!(branch(&p, "LTG60").at, AtPick::At(60));
        assert_eq!(branch(&p, "LTG60").leakage, LeakageProtection::Elcb30mA);
        assert_eq!(branch(&p, "PWR40").at, AtPick::At(40));
        assert_eq!(branch(&p, "PWR40").leakage, LeakageProtection::Elcb30mA);
        assert_eq!(branch(&p, "PWR40").leakage.sensitivity_ma(), Some(30));
        assert_eq!(branch(&p, "FP-1").leakage, LeakageProtection::AlarmReview);
        assert_eq!(branch(&p, "FP-1").leakage.note(), Some("누전경보 대체 검토"));
        assert_eq!(branch(&p, "AHU").leakage, LeakageProtection::Mccb);
        assert!(p.notes.iter().any(|n| n == LEAKAGE_ALARM_REVIEW));
        // single-phase equipment is an ELCB too; three-phase outlet still ELCB
        assert_eq!(leakage_protection(HVAC, false), LeakageProtection::Elcb30mA);
        assert_eq!(leakage_protection(PWR, true), LeakageProtection::Elcb30mA);
        assert_eq!(leakage_protection(FIRE, false), LeakageProtection::AlarmReview);
    }

    // ---- phase rotation per panel ----

    #[test]
    fn phase_start_rotates_per_panel() {
        let outlet = [(6.061, false)];
        let rotated: Vec<[f64; 3]> = (0..3).map(|k| assign_phases(&outlet, k).1).collect();
        let same: Vec<[f64; 3]> = (0..3).map(|_| assign_phases(&outlet, 0).1).collect();
        let sum = |v: &[[f64; 3]]| [0, 1, 2].map(|i| v.iter().map(|p| p[i]).sum::<f64>());
        let r = sum(&rotated);
        near(r[0], 6.061, 1e-9, "L1");
        near(r[1], 6.061, 1e-9, "L2");
        near(r[2], 6.061, 1e-9, "L3");
        // without rotation every outlet lands on L1 (the flaw rule E7 would show)
        assert_eq!(sum(&same), [3.0 * 6.061, 0.0, 0.0]);
        assert_eq!(assign_phases(&outlet, 1).0, vec![PhaseTag::L2]);
        assert_eq!(assign_phases(&outlet, 2).0, vec![PhaseTag::L3]);
        assert_eq!(assign_phases(&outlet, 4).0, vec![PhaseTag::L2]);
        // the incomer sees equal phases
        let s = size_incomer(&IncomerSpec { panel_phase_demand_a: rotated, min_at_a: 15.0, ambient_c: 40.0, length_m: None, breaker_use: BreakerUse::Industrial }).unwrap();
        near(s.ib_a, 6.061, 1e-9, "incomer Ib");
    }

    #[test]
    fn three_phase_loads_add_to_all_phases_and_ties_follow_order() {
        let (tags, ph) = assign_phases(&[(1.0, false), (3.0, true), (1.0, false), (1.0, false), (2.0, false)], 0);
        // 3P first: 3/3/3; then 2.0 -> L1; 1.0 (index 0) -> L2; 1.0 (index 2) -> L3; 1.0 (index 3) -> L2
        assert_eq!(tags, vec![PhaseTag::L2, PhaseTag::ThreePhase, PhaseTag::L3, PhaseTag::L2, PhaseTag::L1]);
        assert_eq!(ph, [5.0, 5.0, 4.0]);
    }

    // ---- lighting split ----

    #[test]
    fn lighting_split_by_current_and_order() {
        // 30 lights of 200 W: by count 3, current 6000/209 = 28.7 A / 16 = 1.79 -> 2; n = 3
        let l: Vec<LightLoad> = (0..30).map(|i| LightLoad { id: i, distance_m: i as f64, watts: 200.0 }).collect();
        assert_eq!(split_lighting(&l, 220.0, 0.95).unwrap().len(), 3);
        // 10 lights of 400 W: by count 1, current 4000/209 = 19.1 A / 16 -> 2
        let l: Vec<LightLoad> = (0..10).map(|i| LightLoad { id: i, distance_m: 5.0, watts: 400.0 }).collect();
        let g = split_lighting(&l, 220.0, 0.95).unwrap();
        assert_eq!(g.len(), 2);
        // equal distance: smaller id first
        assert_eq!(g[0].light_ids, vec![0, 1, 2, 3, 4]);
        // 16 A exactly is one circuit (3,344 W / 209 = 16.0 A)
        let l = vec![LightLoad { id: 1, distance_m: 5.0, watts: 16.0 * 209.0 }];
        assert_eq!(split_lighting(&l, 220.0, 0.95).unwrap().len(), 1);
        // farthest first
        let l = lights(25, 25.31);
        let g = split_lighting(&l, 220.0, 0.95).unwrap();
        near(g[0].far_distance_m, 25.31, 1e-12, "first group far");
        near(g[1].far_distance_m, 25.31 - 0.5 * 9.0, 1e-12, "second group far");
        assert!(split_lighting(&[], 220.0, 0.95).unwrap().is_empty());
    }

    // ---- boundaries ----

    #[test]
    fn breaker_table_ends() {
        assert_eq!(pick_at(0.0).unwrap(), AtPick::At(15));
        assert_eq!(pick_at(15.0).unwrap(), AtPick::At(15));
        assert_eq!(pick_at(15.01).unwrap(), AtPick::At(20));
        assert_eq!(pick_at(45.0).unwrap(), AtPick::At(50));
        assert_eq!(pick_at(800.0).unwrap(), AtPick::At(800));
        assert_eq!(pick_at(800.01).unwrap(), AtPick::OutOfRange);
        assert!(pick_at(f64::NAN).is_err());
        assert!(pick_at(f64::INFINITY).is_err());
        assert!(pick_at(-1.0).is_err());
        assert_eq!(BREAKER_AT_TABLE.len(), 21);
        assert!(BREAKER_AT_TABLE.contains(&50) && !BREAKER_AT_TABLE.contains(&25));
        assert_eq!(breaker_af(15), Some(50));
        assert_eq!(breaker_af(60), Some(100));
        assert_eq!(breaker_af(125), Some(250));
        assert_eq!(breaker_af(300), Some(400));
        assert_eq!(breaker_af(800), Some(800));
        assert_eq!(breaker_af(900), None);
    }

    #[test]
    fn cable_table_is_xlpe_method_e() {
        assert_eq!(XLPE_E_TABLE.len(), 15);
        assert_eq!(XLPE_E_TABLE[0], (2.5, 36.0, 32.0));
        assert_eq!(XLPE_E_TABLE[14], (300.0, 741.0, 621.0));
        assert_eq!(XLPE_E_TABLE[12], (185.0, 542.0, 456.0));
    }

    #[test]
    fn ambient_and_grouping_factors() {
        assert_eq!(xlpe_kt(30.0), Some(1.00));
        assert_eq!(xlpe_kt(40.0), Some(0.91));
        assert_eq!(xlpe_kt(37.0), Some(0.91)); // next hotter row
        assert_eq!(xlpe_kt(-5.0), Some(1.15));
        assert_eq!(xlpe_kt(60.0), Some(0.71));
        assert_eq!(xlpe_kt(61.0), None);
        assert_eq!(xlpe_kt(f64::NAN), None);
        assert_eq!(tray_kg(0), 1.00);
        assert_eq!(tray_kg(1), 1.00);
        assert_eq!(tray_kg(2), 0.88);
        assert_eq!(tray_kg(9), 0.72);
        assert_eq!(tray_kg(12), 0.72); // above nine: nine-circuit value
        assert_eq!(tray_kg(4), 0.77);
    }

    #[test]
    fn parallel_cables_when_300_is_not_enough() {
        // 700AT, 3 loaded, 40 C: 300 mm2 = 621 x 0.91 = 565 A < 700.
        // Two runs count as two circuits (Kg 0.88): each needs 700/(2 x 0.91 x 0.88)
        // = 437 A -> 185 mm2 (456 A); 150 mm2 (399 A) is not enough.
        let c = ampacity_candidates(700, LoadedConductors::Three, 40.0, 1, BreakerUse::Industrial).unwrap();
        assert_eq!(c[0].runs, 2);
        assert_eq!(c[0].mm2, 185.0);
        assert!(c.iter().all(|x| x.runs == 2 && x.mm2 >= 50.0));
        near(c[0].iz_a, 2.0 * 456.0 * 0.91 * 0.88, 1e-9, "parallel Iz");
        // 800AT at 40 C: 2 x 240 = 2 x 538 x 0.91 x 0.88 = 861.7 A
        let c = ampacity_candidates(800, LoadedConductors::Three, 40.0, 1, BreakerUse::Industrial).unwrap();
        assert_eq!((c[0].runs, c[0].mm2), (2, 240.0));
        // single cable is enough: no parallel offered
        let c = ampacity_candidates(400, LoadedConductors::Three, 30.0, 1, BreakerUse::Industrial).unwrap();
        assert!(c.iter().all(|x| x.runs == 1));
        assert_eq!(c[0].mm2, 185.0);
        // parallel feeder drop uses the summed cross-section
        near(feeder_drop_pct([100.0; 3], 10.0, 2.0 * 185.0), 17.8 * 10.0 * 100.0 / (1000.0 * 370.0) / 220.0 * 100.0, 1e-12, "parallel drop");
    }

    #[test]
    fn feeder_drop_known_forms() {
        // balanced: 17.8 L I / 1000 A on 220 V
        near(feeder_drop_pct([10.0; 3], 50.0, 10.0), 17.8 * 50.0 * 10.0 / 10000.0 / 220.0 * 100.0, 1e-12, "balanced");
        // one phase only: 35.6 L I / 1000 A
        near(feeder_drop_pct([0.0, 10.0, 0.0], 50.0, 10.0), 35.6 * 50.0 * 10.0 / 10000.0 / 220.0 * 100.0, 1e-12, "one phase");
        // the heaviest phase need not be listed first
        near(feeder_drop_pct([9.071, 13.926, 10.009], 10.0, 2.5), 0.593, 0.001, "rotated");
        assert_eq!(feeder_drop_pct([0.0; 3], 10.0, 2.5), 0.0);
        assert_eq!(feeder_drop_pct([10.0; 3], 0.0, 2.5), 0.0);
    }

    #[test]
    fn zero_current_and_no_load() {
        let mut spec = research_panel(1, 5.0, None, 10.0).0;
        spec.circuits = vec![circuit("SPARE", PWR, 0.0, false, 0.9, 10.0, 1)];
        let p = size_panel(&spec).unwrap();
        assert_eq!(p.branches[0].at, AtPick::At(15));
        assert!(p.ok);
        assert_eq!(p.main_demand_factor, None);
        assert_eq!(main_demand_factor_text(p.main_demand_factor), "");
        spec.circuits.clear();
        let p = size_panel(&spec).unwrap();
        assert!(p.no_load && p.ok);
        assert_eq!(p.main_at, None);
        assert_eq!(p.notes, vec![NO_LOAD.to_string()]);
    }

    #[test]
    fn bad_numbers_are_rejected() {
        let base = research_panel(10, 20.0, Some(15.0), 10.0).0;
        let cases: Vec<(&str, Box<dyn Fn(&mut PanelSpec)>)> = vec![
            ("feeder NaN", Box::new(|s: &mut PanelSpec| s.feeder_length_m = f64::NAN)),
            ("feeder inf", Box::new(|s: &mut PanelSpec| s.feeder_length_m = f64::INFINITY)),
            ("feeder negative", Box::new(|s: &mut PanelSpec| s.feeder_length_m = -1.0)),
            ("incomer negative", Box::new(|s: &mut PanelSpec| s.incomer_length_m = -1.0)),
            ("ambient 70", Box::new(|s: &mut PanelSpec| s.ambient_c = 70.0)),
            ("ambient NaN", Box::new(|s: &mut PanelSpec| s.ambient_c = f64::NAN)),
            ("power negative", Box::new(|s: &mut PanelSpec| s.circuits[0].power_w = -40.0)),
            ("power inf", Box::new(|s: &mut PanelSpec| s.circuits[0].power_w = f64::INFINITY)),
            ("voltage zero", Box::new(|s: &mut PanelSpec| s.circuits[0].voltage_v = 0.0)),
            ("pf zero", Box::new(|s: &mut PanelSpec| s.circuits[0].pf = 0.0)),
            ("pf above one", Box::new(|s: &mut PanelSpec| s.circuits[0].pf = 1.2)),
            ("pf NaN", Box::new(|s: &mut PanelSpec| s.circuits[0].pf = f64::NAN)),
            ("df above one", Box::new(|s: &mut PanelSpec| s.circuits[0].demand_factor = 1.5)),
            ("length NaN", Box::new(|s: &mut PanelSpec| s.circuits[0].length_m = f64::NAN)),
        ];
        for (what, f) in cases {
            let mut s = base.clone();
            f(&mut s);
            assert!(size_panel(&s).is_err(), "{what} accepted");
        }
        assert!(size_panel(&base).is_ok());
        assert!(split_lighting(&[LightLoad { id: 1, distance_m: f64::NAN, watts: 40.0 }], 220.0, 0.95).is_err());
        assert!(split_lighting(&[LightLoad { id: 1, distance_m: 1.0, watts: -40.0 }], 220.0, 0.95).is_err());
        assert!(ampacity_candidates(20, LoadedConductors::Two, f64::INFINITY, 1, BreakerUse::Industrial).is_err());
        assert!(size_incomer(&IncomerSpec { panel_phase_demand_a: vec![[f64::NAN, 0.0, 0.0]], min_at_a: 0.0, ambient_c: 40.0, length_m: None, breaker_use: BreakerUse::Industrial }).is_err());
        assert!(size_incomer(&IncomerSpec { panel_phase_demand_a: vec![], min_at_a: 0.0, ambient_c: 40.0, length_m: Some(-3.0), breaker_use: BreakerUse::Industrial }).is_err());
    }

    #[test]
    fn grouping_above_nine_circuits_uses_nine() {
        let a = ampacity_candidates(20, LoadedConductors::Three, 40.0, 9, BreakerUse::Industrial).unwrap();
        let b = ampacity_candidates(20, LoadedConductors::Three, 40.0, 15, BreakerUse::Industrial).unwrap();
        assert_eq!(a, b);
        near(b[0].kg, 0.72, 1e-12, "kg");
    }

    #[test]
    fn long_feeder_and_branch_take_two_runs_each() {
        // W1d: same input as W1b's long_feeder_passes_with_two_parallel_runs (and W1's
        // no_passing_combination_keeps_best_and_is_ng); W1b's answer again, now because it
        // has the fewest cables to lay. (W1c took the fewest parallel circuits: feeder 1 x
        // 300 + branch 7 x 300 = 8 runs, 15,000,000.)
        // 60 kW three-phase at 2,000 m behind a 2,000 m feeder.
        // Ib = 60000/(sqrt3 x 380 x 0.85) = 107.25 A -> 125AT (25 mm2 115.6 A < 125);
        // demand 0.8 x 107.25 = 85.80 A on each phase. Limit 5 + 0.5 = 5.5 %.
        // Single cables (W1): best 300/300 = 4.628 + 5.795 = 10.42 % > 5.5: no pass.
        // Three runs in all (one circuit doubled): feeder 2 x 300 (2.314 %) + branch 300
        // (5.795 %) fails, feeder 300 (4.628 %) + branch 2 x 300 (2.898 %) fails.
        // Four runs: only 2 x 300 + 2 x 300 passes: 2.314 + 30.8 x 2000 x 107.25 /
        // 600000 / 380 = 2.898 -> 5.211 % (2 x 240 on either side fails). Kg(2) = 0.88:
        // 2 x 621 x 0.91 x 0.88 = 994.6 A. Copper 4 x 600 x 2000 + 3 x 600 x 2000 =
        // 8,400,000. Criteria 1 and 2 disagree here: least copper alone would take
        // 7 x 70 + 7 x 95 (14 runs, 7,910,000).
        let spec = PanelSpec {
            supply: LV,
            feeder_length_m: 2000.0,
            incomer_length_m: 0.0,
            incomer_drop_pct: 0.0,
            ambient_c: 40.0,
            breaker_use: BreakerUse::Industrial,
            phase_start: 0,
            feeder_tray_cables_incl_self: 1,
            circuits: vec![circuit("EQ", HVAC, 60_000.0, true, 0.85, 2000.0, 1)],
        };
        let p = size_panel(&spec).unwrap();
        assert!(p.ok);
        assert_eq!(p.main_at, Some(AtPick::At(125)));
        let f = p.feeder.unwrap();
        assert_eq!((f.runs, f.mm2), (2, 300.0));
        near(f.kg, 0.88, 1e-12, "feeder kg");
        near(f.iz_a, 994.6, 0.05, "feeder Iz");
        let c = p.branches[0].cable.unwrap();
        assert_eq!((c.runs, c.mm2), (2, 300.0));
        near(c.kg, 0.88, 1e-12, "branch kg");
        near(p.feeder_drop_pct.unwrap(), 2.314, 0.001, "feeder %");
        near(p.branches[0].total_drop_pct.unwrap(), 5.211, 0.001, "total %");
        near(p.branches[0].limit_pct, 5.5, 1e-9, "limit");
        near(p.copper_mm2_m.unwrap(), 8_400_000.0, 1e-3, "copper");
        assert!(p.branches[0].ok);
        assert_eq!(p.branches[0].fail, None);
        assert!(!p.notes.iter().any(|n| n == NO_PASSING_COMBINATION));
    }

    #[test]
    fn w1_no_pass_input_kept_for_reference() {
        // W1's single-cable result for the input above, still what the single
        // candidates alone give (select_panel_cables is unchanged).
        let i = 60000.0 / (3.0_f64.sqrt() * 380.0 * 0.85);
        let one = |at| ampacity_candidates(at, LoadedConductors::Three, 40.0, 1, BreakerUse::Industrial).unwrap();
        let spec = CableSelectSpec {
            supply: LV,
            phase_demand_a: [0.8 * i; 3],
            feeder_length_m: 2000.0,
            incomer_length_m: 0.0,
            incomer_drop_pct: 0.0,
            feeder_candidates: one(125),
            branches: vec![BranchCableSpec { category: HVAC, feeds_lights: false, ib_a: i, voltage_v: 380.0, three_phase: true, length_m: 2000.0, candidates: one(125) }],
        };
        let s = select_panel_cables(&spec);
        assert!(!s.ok);
        assert_eq!(spec.feeder_candidates[s.feeder.unwrap()].mm2, 300.0);
        near(s.feeder_drop_pct.unwrap(), 4.628, 0.001, "feeder %");
    }

    #[test]
    fn no_passing_combination_even_with_parallel_keeps_w1_result() {
        // R03 / F1: 10 x the lengths of cases-r 8 so that 8 x 300 fails too.
        // Feeder 20,000 m, EQ 60 kW 3P df 0.8 at 20,000 m, LTG 400 W at 10 m.
        // L1 = 85.80 + 0.7 x 400/209 = 87.14 A, L2 = L3 = 85.80 A. Even the feeder alone
        // on 8 x 300 = 2400 mm2: 17.8 x 20000 / 2.4e6 x (2 x 87.14 - 85.80) / 220 =
        // 5.965 % > 5.5 (EQ) and > 3.5 (LTG): no level passes. The single-cable W1
        // result is kept: feeder and EQ on 300 (smallest worst ratio), lighting on the
        // thinnest cable within that ratio, 2.5 mm2 (not the thickest).
        // Copper 4 x 300 x 20000 + 3 x 300 x 20000 + 2 x 2.5 x 10 = 42,000,050.
        let spec = PanelSpec {
            supply: LV,
            feeder_length_m: 20_000.0,
            incomer_length_m: 0.0,
            incomer_drop_pct: 0.0,
            ambient_c: 40.0,
            breaker_use: BreakerUse::Industrial,
            phase_start: 0,
            feeder_tray_cables_incl_self: 1,
            circuits: vec![circuit("EQ", HVAC, 60_000.0, true, 0.85, 20_000.0, 1), circuit("LTG", LTG, 400.0, false, 0.95, 10.0, 1)],
        };
        let p = size_panel(&spec).unwrap();
        assert!(!p.ok);
        assert_eq!(p.feeder.map(|f| (f.runs, f.mm2)), Some((1, 300.0)));
        assert_eq!(branch(&p, "EQ").cable.map(|c| (c.runs, c.mm2)), Some((1, 300.0)));
        assert_eq!(branch(&p, "LTG").cable.map(|c| (c.runs, c.mm2)), Some((1, 2.5)));
        near(p.copper_mm2_m.unwrap(), 42_000_050.0, 1e-3, "copper");
        near(p.feeder_drop_pct.unwrap(), 47.72, 0.01, "feeder %");
        for name in ["EQ", "LTG"] {
            assert!(!branch(&p, name).ok);
            assert_eq!(branch(&p, name).fail, Some(BranchFail::DropOverLimit { max_runs_tried: MAX_PARALLEL_RUNS }));
        }
        assert!(p.notes.iter().any(|n| n == NO_PASSING_COMBINATION));
    }

    #[test]
    fn no_pass_ratio_tie_keeps_less_copper() {
        // R10: demand factor 0 -> no feeder current, every feeder has 0 % and the same
        // worst ratio. The branch (60 kW 3P at 20,000 m: 30.8 x 20000 x 107.25 /
        // 2.4e6 / 380 = 7.24 % on 8 x 300 > 5.5) fails at every level, so the W1
        // single-cable result is kept: equal ratio -> less copper -> the thinnest
        // feeder for 125AT, 35 mm2 (25 mm2 carries 127 x 0.91 = 115.6 A < 125).
        // Copper 4 x 35 x 10 + 3 x 300 x 20000 = 18,001,400.
        let mut eq = circuit("EQ", HVAC, 60_000.0, true, 0.85, 20_000.0, 1);
        eq.demand_factor = 0.0;
        let spec = PanelSpec {
            supply: LV,
            feeder_length_m: 10.0,
            incomer_length_m: 0.0,
            incomer_drop_pct: 0.0,
            ambient_c: 40.0,
            breaker_use: BreakerUse::Industrial,
            phase_start: 0,
            feeder_tray_cables_incl_self: 1,
            circuits: vec![eq],
        };
        let p = size_panel(&spec).unwrap();
        assert!(!p.ok);
        assert_eq!(p.main_at, Some(AtPick::At(125)));
        assert_eq!(p.feeder.map(|f| (f.runs, f.mm2)), Some((1, 35.0)));
        assert_eq!(p.branches[0].cable.map(|c| (c.runs, c.mm2)), Some((1, 300.0)));
        near(p.copper_mm2_m.unwrap(), 18_001_400.0, 1e-3, "copper");
        near(p.feeder_drop_pct.unwrap(), 0.0, 1e-12, "feeder %");
    }

    #[test]
    fn branch_above_800at_is_out_of_range() {
        let mut spec = research_panel(1, 5.0, None, 10.0).0;
        spec.circuits = vec![circuit("BIG", HVAC, 600_000.0, true, 0.85, 10.0, 1)];
        let p = size_panel(&spec).unwrap();
        assert_eq!(p.branches[0].at, AtPick::OutOfRange);
        assert_eq!(p.main_at, Some(AtPick::OutOfRange));
        assert_eq!(p.feeder, None);
        assert_eq!(p.branches[0].cable, None);
        assert!(!p.ok);
        assert!(p.notes.iter().any(|n| n == OUT_OF_RANGE));
    }

    #[test]
    fn equal_copper_keeps_thinner_feeder() {
        // Zero-length feeder: every feeder size has zero copper and zero drop, so the
        // branch choices are the same and the copper ties: the thinnest feeder stays.
        let mut spec = research_panel(10, 20.0, None, 0.0).0;
        spec.circuits.truncate(1);
        let p = size_panel(&spec).unwrap();
        assert!(p.ok);
        assert_eq!(p.feeder.unwrap().mm2, 2.5);
    }

    #[test]
    fn least_copper_wins_over_first_passing_feeder() {
        // Hand calculation (found with scripts/brute.cjs, numbers worked by hand):
        // EQ 10 kW 3P at 5 m: 17.874 A -> 20AT, demand 14.300 A. LTG 1,000 W at 150 m:
        // 4.785 A -> 15AT, demand 3.349 A on L1. Phases 17.649 / 14.300 / 14.300,
        // main 20AT. Feeder % = 1.6989 / mm2; lighting % = 11.6145 / mm2; limit 3.3 %
        // (160 m). Feeder 2.5: lighting needs 6 mm2 -> copper 100 + 1800 + 37.5 =
        // 1937.5. Feeder 4: lighting 6 -> 1997.5. Feeder 6: lighting 4 (2.904 <=
        // 3.017) -> 240 + 1200 + 37.5 = 1477.5 (least). Feeder 10: 1637.5.
        let spec = PanelSpec {
            supply: LV,
            feeder_length_m: 10.0,
            incomer_length_m: 0.0,
            incomer_drop_pct: 0.0,
            ambient_c: 40.0,
            breaker_use: BreakerUse::Industrial,
            phase_start: 0,
            feeder_tray_cables_incl_self: 1,
            circuits: vec![circuit("EQ", HVAC, 10_000.0, true, 0.85, 5.0, 1), circuit("LTG1", LTG, 1000.0, false, 0.95, 150.0, 1)],
        };
        let p = size_panel(&spec).unwrap();
        assert!(p.ok);
        assert_eq!(p.main_at, Some(AtPick::At(20)));
        assert_eq!(p.feeder.unwrap().mm2, 6.0);
        assert_eq!(branch(&p, "LTG1").cable.unwrap().mm2, 4.0);
        assert_eq!(branch(&p, "EQ").cable.unwrap().mm2, 2.5);
        near(p.copper_mm2_m.unwrap(), 1477.5, 1e-6, "copper");
        near(branch(&p, "LTG1").limit_pct, 3.3, 1e-9, "limit");
        near(branch(&p, "LTG1").total_drop_pct.unwrap(), 1.6989 / 6.0 + 11.6145 / 4.0, 0.001, "lighting total");
    }

    #[test]
    fn high_voltage_branch_over_low_voltage_limit_is_advisory() {
        // Lighting 3,000 W single-phase at 60 m, 2.5 mm2 fails 3 % but passes 6 %:
        // 35.6 x 60 x 14.354 / 2500 / 220 = 5.575 % own drop on 2.5 mm2.
        let spec = PanelSpec {
            supply: HV,
            feeder_length_m: 0.0,
            incomer_length_m: 0.0,
            incomer_drop_pct: 0.0,
            ambient_c: 40.0,
            breaker_use: BreakerUse::Industrial,
            phase_start: 0,
            feeder_tray_cables_incl_self: 1,
            circuits: vec![circuit("LTG1", LTG, 3000.0, false, 0.95, 60.0, 1)],
        };
        let p = size_panel(&spec).unwrap();
        assert!(p.ok);
        let b = &p.branches[0];
        assert_eq!(b.cable.unwrap().mm2, 2.5);
        near(b.branch_drop_pct.unwrap(), 5.575, 0.001, "own drop");
        assert!(b.advisory_over_lv);
        assert!(p.notes.iter().any(|n| n == ADVISORY_OVER_LV));
        let mut lv = spec.clone();
        lv.supply = LV;
        let p = size_panel(&lv).unwrap();
        assert!(!p.branches[0].advisory_over_lv);
        assert!(p.branches[0].cable.unwrap().mm2 > 2.5);
    }

    #[test]
    fn incomer_drop_and_length_reach_every_branch() {
        let mut spec = research_panel(10, 20.0, None, 10.0).0;
        let p0 = size_panel(&spec).unwrap();
        spec.incomer_drop_pct = 0.5;
        spec.incomer_length_m = 95.0;
        let p1 = size_panel(&spec).unwrap();
        let (a, b) = (branch(&p0, "LTG1"), branch(&p1, "LTG1"));
        near(b.total_length_m - a.total_length_m, 95.0, 1e-9, "length");
        assert!(b.limit_pct > a.limit_pct);
        near(p1.feeder_drop_pct.unwrap() - p0.feeder_drop_pct.unwrap(), 0.5, 1e-9, "incomer % in the upstream share");
    }

    #[test]
    fn residential_breakers_use_145() {
        assert_eq!(BreakerUse::Residential.i2_multiple(), 1.45);
        assert_eq!(BreakerUse::default(), BreakerUse::Industrial);
        // I2 rule: 1.45 x In <= 1.45 x Iz -> In <= Iz
        assert!(coordination_ok(10.0, 20, 20.0, BreakerUse::Residential));
        assert!(!coordination_ok(10.0, 20, 19.9, BreakerUse::Residential));
        assert!(!coordination_ok(21.0, 20, 30.0, BreakerUse::Industrial));
    }

    // ---- W1b: review fixes (pb-4c-w1-review report.ko.md F1, F2, L1, L3, L4, L8) ----

    fn panel(supply: KecSupplyMode, feeder_m: f64, circuits: Vec<CircuitSpec>) -> PanelSpec {
        PanelSpec {
            supply,
            feeder_length_m: feeder_m,
            incomer_length_m: 0.0,
            incomer_drop_pct: 0.0,
            ambient_c: 40.0,
            breaker_use: BreakerUse::Industrial,
            phase_start: 0,
            feeder_tray_cables_incl_self: 1,
            circuits,
        }
    }

    #[test]
    fn f1_no_feeder_leaves_totals_blank_with_a_reason() {
        // cases-r 0: 16 fire 3P 30 kW at 20 m, lighting 360 W at 40 m (4 on the tray),
        // outlet 2,400 W at 22 m, feeder 60 m. 30000 / (sqrt3 x 380 x 0.85) = 53.62 A ->
        // 60AT, 10 mm2 (6 mm2 = 54 x 0.91 = 49.1 A < 60). L1 = 16 x 53.62 + 0.5 x
        // 12.121 = 864.0 A > 800AT: main OUT_OF_RANGE, no feeder.
        // Own drops: 30.8 x 20 x 53.62 / 10000 / 380 = 0.869 %; 35.6 x 40 x 1.722 /
        // 2500 / 220 = 0.446 %; 35.6 x 22 x 12.121 / 2500 / 220 = 1.726 %.
        let mut circuits: Vec<CircuitSpec> = (1..=16).map(|i| circuit(&format!("FP{i}"), FIRE, 30_000.0, true, 0.85, 20.0, 1)).collect();
        circuits.push(circuit("LTG", LTG, 360.0, false, 0.95, 40.0, 4));
        circuits.push(circuit("PWR", PWR, 2400.0, false, 0.90, 22.0, 1));
        let p = size_panel(&panel(LV, 60.0, circuits)).unwrap();
        near(p.phase_demand_a[0], 864.04, 0.01, "L1");
        assert_eq!(p.main_at, Some(AtPick::OutOfRange));
        assert_eq!(p.feeder, None);
        assert_eq!(p.feeder_drop_pct, None);
        assert!(!p.ok);
        assert!(p.notes.iter().any(|n| n == OUT_OF_RANGE));
        for b in &p.branches {
            assert_eq!(b.total_drop_pct, None, "{} total", b.name);
            assert!(!b.ok, "{}", b.name);
            assert_eq!(b.fail, Some(BranchFail::FeederNotSelected), "{}", b.name);
        }
        near(branch(&p, "FP1").branch_drop_pct.unwrap(), 0.869, 0.001, "fire own");
        near(branch(&p, "LTG").branch_drop_pct.unwrap(), 0.446, 0.001, "lighting own");
        near(branch(&p, "PWR").branch_drop_pct.unwrap(), 1.726, 0.001, "outlet own");
    }

    #[test]
    fn f1_incomer_share_never_fills_a_total_without_feeder() {
        // R11 as it was: with no feeder the total once took the incomer share alone.
        // Now it stays blank whatever the incomer share is.
        let mut circuits: Vec<CircuitSpec> = (1..=16).map(|i| circuit(&format!("FP{i}"), FIRE, 30_000.0, true, 0.85, 20.0, 1)).collect();
        circuits.push(circuit("LTG", LTG, 360.0, false, 0.95, 40.0, 4));
        let mut spec = panel(LV, 60.0, circuits);
        spec.incomer_drop_pct = 0.7;
        let p = size_panel(&spec).unwrap();
        assert!(p.branches.iter().all(|b| b.total_drop_pct.is_none()));
    }

    #[test]
    fn f1_branch_above_table_is_its_own_reason() {
        // cases-r 1 (R09): 500 kW 3P df 0.5 = 893.7 A -> branch OUT_OF_RANGE. Demand
        // alone (446.9 + lighting) would give 500AT, but main >= largest branch AT,
        // so the main is OUT_OF_RANGE too and there is no feeder.
        let mut big = circuit("BIG", HVAC, 500_000.0, true, 0.85, 10.0, 1);
        big.demand_factor = 0.5;
        let p = size_panel(&panel(LV, 10.0, vec![big, circuit("LTG", LTG, 360.0, false, 0.95, 30.0, 2)])).unwrap();
        near(branch(&p, "BIG").ib_a, 893.7, 0.05, "Ib");
        near(p.ib_a, 448.07, 0.01, "largest phase");
        assert_eq!(branch(&p, "BIG").at, AtPick::OutOfRange);
        assert_eq!(p.main_at, Some(AtPick::OutOfRange));
        assert_eq!(p.feeder, None);
        assert!(!p.ok);
        assert_eq!(branch(&p, "BIG").fail, Some(BranchFail::BranchOutOfRange));
        assert_eq!(branch(&p, "BIG").total_drop_pct, None);
        assert_eq!(branch(&p, "BIG").branch_drop_pct, None);
        assert_eq!(branch(&p, "LTG").fail, Some(BranchFail::FeederNotSelected));
    }

    #[test]
    fn f1_passing_branches_have_no_reason() {
        let (spec, _) = research_panel(25, 25.31, Some(13.03 + 1.8 + 2.0), 10.0);
        let p = size_panel(&spec).unwrap();
        assert!(p.ok);
        assert!(p.branches.iter().all(|b| b.fail.is_none()));
    }

    #[test]
    fn f1_incomer_drop_status_tells_why_it_is_blank() {
        let spec = |kw: f64, length_m: Option<f64>| {
            let i = kw * 1000.0 / (3.0_f64.sqrt() * 380.0 * 0.85);
            IncomerSpec { panel_phase_demand_a: vec![[i; 3]], min_at_a: 0.0, ambient_c: 40.0, length_m, breaker_use: BreakerUse::Industrial }
        };
        let s = size_incomer(&spec(200.0, Some(20.0))).unwrap();
        assert_eq!(s.drop_status, IncomerDrop::Calculated);
        assert!(s.drop_pct.is_some());
        let s = size_incomer(&spec(200.0, None)).unwrap();
        assert_eq!(s.drop_status, IncomerDrop::LengthNotGiven);
        assert_eq!(s.drop_pct, None);
        assert!(!s.notes.iter().any(|n| n == INCOMER_CABLE_NOT_SELECTED));
        // 500 kW = 893.7 A: OUT_OF_RANGE, no cable although the length is given
        let s = size_incomer(&spec(500.0, Some(20.0))).unwrap();
        assert_eq!(s.drop_status, IncomerDrop::CableNotSelected);
        assert_eq!(s.drop_pct, None);
        assert!(s.notes.iter().any(|n| n == INCOMER_CABLE_NOT_SELECTED));
        assert!(!s.notes.iter().any(|n| n == INCOMER_LENGTH_NOT_GIVEN));
        let s = size_incomer(&spec(500.0, None)).unwrap();
        assert_eq!(s.drop_status, IncomerDrop::LengthNotGivenAndCableNotSelected);
        assert!(s.notes.iter().any(|n| n == INCOMER_CABLE_NOT_SELECTED));
        assert!(s.notes.iter().any(|n| n == INCOMER_LENGTH_NOT_GIVEN));
    }

    #[test]
    fn r01_phase_tie_ignores_float_noise() {
        // 0.4 + 0.2 = 0.6000000000000001 and 0.3 + 0.3 = 0.6: the last 0.1 sees L2
        // and L3 equal within 1e-9 and takes the first in order (L2), not the phase
        // that is lighter only by rounding (L3). Found with scripts/findtie.cjs.
        let loads = [(0.1, false), (0.2, false), (0.3, false), (0.3, false), (0.4, false), (0.7, false)];
        let (tags, ph) = assign_phases(&loads, 0);
        use PhaseTag::*;
        assert_eq!(tags, vec![L2, L2, L3, L3, L2, L1]);
        near(ph[0], 0.7, 1e-12, "L1");
        near(ph[1], 0.7, 1e-12, "L2");
        near(ph[2], 0.6, 1e-12, "L3");
    }

    #[test]
    fn r02_never_more_lighting_circuits_than_lights() {
        // one 10 kW light: by current ceil(10000 / 209 / 16) = 3, capped at 1 light
        let l = vec![LightLoad { id: 7, distance_m: 12.0, watts: 10_000.0 }];
        let g = split_lighting(&l, 220.0, 0.95).unwrap();
        assert_eq!(g.len(), 1);
        assert_eq!(g[0].light_ids, vec![7]);
        // two lights of 5 kW: by current 3, capped at 2, one light each
        let l: Vec<LightLoad> = (0..2).map(|i| LightLoad { id: i, distance_m: 5.0, watts: 5000.0 }).collect();
        let g = split_lighting(&l, 220.0, 0.95).unwrap();
        assert_eq!(counts(&g), vec![1, 1]);
    }

    #[test]
    fn r05_icu_equal_to_isc_passes() {
        assert!(matches!(short_circuit_check(15.0, Some(15_000.0)), ShortCircuitCheck::Ok { .. }));
        assert!(matches!(short_circuit_check(15.0, Some(15_001.0)), ShortCircuitCheck::Ng { .. }));
    }

    #[test]
    fn r06_r07_frames_and_default_icu() {
        assert_eq!(breaker_af(50), Some(50));
        assert_eq!(breaker_af(51), Some(100));
        assert_eq!(breaker_af(100), Some(100));
        assert_eq!(breaker_af(101), Some(250));
        assert_eq!(breaker_af(250), Some(250));
        assert_eq!(breaker_af(400), Some(400));
        assert_eq!(default_icu_ka(50), 10);
        assert_eq!(default_icu_ka(100), 18);
        assert_eq!(default_icu_ka(250), 25);
        assert_eq!(default_icu_ka(800), 25);
    }

    #[test]
    fn r08_r12_r13_negative_inputs_are_rejected() {
        let base = research_panel(10, 20.0, Some(15.0), 10.0).0;
        let mut s = base.clone();
        s.incomer_drop_pct = -0.1;
        assert!(size_panel(&s).is_err(), "negative incomer drop");
        let mut s = base.clone();
        s.circuits[0].length_m = -1.0;
        assert!(size_panel(&s).is_err(), "negative circuit length");
        assert!(split_lighting(&[LightLoad { id: 1, distance_m: -1.0, watts: 40.0 }], 220.0, 0.95).is_err());
        assert!(size_panel(&base).is_ok());
    }

    #[test]
    fn r14_feeder_runs_alone_whatever_the_branch_grouping() {
        // branches on a 9-circuit tray (Kg 0.72); the feeder is its own run (Kg 1)
        let circuits: Vec<CircuitSpec> = (1..=3).map(|i| circuit(&format!("AHU{i}"), HVAC, 7_500.0, true, 0.85, 15.0, 9)).collect();
        let p = size_panel(&panel(LV, 10.0, circuits)).unwrap();
        assert!(p.ok);
        near(p.feeder.unwrap().kg, 1.0, 1e-12, "feeder kg");
        near(p.branches[0].cable.unwrap().kg, 0.72, 1e-12, "branch kg");
    }

    #[test]
    fn l1_cases_r2_passes_with_two_parallel_runs() {
        // cases-r 2: fire 3P 180 kW df 1 at 1 m, feeder 700 m. 180000 / 559.45 =
        // 321.74 A -> 350AT. Limit 5 + 0.5 = 5.5 % (701 m). Single cables: the
        // thickest feeder 300 mm2 alone is 17.8 x 700 x 321.74 / 300000 / 220 =
        // 6.074 % > 5.5, so W1 had no pass. Two runs (Kg(2) = 0.88): feeder needs
        // 1822.3 / A <= 5.5 - branch. 2 x 150 = 300 mm2 fails (6.074); 2 x 185 =
        // 370 mm2 = 4.925 % passes, 2 x 185 carries 2 x 456 x 0.91 x 0.88 = 730.3 A.
        // W1d order: fewest runs in all, then copper. The feeder must be parallel; 2 x 185
        // is the thinnest 2-run feeder that passes (5 x 70 = 350 mm2 has less copper but
        // 5 runs), and the branch stays single, 150 mm2 (399 x 0.91 = 363.1 A >= 350),
        // 2.6078 / 150 = 0.017 %: 3 runs in all (W1b: 2 x 70 branch, 4 runs, least
        // copper; W1c the same as W1d).
        // Total 4.942 %. Copper 4 x 370 x 700 + 3 x 150 x 1 = 1,036,450.
        // 2 x 300 on both (the review's example, 3.041 %) passes too.
        let p = size_panel(&panel(LV, 700.0, vec![circuit("FP", FIRE, 180_000.0, true, 0.85, 1.0, 1)])).unwrap();
        assert_eq!(p.main_at, Some(AtPick::At(350)));
        assert!(p.ok);
        let f = p.feeder.unwrap();
        assert_eq!((f.runs, f.mm2), (2, 185.0));
        near(f.iz_a, 730.3, 0.05, "feeder Iz");
        assert_eq!(p.branches[0].cable.map(|c| (c.runs, c.mm2)), Some((1, 150.0)));
        near(p.feeder_drop_pct.unwrap(), 4.925, 0.001, "feeder %");
        near(p.branches[0].total_drop_pct.unwrap(), 4.942, 0.001, "total %");
        near(p.copper_mm2_m.unwrap(), 1_036_450.0, 1e-3, "copper");
        assert_eq!(p.branches[0].fail, None);
        // 2 x 300 on both would pass as well
        near(feeder_drop_pct([321.743; 3], 700.0, 600.0) + branch_drop_pct(321.743, 1.0, 600.0, 380.0, true), 3.041, 0.001, "2 x 300");
    }

    #[test]
    fn l1_single_cable_pass_is_not_touched() {
        // A panel that passes with single cables keeps them even where a parallel set
        // would have less copper or less drop (least_copper_wins_over_first_passing_feeder
        // checks the exact W1 choice).
        let (spec, _) = research_panel(34, 43.79, Some(20.0), 10.0);
        let p = size_panel(&spec).unwrap();
        assert!(p.ok);
        assert_eq!(p.feeder.unwrap().runs, 1);
        assert!(p.branches.iter().all(|b| b.cable.unwrap().runs == 1));
        // cases-r 2 with a 250 m feeder: single 150 mm2 passes, 17.8 x 250 x 321.74 /
        // 150000 / 220 = 4.339 % + branch 30.8 x 1 x 321.74 / 150000 / 380 = 0.017 %
        // = 4.356 % <= 5.5 (251 m). 2 x 70 = 140 mm2 would pass with less copper
        // (4.649 + 0.019 %), but singles pass, so W1's 150 / 150 stays.
        // Copper 4 x 150 x 250 + 3 x 150 x 1 = 150,450.
        let p = size_panel(&panel(LV, 250.0, vec![circuit("FP", FIRE, 180_000.0, true, 0.85, 1.0, 1)])).unwrap();
        assert!(p.ok);
        assert_eq!(p.feeder.map(|f| (f.runs, f.mm2)), Some((1, 150.0)));
        assert_eq!(p.branches[0].cable.map(|c| (c.runs, c.mm2)), Some((1, 150.0)));
        near(p.branches[0].total_drop_pct.unwrap(), 4.356, 0.001, "total %");
        near(p.copper_mm2_m.unwrap(), 150_450.0, 1e-3, "copper");
    }

    #[test]
    fn l1_parallel_candidates_by_level() {
        // 350AT, 3 loaded, 40 C, alone: singles 150..300; with up to 2 runs also
        // 2 x 70 .. 2 x 300 (2 x 50 = 2 x 192 x 0.91 x 0.88 = 307.5 A < 350).
        let c = parallel_candidates(350, LoadedConductors::Three, 40.0, 1, BreakerUse::Industrial, 2).unwrap();
        let sets: Vec<(u8, f64)> = c.iter().map(|x| (x.runs, x.mm2)).collect();
        assert_eq!(
            sets,
            vec![(2, 70.0), (1, 150.0), (1, 185.0), (2, 95.0), (1, 240.0), (2, 120.0), (1, 300.0), (2, 150.0), (2, 185.0), (2, 240.0), (2, 300.0)]
        );
        // level 1 is the W1 list
        assert_eq!(
            parallel_candidates(350, LoadedConductors::Three, 40.0, 1, BreakerUse::Industrial, 1).unwrap(),
            ampacity_candidates(350, LoadedConductors::Three, 40.0, 1, BreakerUse::Industrial).unwrap()
        );
        // a tray of 3 circuits: 2 runs count as 4 circuits, Kg 0.77
        let c = parallel_candidates(350, LoadedConductors::Three, 40.0, 3, BreakerUse::Industrial, 2).unwrap();
        near(c.iter().find(|x| x.runs == 2).unwrap().kg, 0.77, 1e-12, "kg 3 + 1");
        // parallel sets keep the 50 mm2 floor even where 2 x 2.5 would carry 15AT
        let c = parallel_candidates(15, LoadedConductors::Two, 40.0, 1, BreakerUse::Industrial, 8).unwrap();
        assert_eq!((c[0].runs, c[0].mm2), (1, 2.5));
        assert!(c.iter().filter(|x| x.runs > 1).all(|x| x.mm2 >= 50.0));
        assert_eq!(c.iter().filter(|x| x.runs > 1).count(), 7 * 8);
        assert_eq!(c.last().map(|x| (x.runs, x.mm2)), Some((8, 300.0)));
    }

    #[test]
    fn l3_high_voltage_advisory_uses_flat_low_voltage_limits() {
        // cases-r 5: HV, incomer 120 m, lighting 1,000 W at 103.3 m: 1000 / 209 =
        // 4.785 A, 35.6 x 103.3 x 4.785 / 2500 / 220 = 3.199 % own. Rule 8: advisory
        // above 3 % flat (W1 used 3 + 0.5 = 3.5 % with the 223 m allowance: no mark).
        let mut spec = panel(HV, 0.0, vec![circuit("LTG", LTG, 1000.0, false, 0.95, 103.3, 1)]);
        spec.incomer_length_m = 120.0;
        let p = size_panel(&spec).unwrap();
        let b = &p.branches[0];
        near(b.branch_drop_pct.unwrap(), 3.199, 0.001, "own");
        assert!(b.advisory_over_lv);
        assert!(p.notes.iter().any(|n| n == ADVISORY_OVER_LV));
        // the HV limit keeps its allowance: 6 + 0.5
        near(b.limit_pct, 6.5, 1e-9, "HV limit");
        assert!(p.ok);
        // cases-r 6: same branch, no incomer
        spec.incomer_length_m = 0.0;
        assert!(size_panel(&spec).unwrap().branches[0].advisory_over_lv);
        // other loads: 5 % flat. 3P 30 kW = 53.62 A -> 60AT -> 10 mm2 at 120 m:
        // 30.8 x 120 x 53.62 / 10000 / 380 = 5.216 %: above 5 (advisory) though below
        // 5 + 0.5 (what W1 used with the 320 m allowance); within 8 + 0.5.
        let mut eq = panel(HV, 0.0, vec![circuit("EQ", HVAC, 30_000.0, true, 0.85, 120.0, 1)]);
        eq.incomer_length_m = 200.0;
        let p = size_panel(&eq).unwrap();
        assert_eq!(p.branches[0].cable.unwrap().mm2, 10.0);
        near(p.branches[0].branch_drop_pct.unwrap(), 5.216, 0.001, "own");
        assert!(p.branches[0].advisory_over_lv);
        near(p.branches[0].limit_pct, 8.5, 1e-9, "HV limit");
    }

    #[test]
    fn r04_advisory_looks_at_the_branch_alone() {
        // cases-r 7: HV, feeder 30 m, lighting 1,000 W at 93.65 m: own 35.6 x 93.65 x
        // 4.785 / 2500 / 220 = 2.900 % < 3; feeder 17.8 x 30 x (2 x 3.349) / 2500 / 220 =
        // 0.651 %, total 3.551 % > 3. Only the branch counts: no advisory.
        let p = size_panel(&panel(HV, 30.0, vec![circuit("LTG", LTG, 1000.0, false, 0.95, 93.65, 1)])).unwrap();
        let b = &p.branches[0];
        near(b.branch_drop_pct.unwrap(), 2.900, 0.001, "own");
        near(b.total_drop_pct.unwrap(), 3.551, 0.001, "total");
        assert!(!b.advisory_over_lv);
        assert!(!p.notes.iter().any(|n| n == ADVISORY_OVER_LV));
    }

    #[test]
    fn l4_ambient_below_ten_is_marked() {
        // cases-r 4: -40 C takes the 10 C factor 1.15 and says so
        let mut spec = panel(LV, 10.0, vec![circuit("LTG", LTG, 400.0, false, 0.95, 30.0, 1)]);
        spec.ambient_c = -40.0;
        let p = size_panel(&spec).unwrap();
        assert!(p.ambient_below_10c);
        assert!(p.notes.iter().any(|n| n == AMBIENT_BELOW_10C));
        near(p.branches[0].cable.unwrap().kt, 1.15, 1e-12, "kt");
        for (t, marked) in [(9.99, true), (10.0, false), (40.0, false)] {
            spec.ambient_c = t;
            let p = size_panel(&spec).unwrap();
            assert_eq!(p.ambient_below_10c, marked, "{t}");
            assert_eq!(p.notes.iter().any(|n| n == AMBIENT_BELOW_10C), marked, "{t}");
        }
        spec.circuits.clear();
        spec.ambient_c = 0.0;
        assert!(size_panel(&spec).unwrap().ambient_below_10c);
        let inc = |t: f64| size_incomer(&IncomerSpec { panel_phase_demand_a: vec![[10.0; 3]], min_at_a: 0.0, ambient_c: t, length_m: None, breaker_use: BreakerUse::Industrial }).unwrap();
        assert!(inc(5.0).ambient_below_10c && inc(5.0).notes.iter().any(|n| n == AMBIENT_BELOW_10C));
        assert!(!inc(30.0).ambient_below_10c);
    }

    #[test]
    fn grouping_count_includes_the_circuit_itself() {
        // tray_circuits_incl_self counts this circuit too: 1 = alone, 2 = this one and
        // one other (Kg 0.88). 0 is read as alone. A caller that counts only the
        // others would get one step too good a Kg.
        for (n, kg) in [(0, 1.00), (1, 1.00), (2, 0.88), (3, 0.82), (9, 0.72)] {
            let c = CircuitSpec { tray_circuits_incl_self: n, ..circuit("AHU", HVAC, 7_500.0, true, 0.85, 15.0, 1) };
            let p = size_panel(&panel(LV, 10.0, vec![c])).unwrap();
            near(p.branches[0].cable.unwrap().kg, kg, 1e-12, &format!("{n} circuits"));
        }
        let c = circuit("X", HVAC, 1.0, true, 0.85, 1.0, 2);
        assert_eq!(c.tray_circuits_incl_self, 2);
    }

    #[test]
    fn l8_drop_helpers_are_private() {
        // branch_drop_pct and feeder_drop_pct return 0 for non-positive inputs, so they
        // stay inside this file (callers go through size_panel / size_incomer).
        let src = include_str!("kecpanel.rs");
        for f in ["branch_drop_pct(", "feeder_drop_pct("] {
            assert!(src.contains(&format!("\nfn {f}")), "{f} defined privately");
            assert!(!src.contains(&format!("pub fn {f}")), "{f} not pub");
            assert!(!src.contains(&format!("pub(crate) fn {f}")), "{f} not pub(crate)");
        }
    }

    // ---- W1c/W1d: parallel order (coordinator rule, W1d): among all passing combinations
    // with single cables and 2..8-run sets, (1) fewest runs in all (feeder + every
    // branch, a single cable counts 1), (2) least copper, (3) earlier feeder / branch
    // candidate. Expected values from hand/w1d-hand.cjs (every combination enumerated)
    // and the arithmetic below. W1c's order (fewest parallel circuits first) is gone.

    fn runs_mm2(c: Option<CableChoice>) -> Option<(u8, f64)> {
        c.map(|c| (c.runs, c.mm2))
    }

    #[test]
    fn w1c_only_the_feeder_is_long() {
        // Feeder 800 m, two 3P 90 kW at 20 / 30 m (160.87 A -> 175AT, 70 mm2: 50 mm2 is
        // 192 x 0.91 = 174.7 A < 175), lighting 400 W at 15 m. Phases 258.73 / 257.39 /
        // 257.39 A -> main 300AT. Feeder single 300 mm2: 17.8 x 800 / 300000 x (2 x
        // 258.73 - 257.39) / 220 = 5.611 % > 5.5 alone: the feeder must be parallel and
        // the branches stay single. Two runs: 2 x 240 = 3.507 % leaves no room under the
        // lighting limit 3.5 %; 2 x 300 = 2.806 %. Totals 3.178 / 3.364 / 2.992 %.
        // Copper 4 x 600 x 800 + 3 x 70 x 20 + 3 x 70 x 30 + 2 x 2.5 x 15 = 1,930,575.
        // (Least copper alone would take a 7 x 70 feeder, 1,578,800.)
        let eq2 = circuit("EQ2", HVAC, 90_000.0, true, 0.85, 30.0, 1);
        let p = size_panel(&panel(LV, 800.0, vec![circuit("EQ1", HVAC, 90_000.0, true, 0.85, 20.0, 1), eq2, circuit("LTG", LTG, 400.0, false, 0.95, 15.0, 1)])).unwrap();
        assert!(p.ok);
        assert_eq!(p.main_at, Some(AtPick::At(300)));
        assert_eq!(runs_mm2(p.feeder), Some((2, 300.0)));
        assert_eq!(runs_mm2(branch(&p, "EQ1").cable), Some((1, 70.0)));
        assert_eq!(runs_mm2(branch(&p, "EQ2").cable), Some((1, 70.0)));
        assert_eq!(runs_mm2(branch(&p, "LTG").cable), Some((1, 2.5)));
        near(p.feeder_drop_pct.unwrap(), 2.806, 0.001, "feeder %");
        near(branch(&p, "EQ2").total_drop_pct.unwrap(), 3.364, 0.001, "EQ2 total");
        near(branch(&p, "LTG").total_drop_pct.unwrap(), 2.992, 0.001, "LTG total");
        near(p.copper_mm2_m.unwrap(), 1_930_575.0, 1e-3, "copper");
    }

    #[test]
    fn w1c_parallel_choice_uses_the_whole_route_length_allowance() {
        // Feeder 800 m, two 3P 90 kW at 50 m (160.87 A -> 175AT, 70 mm2), phases 257.39 A
        // -> main 300AT. Route 850 m: limit 5 + 100 x 0.005 = 5.5 %. Single 300 mm2 (and
        // 2 x 150) feeder is 17.8 x 800 / 300000 x 257.39 / 220 = 5.553 % alone, so the
        // feeder must be parallel; the thinnest passing pair is 2 x 185 = 4.503 %. Branch
        // 1 x 70 is 30.8 x 50 x 160.87 / 70000 / 380 = 0.931 % -> total 5.434 % <= 5.5.
        // With the limit taken from the 50 m branch alone (5.0 %) 70/95/120 would fail and
        // 1 x 150 (4.938 %) would be chosen. Copper 4 x 370 x 800 + 2 x 3 x 70 x 50 =
        // 1,205,000.
        let p = size_panel(&panel(LV, 800.0, vec![circuit("EQ1", HVAC, 90_000.0, true, 0.85, 50.0, 1), circuit("EQ2", HVAC, 90_000.0, true, 0.85, 50.0, 1)])).unwrap();
        assert!(p.ok);
        assert_eq!(p.main_at, Some(AtPick::At(300)));
        assert_eq!(runs_mm2(p.feeder), Some((2, 185.0)));
        assert_eq!(runs_mm2(branch(&p, "EQ1").cable), Some((1, 70.0)));
        assert_eq!(runs_mm2(branch(&p, "EQ2").cable), Some((1, 70.0)));
        near(p.feeder_drop_pct.unwrap(), 4.503, 0.001, "feeder %");
        near(branch(&p, "EQ1").total_drop_pct.unwrap(), 5.434, 0.001, "EQ1 total");
        near(branch(&p, "EQ1").limit_pct, 5.5, 1e-9, "EQ1 limit");
        near(p.copper_mm2_m.unwrap(), 1_205_000.0, 1e-3, "copper");
    }

    #[test]
    fn w1c_only_one_branch_is_long() {
        // Feeder 10 m, EQ 60 kW 3P at 3,000 m, lighting 400 W at 20 m. EQ on 300 mm2 alone
        // is 30.8 x 3000 x 107.25 / 300000 / 380 = 8.69 % > 5.5: EQ must be parallel, the
        // feeder and lighting stay single. Fewest runs = 2. 2 x 240 = 480 mm2 is 5.433 %:
        // it passes when the feeder is at most 0.067 %, i.e. 120 mm2 (17.8 x 10 / 120000 x
        // (2 x 87.14 - 85.80) / 220 = 0.060 %); 95 mm2 gives 0.075 %. With the thinnest
        // feeder 35 mm2 (0.205 %) EQ needs 2 x 300. Copper: 120 + 2 x 240 = 4 x 120 x 10 +
        // 3 x 480 x 3000 + 2 x 2.5 x 20 = 4,324,900 < 35 + 2 x 300 = 5,401,500.
        // 2 x 240 carries 2 x 538 x 0.91 x 0.88 = 861.7 A. Totals 5.493 / 0.307 %.
        let p = size_panel(&panel(LV, 10.0, vec![circuit("EQ", HVAC, 60_000.0, true, 0.85, 3000.0, 1), circuit("LTG", LTG, 400.0, false, 0.95, 20.0, 1)])).unwrap();
        assert!(p.ok);
        assert_eq!(runs_mm2(p.feeder), Some((1, 120.0)));
        assert_eq!(runs_mm2(branch(&p, "EQ").cable), Some((2, 240.0)));
        near(branch(&p, "EQ").cable.unwrap().iz_a, 861.7, 0.05, "EQ Iz");
        assert_eq!(runs_mm2(branch(&p, "LTG").cable), Some((1, 2.5)));
        near(branch(&p, "EQ").total_drop_pct.unwrap(), 5.493, 0.001, "EQ total");
        near(branch(&p, "LTG").total_drop_pct.unwrap(), 0.307, 0.001, "LTG total");
        near(p.copper_mm2_m.unwrap(), 4_324_900.0, 1e-3, "copper");
    }

    #[test]
    fn w1c_parallel_feeder_lets_every_branch_stay_single() {
        // Feeder 650 m, two EQ 60 kW 3P at 1,000 m. Phases 171.60 A -> main 175AT.
        // Feeder single 300 mm2: 17.8 x 650 / 300000 x 171.60 / 220 = 3.008 %; a branch
        // single 300 mm2: 2.898 %; 5.906 % > 5.5, so with a single feeder BOTH branches
        // must be parallel (two parallel circuits). With the feeder parallel: 2 x 150 is
        // still 3.008 %, 2 x 185 = 370 mm2 = 2.439 % + 2.898 = 5.337 % <= 5.5 with both
        // branches single on 300 mm2: 4 runs in all (a single feeder needs both branches
        // doubled, 5 runs or more).
        // 2 x 185 carries 2 x 456 x 0.91 x 0.88 = 730.3 A >= 175.
        // Copper 4 x 370 x 650 + 2 x 3 x 300 x 1000 = 2,762,000.
        let p = size_panel(&panel(LV, 650.0, vec![circuit("EQ1", HVAC, 60_000.0, true, 0.85, 1000.0, 1), circuit("EQ2", HVAC, 60_000.0, true, 0.85, 1000.0, 1)])).unwrap();
        assert!(p.ok);
        assert_eq!(p.main_at, Some(AtPick::At(175)));
        assert_eq!(runs_mm2(p.feeder), Some((2, 185.0)));
        assert!(p.branches.iter().all(|b| runs_mm2(b.cable) == Some((1, 300.0))));
        near(p.branches[0].total_drop_pct.unwrap(), 5.337, 0.001, "total");
        near(p.copper_mm2_m.unwrap(), 2_762_000.0, 1e-3, "copper");
    }

    #[test]
    fn w1d_equal_runs_least_copper_keeps_the_feeder_single() {
        // Same total runs, copper decides. Feeder 500 m, EQ 60 kW 3P at 1,500 m.
        // Main 125AT. Nothing single passes: feeder 300 = 1.157 % + branch 300 =
        // 4.346 % = 5.503 % > 5.5. Three runs in all (no fewer is possible) can be
        //  a) feeder 185 single (1.876 %) + branch 2 x 185 (3.524 %) = 5.400 %, copper
        //     4 x 185 x 500 + 3 x 370 x 1500 = 2,035,000, or
        //  b) feeder 2 x 185 (0.938 %) + branch 300 single (4.346 %) = 5.284 %, copper
        //     4 x 370 x 500 + 3 x 300 x 1500 = 2,090,000 (the cheapest 3-run set with the
        //     feeder doubled).
        // Same runs: copper decides, a) - the branch is parallel, the feeder stays single.
        // (Thinner single feeders fail: 150 = 2.314 + 3.524 > 5.5.) 185 + 3 x 120 has less
        // copper (1,990,000) but 4 runs.
        let p = size_panel(&panel(LV, 500.0, vec![circuit("EQ", HVAC, 60_000.0, true, 0.85, 1500.0, 1)])).unwrap();
        assert!(p.ok);
        assert_eq!(runs_mm2(p.feeder), Some((1, 185.0)));
        assert_eq!(runs_mm2(p.branches[0].cable), Some((2, 185.0)));
        near(p.feeder_drop_pct.unwrap(), 1.876, 0.001, "feeder %");
        near(p.branches[0].total_drop_pct.unwrap(), 5.400, 0.001, "total");
        near(p.copper_mm2_m.unwrap(), 2_035_000.0, 1e-3, "copper");
    }

    #[test]
    fn w1d_fewest_runs_before_fewest_parallel_circuits() {
        // Feeder 2,000 m, EQ 60 kW 3P at 1,500 m. No set of 3 runs passes: feeder 300
        // single = 4.628 % leaves 0.872 % for the branch, 1303.9 / A -> A >= 1495, i.e.
        // 5 x 300 (6 runs in all, W1c's pick: one parallel circuit, 9,150,000); feeder
        // 2 x 300 = 2.314 % + branch 300 = 4.346 % fails. Four runs: feeder 2 x 240 =
        // 17.8 x 2000 / 480000 x 85.80 / 220 = 2.892 % + branch 2 x 300 = 30.8 x 1500 x
        // 107.25 / 600000 / 380 = 2.173 % = 5.066 % <= 5.5 (two parallel circuits).
        // Other 4-run sets: 2 x 300 + 2 x 240 (6,960,000), 2 x 300 + 2 x 300 (7,500,000);
        // 2 x 185 feeder (3.752 %) fails with 2 x 300. Copper 4 x 480 x 2000 +
        // 3 x 600 x 1500 = 6,540,000. Least copper alone: 6 x 70 + 2 x 300 (8 runs,
        // 6,060,000).
        let p = size_panel(&panel(LV, 2000.0, vec![circuit("EQ", HVAC, 60_000.0, true, 0.85, 1500.0, 1)])).unwrap();
        assert!(p.ok);
        assert_eq!(runs_mm2(p.feeder), Some((2, 240.0)));
        let c = p.branches[0].cable.unwrap();
        assert_eq!((c.runs, c.mm2), (2, 300.0));
        near(p.feeder_drop_pct.unwrap(), 2.892, 0.001, "feeder %");
        near(p.branches[0].total_drop_pct.unwrap(), 5.066, 0.001, "total");
        near(p.copper_mm2_m.unwrap(), 6_540_000.0, 1e-3, "copper");
    }

    #[test]
    fn w1d_a_single_cable_counts_one_run() {
        // Feeder 1,500 m, EQ 60 kW 3P at 1,500 m (107.25 A, 125AT, phases 85.80 A); route
        // 3,000 m: limit 5.5 %. No 3-run set passes (300 + 2 x 300 = 3.471 + 2.173 =
        // 5.644 %; 2 x 300 + 300 = 1.735 + 4.346 = 6.081 %). Four runs in all:
        //  a) feeder 2 x 185 = 17.8 x 1500 / 370000 x 85.80 / 220 = 2.814 % + branch
        //     2 x 300 = 30.8 x 1500 x 107.25 / 600000 / 380 = 2.173 % = 4.988 %, copper
        //     4 x 370 x 1500 + 3 x 600 x 1500 = 4,920,000;
        //  b) feeder 300 single (3.471 %) + branch 3 x 240 (1.811 %) = 5.282 %, copper
        //     4 x 300 x 1500 + 3 x 720 x 1500 = 5,040,000.
        // Both are 4 cables to lay, so copper decides: a). Counting only the cables of
        // parallel circuits (a single cable 0) would make b) 3 against 4 and take it.
        let p = size_panel(&panel(LV, 1500.0, vec![circuit("EQ", HVAC, 60_000.0, true, 0.85, 1500.0, 1)])).unwrap();
        assert!(p.ok);
        assert_eq!(runs_mm2(p.feeder), Some((2, 185.0)));
        assert_eq!(runs_mm2(p.branches[0].cable), Some((2, 300.0)));
        near(p.feeder_drop_pct.unwrap(), 2.814, 0.001, "feeder %");
        near(p.branches[0].total_drop_pct.unwrap(), 4.988, 0.001, "total");
        near(p.copper_mm2_m.unwrap(), 4_920_000.0, 1e-3, "copper");
    }

    #[test]
    fn w1d_equal_runs_and_copper_keep_the_thinnest_feeder() {
        // Runs and copper both equal. Feeder 0 m: every feeder has 0 % and 0 copper, so
        // every single feeder gives the same (3 runs, copper) total; the thinnest for
        // 125AT (35 mm2) stays. EQ 60 kW at 3,000 m: 2607.9 / A <= 5.5 -> 2 x 240 =
        // 480 mm2 (5.433 %); 4 x 120 is also 480 mm2 but 4 runs. Copper 3 x 480 x 3000 =
        // 4,320,000.
        let p = size_panel(&panel(LV, 0.0, vec![circuit("EQ", HVAC, 60_000.0, true, 0.85, 3000.0, 1)])).unwrap();
        assert!(p.ok);
        assert_eq!(runs_mm2(p.feeder), Some((1, 35.0)));
        assert_eq!(runs_mm2(p.branches[0].cable), Some((2, 240.0)));
        near(p.copper_mm2_m.unwrap(), 4_320_000.0, 1e-3, "copper");
    }

    #[test]
    fn p10_high_voltage_equipment_between_3_and_5_is_not_advisory() {
        // Review P10: HV, 3P 30 kW (53.62 A -> 60AT -> 10 mm2) at 80 m: 30.8 x 80 x 53.62
        // / 10000 / 380 = 3.477 %: above the lighting 3 % but below the 5 % for other loads.
        let p = size_panel(&panel(HV, 0.0, vec![circuit("EQ", HVAC, 30_000.0, true, 0.85, 80.0, 1)])).unwrap();
        let b = &p.branches[0];
        assert_eq!(runs_mm2(b.cable), Some((1, 10.0)));
        near(b.branch_drop_pct.unwrap(), 3.477, 0.001, "own");
        assert!(!b.advisory_over_lv);
        assert!(!p.notes.iter().any(|n| n == ADVISORY_OVER_LV));
    }

    /// W1b L1 timing: size_panel on panels that pass with single cables (stage A
    /// only) and on panels where every level 2..8 is tried and fails (worst case).
    /// Run by hand: cargo test --release -- --ignored --exact kecpanel::w1_tests::w1b_parallel_timing --nocapture
    #[test]
    #[ignore]
    fn w1b_parallel_timing() {
        let make = |n: usize, len: f64| {
            let mut c: Vec<CircuitSpec> = (0..n).map(|i| circuit(&format!("EQ{i}"), HVAC, 5_000.0 + 1_000.0 * (i % 7) as f64, true, 0.85, len, 1 + i % 9)).collect();
            c.extend((0..n).map(|i| circuit(&format!("L{i}"), LTG, 400.0 + 50.0 * (i % 5) as f64, false, 0.95, len / 4.0, 1 + i % 9)));
            panel(LV, len, c)
        };
        for (what, spec) in [("pass, singles", make(20, 30.0)), ("no pass, levels 2..8", make(20, 5_000.0)), ("pass, singles, 60 circuits", make(30, 30.0)), ("no pass, 60 circuits", make(30, 5_000.0))] {
            let p = size_panel(&spec).unwrap();
            let t = std::time::Instant::now();
            let n = 50;
            for _ in 0..n {
                std::hint::black_box(size_panel(std::hint::black_box(&spec)).unwrap());
            }
            eprintln!("W1B_TIMING {what}: {} circuits, ok {}, {:.3} ms per panel", spec.circuits.len(), p.ok, t.elapsed().as_secs_f64() * 1000.0 / n as f64);
        }
    }

    /// Dump for the exhaustive comparison (scripts/brute.cjs). Reads the cases from
    /// `KEC_W1_CASES` and writes the results to `KEC_W1_OUT`; does nothing without them.
    #[test]
    #[ignore]
    fn w1_dump_for_brute_force() {
        let (Ok(inp), Ok(out)) = (std::env::var("KEC_W1_CASES"), std::env::var("KEC_W1_OUT")) else {
            return;
        };
        let text = std::fs::read_to_string(inp).unwrap();
        let cases: Vec<PanelSpec> = serde_json::from_str(&text).unwrap();
        let results: Vec<serde_json::Value> = cases
            .iter()
            .map(|c| match size_panel(c) {
                Ok(p) => serde_json::json!({ "ok": true, "result": p }),
                Err(e) => serde_json::json!({ "ok": false, "error": e }),
            })
            .collect();
        std::fs::write(out, serde_json::to_string(&results).unwrap()).unwrap();
    }
}

#[cfg(test)]
#[path = "tests4c/w3.rs"]
mod tests4c_w3;
#[cfg(test)]
#[path = "tests4c/w4.rs"]
mod tests4c_w4;
#[cfg(test)]
#[path = "tests4c/w4b.rs"]
mod tests4c_w4b;
#[cfg(test)]
#[path = "tests4c/w3b.rs"]
mod tests4c_w3b;
#[cfg(test)]
#[path = "tests4c/w4c.rs"]
mod tests4c_w4c;
