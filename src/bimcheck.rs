//! Deterministic BIM quality check: 14 items in 8 gates, each scored with a ratio and a
//! basis (model values or assumed values), giving two numbers and a verdict.
//!
//! - quality score = `100 * sum(weight * ratio) / sum(weight of applicable items)`;
//!   an item that could not be evaluated scores 0 and stays in the denominator;
//! - `model_basis_pct` = share of the applicable weight checked from model values;
//! - verdict: Fail -> NotEvaluated -> Incomplete -> Conditional -> Pass.
//!
//! Pure Rust, compatible with both desktop and `wasm32` targets (no `std::fs`).
//! All UI and report strings stick to NanumGothic-safe characters (Korean, ASCII
//! alphanumerics, and basic ASCII symbols `% + - / ( ) [ ] . , : = < > _`).

use crate::airflow;
use crate::clash::{self, Group as ClashGroup, Who};
use crate::kestimate;
use crate::mepeng;
use crate::model::{seg_dist, Kind, Project, P2};
use crate::openbim;
use serde::{Deserialize, Serialize};
use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

/// Eight BIM quality gates (weights sum to exactly 100.0).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum BimGateId {
    ArchSpace,
    MepConnectivity,
    ClashClearance,
    DuctAirflow,
    HydronicPiping,
    TrayAndSleeves,
    OpenBimAndBudget,
    FireProtection,
}

impl BimGateId {
    pub const ALL: [BimGateId; 8] = [
        BimGateId::ArchSpace,
        BimGateId::MepConnectivity,
        BimGateId::ClashClearance,
        BimGateId::DuctAirflow,
        BimGateId::HydronicPiping,
        BimGateId::TrayAndSleeves,
        BimGateId::OpenBimAndBudget,
        BimGateId::FireProtection,
    ];

    pub fn code(self) -> &'static str {
        match self {
            BimGateId::ArchSpace => "G1_ARCH",
            BimGateId::MepConnectivity => "G2_CONN",
            BimGateId::ClashClearance => "G3_CLASH",
            BimGateId::DuctAirflow => "G4_DUCT",
            BimGateId::HydronicPiping => "G5_PIPE",
            BimGateId::TrayAndSleeves => "G6_TRAY_BWO",
            BimGateId::OpenBimAndBudget => "G7_IFC_COST",
            BimGateId::FireProtection => "G8_FIRE",
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            BimGateId::ArchSpace => "건축 형상과 브리프 조건",
            BimGateId::MepConnectivity => "MEP 연결성",
            BimGateId::ClashClearance => "3D 간섭과 겹침",
            BimGateId::DuctAirflow => "덕트 유속과 실별 급기량",
            BimGateId::HydronicPiping => "수배관 수리 계산(Hazen-Williams)",
            BimGateId::TrayAndSleeves => "트레이, BWO 슬리브, KEC 분전반",
            BimGateId::OpenBimAndBudget => "IFC4 왕복 요소 비교와 예산",
            BimGateId::FireProtection => "소화 설비(NFPC 103 예비 계산, 헤드 포용)",
        }
    }

    /// Sum of the weights of the gate's items.
    pub fn weight(self) -> f32 {
        CHECKS.iter().filter(|c| c.2 == self).map(|c| c.3).sum()
    }
}

/// Severity of a detected BIM defect.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum DefectSeverity {
    Info,
    Warning,
    Critical,
}

impl DefectSeverity {
    pub fn label(self) -> &'static str {
        match self {
            DefectSeverity::Info => "INFO",
            DefectSeverity::Warning => "WARN",
            DefectSeverity::Critical => "CRITICAL",
        }
    }
}

/// Single machine-readable BIM defect record.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct BimDefect {
    pub gate: BimGateId,
    pub code: String,
    pub severity: DefectSeverity,
    pub element_ids: Vec<u64>,
    pub level: usize,
    pub position_mm: Option<[f32; 2]>,
    pub measured: String,
    pub threshold: String,
    pub message: String,
    pub suggested_planscript: Option<String>,
    /// The scored item the defect lowers (`CLASH`, `TRAY`, ...).
    #[serde(default)]
    pub check: String,
    /// Stage 5 O9: the absolute height (mm) of the clash point; only clash defects have it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub z_mm: Option<f32>,
    /// Stage 5 O9: how far the bodies run into each other (mm); only clash defects have it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub overlap_mm: Option<f32>,
}

/// What a score item's ratio rests on.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum CheckBasis {
    /// Values read from the model.
    Model,
    /// Calculated with assumed values (loads, cable currents, unit prices, ...).
    Assumed,
    /// Could not be evaluated: scores 0 and stays in the denominator.
    #[default]
    NotEvaluated,
    /// Not part of this design (left out by the brief): out of the denominator.
    NotApplicable,
}

impl CheckBasis {
    /// On screen, in the screen's language (studio-17).
    pub fn ui_label(self) -> &'static str {
        use crate::i18n::t;
        match self {
            CheckBasis::Model => t("모델 값", "Model values"),
            CheckBasis::Assumed => t("가정값으로 계산", "Assumed values"),
            CheckBasis::NotEvaluated => t("평가 안 됨", "Not evaluated"),
            CheckBasis::NotApplicable => t("해당 없음", "Not applicable"),
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            CheckBasis::Model => "모델 값",
            CheckBasis::Assumed => "가정값으로 계산",
            CheckBasis::NotEvaluated => "평가 안 됨",
            CheckBasis::NotApplicable => "해당 없음",
        }
    }
    fn evaluated(self) -> bool {
        matches!(self, CheckBasis::Model | CheckBasis::Assumed)
    }
}

/// One scored item.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CheckScore {
    pub code: String,
    pub title: String,
    pub gate: BimGateId,
    pub weight: f32,
    pub basis: CheckBasis,
    /// 0..1 (0 when not evaluated or not applicable).
    pub ratio: f32,
    /// `weight * ratio`.
    pub score: f32,
    pub reason: String,
}

/// Verdict of a check run.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Verdict {
    Pass,
    /// Everything evaluated, but some items rest on assumed values.
    Conditional,
    /// Some item could not be evaluated.
    Incomplete,
    /// Nothing could be evaluated.
    #[default]
    NotEvaluated,
    Fail,
}

impl Verdict {
    /// On screen, in the screen's language (studio-17).
    pub fn ui_label(self) -> &'static str {
        use crate::i18n::t;
        match self {
            Verdict::Pass => t("합격", "Pass"),
            Verdict::Conditional => t("조건부", "Conditional"),
            Verdict::Incomplete => t("미완", "Incomplete"),
            Verdict::NotEvaluated => t("평가 안 됨", "Not evaluated"),
            Verdict::Fail => t("미달", "Fail"),
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Verdict::Pass => "합격",
            Verdict::Conditional => "조건부",
            Verdict::Incomplete => "미완",
            Verdict::NotEvaluated => "평가 안 됨",
            Verdict::Fail => "미달",
        }
    }
    /// `--auto-bim` exit code: 0 pass, 2 fail, 3 conditional / incomplete / not evaluated.
    pub fn exit_code(self) -> i32 {
        match self {
            Verdict::Pass => 0,
            Verdict::Fail => 2,
            _ => 3,
        }
    }
}

/// Evaluation result for one quality gate.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct GateScore {
    pub gate: BimGateId,
    pub title: String,
    pub weight: f32,
    pub score: f32,
    pub passed: bool,
    pub summary: String,
    pub defects: Vec<BimDefect>,
}

/// Threshold configuration for the BIM quality gates.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct BimCheckConfig {
    pub duct_max_velocity_ms: f64,
    pub duct_max_friction_pa_m: f64,
    pub pipe_max_velocity_ms: f32,
    pub pipe_max_friction_pa_m: f32,
    pub tray_max_fill_pct: f32,
    pub clash_tolerance_mm: f32,
    pub min_clearance_mm: f32,
    pub bwo_margin_mm: f32,
    pub target_budget_krw: Option<f64>,
    pub max_budget_delta_pct: f64,
    /// Target quality score: below it the verdict is Fail.
    pub min_pass_score: f32,
    /// Fire supply pressure (MPa) at design flow. Absent means required pressure only.
    #[serde(default)]
    pub fire_supply_mpa: Option<f32>,
}

impl Default for BimCheckConfig {
    fn default() -> Self {
        Self {
            duct_max_velocity_ms: 8.0,
            duct_max_friction_pa_m: 1.5,
            pipe_max_velocity_ms: 1.8,
            pipe_max_friction_pa_m: 350.0,
            tray_max_fill_pct: 60.0,
            clash_tolerance_mm: 5.0,
            min_clearance_mm: 50.0,
            bwo_margin_mm: 50.0,
            target_budget_krw: None,
            max_budget_delta_pct: 10.0,
            min_pass_score: 90.0,
            fire_supply_mpa: None,
        }
    }
}

/// Aggregated BIM quality scorecard.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct BimScorecard {
    /// Quality score (0-100).
    pub total_score: f32,
    /// `A`..`F`, or `-` when nothing was evaluated.
    pub grade: String,
    /// `verdict == Pass`.
    pub all_passed: bool,
    pub gates: Vec<GateScore>,
    pub defects: Vec<BimDefect>,
    pub repair_planscript_hints: Vec<String>,
    #[serde(default)]
    pub checks: Vec<CheckScore>,
    /// Weight of the items evaluated (model or assumed basis).
    #[serde(default)]
    pub evaluated_weight: f32,
    /// Share of the applicable weight checked from model values (%).
    #[serde(default)]
    pub model_basis_pct: f32,
    #[serde(default)]
    pub verdict: Verdict,
    #[serde(default)]
    pub verdict_reasons: Vec<String>,
    /// Every defect found, also those left out of `defects` when a list is cut.
    #[serde(default)]
    pub defect_total: usize,
    /// Critical defects left out of `defects` when a list is cut (scoring-5).
    #[serde(default)]
    pub critical_hidden: usize,
    /// Retain the uncapped critical breakdown even when the display cuts off at 20.
    #[serde(default, skip_serializing_if="BTreeMap::is_empty")]
    pub hidden_by_code:BTreeMap<String,usize>,
}

impl BimScorecard {
    /// `A (조건부)`: the grade is never shown without the verdict.
    pub fn grade_label(&self) -> String {
        format!("{} ({})", self.grade, self.verdict.label())
    }
    /// The headline in the screen's language (studio-17); files keep `headline`.
    pub fn ui_headline(&self) -> String {
        use crate::i18n::t;
        format!(
            "{} {}, {} {:.1}, {} {:.1}%, {} {} ({})",
            t("판정", "Verdict"),
            self.verdict.ui_label(),
            t("품질 점수", "quality score"),
            self.total_score,
            t("모델 값으로 확인한 비율", "checked on model values"),
            self.model_basis_pct,
            t("등급", "grade"),
            self.grade,
            self.verdict.ui_label()
        )
    }
    /// 2f 1.6 (checks-6): information lines, told apart from the faults.
    pub fn info_count(&self) -> usize {
        self.defects.iter().filter(|d| d.severity == DefectSeverity::Info).count()
    }
    /// `판정 조건부, 품질 점수 97.0, 모델 값으로 확인한 비율 57.0%, 등급 A (조건부)`.
    pub fn headline(&self) -> String {
        format!(
            "판정 {}, 품질 점수 {:.1}, 모델 값으로 확인한 비율 {:.1}%, 등급 {}",
            self.verdict.label(),
            self.total_score,
            self.model_basis_pct,
            self.grade_label()
        )
    }
    /// Every critical defect, also those of cut lists.
    pub fn critical_defects(&self) -> usize {
        self.defects.iter().filter(|d| d.severity == DefectSeverity::Critical).count() + self.critical_hidden
    }
    pub fn check(&self, code: &str) -> Option<&CheckScore> {
        self.checks.iter().find(|c| c.code == code)
    }
}

pub(crate) fn grade_for(score: f32) -> String {
    if score >= 95.0 {
        "A".to_string()
    } else if score >= 85.0 {
        "B".to_string()
    } else if score >= 75.0 {
        "C".to_string()
    } else if score >= 60.0 {
        "D".to_string()
    } else {
        "F".to_string()
    }
}

/// What a run step ran into, and where the current model shows it again (1.2: the
/// verdict comes from the model; a run's words are not counted).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum IssueKind {
    /// The model alone cannot show it: listed as `실행 때의 문제`, not counted.
    #[default]
    Run,
    /// A piece left crossing or too close to something: gate 3 counts the real overlaps,
    /// the rest is a clearance warning with the real gap.
    Blocked,
    /// Fixtures not reached: gate 2.
    Unreached,
    /// A duct taller than the height plan: gate 3.
    DuctHeight,
    /// A tie-in not made or blocked: the brief's tie-in condition and gate 3.
    TieIn,
    /// Sleeves not made: the BWO item.
    Sleeves,
    /// Fixture places: the architecture item and the brief's end fixtures.
    Fixtures,
    /// An element of another storey reaching into the new plan: the brief condition.
    Reach,
}

#[derive(Clone,Copy,Debug,Default,PartialEq,Eq,Serialize,Deserialize)]
pub enum IssueSource{#[default] Plan,Model}

/// A problem one step of the automatic design ran into. Critical problems stop the
/// run's step being accepted; the verdict counts what the model shows (`kind`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PipelineIssue {
    #[serde(default)]
    pub source:IssueSource,
    #[serde(default,skip_serializing_if="Option::is_none")]
    pub height_limit:Option<f32>,
    pub stage: String,
    pub level: Option<usize>,
    pub message: String,
    pub critical: bool,
    #[serde(default)]
    pub kind: IssueKind,
    /// Elements the problem is about (blocked pieces), when known.
    #[serde(default)]
    pub ids: Vec<u64>,
    /// 2d 2.2: the place a fixture could not go, counted again on the model.
    #[serde(default)]
    pub cell: Option<FixtureCell>,
}

/// 2d 2.2: a fixture place a run left empty: its room, the kind, the grid cell (centre
/// and half size, mm) and how many of the kind the room's grid had.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct FixtureCell {
    pub room: String,
    pub kind: String,
    pub at: [f32; 2],
    pub half: f32,
    pub planned: usize,
    /// 2g 5.2: half width and half depth of the cell as the layout wrote it (0 in older
    /// files: `half` both ways).
    #[serde(default)]
    pub hx: f32,
    #[serde(default)]
    pub hy: f32,
}

impl FixtureCell {
    /// Is a supply diffuser at `p` in the cell?
    pub fn holds(&self, p: P2) -> bool {
        let (hx, hy) = if self.hx > 0.0 && self.hy > 0.0 { (self.hx, self.hy) } else { (self.half, self.half) };
        (p.x - self.at[0]).abs() <= hx && (p.y - self.at[1]).abs() <= hy
    }
}

/// Match each supply terminal to at most one planned cell. A boundary
/// terminal may be reassigned if a later cell has no other candidate.
fn filled_fixture_cells(p: &Project, cells: &[(usize, FixtureCell)]) -> BTreeSet<usize> {
    let choices: Vec<Vec<u64>> = cells.iter().map(|(l,c)| p.elements.iter()
        .filter(|e| e.level == *l && matches!(&e.kind,
            Kind::Terminal { p, sys: crate::model::DuctSys::Supply, .. } if c.holds(*p)))
        .map(|e| e.id).collect()).collect();
    let mut owner = BTreeMap::<u64,usize>::new();
    for start in 0..cells.len() {
        let mut queue = std::collections::VecDeque::from([start]);
        let mut via = BTreeMap::new();
        'search: while let Some(i) = queue.pop_front() {
            for &id in &choices[i] {
                if let Some(&j) = owner.get(&id) {
                    if i != j && !via.contains_key(&j) {
                        via.insert(j,(i,id));
                        queue.push_back(j);
                    }
                } else {
                    owner.insert(id,i);
                    let mut at = i;
                    while let Some(&(prev,used)) = via.get(&at) {
                        owner.insert(used,prev);
                        at = prev;
                    }
                    break 'search;
                }
            }
        }
    }
    owner.into_values().collect()
}

/// 2d 1.1: one budget and the storeys it is for. A run's budget stays with its storeys
/// when a later run on other storeys splits it, and is compared once with what they
/// cost together.
#[derive(Clone, Debug, PartialEq)]
pub struct BudgetShare {
    /// `None`: a budget of `null` (not compared).
    pub amount: Option<f64>,
    pub levels: Vec<usize>,
    pub from: String,
}

impl PipelineIssue {
    pub fn new(stage: &str, level: Option<usize>, message: String, critical: bool) -> Self {
        PipelineIssue { source:IssueSource::Plan,height_limit:None,stage: stage.to_string(), level, message, critical, kind: IssueKind::Run, ids: Vec::new(), cell: None }
    }
    /// The same problem with where the model shows it.
    pub fn kind(mut self, kind: IssueKind) -> Self {
        if self.level.is_some() && matches!(kind,IssueKind::Blocked|IssueKind::Unreached|IssueKind::TieIn|IssueKind::DuctHeight){self.source=IssueSource::Model;}
        self.kind = kind;
        self
    }
    pub fn cell(mut self, cell: FixtureCell) -> Self {
        self.cell = Some(cell);
        self
    }
    pub fn height(mut self, mm:f32)->Self{self.height_limit=Some(mm);self}
    pub fn ids(mut self, ids: Vec<u64>) -> Self {
        self.ids = ids;
        self
    }
    /// One line: `[stage 1F] message (심각)` (2g 2.3: the storey by its name).
    pub fn line(&self, p: &Project) -> String {
        let lvl = self.level.map(|l| format!(" {}", p.level_name(l))).unwrap_or_default();
        format!("[{}{}] {}{}", self.stage, lvl, self.message, if self.critical { " (심각)" } else { "" })
    }
}

/// Everything a check run looks at. The same input is used before and after a change
/// (rollback guard) and for every output of a run.
#[derive(Clone)]
pub struct GateInput<'a> {
    pub proj: &'a Project,
    pub cfg: &'a BimCheckConfig,
    /// Reference boxes `([min], [max])` in absolute mm.
    pub obstacles: &'a [([f32; 3], [f32; 3])],
    /// Storeys the run made (`None`: no run). The whole building is scored; the brief
    /// conditions and the budget are compared on these storeys only (1.1).
    pub levels: Option<crate::model::Storeys>,
    /// A run scored on its own: its brief and the problems it met.
    pub brief: Option<&'a crate::brief::ResolvedBrief>,
    pub issues: &'a [PipelineIssue],
    /// 2f 1.3: the record (one row per storey a run made). When given, the boxes, the
    /// issues and every condition come from it, not from the fields above.
    pub table: Option<&'a crate::runtable::RunTable>,
}

impl<'a> GateInput<'a> {
    pub fn plain(proj: &'a Project, cfg: &'a BimCheckConfig) -> Self {
        GateInput { proj, cfg, obstacles: &[], levels: None, brief: None, issues: &[], table: None }
    }
}

/// The 14 items: code, title, gate, weight, basis when evaluated.
/// An item's name on screen: the Korean title, or the English one (studio-17).
pub fn check_title_ui(code: &str, title: &str) -> String {
    if !crate::i18n::is_english() {
        return title.to_string();
    }
    match code {
        "ARCH_GEOM" => "Walls, doors, windows",
        "BRIEF_MATCH" => "Matches the brief",
        "CONN" => "Services connected",
        "CLASH" => "Clashes and overlaps",
        "DUCT_VEL" => "Duct velocity and friction",
        "AIR_SUPPLY" => "Supply air per room",
        "PIPE_HYD" => "Pipe hydraulics (Q tags)",
        "TRAY" => "Tray fill and panel connection",
        "BWO" => "Wall opening markers",
        "KEC" => "KEC panels",
        "IFC_RT" => "IFC4 round trip",
        "BUDGET" => "Cost against budget",
        "NFPC" => "NFPC 103 preliminary",
        "COVERAGE" => "Sprinkler coverage",
        _ => title,
    }
    .to_string()
}

pub const CHECKS: [(&str, &str, BimGateId, f32, CheckBasis); 14] = [
    ("ARCH_GEOM", "벽, 문, 창 형상", BimGateId::ArchSpace, 6.0, CheckBasis::Model),
    ("BRIEF_MATCH", "브리프 조건 일치", BimGateId::ArchSpace, 6.0, CheckBasis::Model),
    ("CONN", "설비 연결", BimGateId::MepConnectivity, 12.0, CheckBasis::Model),
    ("CLASH", "간섭과 같은 계통 겹침", BimGateId::ClashClearance, 16.0, CheckBasis::Model),
    ("DUCT_VEL", "덕트 유속과 마찰", BimGateId::DuctAirflow, 8.0, CheckBasis::Model),
    ("AIR_SUPPLY", "실별 급기량", BimGateId::DuctAirflow, 8.0, CheckBasis::Assumed),
    ("PIPE_HYD", "배관 수리(Q 태그)", BimGateId::HydronicPiping, 8.0, CheckBasis::Assumed),
    ("TRAY", "트레이 채움과 분전반 연결", BimGateId::TrayAndSleeves, 4.0, CheckBasis::Assumed),
    ("BWO", "벽 관통 슬리브 표식", BimGateId::TrayAndSleeves, 4.0, CheckBasis::Model),
    ("KEC", "KEC 분전반", BimGateId::TrayAndSleeves, 6.0, CheckBasis::Assumed),
    ("IFC_RT", "IFC4 왕복 요소 비교", BimGateId::OpenBimAndBudget, 5.0, CheckBasis::Model),
    ("BUDGET", "예산 대비 공사비", BimGateId::OpenBimAndBudget, 5.0, CheckBasis::Assumed),
    ("NFPC", "NFPC 103 예비 계산", BimGateId::FireProtection, 6.0, CheckBasis::Assumed),
    ("COVERAGE", "헤드 포용 범위", BimGateId::FireProtection, 6.0, CheckBasis::Assumed),
];

/// How an item came out.
enum Outcome {
    Ratio(f32),
    NotEvaluated,
    NotApplicable,
}

/// One item's result before it becomes a `CheckScore`.
struct Item {
    outcome: Outcome,
    reason: String,
    defects: Vec<BimDefect>,
    /// Defects counted but not listed (long lists are cut; mcp-7).
    hidden: usize,
    /// Of those, the critical ones (scoring-5).
    hidden_crit: usize,
    /// 2d 2.4: the elements and storey of each critical one not listed.
    cut_crit: Vec<(Vec<u64>, usize)>,
}

impl Item {
    fn ratio(r: f32, reason: String, defects: Vec<BimDefect>) -> Item {
        Item { outcome: Outcome::Ratio(r.clamp(0.0, 1.0)), reason, defects, hidden: 0, hidden_crit: 0, cut_crit: Vec::new() }
    }
    fn not_evaluated(reason: impl Into<String>) -> Item {
        Item { outcome: Outcome::NotEvaluated, reason: reason.into(), defects: Vec::new(), hidden: 0, hidden_crit: 0, cut_crit: Vec::new() }
    }
    fn not_applicable(reason: impl Into<String>) -> Item {
        Item { outcome: Outcome::NotApplicable, reason: reason.into(), defects: Vec::new(), hidden: 0, hidden_crit: 0, cut_crit: Vec::new() }
    }
}

#[allow(clippy::too_many_arguments)]
fn defect(gate: BimGateId, check: &str, code: &str, severity: DefectSeverity, ids: Vec<u64>, level: usize, pos: Option<[f32; 2]>, measured: String, threshold: String, message: String, hint: Option<String>) -> BimDefect {
    BimDefect {
        gate,
        code: code.to_string(),
        severity,
        element_ids: ids,
        level,
        position_mm: pos,
        measured,
        threshold,
        message,
        suggested_planscript: hint.filter(|s|!s.trim().is_empty()&&s.lines().all(|line|crate::planscript::parse_line(line).is_ok_and(|c|c.spec.mutates))),
        check: check.to_string(),
        z_mm: None,
        overlap_mm: None,
    }
}

/// Quality score, evaluated weight, applicable weight and model basis share of items.
pub fn aggregate(checks: &[CheckScore]) -> (f32, f32, f32, f32) {
    // scoring-14: an empty float sum is -0.0; + 0.0 makes it 0.0
    let applicable: f32 = checks.iter().filter(|c| c.basis != CheckBasis::NotApplicable).map(|c| c.weight).sum::<f32>() + 0.0;
    let evaluated: f32 = checks.iter().filter(|c| c.basis.evaluated()).map(|c| c.weight).sum::<f32>() + 0.0;
    let model: f32 = checks.iter().filter(|c| c.basis == CheckBasis::Model).map(|c| c.weight).sum::<f32>() + 0.0;
    let points: f32 = checks.iter().filter(|c| c.basis.evaluated()).map(|c| c.score).sum::<f32>() + 0.0;
    if applicable <= 0.0 {
        return (0.0, evaluated, applicable, 0.0);
    }
    (100.0 * points / applicable, evaluated, applicable, 100.0 * model / applicable)
}

/// Verdict and its reasons (Fail -> NotEvaluated -> Incomplete -> Conditional -> Pass).
/// The verdict and its reasons. `target`: the brief's target score (`None` with no brief:
/// no target is compared, 1.3). Problems a run met are not counted here: the model is
/// scored again (1.2).
pub fn verdict_for(checks: &[CheckScore], defects: &[BimDefect], target: Option<f32>) -> (Verdict, Vec<String>) {
    verdict_with(checks, defects, 0, target)
}

/// [`verdict_for`] with `crit_hidden` critical defects counted but not listed.
pub fn verdict_with(checks: &[CheckScore], defects: &[BimDefect], crit_hidden: usize, target: Option<f32>) -> (Verdict, Vec<String>) {
    let (quality, evaluated, _, _) = aggregate(checks);
    let mut reasons = Vec::new();
    let crit: Vec<&BimDefect> = defects.iter().filter(|d| d.severity == DefectSeverity::Critical).collect();
    if !crit.is_empty() {
        let codes: BTreeSet<&str> = crit.iter().map(|d| d.code.as_str()).collect();
        reasons.push(format!("심각 결함 {}건 ({})", crit.len() + crit_hidden, codes.into_iter().collect::<Vec<_>>().join(", ")));
    }
    // scoring-1: a model item below half fails; an assumed one below half leads the
    // reasons and is counted as needing a check
    // scoring-14: the lost points first, the largest loss first, never `-0.00점 (1.00)`
    let line = |c: &CheckScore| {
        let (lost, r) = loss_text(c);
        format!("{} -{lost}점 ({r}): {}", c.code, c.reason)
    };
    let by_loss = |v: &mut Vec<&CheckScore>| v.sort_by(|a, b| (b.weight * (1.0 - b.ratio)).total_cmp(&(a.weight * (1.0 - a.ratio))).then_with(|| a.code.cmp(&b.code)));
    let mut low_model: Vec<&CheckScore> = checks.iter().filter(|c| c.basis == CheckBasis::Model && c.ratio < 0.5).collect();
    by_loss(&mut low_model);
    for c in low_model {
        reasons.push(format!("모델 값 항목 비율 0.5 미만: {}", line(c)));
    }
    if let Some(target) = target.filter(|t| evaluated > 0.0 && quality + 1e-4 < *t) {
        reasons.push(format!("품질 점수 {} < 목표 {}", fmt_apart(quality, target).0, fmt_apart(quality, target).1));
    }
    let fail = !reasons.is_empty();
    let mut low_assumed: Vec<&CheckScore> = checks.iter().filter(|c| c.basis == CheckBasis::Assumed && c.ratio < 0.5).collect();
    by_loss(&mut low_assumed);
    if !low_assumed.is_empty() {
        // 2d 2.6: the items and their ratios in the line itself
        let named: Vec<String> = low_assumed.iter().map(|c| format!("{} {}", c.code, loss_text(c).1)).collect();
        let mut lead = vec![format!("확인 필요 {}건 (가정값 항목 비율 0.5 미만: {})", low_assumed.len(), named.join(", "))];
        lead.extend(low_assumed.iter().map(|c| line(c)));
        reasons.splice(0..0, lead);
    }
    let not_eval: Vec<&str> = checks.iter().filter(|c| c.basis == CheckBasis::NotEvaluated).map(|c| c.code.as_str()).collect();
    let assumed: Vec<&str> = checks.iter().filter(|c| c.basis == CheckBasis::Assumed).map(|c| c.code.as_str()).collect();
    if evaluated <= 0.0 {
        reasons.push("평가한 항목이 없음".to_string());
    } else if !not_eval.is_empty() {
        reasons.push(format!("평가 안 된 항목: {}", not_eval.join(", ")));
    }
    if evaluated > 0.0 && !assumed.is_empty() {
        // 2d 2.6: "판정은 조건부" only when the verdict is
        reasons.push(if fail || !not_eval.is_empty() {
            format!("가정값으로 계산한 항목: {}", assumed.join(", "))
        } else {
            format!("가정값으로 계산한 항목이 있어 판정은 조건부: {}", assumed.join(", "))
        });
    }
    // sleeves left out by the brief: say how many crossings are not marked
    for c in checks.iter().filter(|c| c.code == "BWO" && c.basis == CheckBasis::NotApplicable && c.reason.starts_with("벽 관통")) {
        reasons.push(c.reason.clone());
    }
    // every item below 1, the largest loss first
    let mut lost: Vec<&CheckScore> = checks.iter().filter(|c| c.basis.evaluated() && c.ratio < 1.0 && c.ratio >= 0.5).collect();
    by_loss(&mut lost);
    for c in lost {
        reasons.push(line(c));
    }
    // 4C W4 (owner decision, question 1): an item to confirm (incomer above 800AT)
    // never passes outright and costs no points
    let confirm: Vec<&BimDefect> = defects.iter().filter(|d| d.code == "KEC_SUPPLY_CONFIRM").collect();
    for d in &confirm {
        reasons.push(format!("확인 항목: {}", d.message));
    }
    let v = if fail {
        Verdict::Fail
    } else if evaluated <= 0.0 {
        Verdict::NotEvaluated
    } else if !not_eval.is_empty() {
        Verdict::Incomplete
    } else if !assumed.is_empty() || !confirm.is_empty() {
        Verdict::Conditional
    } else {
        Verdict::Pass
    };
    (v, reasons)
}

/// One run of a record as the check sees it (1.1).
struct Run {
    rb: crate::brief::ResolvedBrief,
    levels: crate::model::Storeys,
    run_no: usize,
    label: String,
    /// The storeys of the group the run made (storeys-8).
    made: Vec<usize>,
}

/// "2층", or "1층~3층" for a range of storeys (by name, 2d 2.6).
pub fn storeys_label(p: &Project, r: &crate::model::Storeys) -> String {
    let name = |l: usize| p.levels.get(l).map_or(format!("{}층", l + 1), |x| x.name.replace(['\r','\n'], " "));
    // The run can lose a middle floor after CLEAR. Only compress a contiguous
    // slice in elevation order (level indices can differ from height order).
    if r.len() > 1 {
        let all = crate::model::Storeys((0..p.levels.len()).collect()).with(&crate::model::Storeys::default(), p);
        if !all.0.windows(r.len()).any(|ls| ls == r.0.as_slice()) {
            return r.iter().map(name).collect::<Vec<_>>().join(", ");
        }
    }
    match (r.lowest(), r.top()) {
        (Some(a), Some(b)) if a != b => format!("{}~{}", name(a), name(b)),
        (Some(a), _) => name(a),
        _ => String::new(),
    }
}

/// The storey names of a list, joined.
pub fn storey_names(p: &Project, ls: &[usize]) -> String {
    ls.iter().map(|&l| p.levels.get(l).map_or(format!("{}층", l + 1), |x| x.name.clone())).collect::<Vec<_>>().join(", ")
}

fn run_class(k: &Kind) -> Option<crate::mepnet::RunClass> {
    use crate::mepnet::RunClass;
    match k {
        Kind::Duct { sys, .. } => Some(RunClass::Duct(*sys)),
        Kind::Pipe { sys, .. } => Some(RunClass::Pipe(*sys)),
        Kind::Tray { sys, .. } => Some(RunClass::Tray(*sys)),
        _ => None,
    }
}

/// What an element is, in one word, for clash and clearance lines (2e 3.4).
pub fn body_word(k: &Kind) -> &'static str {
    match k {
        Kind::Duct { .. } => "덕트",
        Kind::Pipe { .. } => "배관",
        Kind::Tray { .. } => "트레이",
        Kind::Equip { .. } => "장비",
        Kind::Panel { .. } => "분전반",
        Kind::Terminal { .. } => "디퓨저",
        Kind::Light { .. } => "조명",
        Kind::Sprinkler { .. } => "헤드",
        Kind::Column { .. } => "기둥",
        Kind::Wall { .. } => "벽",
        _ => "요소",
    }
}

/// `2층 배관 #331`: the name of an element in clash and clearance lines.
pub fn body_label(proj: &Project, id: u64) -> String {
    match proj.get(id) {
        Some(e) => format!("{} {} #{id}", proj.level_name(e.level), body_word(&e.kind)),
        None => format!("#{id}"),
    }
}

/// An element of a building service (runs, fixtures, equipment).
fn is_mep(k: &Kind) -> bool {
    matches!(k, Kind::Duct { .. } | Kind::Pipe { .. } | Kind::Tray { .. } | Kind::Terminal { .. } | Kind::Equip { .. } | Kind::Sprinkler { .. } | Kind::Light { .. } | Kind::Panel { .. })
}

/// The gap from a run to the nearest thing it could hit (1.2, 2e 3.4): the partners of the
/// pair table on every storey by absolute height (unconnected pieces, parallel walls, equipment and
/// panels it does not end at, columns, fixtures of other storeys), the vertical links of
/// other systems and the reference boxes, named as the clash lines name them.
/// `(mm, what)`; infinite when nothing is within 3 m.
fn clearance_of(proj: &Project, id: u64, obstacles: &[([f32; 3], [f32; 3])], names: &[String], links: &[crate::mepnet::VerticalLink]) -> Option<(f32, String)> {
    let e = proj.get(id)?;
    let class = run_class(&e.kind)?;
    let me = body_of(proj, e)?;
    let elev = proj.levels.get(e.level).map_or(0.0, |l| l.elev);
    // 2d 2.5: turned rectangles, a run widened across its width only; the plan gap and
    // the height gap together
    let gap = |q: &crate::mepnet::Quad, z0: f32, z1: f32| -> f32 {
        let h = crate::mepnet::quad_gap(&me.quad, q);
        let v = (z0 - me.z1).max(me.z0 - z1).max(0.0);
        (h * h + v * v).sqrt()
    };
    let mut best = (f32::INFINITY, String::new());
    let mut take = |g: f32, what: String| {
        if g < best.0 {
            best = (g, what);
        }
    };
    let mine = crate::clash::own_solid(proj, e)?;
    let (a, b, _) = mine.line?;
    let dir = (b-a).norm();
    let mut wall = None;
    for o in proj.elements.iter().filter(|o| o.id != id) {
        let Some(s) = crate::clash::own_solid(proj, o) else { continue };
        let q = crate::mepnet::Quad(s.foot);
        let dz = s.z.1.min(me.z1) - s.z.0.max(me.z0);
        match &o.kind {
            Kind::Wall { a, b, .. } => {
                if (*b-*a).norm().perp().dot(dir).abs() > 15f32.to_radians().sin() { continue; }
                if let Some(depth) = crate::clash::overlap(&mine.foot, &s.foot).filter(|_| dz > 0.0) {
                    wall = Some((0.0, format!("벽 #{} 속 {depth:.0} mm", o.id)));
                }
            }
            Kind::Terminal { .. } | Kind::Light { .. } | Kind::Sprinkler { .. } if o.level == e.level => continue,
            Kind::Equip { .. } | Kind::Panel { .. } if crate::clash::joined(&mine, &s) => continue,
            _ if run_class(&o.kind) == Some(class) && dz >= -10.0 && crate::clash::joined(&mine, &s) => continue,
            _ => {}
        }
        take(gap(&q, s.z.0, s.z.1), body_label(proj, o.id));
    }
    if wall.is_some() { return wall; }
    for l in links.iter().filter(|l| l.level == e.level && l.class != class) {
        let (hx, hy) = if l.along_x { (l.h * 0.5, l.w * 0.5) } else { (l.w * 0.5, l.h * 0.5) };
        take(gap(&crate::mepnet::rect_quad(l.p, hx, hy, 0.0), elev + l.z_bot, elev + l.z_top), format!("수직 연결 #{}-#{}", l.run, l.fixture.or(l.other_run).unwrap_or(l.run)));
    }
    for (k, o) in obstacles.iter().enumerate() {
        take(gap(&crate::mepnet::box_quad(o.0[0], o.0[1], o.1[0], o.1[1]), o.0[2], o.1[2]), names[k].clone());
    }
    Some(if best.0 <= 3000.0 { best } else { (f32::INFINITY, String::new()) })
}

/// What a body of the model is for clash and clearance checks (2e 3.1).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BodyCat {
    /// A duct, pipe or tray piece.
    Piece,
    /// A diffuser, light or sprinkler head.
    Fixture,
    /// Equipment or a panel.
    Equip,
    Column,
    Wall,
}

/// The turned plan rectangle and absolute height range of an element (2d 2.5): a run is
/// as long as it is (no end caps) and as wide as its width or outer diameter, equipment
/// from `EquipType::base()`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Body {
    pub quad: crate::mepnet::Quad,
    pub z0: f32,
    pub z1: f32,
    pub cat: BodyCat,
}

pub fn body_of(proj: &Project, e: &crate::model::Element) -> Option<Body> {
    let s = crate::clash::own_solid(proj, e)?;
    let cat = match e.kind {
        Kind::Wall { .. } => BodyCat::Wall,
        Kind::Column { .. } => BodyCat::Column,
        Kind::Equip { .. } | Kind::Panel { .. } => BodyCat::Equip,
        Kind::Duct { .. } | Kind::Tray { .. } | Kind::Pipe { .. } => BodyCat::Piece,
        _ => BodyCat::Fixture,
    };
    Some(Body { quad: crate::mepnet::Quad(s.foot), z0: s.z.0, z1: s.z.1, cat })
}

/// Lost points and ratio of an item, with as many decimals (2 to 6) as it takes for
/// a ratio below 1 not to read 1.00 and a loss not to read 0.00 (scoring-14).
pub fn loss_text(c: &CheckScore) -> (String, String) {
    let lost = c.weight * (1.0 - c.ratio);
    for d in 2..=6 {
        let (l, r) = (format!("{lost:.d$}"), format!("{:.d$}", c.ratio));
        let zero = l.trim_start_matches(['0', '.']).is_empty();
        if !(c.ratio < 1.0 && (zero || r.starts_with('1'))) {
            return (l, r);
        }
    }
    (format!("{lost:.6}"), format!("{:.6}", c.ratio))
}

/// Two numbers written with enough decimals to show they differ (mcp-19: never
/// `98.4 < 목표 98.4`).
pub fn fmt_apart(a: f32, b: f32) -> (String, String) {
    for d in 1..=4 {
        let (x, y) = (format!("{a:.d$}"), format!("{b:.d$}"));
        if x != y {
            return (x, y);
        }
    }
    (format!("{a}"), format!("{b}"))
}

/// Largest actual row or intra-row pitch, bounded below by the room
/// dimension divided by the number of cells. Corridors use the same rule.
pub fn max_diffuser_spacing(proj: &Project, levels: Option<&crate::model::Storeys>) -> Option<(f32, String, usize)> {
    let mut best: Option<(f32, String, usize)> = None;
    for r in proj.elements.iter().filter(|e| levels.is_none_or(|l| l.contains(&e.level))) {
        let Kind::Room { a, b, name, .. } = &r.kind else { continue };
        let (lo, hi) = (crate::model::p2(a.x.min(b.x), a.y.min(b.y)), crate::model::p2(a.x.max(b.x), a.y.max(b.y)));
        let pts: Vec<P2> = proj
            .elements
            .iter()
            .filter(|e| e.level == r.level)
            .filter_map(|e| match &e.kind {
                Kind::Terminal { p, sys: crate::model::DuctSys::Supply, .. } if p.x > lo.x && p.x < hi.x && p.y > lo.y && p.y < hi.y => Some(*p),
                _ => None,
            })
            .collect();
        if pts.is_empty() {
            continue;
        }
        let (w,d)=(hi.x-lo.x,hi.y-lo.y);
        let mut points:Vec<_>=pts.into_iter().map(|p|if w>=d{(p.y,p.x)}else{(p.x,p.y)}).collect();
        points.sort_by(|a,b|a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1)));
        let pitch=|v:&[f32],length:f32|v.windows(2).map(|p|p[1]-p[0]).fold(length/v.len() as f32,f32::max);
        let mut sides=vec![];
        let mut s=0.0f32;
        for row in points.chunk_by(|a,b|(a.0-b.0).abs()<1.) {
            sides.push(row[0].0);
            let mut along:Vec<_>=row.iter().map(|p|p.1).collect();
            along.sort_by(f32::total_cmp);
            s=s.max(pitch(&along,w.max(d)));
        }
        s=s.max(pitch(&sides,w.min(d)));
        if best.as_ref().is_none_or(|(bs, _, _)| s > *bs) {
            best = Some((s, name.clone(), r.level));
        }
    }
    best
}

/// Evaluate the gates on the whole project with no brief.
pub fn evaluate_bim_gates(proj: &Project, cfg: &BimCheckConfig) -> BimScorecard {
    evaluate_gates(&GateInput::plain(proj, cfg))
}

/// Evaluate the gates on the whole project with reference obstacles `[min, max]` (mm).
pub fn evaluate_bim_gates_with_obstacles(proj: &Project, cfg: &BimCheckConfig, ref_obstacles: &[([f32; 3], [f32; 3])]) -> BimScorecard {
    evaluate_gates(&GateInput { obstacles: ref_obstacles, ..GateInput::plain(proj, cfg) })
}

/// Evaluate every item for one input.
/// A stored plan failure remains a fact about the run. Recheck only
/// diagnostics for which the original run recorded enough geometry.
pub(crate) fn current_issues(p:&Project,obstacles:&[([f32;3],[f32;3])],issues:&[PipelineIssue])->Vec<PipelineIssue>{
    let mut unserved=None;
    let mut links=None;
    let names=obstacle_names(obstacles.len(),None);
    let mut result=Vec::new();
    for src in issues{
        let mut i=src.clone();
        if i.source==IssueSource::Model&&!i.ids.is_empty(){
            let original=i.ids.len();
            match i.kind{
                IssueKind::Unreached=>{
                    let ids=unserved.get_or_insert_with(||crate::mepnet::connectivity(p).unserved.into_iter().flat_map(|(_,_,_,v)|v).collect::<BTreeSet<_>>());
                    // Missing endpoints cannot prove a successful connection.
                    i.ids.retain(|id|p.get(*id).is_none()||ids.contains(id));
                }
                IssueKind::Blocked|IssueKind::TieIn=>{
                    let links=links.get_or_insert_with(||crate::mepnet::vertical_links(p));
                    i.ids.retain(|id|clearance_of(p,*id,obstacles,&names,links).is_none_or(|(gap,_)|gap<0.5));
                }
                IssueKind::DuctHeight=>if let Some(limit)=i.height_limit{
                    i.ids.retain(|id|p.get(*id).is_some_and(|e|matches!(e.kind,Kind::Duct{h,..} if h>limit+0.5)));
                },
                _=>{}
            }
            if i.ids.is_empty(){continue;}
            if i.ids.len()!=original{i.message=format!("현재 모델에서 남은 문제 {}개",i.ids.len());}
        }
        result.push(i);
    }
    result
}

pub fn evaluate_gates(inp: &GateInput) -> BimScorecard {
    let full = inp.proj;
    let cfg = inp.cfg;
    // 2f 1: the record is a table, one row per storey a run made; a run on its own is
    // scored with a table of that run alone (the same function either way)
    let single;
    let table: Option<&crate::runtable::RunTable> = match (inp.table, inp.brief) {
        (Some(t), _) => Some(t),
        (None, Some(rb)) => {
            let lv = inp.levels.clone().unwrap_or_else(|| crate::autobim::run_storeys(full, rb.brief.level, rb.brief.levels.max(1), false));
            let mut t = crate::runtable::RunTable::single(full, rb, &lv, inp.issues);
            t.building.ref_boxes = rb.brief.ref_obstacles.clone();
            t.building.ref_ifc_boxes = rb.ifc_boxes;
            t.building.ref_ifc_owner = rb.ifc_owner.clone();
            t.building.ref_coverings = rb.brief.ref_coverings.clone();
            t.building.ref_slabs = rb.brief.ref_slabs.clone();
            single = t;
            Some(&single)
        }
        (None, None) => None,
    };
    let has_rows = table.is_some_and(|t| !t.rows.is_empty());
    let runs: Vec<Run> = table
        .map(|t| {
            t.groups()
                .into_iter()
                .map(|(rb, levels, run_no, made)| {
                    let label = format!("{} 실행", storeys_label(full, &levels));
                    Run { rb, levels, run_no, label, made }
                })
                .collect()
        })
        .unwrap_or_default();
    let issues_owned: Vec<PipelineIssue> = match inp.table {
        Some(t) => t.live_issues(),
        None => inp.issues.to_vec(),
    };

    let obstacles_owned: Vec<([f32; 3], [f32; 3])> = match inp.table {
        Some(t) => t.obstacles(full),
        None => inp.obstacles.to_vec(),
    };
    let obstacles: &[([f32; 3], [f32; 3])] = &obstacles_owned;
    let live=current_issues(full,obstacles,&issues_owned);
    let issues:&[PipelineIssue]=&live;
    let ob_names = match inp.table {
        Some(t) => t.obstacle_names(obstacles.len()),
        None => obstacle_names(obstacles.len(), inp.brief),
    };
    let row = |l: usize| table.and_then(|t| t.row(l));
    // storeys given with no brief: what is outside them is told by storey
    let levels_only: Option<&crate::model::Storeys> = inp.levels.as_ref().filter(|_| table.is_none());
    let in_target = |l: usize| row(l).is_some() || levels_only.is_some_and(|r| r.contains(&l));
    let targets: Vec<crate::model::Storeys> = runs.iter().map(|r| r.levels.clone()).chain(levels_only.cloned()).collect();
    // the whole building is scored; a storey outside the runs is scored on what it has:
    // with no MEP at all, the MEP items do not look at it
    let mep_scope: Cow<Project> = if targets.is_empty() {
        Cow::Borrowed(full)
    } else {
        let with_mep: BTreeSet<usize> = full.elements.iter().filter(|e| is_mep(&e.kind)).map(|e| e.level).collect();
        // 2c 1.1: what reaches into a run's storeys stays, so the clash checks see it
        let reach: BTreeSet<u64> = targets.iter().flat_map(|r| crate::autobim::reaching_elements(full, r)).map(|r| r.id).collect();
        if full.elements.iter().any(|e| !in_target(e.level) && !with_mep.contains(&e.level) && !reach.contains(&e.id)) {
            let mut p = full.clone();
            p.elements.retain(|e| in_target(e.level) || with_mep.contains(&e.level) || reach.contains(&e.id));
            Cow::Owned(p)
        } else {
            Cow::Borrowed(full)
        }
    };
    let proj: &Project = &mep_scope;
    let is_duct = |k: &Kind| matches!(k, Kind::Duct { .. } | Kind::Terminal { .. });
    let is_hw = |k: &Kind| matches!(k, Kind::Pipe { sys: crate::model::PipeSys::HwSupply | crate::model::PipeSys::HwReturn, .. }
        | Kind::Equip { et: crate::model::EquipType::Pump | crate::model::EquipType::Chiller | crate::model::EquipType::Ahu, .. });
    let is_fire = |k: &Kind| matches!(k, Kind::Sprinkler { .. } | Kind::Pipe { sys: crate::model::PipeSys::Fire, .. });
    let is_tray = |k: &Kind| matches!(k, Kind::Tray { .. } | Kind::Light { .. });
    let is_run = |k: &Kind| matches!(k, Kind::Duct { .. } | Kind::Pipe { .. } | Kind::Tray { .. });
    let is_air = |k: &Kind| is_duct(k) || matches!(k, Kind::Equip { et: crate::model::EquipType::Ahu, .. });
    // 2f 1.4: the storeys scored for each system: a storey with a row when its run has
    // the system, a storey with no row when it has elements of it. Each item counts the
    // elements and rooms of those storeys only.
    let n_levels = full.levels.len();
    let sys_on: BTreeMap<usize, [bool; 5]> = {
        let mut m: BTreeMap<usize, [bool; 5]> = BTreeMap::new();
        for e in &full.elements {
            let x = m.entry(e.level).or_default();
            x[0] |= is_air(&e.kind);
            x[1] |= is_fire(&e.kind);
            x[2] |= is_tray(&e.kind);
            x[3] |= is_run(&e.kind);
            // An air-side AHU is required even on a floor whose brief excludes
            // all pipework. Actual water plant/lines and hand-drawn floors still count.
            let air_only = row(e.level).is_some_and(|r| r.include_duct && !r.include_pipe)
                && matches!(e.kind, Kind::Equip { et: crate::model::EquipType::Ahu, .. });
            x[4] |= (is_hw(&e.kind) && !air_only) || (row(e.level).is_none() && is_duct(&e.kind));
        }
        m
    };
    let included = |l: usize, r: &crate::runtable::Row| {
        let water = (r.include_duct && r.include_pipe) || sys_on.get(&l).is_some_and(|x| x[4]);
        [r.include_duct, r.include_pipe, r.include_tray, r.include_sleeves, water]
    };
    let scored = |k: usize| -> Vec<usize> {
        (0..n_levels)
            .filter(|&l| match row(l) {
                Some(r) => included(l, r)[k],
                None => sys_on.get(&l).is_some_and(|x| x[k]),
            })
            .collect()
    };
    let (sc_duct, sc_pipe, sc_tray, sc_sleeves) = (scored(0), scored(1), scored(2), scored(3));
    let sc_hw = scored(4);
    let off_of = |sc: &[usize]| -> Vec<usize> { (0..n_levels).filter(|l| !sc.contains(l)).collect() };
    let (off_duct, off_pipe, off_tray) = (off_of(&sc_duct), off_of(&sc_pipe), off_of(&sc_tray));
    // the storeys whose run left the system out (what the reasons name)
    let left_out = |k: usize| -> Vec<usize> { (0..n_levels).filter(|&l| row(l).is_some_and(|r| !included(l, r)[k])).collect() };
    let off_all3: Vec<usize> = left_out(0).into_iter().filter(|l| left_out(1).contains(l) && left_out(2).contains(l)).collect();
    let mask = |v: &[usize]| v.iter().filter(|&&l| l < 64).fold(0u64, |m, &l| m | (1u64 << l));
    // the item on the storeys scored: the rest's elements of the system and rooms go
    let without = |p: &Project, off: &[usize], drop: &dyn Fn(&Kind) -> bool| -> Project {
        let mut q = p.clone();
        q.elements.retain(|e| !(off.contains(&e.level) && (drop(&e.kind) || matches!(e.kind, Kind::Room { .. }))));
        q
    };
    let note_off = |mut it: Item, off: &[usize], what: &str| -> Item {
        if !off.is_empty() {
            it.reason = format!("{} / {}은 브리프에서 {what} 제외", it.reason, storey_names(full, off));
        }
        it
    };
    let rooms_on = |off: &[usize]| full.elements.iter().filter(|e| off.contains(&e.level) && !in_target(e.level) && matches!(e.kind, Kind::Room { .. })).count();
    let scoped = |proj: &Project, k: usize, sc: &[usize], what: &str, drop: &dyn Fn(&Kind) -> bool, eval: &dyn Fn(&Project) -> Item, none: &dyn Fn() -> Item| -> Item {
        if sc.is_empty() {
            return if has_rows { Item::not_applicable(format!("브리프에서 {what} 제외")) } else { none() };
        }
        let off = off_of(sc);
        if off.is_empty() {
            return eval(proj);
        }
        let mut it = note_off(eval(&without(proj, &off, drop)), &left_out(k), what);
        if k == 0 {
            let n = rooms_on(&off);
            if n > 0 {
                it.reason.push_str(&format!(" (덕트 없는 층의 실 {n}개 뺌)"));
            }
        }
        it
    };
    let opts = crate::mepnet::ConnOpts { no_duct_at: mask(&off_duct), no_pipe_at: mask(&off_pipe), no_tray_at: mask(&off_tray), ..Default::default() };
    let conn = crate::mepnet::connectivity_with(proj, &opts);
    let links = crate::mepnet::vertical_links(proj);
    let riser_summary = crate::mepnet::riser_check_summary(proj);

    let all_out = has_rows && sc_duct.is_empty() && sc_pipe.is_empty() && sc_tray.is_empty() && sc_hw.is_empty();
    // 2d 1.1: the supply pressure is the building's: the lowest one given (and which
    // storeys), else the assumed value
    let many_runs = table.is_some_and(|t| t.rows.iter().map(|r| r.run_no).collect::<BTreeSet<_>>().len() > 1);
    let given_mpa: Option<(f32, String)> = table.and_then(|t| t.pressure().and_then(|s| s.value.map(|m| (m as f32, t.run_label(s.run_no, full)))));
    let fire_cfg = match &given_mpa {
        Some((m, _)) => BimCheckConfig { fire_supply_mpa: Some(*m), ..cfg.clone() },
        None if table.is_some() => BimCheckConfig { fire_supply_mpa: None, ..cfg.clone() },
        None => cfg.clone(),
    };
    let mut draft;
    let fire_input = if let Some(t) = table.filter(|t| **t != proj.run_table) {
        draft = proj.clone();
        draft.run_table = t.clone();
        &draft
    } else {
        proj
    };
    // brief-13: the reference IFC's ceilings; 2d 4.2: the floor kinds among the boxes
    let coverings: Vec<([f32; 3], [f32; 3])> = table.map(|t| t.building.ref_coverings.clone()).unwrap_or_default();
    let slabs: Vec<([f32; 3], [f32; 3])> = table.map(|t| t.building.ref_slabs.clone()).unwrap_or_default();
    // 2e 2: every riser once, by system and spot; a riser whose storey's row has its
    // system (a run made it with that system) is the run's, others are drawn by hand
    let groups = crate::mepnet::riser_groups(full);
    // the storeys each riser still has to pass, and what is in the way (slabs let it by)
    let path_boxes: Vec<([f32; 3], [f32; 3])> = obstacles.iter().filter(|b| !within_slab(b, &slabs)).copied().collect();
    let gaps = crate::mepnet::riser_gaps(full, &groups, cfg.clash_tolerance_mm.max(0.0), &path_boxes);
    let in_table = |l: usize, c: crate::mepnet::RunClass| {
        row(l).is_some_and(|r| match c.kind() {
            crate::mepnet::RunKind::Duct => r.include_duct,
            crate::mepnet::RunKind::Pipe => r.include_pipe,
            crate::mepnet::RunKind::Tray => r.include_tray,
        })
    };
    let budget_shares: Option<Vec<BudgetShare>> = table.map(|t| {
        t.building
            .budgets
            .iter()
            .filter(|s| s.levels.iter().any(|l| in_target(*l)))
            .map(|s| BudgetShare { amount: s.value, levels: s.levels.clone(), from: t.run_label(s.run_no, full) })
            .collect()
    });
    let air_none = || Item::not_evaluated(format!("덕트, 디퓨저, AHU 없음 (실 {}개)", full.elements.iter().filter(|e| matches!(e.kind, Kind::Room { .. })).count()));
    let items: Vec<Item> = vec![
        eval_arch(full, has_rows),
        eval_brief(full, &runs, table),
        if all_out { Item::not_applicable("브리프가 덕트, 배관, 트레이를 모두 제외") } else { note_off(eval_conn(proj, &conn, &links, &riser_summary, &groups, &gaps, &in_table), &off_all3, "덕트, 배관, 트레이") },
        if all_out { Item::not_applicable("브리프가 덕트, 배관, 트레이를 모두 제외") } else { note_off(eval_clash(full, cfg, obstacles, &ob_names, &coverings, &slabs, &links, &groups, &gaps, &in_table), &off_all3, "덕트, 배관, 트레이") },
        scoped(proj, 0, &sc_duct, "덕트", &is_duct, &|p| eval_duct_vel(p, cfg), &|| eval_duct_vel(proj, cfg)),
        scoped(proj, 0, &sc_duct, "덕트", &is_duct, &eval_air_supply, &air_none),
        if has_rows && sc_hw.is_empty() { Item::not_applicable("브리프에서 덕트 또는 배관 제외 (냉온수 배관 없음)") } else { scoped(proj, 4, &sc_hw, "냉온수", &is_hw, &|p| eval_pipe_hyd(p, cfg), &|| eval_pipe_hyd(proj, cfg)) },
        scoped(proj, 2, &sc_tray, "트레이", &is_tray, &|p| eval_tray(p, cfg, &conn), &|| eval_tray(proj, cfg, &conn)),
        if all_out {
            Item::not_applicable("브리프가 덕트, 배관, 트레이를 모두 제외")
        } else if has_rows && sc_sleeves.is_empty() {
            // scoring-2: left out like a system, with the count of what is not marked
            Item::not_applicable(format!("벽 관통 {}곳 표식 없음 (브리프에서 뺌)", mepeng::wall_sleeves(proj, cfg.bwo_margin_mm).len()))
        } else {
            scoped(proj, 3, &sc_sleeves, "슬리브", &is_run, &|p| eval_bwo(p, cfg), &|| eval_bwo(proj, cfg))
        },
        eval_kec(proj),
        // 2d 2.6 (verdict-11): the round trip is the whole building's
        eval_ifc_rt(full),
        eval_budgets(full, table.unwrap_or(&full.run_table), budget_shares.as_deref(), inp.levels.as_ref(), cfg,
            std::ptr::eq(proj, full).then_some(links.as_slice())),
        scoped(fire_input, 1, &sc_pipe, "배관(소화)", &|_| true, &|p| eval_nfpc(p, &fire_cfg), &|| eval_nfpc(fire_input, &fire_cfg)),
        scoped(fire_input, 1, &sc_pipe, "배관(소화)", &|_| true, &eval_coverage, &|| eval_coverage(fire_input)),
    ];

    let mut checks = Vec::new();
    let mut all_defects: Vec<BimDefect> = Vec::new();
    let mut hidden = 0usize;
    let mut hidden_crit = 0usize;
    let mut gate_hidden: BTreeMap<&str, usize> = BTreeMap::new();
    let mut cut_crit: Vec<(Vec<u64>, usize)> = Vec::new();
    for ((code, title, gate, weight, basis), it) in CHECKS.iter().zip(items) {
        let (basis, ratio) = match it.outcome {
            Outcome::Ratio(r) => (*basis, r),
            Outcome::NotEvaluated => (CheckBasis::NotEvaluated, 0.0),
            Outcome::NotApplicable => (CheckBasis::NotApplicable, 0.0),
        };
        checks.push(CheckScore {
            code: code.to_string(),
            title: title.to_string(),
            gate: *gate,
            weight: *weight,
            basis,
            ratio,
            score: weight * ratio,
            reason: it.reason,
        });
        all_defects.extend(it.defects);
        hidden += it.hidden;
        hidden_crit += it.hidden_crit;
        cut_crit.extend(it.cut_crit);
        *gate_hidden.entry(gate.code()).or_insert(0) += it.hidden_crit;
    }

    // 2d 2.2: diffuser places a run left empty, counted on the model: still empty when no
    // supply diffuser of the storey is in the cell (2g 5.2). 2g 5.1: the places of every
    // storey's run are in its row of the table; the issues give this run's storeys
    let mut cells: Vec<(usize, FixtureCell)> = issues.iter().filter(|i| i.kind == IssueKind::Fixtures).filter_map(|i| Some((i.level?, i.cell.clone()?))).collect();
    let in_issues: BTreeSet<usize> = issues.iter().filter_map(|i| i.level).collect();
    if let Some(t) = table {
        cells.extend(t.rows.iter().filter(|r| !in_issues.contains(&r.level) && r.include_duct).flat_map(|r| r.empty_cells.iter().map(move |c| (r.level, c.clone()))));
    }
    let mut empty_cells: BTreeMap<(usize, String, String), (usize, usize, [f32; 2])> = BTreeMap::new();
    let filled = filled_fixture_cells(proj, &cells);
    for (i, (l, c)) in cells.iter().enumerate() {
        let l = *l;
        if !filled.contains(&i) && l < proj.levels.len() {
            let e = empty_cells.entry((l, c.room.clone(), c.kind.clone())).or_insert((0, c.planned, c.at));
            e.0 += 1;
        }
    }
    for ((l, room, kind), (n, planned, at)) in &empty_cells {
        let sev = if in_target(*l) { DefectSeverity::Critical } else { DefectSeverity::Warning };
        all_defects.push(defect(BimGateId::MepConnectivity, "CONN", "FIXTURE_NO_ROOM", sev, vec![], *l, Some(*at), format!("{n}개"), "0".into(), format!("{} {room} {kind} {planned}개 중 {n}개 없음 (실행이 놓지 못한 자리)", full.level_name(*l)), None));
    }
    // 1.2: a piece a router called blocked is a fault only where the model overlaps
    // (gate 3 says so); otherwise it is a clearance warning with the real gap
    let crit_ids: BTreeSet<u64> = all_defects.iter().filter(|d| d.severity == DefectSeverity::Critical).flat_map(|d| d.element_ids.iter().copied()).chain(cut_crit.iter().flat_map(|c| c.0.iter().copied())).collect();
    let mut stacked = BTreeMap::new();
    // Keep the router evidence for measured clearance warnings even if the obstruction is gone.
    if issues_owned.iter().any(|i| i.kind == IssueKind::Blocked) {
        for (a,b,_,_) in stacked_runs(full) {
            stacked.entry(a).or_insert(b);
            stacked.entry(b).or_insert(a);
        }
    }
    for i in issues_owned.iter().filter(|i| i.kind == IssueKind::Blocked) {
        for id in i.ids.iter().filter(|id| !crit_ids.contains(id)) {
            if let Some((gap, near)) = stacked.get(id).map(|other| (0.0, format!("같은 계통 #{other}와 겹침"))).or_else(|| clearance_of(full, *id, obstacles, &ob_names, &links)) {
                let e = proj.get(*id);
                let at = e.and_then(|e| match &e.kind {
                    Kind::Duct { a, b, .. } | Kind::Pipe { a, b, .. } | Kind::Tray { a, b, .. } => Some([(a.x + b.x) * 0.5, (a.y + b.y) * 0.5]),
                    _ => None,
                });
                let lvl = e.map_or(i.level.unwrap_or(0), |e| e.level);
                let what = if stacked.contains_key(id) || near.starts_with("벽 #") { near.clone() } else if gap.is_finite() { format!("{near}까지 틈 {gap:.0} mm") } else { "가까운 것 없음".to_string() };
                // 2d 2.4: touching is not "no overlap"
                let msg = if stacked.contains_key(id) || near.starts_with("벽 #") { format!("경로 찾기가 막힘으로 본 #{id}: {near} (틈 0 mm, 간격 부족)") } else if gap.is_finite() && gap < 0.5 { format!("경로 찾기가 막힘으로 본 #{id}: {near}에 닿아 있음 (틈 0 mm, 간격 부족)") } else { format!("경로 찾기가 막힘으로 본 #{id}: 지금 모델에서 겹치지 않음, {what} (간격 부족)") };
                all_defects.push(defect(BimGateId::ClashClearance, "CLASH", "ROUTE_CLEARANCE", DefectSeverity::Warning, vec![*id], lvl, at, what.clone(), if gap < 0.5 { "닿음".into() } else { "겹침 없음".into() }, msg, None));
            }
        }
    }
    let gates: Vec<GateScore> = BimGateId::ALL
        .iter()
        .map(|&g| {
            let mine: Vec<&CheckScore> = checks.iter().filter(|c| c.gate == g).collect();
            let defects: Vec<BimDefect> = all_defects.iter().filter(|d| d.gate == g).cloned().collect();
            let n_crit = defects.iter().filter(|d| d.severity == DefectSeverity::Critical).count() + gate_hidden.get(g.code()).copied().unwrap_or(0);
            let crit = n_crit > 0;
            let passed = !crit && mine.iter().all(|c| c.basis == CheckBasis::NotApplicable || (c.basis.evaluated() && c.ratio >= 0.7));
            // a failed gate says why
            let mut why: Vec<String> = Vec::new();
            if crit {
                why.push(format!("심각 결함 {n_crit}건"));
            }
            for c in &mine {
                match c.basis {
                    CheckBasis::NotEvaluated => why.push(format!("{} 평가 안 됨", c.code)),
                    CheckBasis::Model | CheckBasis::Assumed if c.ratio < 0.7 => why.push(format!("{} 비율 {:.2} < 0.70", c.code, c.ratio)),
                    _ => {}
                }
            }
            let items = mine.iter().map(|c| format!("{} {}: {}", c.code, c.basis.label(), c.reason)).collect::<Vec<_>>().join(" / ");
            GateScore {
                gate: g,
                title: g.title().to_string(),
                weight: g.weight(),
                score: mine.iter().map(|c| c.score).sum(),
                passed,
                summary: if passed { items } else { format!("불합격 ({}) / {items}", why.join(", ")) },
                defects,
            }
        })
        .collect();

    let mut defects = all_defects;
    defects.sort_by(|a, b| b.severity.cmp(&a.severity).then_with(|| a.gate.cmp(&b.gate)).then_with(|| a.code.cmp(&b.code)));
    let mut seen_hints: BTreeSet<String> = BTreeSet::new();
    let mut repair_planscript_hints: Vec<String> = Vec::new();
    for d in &defects {
        if let Some(hint) = &d.suggested_planscript {
            let trimmed = hint.trim();
            if !trimmed.is_empty() && seen_hints.insert(trimmed.to_string()) {
                repair_planscript_hints.push(trimmed.to_string());
            }
        }
    }
    // 2d 2.4: an info line is not a fault
    let infos = defects.iter().filter(|d| d.severity == DefectSeverity::Info).count();
    let defect_total = defects.len() - infos + hidden;
    let (quality, evaluated_weight, _, model_basis_pct) = aggregate(&checks);
    // 1.3: no brief, no target; 2d 1.1: the highest target of the runs that keep storeys
    let top: Option<(f32, String)> = table.and_then(|t| t.target().and_then(|s| s.value.map(|v| (v as f32, t.run_label(s.run_no, full)))));
    let target = top.as_ref().map(|t| t.0);
    let (verdict, mut verdict_reasons) = verdict_with(&checks, &defects, hidden_crit, target);
    if let Some((t, from)) = top.filter(|_| many_runs) {
        for r in verdict_reasons.iter_mut().filter(|r| r.contains("< 목표")) {
            r.push_str(&format!(" ({from}의 목표 {t:.1})"));
        }
    }
    if let (Some((m, from)), true) = (given_mpa, many_runs) {
        verdict_reasons.push(format!("급수압 {m:.2} MPa ({from}의 값, 건물 전체에 씀)"));
    }
    // 1.1: the critical faults of each storey outside the runs, by storey
    if !targets.is_empty() {
        let mut by: BTreeMap<usize, (usize, BTreeSet<String>)> = BTreeMap::new();
        // 2d 2.6: faults with no storey (budget, IFC round trip) are not counted by storey
        for d in defects.iter().filter(|d| d.severity == DefectSeverity::Critical && !in_target(d.level) && !matches!(d.code.as_str(), "BUDGET_EXCEEDED") && d.gate != BimGateId::OpenBimAndBudget) {
            let e = by.entry(d.level).or_default();
            e.0 += 1;
            e.1.insert(d.code.clone());
        }
        for c in cut_crit.iter().filter(|c| !in_target(c.1)) {
            by.entry(c.1).or_default().0 += 1;
        }
        // 2d 2.6: with the codes of the storey's faults
        for (k, (l, (n, codes))) in by.into_iter().enumerate() {
            let codes = if codes.is_empty() { String::new() } else { format!(" ({})", codes.into_iter().collect::<Vec<_>>().join(", ")) };
            verdict_reasons.insert(k, format!("대상 밖 {}: 심각 {n}건{codes}", full.level_name(l)));
        }
    }
    // 1.2: what the run met that the model cannot show is listed, not counted
    // 2d 2.2: fixture problems with no place to count, and duct heights, are the run's
    for i in issues.iter().filter(|i| i.critical && (i.kind == IssueKind::Run || i.kind == IssueKind::DuctHeight || (i.kind == IssueKind::Fixtures && i.cell.is_none()))) {
        let lvl = i.level.map(|l| format!(" {}", proj.level_name(l))).unwrap_or_default();
        verdict_reasons.push(format!("실행 때의 문제 (지금 모델에서는 확인 안 함): [{}{lvl}] {}", i.stage, i.message));
    }
    if let Some(t) = table {
        // 2d 1.3, 2f 1.1: storeys filled after a new-model run are told (what the run
        // left was checked once, when it finished)
        let extra: BTreeSet<usize> = t.log.iter().filter(|e| t.alive(e.run_no)).filter_map(|e| e.extra.as_ref()).flatten().copied().collect();
        if t.log.iter().any(|e| e.extra.is_some() && t.alive(e.run_no)) {
            let later: Vec<usize> = (0..full.levels.len()).filter(|&l| !in_target(l) && !extra.contains(&l) && full.elements.iter().any(|e| e.level == l)).collect();
            if !later.is_empty() {
                verdict_reasons.push(format!("실행 뒤 더한 층 {} (정보, 브리프 조건으로 보지 않음)", storey_names(full, &later)));
            }
        }
        // 1.3: shapes of the reference IFC not read were not checked for clashes, once
        // per file (records-11)
        if let Some(l) = crate::brief::ifc_unread_line(t.unread_total()) {
            verdict_reasons.insert(0, l);
        }
        // 2f 1.3: built from the table each time
        verdict_reasons.extend(t.notes());
        // brief-16: a spacing given in the brief and a wider one in the model
        for r in runs.iter().filter(|r| r.rb.explicit.contains("terminal_spacing_mm")) {
            if let Some((s, room, l)) = max_diffuser_spacing(proj, Some(&r.levels)) {
                if s > r.rb.brief.terminal_spacing_mm + 0.01 {
                    verdict_reasons.push(format!("디퓨저 실제 최대 간격 {s:.0} mm > 준 값 {:.0} mm ({} {room}; 간격 확인 필요)", r.rb.brief.terminal_spacing_mm, proj.level_name(l)));
                }
            }
        }
    }
    BimScorecard {
        total_score: quality,
        grade: if evaluated_weight > 0.0 { grade_for(quality) } else { "-".to_string() },
        all_passed: verdict == Verdict::Pass,
        gates,
        defects,
        repair_planscript_hints,
        checks,
        evaluated_weight,
        model_basis_pct,
        verdict,
        verdict_reasons,
        defect_total,
        critical_hidden: hidden_crit,
        hidden_by_code: {
            let mut counts=BTreeMap::new();
            for (ids,_) in cut_crit{
                let code=if ids.len()==2{"CLASH_HARD_3D"}else{"REF_CLASH"};
                *counts.entry(code.to_owned()).or_default()+=1;
            }
            counts
        },
    }
}

// ---------------------------------------------------------------------------
// G1: walls, doors, windows and the brief
// ---------------------------------------------------------------------------

/// Lowest height of a ceiling fixture (diffuser, head, light) above its floor (mm).
pub const CEILING_FIXTURE_MIN_MM: f32 = 1800.0;

/// Overlap is a diagnostic. Removing a run requires two interchangeable
/// pieces, not just the shorter piece lying inside the longer one's width.
fn duplicate_repair(proj: &Project, a: u64, b: u64) -> Option<String> {
    let (x, y) = (proj.get(a)?, proj.get(b)?);
    if a == b || x.note.starts_with("RISER ") || y.note.starts_with("RISER ") {
        // Even coincident landings can be candidates for distinct storey links.
        return None;
    }
    // Nearby terminals can serve different systems. Even identical entries
    // have distinct demand IDs, so proximity alone cannot justify removal.
    if matches!(x.kind, Kind::Terminal { .. }) || matches!(y.kind, Kind::Terminal { .. }) {
        return None;
    }
    if !matches!(x.kind, Kind::Pipe { .. } | Kind::Tray { .. } | Kind::Duct { .. }) {
        return Some(format!("DELETE id={b}"));
    }
    if x.mark != y.mark || x.note != y.note || x.note.starts_with("TIE_IN:") {
        return None;
    }
    let left = crate::mepnet::run_of(x)?;
    let mut right = crate::mepnet::run_of(y)?;
    // Plain segments have no directed tags. Compare both actual endpoints,
    // level, class, section and height exactly, ignoring only the element ID.
    if x.note.is_empty() && left.a == right.b && left.b == right.a {
        std::mem::swap(&mut right.a, &mut right.b);
    }
    right.id = left.id;
    if left != right {
        return None;
    }
    // A sleeve that explicitly names a service needs that ID to survive.
    let mut pinned = (false, false);
    for e in &proj.elements {
        if let Some((_, ids)) = mepeng::bwo_marker_ids(&e.note) {
            pinned.0 |= ids.contains(&a);
            pinned.1 |= ids.contains(&b);
        }
    }
    let remove = match pinned {
        (true, true) => return None,
        (true, false) => b,
        (false, true) => a,
        (false, false) => a.max(b),
    };
    Some(format!("DELETE id={remove}"))
}

/// Duplicates on one storey (scoring-2, -6), as (kept, duplicate, level, place, what):
/// - ducts, pipes and trays of one kind and system whose height ranges overlap and
///   that lie on one line (50 mm) overlapping by more than half the shorter piece,
///   so joined pieces end to end are not duplicates;
/// - fixtures, equipment, panels and columns of one kind within 50 mm;
/// - doors and windows on one wall with centres within 50 mm;
/// - rooms with both corners within 50 mm.
fn duplicates(proj: &Project, wall_of: &std::collections::HashMap<u64, (usize, P2, P2, f32)>) -> Vec<(u64, u64, usize, P2, String)> {
    use std::collections::{HashMap, HashSet};
    const TOL: f32 = 50.0;
    // angle bucket width (rad), the canonical direction range starts at WRAP (an odd
    // angle, so axis lines never sit on the wrap)
    const AB: f32 = 0.01;
    const WRAP: f32 = -0.18;
    let nb = (std::f32::consts::PI / AB).ceil() as i64;
    struct Lin {
        id: u64,
        lvl: usize,
        k: u8,
        sys: u8,
        z: (f32, f32),
        u: P2,
        off: f32,
        t: (f32, f32),
        len: f32,
        mid: P2,
    }
    let mut lins: Vec<Lin> = Vec::new();
    let mut out: Vec<(u64, u64, usize, P2, String)> = Vec::new();
    let mut pts: HashMap<(usize, u8, i64, i64), Vec<(u64, P2, f32)>> = HashMap::new();
    let mut opens: HashMap<(u8, u64), Vec<(u64, f32)>> = HashMap::new();
    let mut rooms: HashMap<(usize, i64, i64), Vec<(u64, P2, P2)>> = HashMap::new();
    for e in &proj.elements {
        let lin = match &e.kind {
            Kind::Duct { a, b, h, z, sys, .. } => Some((1u8, *sys as u8, *a, *b, (z - h * 0.5, z + h * 0.5))),
            Kind::Pipe { a, b, dia, z, sys } => Some((2, *sys as u8, *a, *b, (z - dia * 0.5, z + dia * 0.5))),
            Kind::Tray { a, b, h, z, .. } => Some((3, 0, *a, *b, (z - h * 0.5, z + h * 0.5))),
            _ => None,
        };
        if let Some((k, sys, a, b, z)) = lin {
            let len = a.dist(b);
            if len < 1.0 {
                continue;
            }
            let mut u = (b - a) * (1.0 / len);
            let mut ang = u.y.atan2(u.x);
            while ang < WRAP {
                ang += std::f32::consts::PI;
                u = -u;
            }
            while ang >= WRAP + std::f32::consts::PI {
                ang -= std::f32::consts::PI;
                u = -u;
            }
            let n = crate::model::p2(-u.y, u.x);
            let (ta, tb) = (u.dot(a), u.dot(b));
            lins.push(Lin { id: e.id, lvl: e.level, k, sys, z, u, off: n.dot(a), t: (ta.min(tb), ta.max(tb)), len, mid: (a + b) * 0.5 });
            continue;
        }
        let pt = match &e.kind {
            Kind::Terminal { p, z, .. } => Some((4u8, *p, *z)),
            Kind::Sprinkler { p, z } => Some((5, *p, *z)),
            Kind::Light { p, z, .. } => Some((6, *p, *z)),
            Kind::Equip { p, .. } => Some((7, *p, 0.0)),
            Kind::Panel { p, .. } => Some((8, *p, 0.0)),
            Kind::Column { p, .. } => Some((9, *p, 0.0)),
            _ => None,
        };
        if let Some((k, p, z)) = pt {
            let (cx, cy) = ((p.x / TOL).floor() as i64, (p.y / TOL).floor() as i64);
            let mut twin = None;
            'look: for dx in -1..=1 {
                for dy in -1..=1 {
                    if let Some(o) = pts.get(&(e.level, k, cx + dx, cy + dy)).and_then(|v| v.iter().find(|(_, op, oz)| op.dist(p) <= TOL && (oz - z).abs() <= TOL)) {
                        twin = Some(o.0);
                        break 'look;
                    }
                }
            }
            match twin {
                Some(o) => out.push((o, e.id, e.level, p, format!("{TOL:.0} mm 안"))),
                None => pts.entry((e.level, k, cx, cy)).or_default().push((e.id, p, z)),
            }
            continue;
        }
        match &e.kind {
            Kind::Door { host, d, .. } | Kind::Window { host, d, .. } => {
                let k = u8::from(matches!(e.kind, Kind::Window { .. }));
                let v = opens.entry((k, *host)).or_default();
                if let Some(&(o, od)) = v.iter().find(|(_, od)| (od - d).abs() <= TOL) {
                    let at = wall_of.get(host).map_or(crate::model::p2(0.0, 0.0), |&(_, a, b, _)| a + (b - a) * (d / a.dist(b).max(1.0)));
                    out.push((o, e.id, e.level, at, format!("벽 #{host}, 중심 차이 {:.0} mm", (od - d).abs())));
                } else {
                    v.push((e.id, *d));
                }
            }
            Kind::Room { a, b, .. } => {
                let (lo, hi) = (crate::model::p2(a.x.min(b.x), a.y.min(b.y)), crate::model::p2(a.x.max(b.x), a.y.max(b.y)));
                let (cx, cy) = ((lo.x / TOL).floor() as i64, (lo.y / TOL).floor() as i64);
                let mut twin = None;
                'room: for dx in -1..=1 {
                    for dy in -1..=1 {
                        if let Some(o) = rooms.get(&(e.level, cx + dx, cy + dy)).and_then(|v| v.iter().find(|(_, ol, oh)| ol.dist(lo) <= TOL && oh.dist(hi) <= TOL)) {
                            twin = Some(o.0);
                            break 'room;
                        }
                    }
                }
                match twin {
                    Some(o) => out.push((o, e.id, e.level, (lo + hi) * 0.5, "두 모서리 50 mm 안".into())),
                    None => rooms.entry((e.level, cx, cy)).or_default().push((e.id, lo, hi)),
                }
            }
            _ => {}
        }
    }
    // runs: bucket by storey, kind, system, direction and line offset, then sweep
    // along the line over each bucket and its neighbours
    let key = |l: &Lin| {
        let ab = (((l.u.y.atan2(l.u.x) - WRAP) / AB).floor() as i64).clamp(0, nb - 1);
        (l.lvl, l.k, l.sys, ab, (l.off / TOL).floor() as i64)
    };
    let mut buckets: BTreeMap<(usize, u8, u8, i64, i64), Vec<usize>> = BTreeMap::new();
    for (i, l) in lins.iter().enumerate() {
        buckets.entry(key(l)).or_default().push(i);
    }
    let mut pairs: HashSet<(usize, usize)> = HashSet::new();
    let mut dup_of: BTreeMap<usize, (usize, f32)> = BTreeMap::new();
    for (&(lvl, k, sys, ab, ob), _) in &buckets {
        let mut cand: Vec<usize> = Vec::new();
        for da in -1..=1i64 {
            // across the wrap the direction flips, so the offset does too
            let (a2, flip) = match ab + da {
                x if x < 0 => (x + nb, true),
                x if x >= nb => (x - nb, true),
                x => (x, false),
            };
            for dob in -1..=1i64 {
                let o2 = if flip { -ob - 1 + dob } else { ob + dob };
                if let Some(v) = buckets.get(&(lvl, k, sys, a2, o2)) {
                    cand.extend_from_slice(v);
                }
            }
        }
        cand.sort_unstable();
        cand.dedup();
        // along this bucket's direction
        let u0 = lins[buckets[&(lvl, k, sys, ab, ob)][0]].u;
        let span = |i: usize| {
            let l = &lins[i];
            let s = if l.u.dot(u0) < 0.0 { -1.0 } else { 1.0 };
            let (a, b) = (l.t.0 * s, l.t.1 * s);
            (a.min(b), a.max(b))
        };
        cand.sort_by(|&i, &j| span(i).0.total_cmp(&span(j).0).then(i.cmp(&j)));
        let mut active: Vec<usize> = Vec::new();
        for &i in &cand {
            let (t0, t1) = span(i);
            active.retain(|&j| span(j).1 > t0);
            for &j in &active {
                let (p, q) = (i.min(j), i.max(j));
                if !pairs.insert((p, q)) {
                    continue;
                }
                let (a, b) = (&lins[p], &lins[q]);
                let parallel = (a.u.x * b.u.y - a.u.y * b.u.x).abs() <= 0.02;
                // b's middle off a's line
                let n = crate::model::p2(-a.u.y, a.u.x);
                let near = (n.dot(b.mid) - a.off).abs() <= TOL;
                let over = t1.min(span(j).1) - t0.max(span(j).0);
                let z_over = a.z.0 < b.z.1 && b.z.0 < a.z.1;
                if parallel && near && z_over && over > 0.5 * a.len.min(b.len) && !dup_of.contains_key(&q) {
                    dup_of.insert(q, (p, over));
                }
            }
            active.push(i);
        }
    }
    for (q, (p, over)) in dup_of {
        let (a, b) = (&lins[p], &lins[q]);
        out.push((a.id, b.id, b.lvl, b.mid, format!("같은 선에서 {over:.0} mm 겹침")));
    }
    out
}

/// Length of the side `ea`-`eb` (axis-aligned) not covered by walls lying on it
/// (within half their thickness + 50 mm), and how much of that lies between two
/// walls along the line (doorways).
fn side_gap(ws: &[(P2, P2, f32)], ea: P2, eb: P2) -> (f32, f32) {
    let horiz = (ea.y - eb.y).abs() < 0.5;
    let (lo, hi) = if horiz { (ea.x.min(eb.x), ea.x.max(eb.x)) } else { (ea.y.min(eb.y), ea.y.max(eb.y)) };
    let mut spans: Vec<(f32, f32)> = ws
        .iter()
        .filter(|(wa, wb, t)| {
            let tol = t * 0.5 + 50.0;
            if horiz { (wa.y - wb.y).abs() < 0.5 && (wa.y - ea.y).abs() <= tol } else { (wa.x - wb.x).abs() < 0.5 && (wa.x - ea.x).abs() <= tol }
        })
        .map(|(wa, wb, _)| if horiz { (wa.x.min(wb.x), wa.x.max(wb.x)) } else { (wa.y.min(wb.y), wa.y.max(wb.y)) })
        .collect();
    spans.sort_by(|p, q| p.0.total_cmp(&q.0));
    let mut reach = lo;
    let mut gap = 0.0f32;
    // gaps with a wall on both sides along the line (doorways)
    let mut between = 0.0f32;
    for (s0, s1) in spans {
        if s1 <= reach {
            continue;
        }
        if s0 > reach {
            let g = (s0.min(hi) - reach).max(0.0);
            gap += g;
            if reach > lo + 0.5 && s0 < hi {
                between += g;
            }
        }
        reach = reach.max(s1);
        if reach >= hi {
            break;
        }
    }
    gap += (hi - reach).max(0.0);
    (gap, between)
}

/// Architecture defect codes in reason order with their labels (scoring-11).
const ARCH_KINDS: [(&str, &str); 13] = [
    ("ARCH_ZERO_WALL", "길이 0 벽"),
    ("ARCH_DUP_WALL", "겹친 벽"),
    ("ARCH_WALL_HEIGHT", "벽 높이"),
    ("ARCH_ORPHAN_OPENING", "벽 없는 문/창"),
    ("ARCH_OPENING_OFF_WALL", "벽 밖 문/창"),
    ("ARCH_OPENING_HEIGHT", "벽보다 높은 문/창"),
    ("ARCH_ROOM_OPEN", "벽 없는 변이 있는 실"),
    ("ARCH_ROOM_NO_DOOR", "문 없는 실"),
    ("ARCH_DOORWAY", "출입구로 본 틈 (정보)"),
    ("ARCH_DUPLICATE", "중복"),
    ("ARCH_FIXTURE_OUTSIDE", "제자리 밖 기구"),
    ("ARCH_COLUMN", "기둥 높이 또는 위치"),
    ("CEILING_LOW", "낮은 천장"),
];

/// `record`: the model has a run record (scoring-17: without one a gap between two
/// walls on one line is a doorway, reported as information).
fn eval_arch(proj: &Project, record: bool) -> Item {
    use std::collections::HashMap;
    let g = BimGateId::ArchSpace;
    let mut defects = Vec::new();
    let mut penalty = 0.0f32;
    let mut walls: Vec<(u64, usize, P2, P2, f32)> = Vec::new();
    let mut zero = 0usize;
    // walls by id (Project::get is a scan) and the wall heights against the storey
    let mut wall_of: HashMap<u64, (usize, P2, P2, f32)> = HashMap::new();
    let mut wall_h: HashMap<u64, f32> = HashMap::new();
    let mut tall = Vec::new();
    for e in &proj.elements {
        if let Kind::Wall { a, b, t, h, wt } = &e.kind {
            wall_of.insert(e.id, (e.level, *a, *b, *t));
            wall_h.insert(e.id, *h);
            if a.dist(*b) < 10.0 {
                zero += 1;
                penalty += 3.0;
                defects.push(defect(g, "ARCH_GEOM", "ARCH_ZERO_WALL", DefectSeverity::Critical, vec![e.id], e.level, Some([a.x, a.y]), format!("{:.1}mm", a.dist(*b)), ">= 10.0mm".into(), format!("벽체 #{} 길이가 0에 가깝습니다.", e.id), Some(format!("DELETE id={}", e.id))));
            } else {
                walls.push((e.id, e.level, *a, *b, *t));
            }
            if let Some(lv) = proj.levels.get(e.level) {
                // a parapet is meant to be low
                if (h - lv.height).abs() > 1.0 && !(*wt == crate::model::WallType::Parapet && *h < lv.height) {
                    tall.push((e.id, e.level, *a, *h, lv.height));
                }
            }
        }
    }
    // scoring-15: a wall as high as its storey. Taller pokes into the storey above;
    // lower is a fault only where the wall closes a room (a parapet or a low screen
    // with no room behind it is not)
    let room_edge = |l: usize, a: P2| {
        proj.elements.iter().any(|r| {
            r.level == l
                && match &r.kind {
                    Kind::Room { a: ra, b: rb, .. } => {
                        let (x0, x1, y0, y1) = (ra.x.min(rb.x), ra.x.max(rb.x), ra.y.min(rb.y), ra.y.max(rb.y));
                        let near = |v: f32, w: f32| (v - w).abs() <= 300.0;
                        (near(a.x, x0) || near(a.x, x1)) && a.y >= y0 - 300.0 && a.y <= y1 + 300.0 || (near(a.y, y0) || near(a.y, y1)) && a.x >= x0 - 300.0 && a.x <= x1 + 300.0
                    }
                    _ => false,
                }
        })
    };
    tall.retain(|(_, l, a, h, sh)| *h > *sh || room_edge(*l, *a));
    for (id, l, a, h, sh) in &tall {
        penalty += 1.0;
        defects.push(defect(g, "ARCH_GEOM", "ARCH_WALL_HEIGHT", DefectSeverity::Warning, vec![*id], *l, Some([a.x, a.y]), format!("{h:.0}mm"), format!("층고 {sh:.0}mm"), format!("벽체 #{id} 높이 {h:.0} mm가 층고 {sh:.0} mm와 다릅니다."), None));
    }
    // openings: on their wall, the whole width inside it (no clamp, scoring-8)
    let mut openings: Vec<(u64, usize, P2, &str)> = Vec::new();
    for e in &proj.elements {
        let (host, d, w, top, label) = match &e.kind {
            Kind::Door { host, d, w, h, .. } => (*host, *d, *w, *h, "문"),
            Kind::Window { host, d, w, h, sill } => (*host, *d, *w, sill + h, "창"),
            _ => continue,
        };
        let Some(&(_, a, b, _)) = wall_of.get(&host) else {
            penalty += 3.5;
            defects.push(defect(g, "ARCH_GEOM", "ARCH_ORPHAN_OPENING", DefectSeverity::Critical, vec![e.id], e.level, None, format!("host #{host}"), "있는 벽".into(), format!("{label} #{}의 호스트 벽 #{host}이 없습니다.", e.id), Some(format!("DELETE id={}", e.id))));
            continue;
        };
        let len = a.dist(b).max(1.0);
        let p = a + (b - a) * (d / len);
        if d - w * 0.5 < -0.5 || d + w * 0.5 > len + 0.5 {
            penalty += 2.0;
            defects.push(defect(g, "ARCH_GEOM", "ARCH_OPENING_OFF_WALL", DefectSeverity::Warning, vec![e.id, host], e.level, Some([p.x, p.y]), format!("{:.0}~{:.0}mm", d - w * 0.5, d + w * 0.5), format!("0~{len:.0}mm"), format!("{label} #{} (폭 {w:.0} mm, 중심 {d:.0} mm)가 벽 #{host} (길이 {len:.0} mm) 밖으로 나갑니다.", e.id), None));
        }
        // scoring-12: sill + height within the wall
        if let Some(&wh) = wall_h.get(&host) {
            if top > wh + 0.5 {
                penalty += 1.0;
                defects.push(defect(g, "ARCH_GEOM", "ARCH_OPENING_HEIGHT", DefectSeverity::Warning, vec![e.id, host], e.level, Some([p.x, p.y]), format!("윗면 {top:.0}mm"), format!("<= 벽 높이 {wh:.0}mm"), format!("{label} #{}의 윗면 {top:.0} mm (턱 + 높이)가 벽 #{host} 높이 {wh:.0} mm보다 높습니다.", e.id), None));
            }
        }
        openings.push((e.id, e.level, p, label));
    }
    let n_open = openings.len();
    for i in 0..walls.len() {
        for j in (i + 1)..walls.len() {
            let (id_a, lvl_a, aa, ab, _) = walls[i];
            let (id_b, lvl_b, ba, bb, _) = walls[j];
            if lvl_a != lvl_b {
                continue;
            }
            let same_dir = aa.dist(ba) < 20.0 && ab.dist(bb) < 20.0;
            let rev_dir = aa.dist(bb) < 20.0 && ab.dist(ba) < 20.0;
            if same_dir || rev_dir {
                penalty += 2.5;
                defects.push(defect(g, "ARCH_GEOM", "ARCH_DUP_WALL", DefectSeverity::Warning, vec![id_a, id_b], lvl_a, Some([(aa.x + ab.x) * 0.5, (aa.y + ab.y) * 0.5]), "duplicate".into(), "0 duplicates".into(), format!("벽체 #{}와 #{}가 중복 배치되었습니다.", id_a, id_b), Some(format!("DELETE id={}", id_b))));
            }
        }
    }
    for (oid, olvl, op, label) in &openings {
        let attached = walls.iter().any(|(_, wlvl, wa, wb, _)| wlvl == olvl && seg_dist(*op, *wa, *wb) <= 250.0);
        if !attached {
            penalty += 3.5;
            defects.push(defect(g, "ARCH_GEOM", "ARCH_ORPHAN_OPENING", DefectSeverity::Critical, vec![*oid], *olvl, Some([op.x, op.y]), "> 250mm".into(), "<= 250mm".into(), format!("{} #{}가 인접 벽체에 부착되지 않았습니다.", label, oid), Some(format!("DELETE id={}", oid))));
        }
    }
    // scoring-4: every room closed by walls and with a door on its edge
    let mut by_level: BTreeMap<usize, Vec<(P2, P2, f32)>> = BTreeMap::new();
    for (_, l, a, b, t) in &walls {
        by_level.entry(*l).or_default().push((*a, *b, *t));
    }
    let mut rooms = 0usize;
    for e in &proj.elements {
        let Kind::Room { a, b, name, .. } = &e.kind else { continue };
        rooms += 1;
        let (x0, x1, y0, y1) = (a.x.min(b.x), a.x.max(b.x), a.y.min(b.y), a.y.max(b.y));
        let ws = by_level.get(&e.level).map(Vec::as_slice).unwrap_or(&[]);
        let edges = [(crate::model::p2(x0, y0), crate::model::p2(x1, y0)), (crate::model::p2(x1, y0), crate::model::p2(x1, y1)), (crate::model::p2(x1, y1), crate::model::p2(x0, y1)), (crate::model::p2(x0, y1), crate::model::p2(x0, y0))];
        let mut open = Vec::new();
        let mut walled = true;
        for (ea, eb) in edges {
            let (gap, between) = side_gap(ws, ea, eb);
            if gap > 50.0 {
                open.push(format!("{gap:.0} mm"));
                if gap - between > 50.0 {
                    walled = false;
                }
            }
        }
        // scoring-17: with no run record, sides open only between walls on one line
        // are doorways (a vehicle entrance), information only
        let doorway = !record && !open.is_empty() && walled;
        if doorway {
            defects.push(defect(g, "ARCH_GEOM", "ARCH_DOORWAY", DefectSeverity::Info, vec![e.id], e.level, Some([(x0 + x1) * 0.5, (y0 + y1) * 0.5]), format!("벽 사이 틈 {}", open.join(", ")), "정보".into(), format!("실 {name} (#{})의 변에 같은 선의 벽 사이 틈이 있습니다 ({}). 출입구로 봅니다.", e.id, open.join(", ")), None));
        } else if !open.is_empty() {
            penalty += 1.5;
            defects.push(defect(g, "ARCH_GEOM", "ARCH_ROOM_OPEN", DefectSeverity::Warning, vec![e.id], e.level, Some([(x0 + x1) * 0.5, (y0 + y1) * 0.5]), format!("벽 없는 변 {}", open.join(", ")), "벽으로 닫힘".into(), format!("실 {name} (#{})의 변이 벽으로 닫히지 않았습니다 ({}).", e.id, open.join(", ")), None));
        }
        let door = openings.iter().any(|(_, l, p, label)| {
            *label == "문" && *l == e.level && p.x >= x0 - 250.0 && p.x <= x1 + 250.0 && p.y >= y0 - 250.0 && p.y <= y1 + 250.0 && ((p.x - x0).abs().min((p.x - x1).abs()) <= 250.0 || (p.y - y0).abs().min((p.y - y1).abs()) <= 250.0)
        });
        if !door && !doorway {
            penalty += 1.5;
            defects.push(defect(g, "ARCH_GEOM", "ARCH_ROOM_NO_DOOR", DefectSeverity::Warning, vec![e.id], e.level, Some([(x0 + x1) * 0.5, (y0 + y1) * 0.5]), "문 0개".into(), "문 1개 이상".into(), format!("실 {name} (#{})의 변에 문이 없습니다.", e.id), None));
        }
    }
    // duplicates (scoring-2, -6): see `duplicates`
    let dup_list = duplicates(proj, &wall_of);
    let dups = dup_list.len();
    for (n, (o, id, lvl, at, what)) in dup_list.into_iter().enumerate() {
        penalty += 1.0;
        if n < 50 {
            let repair = duplicate_repair(proj, o, id);
            defects.push(defect(g, "ARCH_GEOM", "ARCH_DUPLICATE", DefectSeverity::Warning, vec![o, id], lvl, Some([at.x, at.y]), what.clone(), "중복 0개".into(), format!("#{o}와 #{id}가 같은 층, 같은 종류로 겹칩니다 ({what})."), repair));
        }
    }
    // fixtures off the floor (outside the level's walls) or outside the storey height
    let mut outline: BTreeMap<usize, [f32; 4]> = BTreeMap::new();
    for (_, l, a, b, _) in &walls {
        let o = outline.entry(*l).or_insert([f32::INFINITY, f32::INFINITY, f32::NEG_INFINITY, f32::NEG_INFINITY]);
        *o = [o[0].min(a.x).min(b.x), o[1].min(a.y).min(b.y), o[2].max(a.x).max(b.x), o[3].max(a.y).max(b.y)];
    }
    // scoring-12: columns as high as their storey and inside its walls
    for e in &proj.elements {
        let Kind::Column { p, h, .. } = &e.kind else { continue };
        let sh = proj.levels.get(e.level).map_or(*h, |l| l.height);
        let off = outline.get(&e.level).is_some_and(|o| p.x < o[0] - 50.0 || p.x > o[2] + 50.0 || p.y < o[1] - 50.0 || p.y > o[3] + 50.0);
        if (h - sh).abs() > 1.0 || off {
            penalty += 1.0;
            let what = if off { format!("바닥 밖 ({:.0}, {:.0})", p.x, p.y) } else { format!("높이 {h:.0} mm, 층고 {sh:.0} mm") };
            defects.push(defect(g, "ARCH_GEOM", "ARCH_COLUMN", DefectSeverity::Warning, vec![e.id], e.level, Some([p.x, p.y]), what.clone(), "층고와 같은 높이, 층의 벽 안".into(), format!("기둥 #{}: {what}", e.id), None));
        }
    }
    // ceiling fixtures (diffusers, heads, lights) at least CEILING_FIXTURE_MIN_MM up
    // (scoring-15: all of them on the floor is a broken model)
    let mut outside = 0usize;
    for e in &proj.elements {
        let (p, z0, z1) = match &e.kind {
            Kind::Terminal { p, z, .. } | Kind::Sprinkler { p, z } | Kind::Light { p, z, .. } => (*p, *z, *z),
            Kind::Equip { p, h, .. } | Kind::Panel { p, h, .. } => (*p, 0.0, *h),
            _ => continue,
        };
        let ceiling = matches!(e.kind, Kind::Terminal { .. } | Kind::Sprinkler { .. } | Kind::Light { .. });
        let Some(o) = outline.get(&e.level) else { continue };
        let sh = proj.levels.get(e.level).map_or(f32::INFINITY, |l| l.height);
        let off_floor = p.x < o[0] - 50.0 || p.x > o[2] + 50.0 || p.y < o[1] - 50.0 || p.y > o[3] + 50.0;
        let off_height = z0 < -0.5 || z1 > sh + 0.5 || (ceiling && z0 < CEILING_FIXTURE_MIN_MM);
        if off_floor || off_height {
            outside += 1;
            penalty += 1.0;
            if outside <= 50 {
                let what = if off_floor {
                    format!("바닥 밖 ({:.0}, {:.0})", p.x, p.y)
                } else if ceiling {
                    format!("높이 {z0:.0} mm (천장 기구는 {CEILING_FIXTURE_MIN_MM:.0} mm~층고 {sh:.0} mm)")
                } else {
                    format!("높이 {z0:.0}~{z1:.0} mm, 층고 {sh:.0} mm")
                };
                defects.push(defect(g, "ARCH_GEOM", "ARCH_FIXTURE_OUTSIDE", DefectSeverity::Warning, vec![e.id], e.level, Some([p.x, p.y]), what.clone(), "층의 벽 안, 바닥~층고".into(), format!("기구 #{}가 {what}에 있습니다.", e.id), None));
            }
        }
    }
    // 1.2: the ceiling the fixtures hang at, storey by storey (the plan's CEILING_LOW,
    // found again in the model): below 2100 mm critical, below 2400 mm a warning
    let mut hung: BTreeMap<usize, (f32, u64, P2)> = BTreeMap::new();
    for e in &proj.elements {
        if let Kind::Terminal { p, z, .. } | Kind::Sprinkler { p, z } | Kind::Light { p, z, .. } = &e.kind {
            // fixtures on the floor are ARCH_FIXTURE_OUTSIDE
            if *z >= CEILING_FIXTURE_MIN_MM && hung.get(&e.level).is_none_or(|h| *z < h.0) {
                hung.insert(e.level, (*z, e.id, *p));
            }
        }
    }
    for (l, (z, id, p)) in hung {
        let (sev, lim) = if z < 2100.0 { (DefectSeverity::Critical, 2100.0) } else if z < 2400.0 { (DefectSeverity::Warning, 2400.0) } else { continue };
        if sev == DefectSeverity::Critical {
            penalty += 3.0;
        }
        defects.push(defect(g, "ARCH_GEOM", "CEILING_LOW", sev, vec![id], l, Some([p.x, p.y]), format!("{z:.0}mm"), format!(">= {lim:.0}mm"), format!("{} 천장 높이(기구 #{id} 높이) {z:.0} mm < {lim:.0} mm", proj.level_name(l)), None));
    }
    if walls.is_empty() && zero == 0 && n_open == 0 && defects.is_empty() {
        return Item::not_evaluated("벽, 문, 창 없음");
    }
    let hidden = dups.saturating_sub(50) + outside.saturating_sub(50);
    let n = defects.iter().filter(|d| d.severity != DefectSeverity::Info).count() + hidden;
    // scoring-11: the counts by kind
    let mut kinds: BTreeMap<&str, usize> = BTreeMap::new();
    for d in &defects {
        *kinds.entry(d.code.as_str()).or_insert(0) += 1;
    }
    *kinds.entry("ARCH_DUPLICATE").or_insert(0) += dups.saturating_sub(50);
    *kinds.entry("ARCH_FIXTURE_OUTSIDE").or_insert(0) += outside.saturating_sub(50);
    let by_kind: Vec<String> = ARCH_KINDS.iter().filter_map(|(code, label)| kinds.get(code).filter(|n| **n > 0).map(|n| format!("{label} {n}"))).collect();
    let reason = format!(
        "벽 {}개, 문/창 {}개, 실 {rooms}개, 결함 {n}건{}{} (감점 {:.1} / 15)",
        walls.len() + zero,
        n_open,
        if by_kind.is_empty() { String::new() } else { format!(": {}", by_kind.join(", ")) },
        if hidden > 0 { format!(", 목록에는 {}건", defects.len()) } else { String::new() },
        penalty
    );
    Item { hidden, ..Item::ratio(1.0 - penalty / 15.0, reason, defects) }
}

/// One condition of a brief: name, matches, detail, critical.
type Cond = (&'static str, bool, String, bool);

/// The brief conditions of one run, on the storeys it made (`targets`: the storeys of
/// all runs of the record).
fn brief_conds(proj: &Project, rb: &crate::brief::ResolvedBrief, levels: &crate::model::Storeys, made: &[usize]) -> Vec<Cond> {
    let b = &rb.brief;
    let lv: Vec<usize> = levels.0.clone();
    let fl = |l: usize| proj.levels.get(l).map_or(format!("{}층", l + 1), |x| x.name.clone());
    // (name, matches, detail, critical): scoring-3 / scoring-11 - the building asked for
    // is a critical defect when it differs; tie-ins and the airflow per diffuser are not
    let mut conds: Vec<Cond> = Vec::new();
    let on = |l: usize| proj.elements.iter().filter(move |e| e.level == l);
    let missing: Vec<String> = lv.iter().filter(|&&l| !(l < proj.levels.len() && on(l).next().is_some())).map(|&l| fl(l)).collect();
    conds.push(("층수", missing.is_empty(), format!("{}층 ({}){}", lv.len(), storeys_label(proj, levels), if missing.is_empty() { String::new() } else { format!(", 빈 층 {}", missing.join(", ")) }), true));
    let bad_h: Vec<String> = lv.iter().filter_map(|&l| match proj.levels.get(l) {
        Some(x) if (x.height - b.floor_height_mm).abs() <= 0.5 => None,
        Some(x) => Some(format!("{} {:.0}", fl(l), x.height)),
        None => Some(format!("{} 없음", fl(l))),
    }).collect();
    conds.push(("층고", bad_h.is_empty(), format!("{:.0} mm{}", b.floor_height_mm, if bad_h.is_empty() { String::new() } else { format!(", 다른 층 {}", bad_h.join(", ")) }), true));
    // each storey one storey height above the one just below it by floor height (2c
    // 2.1); critical when runs made both storeys, a warning otherwise (storeys-8)
    let (mut order, mut kept_gap) = (Vec::new(), Vec::new());
    for &l in &lv {
        let (Some(below), Some(x)) = (proj.level_below(l), proj.levels.get(l)) else { continue };
        let y = &proj.levels[below];
        if (x.elev - y.elev - y.height).abs() > 0.5 {
            let line = format!("{} 바닥 {:.0} + 층고 {:.0}인데 {} 바닥은 {:.0}", proj.level_name(below), y.elev, y.height, proj.level_name(l), x.elev);
            if !(made.contains(&l) && made.contains(&below)) {
                kept_gap.push(line);
            } else {
                order.push(line);
            }
        }
    }
    conds.push(("층 높이 순서와 간격", order.is_empty(), if order.is_empty() { "층마다 아래층 바닥 + 층고".to_string() } else { order.join(", ") }, true));
    if !kept_gap.is_empty() {
        conds.push(("기존 층 간격", false, kept_gap.join(", "), false));
    }
    let (mut bad_outline, mut bad_rooms, mut bad_usage, mut bad_area) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
    let mut cmh_ok = true;
    let word = b.room_usage.room_word();
    // scoring-4: the usage is the storey's, read by one function: rooms that read as
    // the brief's usage cover at least half the conditioned area (plant rooms left
    // out); the other rooms are information only
    let want_usage = b.room_usage.kind();
    let mut usage_share: Vec<String> = Vec::new();
    let mut other_rooms: Vec<String> = Vec::new();
    for &l in &lv {
        let (mut cond_area, mut usage_area) = (0.0f64, 0.0f64);
        let mut mn = [f32::INFINITY; 2];
        let mut mx = [f32::NEG_INFINITY; 2];
        let (mut n_rooms, mut area) = (0usize, 0.0f64);
        let mut lw: Vec<(P2, P2, f32)> = Vec::new();
        // a plant room takes the bays it spans; what is left of them is one room
        // (floorplan: `MECH_WHOLE_ROOM` when nothing is left)
        let bay_w = b.width_mm / b.rooms_x.max(1) as f32;
        let mut taken = 0usize;
        for e in on(l) {
            match &e.kind {
                Kind::Wall { a, b, t, .. } => {
                    for p in [a, b] {
                        mn = [mn[0].min(p.x), mn[1].min(p.y)];
                        mx = [mx[0].max(p.x), mx[1].max(p.y)];
                    }
                    lw.push((*a, *b, *t));
                }
                Kind::Room { a, b: c, name, .. } => {
                    area += ((c.x - a.x) as f64 * (c.y - a.y) as f64).abs();
                    if name.contains("기계실") && bay_w > 1.0 {
                        let mw = (c.x - a.x).abs();
                        let nb = ((mw / bay_w) - 1e-3).ceil().max(1.0);
                        taken += nb as usize - usize::from(nb * bay_w - mw > 0.5);
                    }
                    if !name.starts_with("복도") && !name.contains("기계실") {
                        n_rooms += 1;
                    }
                    let u = crate::hvacload::room_usage(e,name).0;
                    if u != crate::hvacload::RoomUsageKind::Mechanical {
                        let a = ((c.x - a.x) as f64 * (c.y - a.y) as f64).abs();
                        cond_area += a;
                        if u == want_usage {
                            usage_area += a;
                        } else if !name.starts_with("복도") && other_rooms.len() < 8 {
                            other_rooms.push(format!("{} {}", fl(l), name.replace(['\r', '\n'], " ")));
                        }
                    }
                }
                Kind::Terminal { flow, sys: crate::model::DuctSys::Supply, .. } => {
                    if (flow - b.cmh_per_terminal).abs() > 0.1 {
                        cmh_ok = false;
                    }
                }
                _ => {}
            }
        }
        if !((mx[0] - mn[0] - b.width_mm).abs() <= 1.0 && (mx[1] - mn[1] - b.depth_mm).abs() <= 1.0) {
            bad_outline.push(if mn[0].is_finite() { format!("{} {:.0} x {:.0}", fl(l), mx[0] - mn[0], mx[1] - mn[1]) } else { format!("{} 벽 없음", fl(l)) });
        } else {
            // scoring-11: and the four sides covered by walls
            let c = |x: f32, y: f32| crate::model::p2(x, y);
            for (side, ea, eb) in [("아래", c(mn[0], mn[1]), c(mx[0], mn[1])), ("오른", c(mx[0], mn[1]), c(mx[0], mx[1])), ("위", c(mx[0], mx[1]), c(mn[0], mx[1])), ("왼", c(mn[0], mx[1]), c(mn[0], mn[1]))] {
                let (gap, _) = side_gap(&lw, ea, eb);
                if gap > 50.0 {
                    bad_outline.push(format!("{} {side}쪽 변에 벽 없는 길이 {gap:.0} mm", fl(l)));
                }
            }
        }
        if n_rooms + taken != b.rooms_x * b.rooms_y {
            bad_rooms.push(format!("{} {n_rooms}개{}", fl(l), if taken > 0 { format!(" (기계실이 실 {taken}개 차지)") } else { String::new() }));
        }
        let want = b.width_mm as f64 * b.depth_mm as f64;
        if (area - want).abs() > 0.01 * want {
            bad_area.push(format!("{} {:.1} m2", fl(l), area / 1e6));
        }
        // scoring-7: a storey with no diffusers is `n층 디퓨저 없음` (포함 계통), not the airflow
        if cond_area > 0.0 {
            let share = usage_area / cond_area;
            usage_share.push(format!("{} {:.0}%", fl(l), share * 100.0));
            if share < 0.5 {
                bad_usage.push(format!("{} {:.0}%", fl(l), share * 100.0));
            }
        } else {
            bad_usage.push(format!("{} 공조 실 없음", fl(l)));
        }
    }
    let tail = |v: &Vec<String>| if v.is_empty() { String::new() } else { format!(", 다름: {}", v.join(", ")) };
    conds.push(("외곽", bad_outline.is_empty(), format!("{:.0} x {:.0} mm{}", b.width_mm, b.depth_mm, tail(&bad_outline)), true));
    conds.push(("실 수", bad_rooms.is_empty(), format!("층마다 {} x {} (복도 제외, 기계실이 통째로 차지한 실 포함){}", b.rooms_x, b.rooms_y, tail(&bad_rooms)), true));
    let others = if other_rooms.is_empty() { String::new() } else { format!(" (정보: 다른 용도 실 {})", other_rooms.join(", ")) };
    conds.push(("용도", bad_usage.is_empty(), format!("`{word}`로 읽히는 실이 공조 실 면적의 50% 이상 ({}){}{others}", usage_share.join(", "), tail(&bad_usage)), true));
    conds.push(("실 면적", bad_area.is_empty(), format!("층마다 실 면적 합 {:.1} m2{}", b.width_mm as f64 * b.depth_mm as f64 / 1e6, tail(&bad_area)), true));
    if b.include_duct {
        conds.push(("개당 풍량", cmh_ok, format!("{:.1} CMH", b.cmh_per_terminal), false));
    }
    // the systems, level by level (`3층 덕트 없음`)
    let mut sys_bad = Vec::new();
    for &l in &lv {
        let has = |f: &dyn Fn(&crate::model::Element) -> bool| on(l).any(f);
        let duct = has(&|e| matches!(e.kind, Kind::Duct { .. }));
        let fire = has(&|e| matches!(e.kind, Kind::Pipe { sys: crate::model::PipeSys::Fire, .. }));
        // 4C W2: the routed tray system is the power trays; a communication tray is not it
        let tray = has(&|e| matches!(e.kind, Kind::Tray { sys: crate::model::TraySys::Power, .. }));
        let marks = has(&mepeng::managed_bwo);
        // scoring-7: each system with its end fixtures, storey by storey
        let diffusers = has(&|e| matches!(e.kind, Kind::Terminal { .. }));
        let heads = has(&|e| matches!(e.kind, Kind::Sprinkler { .. }));
        let lights = has(&|e| matches!(e.kind, Kind::Light { .. }));
        for (name, want, got, end, has_end) in [("덕트", b.include_duct, duct, "디퓨저", diffusers), ("소화 배관", b.include_pipe, fire, "헤드", heads), ("트레이", b.include_tray, tray, "조명", lights)] {
            if want != got {
                sys_bad.push(format!("{} {name} {}", fl(l), if want { "없음" } else { "있음 (브리프에서 뺌)" }));
            }
            if want && !has_end {
                sys_bad.push(format!("{} {end} 없음", fl(l)));
            }
        }
        // Check the built elements, independently of route planning and flow tags.
        if !b.include_pipe && has(&|e| matches!(e.kind, Kind::Pipe { sys, .. } if sys != crate::model::PipeSys::Fire)) {
            sys_bad.push(format!("{} 비소화 배관 있음 (브리프에서 뺌)", fl(l)));
        }
        if !b.include_pipe && heads {
            sys_bad.push(format!("{} 헤드 있음 (브리프에서 뺌)", fl(l)));
        }
        if marks && !b.include_sleeves {
            sys_bad.push(format!("{} 슬리브 표식 있음 (브리프에서 뺌)", fl(l)));
        }
    }
    conds.push(("포함 계통", sys_bad.is_empty(), if sys_bad.is_empty() { format!("덕트 {}, 배관 {}, 트레이 {}, 슬리브 {}", b.include_duct, b.include_pipe, b.include_tray, b.include_sleeves) } else { sys_bad.join(", ") }, true));
    // brief-17: the tie-in is made and ends within 150 mm of the height asked for
    for t in &b.tie_ins {
        let tag = format!("TIE_IN:{} ", t.name);
        // records-8: on the tie-in's storey only
        let z = proj.elements.iter().filter(|e| e.level == t.level && e.note.starts_with(&tag)).find_map(|e| match &e.kind {
            Kind::Duct { z, .. } | Kind::Pipe { z, .. } | Kind::Tray { z, .. } => Some(*z),
            _ => None,
        });
        match z {
            Some(z) => {
                let dz = (z - t.elev_mm).abs();
                conds.push(("tie-in", dz <= 150.0, format!("{} 높이 {:.0} mm, 요청 {:.0} mm, 높이 차 {dz:.0} mm (150 mm까지 일치)", t.name, z, t.elev_mm), false));
            }
            // 1.2: the run's words do not count any more, so a tie-in not made at all is
            // a critical mismatch (a height off is not)
            None => conds.push(("tie-in", false, format!("{} 없음", t.name), true)),
        }
    }
    conds
}

/// fix-5a2 7: the 1-based number of the `k`th box read from a reference IFC: its
/// element's when every box has one (the boxes of one element share it), else its own.
pub(crate) fn ifc_number(owner: &[u32], ifc_boxes: usize, k: usize) -> usize {
    match owner.get(k) {
        Some(o) if owner.len() == ifc_boxes => *o as usize + 1,
        _ => k + 1,
    }
}

/// The name of each record box by where it came from (2c 1.3): the brief's boxes, those
/// read from `ref_ifc_path` (the last `ifc_boxes` of them), the brief's plan obstacles,
/// then the boxes of earlier runs; 1-based.
pub(crate) fn obstacle_names(n: usize, rb: Option<&crate::brief::ResolvedBrief>) -> Vec<String> {
    let Some(rb) = rb else {
        return (0..n).map(|k| format!("참조 장애물 {}", k + 1)).collect();
    };
    let refs = rb.brief.ref_obstacles.len();
    let direct = refs.saturating_sub(rb.ifc_boxes);
    let plan = refs + rb.brief.external_obstacles.len();
    (0..n)
        .map(|k| match k {
            k if k < direct => format!("브리프 장애물 {}", k + 1),
            k if k < refs => format!("참조 IFC 장애물 {}", ifc_number(&rb.ifc_owner, rb.ifc_boxes, k - direct)),
            k if k < plan => format!("브리프 평면 장애물 {}", k - refs + 1),
            k => format!("이전 실행 장애물 {}", k - plan + 1),
        })
        .collect()
}

/// 4.1, 2c 1.1: elements of other storeys reaching into a run's storeys over its plan,
/// by their real outline: one warning line (`1층 벽, 기둥 7개가 최대 100 mm 올라옴`);
/// a real clash with the new design is CLASH_HARD_3D or VERTICAL_LINK_BLOCKED.
fn reach_defects(proj: &Project, r: &Run) -> Vec<BimDefect> {
    let b = &r.rb.brief;
    // 2e 3.5: the new plan out to the outer faces of its walls
    // The brief rectangle has no translation. Use it only as a fallback
    // when the actual plan has no walls to locate it.
    let (mut lo, mut hi) = (crate::model::p2(f32::INFINITY, f32::INFINITY), crate::model::p2(f32::NEG_INFINITY, f32::NEG_INFINITY));
    for e in proj.elements.iter().filter(|e| r.levels.contains(&e.level) && matches!(e.kind, Kind::Wall { .. })) {
        if let Some(w) = body_of(proj, e) {
            for p in w.quad.0 {
                lo = crate::model::p2(lo.x.min(p.x), lo.y.min(p.y));
                hi = crate::model::p2(hi.x.max(p.x), hi.y.max(p.y));
            }
        }
    }
    if !lo.x.is_finite() {
        lo = crate::model::p2(0.0, 0.0);
        hi = crate::model::p2(b.width_mm, b.depth_mm);
    }
    let plan = crate::mepnet::box_quad(lo.x, lo.y, hi.x, hi.y);
    let over: Vec<crate::autobim::Reach> = crate::autobim::reaching_elements(proj, &r.levels).into_iter().filter(|x| crate::mepnet::quads_overlap(&crate::mepnet::Quad(x.foot), &plan, 0.0)).collect();
    if over.is_empty() {
        return Vec::new();
    }
    let mut parts = Vec::new();
    for below in [true, false] {
        let mut by_level: BTreeMap<usize, Vec<&crate::autobim::Reach>> = BTreeMap::new();
        for x in over.iter().filter(|x| x.below == below) {
            by_level.entry(x.level).or_default().push(x);
        }
        for (l, xs) in by_level {
            let mut kinds: Vec<&str> = Vec::new();
            for x in &xs {
                let k = x.group.name();
                if !kinds.contains(&k) {
                    kinds.push(k);
                }
            }
            let max = xs.iter().map(|x| x.depth).fold(0.0f32, f32::max);
            let mut ids: Vec<String> = xs.iter().take(8).map(|x| format!("#{}", x.id)).collect();
            if xs.len() > 8 {
                ids.push("...".into());
            }
            parts.push(format!("{} {} {}개가 최대 {:.0} mm {} ({})", proj.level_name(l), kinds.join(", "), xs.len(), max, if below { "올라옴" } else { "내려옴" }, ids.join(", ")));
        }
    }
    let ids: Vec<u64> = over.iter().map(|x| x.id).collect();
    let first = &over[0];
    let mid = first.foot.iter().fold(crate::model::p2(0.0, 0.0), |a, p| a + *p) * 0.25;
    let m = format!("{} 새 평면에 다른 층 요소가 이어짐: {}", storeys_label(proj, &r.levels), parts.join("; "));
    vec![defect(BimGateId::ArchSpace, "BRIEF_MATCH", "LEVEL_REACH", DefectSeverity::Warning, ids, first.level, Some([mid.x, mid.y]), format!("{}개", over.len()), "대상 층 밖".into(), m, None)]
}

/// 2d 1.1 (storeys-8): the storeys a run made: as written by the run, or (a brief the run
/// did not write) the storeys of its range that were not there before a base=current run.
pub fn made_by(rb: &crate::brief::ResolvedBrief, levels: &crate::model::Storeys) -> Vec<usize> {
    if !rb.made_levels.is_empty() {
        return rb.made_levels.clone();
    }
    levels.iter().filter(|&l| rb.base != Some(crate::brief::BriefBase::Current) || l >= rb.kept_levels).collect()
}

/// The brief conditions of every run of the record, each on its own storeys (1.1). Problems
/// a run met do not count here: the model is checked again (1.2). 2f 1.6 (records-12):
/// one condition per kind however the runs were split, wrong when wrong on any storey.
fn eval_brief(proj: &Project, runs: &[Run], table: Option<&crate::runtable::RunTable>) -> Item {
    let g = BimGateId::ArchSpace;
    if runs.is_empty() {
        return Item::not_applicable("브리프 없이 채점");
    }
    let many = runs.len() > 1;
    // storeys-8: the storeys any run of the record made
    let mut made: Vec<usize> = runs.iter().flat_map(|r| r.made.iter().copied()).collect();
    made.sort_unstable();
    made.dedup();
    // (key, shown name, ok, details of the storeys that differ, the first detail, critical, storey)
    struct C {
        key: String,
        name: &'static str,
        ok: bool,
        bad: Vec<String>,
        crit: bool,
        lvl: usize,
    }
    let mut conds: Vec<C> = Vec::new();
    let mut empty: Vec<String> = Vec::new();
    for r in runs {
        let tag = if many { format!("{} ", r.label) } else { String::new() };
        // scoring-15: nothing on the run's storeys matches nothing
        if !proj.elements.iter().any(|e| r.levels.contains(&e.level)) {
            empty.push(format!("{}{}", tag, storeys_label(proj, &r.levels)));
        }
        for (name, ok, detail, crit) in brief_conds(proj, &r.rb, &r.levels, &made) {
            let key = if name == "tie-in" { format!("tie-in {}", detail.split_whitespace().next().unwrap_or("")) } else { name.to_string() };
            let lvl = r.levels.lowest().unwrap_or(0);
            let c = match conds.iter_mut().position(|c| c.key == key) {
                Some(i) => &mut conds[i],
                None => {
                    conds.push(C { key, name, ok: true, bad: Vec::new(), crit, lvl });
                    conds.last_mut().unwrap()
                }
            };
            if !ok {
                if c.ok {
                    c.crit = crit;
                    c.lvl = lvl;
                } else {
                    c.crit |= crit;
                }
                c.ok = false;
                c.bad.push(format!("{tag}{detail}"));
            }
        }
    }
    // 2f 1.1 (records-2): `남는 층` of each new-model run, as it was checked when the run
    // finished, while the run has a storey
    if let Some(t) = table {
        let runs_new: Vec<&crate::runtable::LogEntry> = t.log.iter().filter(|e| e.extra.is_some() && t.alive(e.run_no)).collect();
        if !runs_new.is_empty() {
            let left: BTreeSet<usize> = runs_new.iter().filter_map(|e| e.extra.as_ref()).flatten().copied().filter(|&l| l < proj.levels.len() && t.row(l).is_none()).collect();
            let names: Vec<String> = left.iter().map(|&l| proj.level_name(l)).collect();
            let ok = left.is_empty();
            let detail = if ok { "없음".to_string() } else { format!("요소가 있는 층 {}", names.join(", ")) };
            conds.push(C { key: "남는 층".into(), name: "남는 층", ok, bad: if ok { Vec::new() } else { vec![detail.clone()] }, crit: true, lvl: left.iter().next().copied().unwrap_or(0) });
        }
    }
    let mut defects: Vec<BimDefect> = runs.iter().flat_map(|r| reach_defects(proj, r)).collect();
    for c in conds.iter().filter(|c| !c.ok) {
        let sev = if c.crit { DefectSeverity::Critical } else { DefectSeverity::Warning };
        let detail = c.bad.join("; ");
        defects.push(defect(g, "BRIEF_MATCH", "BRIEF_MISMATCH", sev, vec![], c.lvl, None, "다름".into(), detail.clone(), format!("브리프 조건 `{}` ({detail})이 모델과 다릅니다.", c.name), None));
    }
    let matched = conds.iter().filter(|c| c.ok).count();
    let differs: Vec<String> = conds.iter().filter(|c| !c.ok).map(|c| format!("{}: {}", c.name, c.bad.join("; "))).collect();
    let mut reason = format!("브리프 조건 {}/{} 일치{}", matched, conds.len(), if differs.is_empty() { String::new() } else { format!(" (다름: {})", differs.join("; ")) });
    let ratio = if empty.is_empty() {
        matched as f32 / conds.len().max(1) as f32
    } else {
        reason.push_str(&format!(", 대상 층에 요소 없음 ({})이라 0", empty.join(", ")));
        0.0
    };
    Item::ratio(ratio, reason, defects)
}

/// `budgets`: the record's budgets and their storeys (`None`: no record, the
/// config's budget on `levels` or the whole model).
fn eval_budgets(
    full: &Project, runs: &crate::runtable::RunTable, budgets: Option<&[BudgetShare]>,
    levels: Option<&crate::model::Storeys>, cfg: &BimCheckConfig, vertical: Option<&[crate::mepnet::VerticalLink]>,
) -> Item {
    // 2d 1.5: the building's cost once per scoring
    let whole = std::cell::OnceCell::new();
    // Each budget selects complete storeys. Within-storey joins are independent
    // by level. Reuse the evaluated links only for the identical input, and
    // keep both kinds of geometry local to this scoring call.
    let topology = std::cell::OnceCell::new();
    let fallback = std::cell::OnceCell::new();
    let risers = std::cell::OnceCell::new();
    let estimate = |p: &Project, scope: Option<&[usize]>| {
        let all = vertical.unwrap_or_else(|| fallback.get_or_init(|| crate::mepnet::vertical_links(full)));
        let selected: Vec<_>;
        let links = if let Some(ls) = scope {
            selected = all.iter().filter(|l| ls.contains(&l.level)).cloned().collect();
            selected.as_slice()
        } else {
            all
        };
        let rises = risers.get_or_init(|| crate::mepnet::riser_links(full));
        kestimate::estimate_resolved(p, &kestimate::EstimateConfig::default(), full, runs,
            topology.get_or_init(|| crate::fabspool::quantities(full, runs)), links, rises).summary.grand_total
    };
    let whole = || *whole.get_or_init(|| estimate(full, None));
    // All scopes share immutable project metadata. Reuse one scratch
    // project inside this evaluation, refilling it from the original in
    // model order even when storey selections overlap.
    let mut scratch: Option<Project> = None;
    let mut on = |ls: &[usize], config: &BimCheckConfig| {
        let p = if full.elements.iter().any(|e| !ls.contains(&e.level)) {
            if let Some(selected) = &mut scratch {
                selected.elements.clear();
                selected.elements.extend(full.elements.iter().filter(|e| ls.contains(&e.level)).cloned());
                &*selected
            } else {
                let mut selected = full.clone();
                selected.elements.retain(|e| ls.contains(&e.level));
                &*scratch.insert(selected)
            }
        } else {
            full
        };
        eval_budget(p, full, Some(ls), config, &estimate, &whole)
    };
    let Some(budgets) = budgets else {
        return match levels {
            Some(r) => {
                let ls: Vec<usize> = r.0.clone();
                on(&ls, cfg)
            }
            None => eval_budget(full, full, None, cfg, &estimate, &whole),
        };
    };
    // each budget with its storeys; one of `null` is not compared (2f 1.2)
    let shares: Vec<BudgetShare> = budgets.iter().filter(|s| s.amount.is_some()).cloned().collect();
    let items: Vec<Item> = shares
        .iter()
        .map(|s| {
            let c = BimCheckConfig { target_budget_krw: s.amount, ..cfg.clone() };
            on(&s.levels, &c)
        })
        .collect();
    if items.len() <= 1 {
        return items.into_iter().next().unwrap_or_else(|| Item::not_applicable("예산 없음 (예산 비교 안 함)"));
    }
    let reason = items.iter().zip(&shares).map(|(it, s)| format!("{}의 예산: {}", s.from, it.reason)).collect::<Vec<_>>().join(" / ");
    let defects: Vec<BimDefect> = items.iter().flat_map(|it| it.defects.iter().cloned()).collect();
    let ratios: Vec<f32> = items.iter().filter_map(|it| if let Outcome::Ratio(x) = it.outcome { Some(x) } else { None }).collect();
    if items.iter().any(|it| matches!(it.outcome, Outcome::NotEvaluated)) {
        Item { defects, ..Item::not_evaluated(reason) }
    } else if ratios.is_empty() {
        Item::not_applicable(reason)
    } else {
        Item::ratio(ratios.iter().copied().fold(1.0, f32::min), reason, defects)
    }
}

// ---------------------------------------------------------------------------
// G2: connectivity
// ---------------------------------------------------------------------------

fn eval_conn(proj: &Project, conn: &crate::mepnet::Connectivity, links: &[crate::mepnet::VerticalLink], riser_summary: &str, groups: &[crate::mepnet::RiserGroup], gaps: &[crate::mepnet::RiserGap], in_table: &dyn Fn(usize, crate::mepnet::RunClass) -> bool) -> Item {
    let run_riser = |g: &crate::mepnet::RiserGroup| g.stubs.iter().any(|s| in_table(s.level, g.class));
    let g = BimGateId::MepConnectivity;
    let mut defects = Vec::new();
    let label = |id: u64| {
        proj.get(id).map_or("선형", |e| match e.kind {
            Kind::Duct { .. } => "덕트",
            Kind::Pipe { .. } => "배관",
            _ => "트레이",
        })
    };
    for &(id, lvl, p) in &conn.isolated {
        defects.push(defect(g, "CONN", "MEP_ISOLATED_RUN", DefectSeverity::Warning, vec![id], lvl, Some([p.x, p.y]), "2 open ends".into(), "0 open ends".into(), format!("{} #{}가 양단 모두 미연결(고립) 상태입니다.", label(id), id), None));
    }
    for &(id, lvl, p) in &conn.open_ends {
        defects.push(defect(g, "CONN", "MEP_OPEN_END", DefectSeverity::Info, vec![id], lvl, Some([p.x, p.y]), "1 open end".into(), "0 open ends".into(), format!("{} #{}의 한쪽 끝단이 미연결 상태입니다 (같은 계통, 평면 150 mm, 높이 차 150 mm 이내만 연결).", label(id), id), None));
    }
    for (lvl, class, kind, ids) in &conn.unserved {
        let p = ids.first().and_then(|id| proj.get(*id)).and_then(|e| match &e.kind {
            Kind::Terminal { p, .. } | Kind::Sprinkler { p, .. } | Kind::Light { p, .. } | Kind::Equip { p, .. } => Some([p.x, p.y]),
            _ => None,
        });
        defects.push(defect(g, "CONN", "MEP_UNSERVED", DefectSeverity::Critical, ids.clone(), *lvl, p, format!("{}개", ids.len()), "0".into(), format!("{} {} {}개에 공급원에서 이어진 {}{} 닿지 않습니다.", proj.level_name(*lvl), kind.label(), ids.len(), class.label(), crate::mepnet::iga(&class.label())), None));
    }
    for (lvl, ids) in &conn.tray_no_panel {
        let p = ids.first().and_then(|id| proj.get(*id)).and_then(|e| match &e.kind {
            Kind::Tray { a, b, .. } => Some([(a.x + b.x) * 0.5, (a.y + b.y) * 0.5]),
            _ => None,
        });
        defects.push(defect(g, "CONN", "TRAY_NO_PANEL", DefectSeverity::Critical, ids.clone(), *lvl, p, format!("{}개", ids.len()), "0".into(), format!("{} 트레이 {}개가 분전반이나 트레이 입상에 이어지지 않습니다.", proj.level_name(*lvl), ids.len()), None));
    }
    for (lvl, class) in &conn.no_source {
        defects.push(defect(g, "CONN", "MEP_NO_SOURCE", DefectSeverity::Info, vec![], *lvl, None, "공급원 없음".into(), "입상, 펌프 또는 냉동기".into(), format!("{} {} 공급원을 확인할 수 없음 (입상, 펌프, 냉동기 없음)", proj.level_name(*lvl), class.label()), None));
    }
    let open = conn.open_count();
    if conn.runs == 0 && conn.needs == 0 {
        return Item::not_evaluated("덕트, 배관, 트레이와 기구 없음");
    }
    let shares: Vec<String> = conn.systems.iter().filter(|(_, (n, _))| *n > 0).map(|(s, (n, k))| format!("{} {k}/{n}", s.label())).collect();
    let mut notes = Vec::new();
    if conn.excluded > 0 {
        notes.push(format!("제외 {}개", conn.excluded));
    }
    if !conn.fire_assumed.is_empty() {
        let lv: Vec<String> = conn.fire_assumed.iter().map(|&l| proj.level_name(l)).collect();
        notes.push(format!("소화 공급원 가정 ({}: 입상 없어 가장 굵은 관 무리)", lv.join(", ")));
    }
    let reason = format!(
        "계통별 이어진 기구 비율 평균 {:.3} ({}), 구간 {}개 미연결 끝 {open}, 모델 밖 연결 {}개는 확인 안 함{}, {}, {}",
        conn.served_share(),
        if shares.is_empty() { "필요한 기구 없음".to_string() } else { shares.join(", ") },
        conn.runs,
        conn.outside,
        if notes.is_empty() { String::new() } else { format!(", {}", notes.join(", ")) },
        crate::mepnet::links_summary(links),
        riser_summary
    );
    // 2e 2.1, 2.2: a riser section smaller than what it carries in the whole building,
    // the load counted on the model; the model is not changed, the fix is given. A riser
    // whose load cannot be counted, or with no way known, is not passed: it is said
    let (mut sections, mut broken) = (0usize, BTreeSet::new());
    let mut not_sized: Vec<String> = Vec::new();
    let mut assumed: Vec<String> = Vec::new();
    // 2g 3.5: risers with no size rule, by system: (sections, stubs and sizes)
    let mut no_rule: BTreeMap<String, (usize, Vec<String>, usize)> = BTreeMap::new();
    // 2h 0: sections whose size is not judged leave the count, unless blocked or cut
    let mut no_size_ids: BTreeSet<u64> = BTreeSet::new();
    for gr in groups {
        sections += gr.stubs.len();
        if gr.need(1.0).is_none() {
            no_size_ids.extend(gr.stubs.iter().map(|s| s.id));
            let no_size = match gr.class {
                crate::mepnet::RunClass::Pipe(crate::model::PipeSys::ColdWater | crate::model::PipeSys::HotWater | crate::model::PipeSys::Sanitary) => true,
                crate::mepnet::RunClass::Tray(_) => gr.flow != crate::mepnet::Flow::Unknown,
                _ => false,
            };
            if no_size {
                // said, and not counted as passed connections
                let e = no_rule.entry(gr.kind_name()).or_insert((0, Vec::new(), gr.stubs[0].level));
                e.0 += gr.stubs.len();
                let size = |s: &crate::mepnet::RiserStub| if matches!(gr.class, crate::mepnet::RunClass::Tray(_)) { format!("W{:.0}", s.size) } else { format!("DN{:.0}", s.size) };
                e.1.extend(gr.stubs.iter().map(|s| format!("{} #{} {}", proj.level_name(s.level), s.id, size(s))));
            }
            if gr.flow == crate::mepnet::Flow::Unknown && matches!(gr.class.kind(), crate::mepnet::RunKind::Duct | crate::mepnet::RunKind::Tray) {
                let s = &gr.stubs[0];
                let sev = if run_riser(&gr) { DefectSeverity::Critical } else { DefectSeverity::Warning };
                if sev == DefectSeverity::Critical {
                    broken.extend(gr.stubs.iter().map(|s| s.id));
                }
                defects.push(defect(g, "CONN", "MEP_NO_SOURCE", sev, gr.stubs.iter().map(|s| s.id).collect(), s.level, Some([gr.at.x, gr.at.y]), "공급원 없음".into(), "AHU, 팬 또는 분전반".into(), format!("{}: 공급원이 모델에 없음 (크기와 경로 확인 안 함)", gr.name(proj)), None));
            }
            continue;
        }
        if let Some(why) = &gr.uncounted {
            not_sized.push(format!("{} ({why})", gr.name(proj)));
            no_size_ids.extend(gr.stubs.iter().map(|s| s.id));
            continue;
        }
        if gr.flow == crate::mepnet::Flow::Many {
            not_sized.push(format!("{} ({})", gr.name(proj), gr.source_note(proj)));
            no_size_ids.extend(gr.stubs.iter().map(|s| s.id));
            continue;
        }
        if gr.flow == crate::mepnet::Flow::Up {
            assumed.push(gr.name(proj));
        }
        let unit = gr.unit().unwrap_or("");
        for s in &gr.stubs {
            let Some(need) = gr.need(s.carried) else { continue };
            if s.size + 0.5 < need {
                broken.insert(s.id);
                let what = if unit == "헤드" { format!("헤드 {}개", s.carried) } else { format!("{:.1} {unit}", s.carried) };
                defects.push(defect(g, "CONN", "RISER_UNDERSIZED", DefectSeverity::Critical, vec![s.id], s.level, Some([s.at.x, s.at.y]), format!("DN{:.0}", s.size), format!("DN{:.0}", need), format!("{} DN{:.0}, 필요 DN{:.0} ({what}, {})", gr.stub_name(proj, s), s.size, need, gr.source_note(proj)), Some(format!("SET id={} dn={:.0}", s.id, need))));
            }
        }
    }
    let mut reason = reason;
    for e in proj.elements.iter().filter(|e| e.note.starts_with("RISER ")) {
        if let (Some((a,b)), Some(tag)) = (e.ends(), crate::mepnet::tie_in_out(&e.note)) {
            match crate::mepnet::outer_end(e, a, b) {
                Some(end) if end.dist(tag) >= 0.1 => reason.push_str(&format!(", 입상 #{}의 OUT과 현재 끝점 불일치, 현재 끝점으로 계산", e.id)),
                None => reason.push_str(&format!(", 입상 #{}의 OUT 끝점을 특정할 수 없어 층간 연결을 제외함", e.id)),
                _ => {}
            }
        }
    }
    for (kind, (n, list, lvl)) in &no_rule {
        let text = format!("크기 평가 안 됨: {kind} 입상 {n}구간 ({}), 크기 기준 없음", list.join(", "));
        reason.push_str(&format!(", {text}"));
        // 2h 0: no size rule in the app (cold, hot water, drain, tray) is only a note
        defects.push(defect(g, "CONN", "RISER_NOT_SIZED", DefectSeverity::Info, vec![], *lvl, None, format!("{n}구간"), "0".into(), text, None));
    }
    if !assumed.is_empty() {
        reason.push_str(&format!(", 공급원을 아래로 가정: {}", assumed.join(", ")));
    }
    if !not_sized.is_empty() {
        reason.push_str(&format!(", 크기 평가 안 됨: {}", not_sized.join(", ")));
        defects.push(defect(g, "CONN", "RISER_NOT_SIZED", DefectSeverity::Warning, vec![], 0, None, format!("{}개", not_sized.len()), "0".into(), format!("크기 평가 안 됨: {}", not_sized.join(", ")), None));
    }
    // 2e 2.5: each storey section of a riser is one connection; a section with a
    // critical size or path defect is broken (the path ones are found with the clashes:
    // not carried on through a storey a run made with the system, or blocked on the way
    // of a run's riser)
    let mut missing = BTreeSet::new();
    for gp in gaps {
        let gr = &groups[gp.group];
        if (gp.by.is_some() && run_riser(gr)) || (gp.by.is_none() && in_table(gp.level, gr.class)) {
            if gp.stubbed {
                broken.insert(gp.stub_id);
            } else {
                // A missing storey has no stub ID of its own. Count its path once.
                missing.insert((gp.level, gp.stub_id));
            }
        }
    }
    let sections = sections - no_size_ids.iter().filter(|id| !broken.contains(id)).count() + missing.len();
    let broken = broken.len() + missing.len();
    let total = 2 * conn.runs + sections;
    reason.push_str(&format!(", 입상 {sections}구간 중 끊김 {broken}개, 연결 분모 {total}개, 미연결 합계 {}개", open + broken));
    Item::ratio(conn.ratio_with(sections, broken), reason, defects)
}


// ---------------------------------------------------------------------------
// G3: clashes, same-system overlaps, reference boxes and blocked vertical links
// ---------------------------------------------------------------------------

// the part of convex polygon `p` inside convex polygon `clip` (both counter- or clockwise)
fn clip(p: &[P2], clip: &[P2]) -> Vec<P2> {
    let area: f32 = (0..clip.len()).map(|i| {
        let (a, b) = (clip[i], clip[(i + 1) % clip.len()]);
        a.x * b.y - b.x * a.y
    }).sum();
    let s = if area >= 0.0 { 1.0 } else { -1.0 };
    let mut out: Vec<P2> = p.to_vec();
    for i in 0..clip.len() {
        let (a, b) = (clip[i], clip[(i + 1) % clip.len()]);
        let side = |q: P2| s * ((b.x - a.x) * (q.y - a.y) - (b.y - a.y) * (q.x - a.x));
        let inp = std::mem::take(&mut out);
        for j in 0..inp.len() {
            let (c, d) = (inp[j], inp[(j + 1) % inp.len()]);
            let (sc, sd) = (side(c), side(d));
            if sc >= 0.0 {
                out.push(c);
            }
            if (sc >= 0.0) != (sd >= 0.0) {
                let t = sc / (sc - sd);
                out.push(P2 { x: c.x + (d.x - c.x) * t, y: c.y + (d.y - c.y) * t });
            }
        }
        if out.is_empty() {
            break;
        }
    }
    out
}

/// 2d 2.1: a duct, pipe or tray going along inside a wall (not through it): its real
/// outline overlaps the wall for more than 300 mm beyond what a square crossing takes
/// (the wall thickness). `(run, wall, level, length along the run mm, critical)`:
/// critical when the run is wider than the wall less 50 mm or comes out of a face of the
/// wall; a thin pipe that stays inside the wall is a warning.
/// 2e 3 (checks-0, 1, 4): a run going along inside a wall of any storey, by absolute
/// heights: the overlap is deeper than `tol` across the wall and in height, the run lies
/// within 15 degrees of the wall (steeper is a crossing) and goes on in it for more than
/// the wall's thickness and 300 mm. `(run, wall, run's storey, mm along, critical)`.
pub fn runs_in_walls(proj: &Project, tol: f32) -> Vec<(u64, u64, usize, f32, bool, f32)> {
    let tol = tol.max(crate::clash::CONTACT_MM);
    fn rect(a: P2, b: P2, w: f32) -> Option<([P2; 4], (f32, f32), (f32, f32))> {
        let (dx, dy) = (b.x - a.x, b.y - a.y);
        let len = (dx * dx + dy * dy).sqrt();
        if len < 1.0 {
            return None;
        }
        let (ux, uy) = (dx / len, dy / len);
        let (nx, ny) = (-uy * w * 0.5, ux * w * 0.5);
        Some(([P2 { x: a.x + nx, y: a.y + ny }, P2 { x: b.x + nx, y: b.y + ny }, P2 { x: b.x - nx, y: b.y - ny }, P2 { x: a.x - nx, y: a.y - ny }], (ux, uy), (a.x, a.y)))
    }
    let mut out = Vec::new();
    let elev = |l: usize| proj.levels.get(l).map_or(0.0, |v| v.elev);
    // (id, outline, along, a point on the centre line, thickness, bottom, top)
    let walls: Vec<(u64, [P2; 4], (f32, f32), (f32, f32), f32, f32, f32)> = proj
        .elements
        .iter()
        .filter_map(|e| match &e.kind {
            Kind::Wall { a, b, t, h, .. } => rect(*a, *b, *t).map(|(r, u, o)| (e.id, r, u, o, *t, elev(e.level), elev(e.level) + h)),
            _ => None,
        })
        .collect();
    let bounds = |r: &[P2; 4]| r.iter().fold((r[0], r[0]), |(lo, hi), p| (P2 { x: lo.x.min(p.x), y: lo.y.min(p.y) }, P2 { x: hi.x.max(p.x), y: hi.y.max(p.y) }));
    let grid = crate::model::BoxGrid::new(&walls.iter().map(|w| bounds(&w.1)).collect::<Vec<_>>());
    let mut near = Vec::new();
    let sin15 = 15f32.to_radians().sin();
    // 2f 2.1 (checks-5): each pair that lies along, with its stretch on the run's line;
    // pieces joined on one line are summed below. (run index, wall index, storey,
    // from, to on the line, critical, the run's line)
    struct Pair {
        run: usize,
        wall: usize,
        level: usize,
        lo: f32,
        hi: f32,
        depth: f32,
        crit: bool,
    }
    let mut pairs: Vec<Pair> = Vec::new();
    // a run's line: (a, b, direction made one way, system key)
    let mut lines: BTreeMap<usize, (P2, P2, (f32, f32), String)> = BTreeMap::new();
    let canon = |u: (f32, f32)| if u.0 > 1e-6 || (u.0.abs() <= 1e-6 && u.1 > 0.0) { u } else { (-u.0, -u.1) };
    for (ei, e) in proj.elements.iter().enumerate() {
        let (a, b, size, z) = match &e.kind {
            Kind::Duct { a, b, w, h, z, .. } | Kind::Tray { a, b, w, h, z, .. } => (*a, *b, (*w, *h), *z),
            // 2e: the outer diameter, from the table for every size
            Kind::Pipe { a, b, dia, z, .. } => {
                let od = crate::mepdim::steel_width(*dia);
                (*a, *b, (od, od), *z)
            }
            _ => continue,
        };
        let Some((r, u, _)) = rect(a, b, size.0) else { continue };
        let (z0, z1) = (elev(e.level) + z - size.1 * 0.5, elev(e.level) + z + size.1 * 0.5);
        let (lo, hi) = bounds(&r);
        grid.near_box(lo, hi, &mut near);
        near.sort_unstable();
        near.dedup();
        for &k in &near {
            let (_, ref wr, wu, wo, t, w0, w1) = walls[k as usize];
            // heights, absolute: deeper than the tolerance
            if z1.min(w1) - z0.max(w0) <= tol {
                continue;
            }
            // steeper than 15 degrees: a crossing
            if (u.0 * wu.1 - u.1 * wu.0).abs() > sin15 {
                continue;
            }
            // across the wall: the run's band against the wall's, deeper than the tolerance
            let off = |q: &P2| (q.x - wo.0) * -wu.1 + (q.y - wo.1) * wu.0;
            let (o0, o1) = r.iter().map(off).fold((f32::MAX, f32::MIN), |(lo, hi), v| (lo.min(v), hi.max(v)));
            let depth = o1.min(t * 0.5) - o0.max(-t * 0.5);
            if depth <= tol {
                continue;
            }
            let poly = clip(&r, wr);
            if poly.len() < 3 {
                continue;
            }
            let cu = canon(u);
            let proj_u: Vec<f32> = poly.iter().map(|q| q.x * cu.0 + q.y * cu.1).collect();
            // across the wall: how far the run reaches from the wall's centre line
            let out_of_face = r.iter().any(|q| off(q).abs() > t * 0.5 + 1.0) && poly.iter().map(|q| off(q).abs()).fold(0.0f32, f32::max) >= t * 0.5 - 1.0;
            let crit = size.0 > t - 50.0 || out_of_face;
            pairs.push(Pair { depth, run: ei, wall: k as usize, level: e.level, lo: proj_u.iter().copied().fold(f32::MAX, f32::min), hi: proj_u.iter().copied().fold(f32::MIN, f32::max), crit });
            lines.entry(ei).or_insert_with(|| (a, b, cu, crate::mepeng::service_key(&e.kind)));
        }
    }
    // pieces on one line: same storey, same direction and line, an end of one at an end
    // of the other. Runs must belong to the same system.
    fn roots(items: &[(usize, P2, P2, (f32, f32), String)]) -> BTreeMap<usize, usize> {
        let mut parent: BTreeMap<usize, usize> = items.iter().map(|x| (x.0, x.0)).collect();
        fn find(p: &mut BTreeMap<usize, usize>, x: usize) -> usize {
            let mut r = x;
            while p[&r] != r {
                r = p[&r];
            }
            p.insert(x, r);
            r
        }
        // Compare directions directly, including lines either side of vertical.
        // Bucket only endpoints. Candidate endpoints can be in neighbouring cells.
        let mut by = BTreeMap::<(i32, i32), Vec<(usize,P2)>>::new();
        let tol = crate::model::JOIN_TOL;
        let sin = 0.5f32.to_radians().sin();
        for (i, a) in items.iter().enumerate() {
            for end in [a.1, a.2] {
                let (x,y) = ((end.x/16.0).floor() as i32, (end.y/16.0).floor() as i32);
                for dx in -1..=1 {
                    for dy in -1..=1 {
                        for &(j,q) in by.get(&(x+dx,y+dy)).into_iter().flatten() {
                            let b = &items[j];
                            if i == j || a.4 != b.4 || (a.3.0*b.3.1 - a.3.1*b.3.0).abs() > sin { continue; }
                            // Allow for the rounding of the two f32 coordinates after rotation.
                            let eps = f32::EPSILON * (end.len() + q.len());
                            if end.dist(q) <= tol + eps {
                                let (ra,rb) = (find(&mut parent,a.0),find(&mut parent,b.0));
                                if ra != rb { parent.insert(ra.max(rb),ra.min(rb)); }
                            }
                        }
                    }
                }
                by.entry((x,y)).or_default().push((i,end));
            }
        }
        let keys: Vec<usize> = parent.keys().copied().collect();
        keys.into_iter().map(|x| (x, find(&mut parent, x))).collect()
    }
    let run_items: Vec<(usize, P2, P2, (f32, f32), String)> = lines.iter().map(|(&i, l)| (i, l.0, l.1, l.2, format!("{} {}", proj.elements[i].level, l.3))).collect();
    let mut wall_set: Vec<usize> = pairs.iter().map(|p| p.wall).collect();
    wall_set.sort_unstable();
    wall_set.dedup();
    let wall_items: Vec<(usize, P2, P2, (f32, f32), String)> = wall_set
        .iter()
        .filter_map(|&k| match &proj.elements.iter().find(|e| e.id == walls[k].0)?.kind {
            Kind::Wall { a, b, .. } => Some((k, *a, *b, canon(walls[k].2), format!("{}", proj.elements.iter().find(|e| e.id == walls[k].0).map_or(0, |e| e.level)))),
            _ => None,
        })
        .collect();
    let (run_root, wall_root) = (roots(&run_items), roots(&wall_items));
    let mut groups: BTreeMap<(usize, usize), Vec<&Pair>> = BTreeMap::new();
    for p in &pairs {
        groups.entry((run_root[&p.run], wall_root.get(&p.wall).copied().unwrap_or(p.wall))).or_default().push(p);
    }
    // the length of stretches together (overlaps once)
    let joined = |ps: &mut Vec<&Pair>| -> f32 {
        ps.sort_by(|a, b| a.lo.total_cmp(&b.lo));
        let (mut total, mut cur) = (0.0f32, (ps[0].lo, ps[0].hi));
        for p in &ps[1..] {
            if p.lo <= cur.1 {
                cur.1 = cur.1.max(p.hi);
            } else {
                total += cur.1 - cur.0;
                cur = (p.lo, p.hi);
            }
        }
        total + cur.1 - cur.0
    };
    for (_, mut ps) in groups {
        let t = ps.iter().map(|p| walls[p.wall].4).fold(0.0f32, f32::max);
        if joined(&mut ps) <= t + 300.0 {
            continue;
        }
        // one line per run piece: its length in the wall line, named by the wall piece it
        // goes furthest along
        let mut by_run: BTreeMap<usize, Vec<&Pair>> = BTreeMap::new();
        for p in ps {
            by_run.entry(p.run).or_default().push(p);
        }
        for (run, mut v) in by_run {
            let along = joined(&mut v);
            let w = v.iter().max_by(|a, b| (a.hi - a.lo).total_cmp(&(b.hi - b.lo))).unwrap();
            out.push((proj.elements[run].id, walls[w.wall].0, w.level, along, v.iter().any(|p| p.crit), w.depth));
        }
    }
    out
}

/// Same-system runs lying on top of each other: `(a, b, level, overlap mm)`.
pub fn stacked_runs(proj: &Project) -> Vec<(u64, u64, usize, f32)> {
    let mut out = Vec::new();
    for net in crate::mepnet::level_nets(proj) {
        let mut by: BTreeMap<crate::mepnet::RunClass, Vec<&crate::mepnet::Run>> = BTreeMap::new();
        for r in &net.runs {
            by.entry(r.class).or_default().push(r);
        }
        for runs in by.values() {
            for i in 0..runs.len() {
                for j in (i + 1)..runs.len() {
                    let (r, s) = (runs[i], runs[j]);
                    let len = r.a.dist(r.b);
                    let slen = s.a.dist(s.b);
                    if len < 1.0 || slen < 1.0 {
                        continue;
                    }
                    let (ux, uy) = ((r.b.x - r.a.x) / len, (r.b.y - r.a.y) / len);
                    let (vx, vy) = (s.b.x - s.a.x, s.b.y - s.a.y);
                    if (ux * vy - uy * vx).abs() / slen > 0.01 {
                        continue;
                    }
                    let off = |p: P2| ((p.x - r.a.x) * uy - (p.y - r.a.y) * ux).abs();
                    if off(s.a) >= (r.w + s.w) * 0.5 - 1.0 || (r.z - s.z).abs() >= (r.h + s.h) * 0.5 - 1.0 {
                        continue;
                    }
                    let t = |p: P2| (p.x - r.a.x) * ux + (p.y - r.a.y) * uy;
                    let (t0, t1) = (t(s.a).min(t(s.b)), t(s.a).max(t(s.b)));
                    let ov = t1.min(len) - t0.max(0.0);
                    if ov > crate::mepnet::JOIN_MM {
                        out.push((r.id, s.id, net.level, ov));
                    }
                }
            }
        }
    }
    out
}

/// Length (mm) of segment `a`-`b`, widened by `hw`, inside the plan box `x0..x1, y0..y1`.
fn clip_len(a: P2, b: P2, hw: f32, x0: f32, x1: f32, y0: f32, y1: f32) -> f32 {
    let (mut t0, mut t1) = (0.0f32, 1.0f32);
    for (p, d, lo, hi) in [(a.x, b.x - a.x, x0 - hw, x1 + hw), (a.y, b.y - a.y, y0 - hw, y1 + hw)] {
        if d.abs() < 1e-6 {
            if p < lo || p > hi {
                return 0.0;
            }
        } else {
            let (mut s0, mut s1) = ((lo - p) / d, (hi - p) / d);
            if s0 > s1 {
                std::mem::swap(&mut s0, &mut s1);
            }
            t0 = t0.max(s0);
            t1 = t1.min(s1);
        }
    }
    if t1 <= t0 {
        return 0.0;
    }
    // a crossing at a right angle still fails over the run's own width
    ((t1 - t0) * a.dist(b)).max(hw.min(a.dist(b))).max(1.0)
}

fn within_slab(b: &crate::runtable::Box3, slabs: &[crate::runtable::Box3]) -> bool {
    slabs.iter().any(|s| (0..3).all(|k| b.0[k] >= s.0[k] - 0.5 && b.1[k] <= s.1[k] + 0.5))
}

fn reference_length(a: P2, b: P2, hw: f32, z: (f32, f32), (lo, hi): &crate::runtable::Box3, tol: f32) -> f32 {
    if z.1 < lo[2].min(hi[2]) + tol || z.0 > lo[2].max(hi[2]) - tol {
        return 0.0;
    }
    clip_len(a, b, hw, lo[0].min(hi[0]) + tol, lo[0].max(hi[0]) - tol, lo[1].min(hi[1]) + tol, lo[1].max(hi[1]) - tol)
}

/// Keep the horizontal reference contacts and vertical obstructions of a proposed
/// resize separate. Even when a report is truncated each partner has its own identity.
pub(crate) fn pipe_reference_partners(
    p: &Project, id: u64, tol: f32, obstacles: &[crate::runtable::Box3], building: &crate::runtable::Building,
) -> (BTreeMap<usize, [f32; 3]>, Vec<crate::mepnet::PathContact>) {
    let mut contacts = BTreeMap::new();
    let mut path = Vec::new();
    let e = p.get(id).expect("earlier riser");
    let Kind::Pipe { a, b, dia, z, .. } = e.kind else { return (contacts, path); };
    let radius = crate::mepdim::steel_width(dia) * 0.5;
    let elev = p.levels[e.level].elev;
    let span = (elev + z - radius, elev + z + radius);
    let mut boxes = Vec::new();
    for (i, bounds) in obstacles.iter().chain(&building.ref_coverings).enumerate() {
        let slab = i < obstacles.len() && within_slab(bounds, &building.ref_slabs);
        if i < obstacles.len() && !slab { boxes.push(*bounds); }
        if slab && (bounds.1[2] - elev).abs() <= 200.0 && span.0 <= bounds.1[2] + 0.5 && span.1 > bounds.1[2] + tol {
            continue;
        }
        if reference_length(a, b, radius, span, bounds, tol) > 0.0 {
            // Track overlap on each axis. A box fully inside the old envelope
            // has the same contact after growth, a partially clipped one may not.
            let lo = [a.x.min(b.x)-radius, a.y.min(b.y)-radius, span.0];
            let hi = [a.x.max(b.x)+radius, a.y.max(b.y)+radius, span.1];
            contacts.insert(i, [0,1,2].map(|k| hi[k].min(bounds.1[k]) - lo[k].max(bounds.0[k])));
        }
    }
    let mut groups = crate::mepnet::riser_groups(p);
    for s in groups.iter_mut().flat_map(|g| &mut g.stubs).filter(|s| s.id == id) {
        s.w = 2.0 * radius;
    }
    crate::mepnet::riser_gaps_with(p, &groups, tol, &boxes, Some(&mut path));
    (contacts, path)
}

/// `coverings`: ceilings of the reference IFC; only horizontal ducts and pipes clash
/// with them (brief-13).
#[allow(clippy::too_many_arguments)]
fn eval_clash(proj: &Project, cfg: &BimCheckConfig, ref_obstacles: &[([f32; 3], [f32; 3])], names: &[String], coverings: &[([f32; 3], [f32; 3])], slabs: &[([f32; 3], [f32; 3])], links: &[crate::mepnet::VerticalLink], groups: &[crate::mepnet::RiserGroup], gaps: &[crate::mepnet::RiserGap], in_table: &dyn Fn(usize, crate::mepnet::RunClass) -> bool) -> Item {
    let run_riser = |g: &crate::mepnet::RiserGroup| g.stubs.iter().any(|s| in_table(s.level, g.class));
    // 2d 4.2: a box is a floor kind when it lies inside a slab (a box cut by a later run
    // is a part of it)
    let is_slab = |b: &crate::runtable::Box3| within_slab(b, slabs);
    let mut on_slab: Vec<(u64, usize, f32)> = Vec::new();
    // 5A-3 (review, later 6): a REF_CLASH's measured value names the obstacle as
    // its message does (the element's number for a reference IFC box), no
    // longer `ref_obstacle#k` with the 0-based box index
    let ob_name = |k: usize| names.get(k).cloned().unwrap_or_else(|| format!("참조 장애물 {}", k + 1));
    let g = BimGateId::ClashClearance;
    let mut defects = Vec::new();
    let mut fail: BTreeMap<u64, f32> = BTreeMap::new();
    let mut seg: BTreeMap<u64, (P2, P2)> = BTreeMap::new();
    for e in &proj.elements {
        if let Kind::Duct { a, b, .. } | Kind::Tray { a, b, .. } | Kind::Pipe { a, b, .. } = &e.kind {
            seg.insert(e.id, (*a, *b));
        }
    }
    let mut extra = 0.0f32;
    let add = |fail: &mut BTreeMap<u64, f32>, id: u64, l: f32| {
        *fail.entry(id).or_insert(0.0) += l;
    };

    // same-system pieces on top of each other: the overlap counts once
    let stacked = stacked_runs(proj);
    let pairs: BTreeSet<(u64, u64)> = stacked.iter().flat_map(|&(a, b, _, _)| [(a, b), (b, a)]).collect();
    // 2d 1.5 (tests-16): 50 listed, the rest counted
    let mut stacked_cut = 0usize;
    for (k, &(a, b, lvl, ov)) in stacked.iter().enumerate() {
        add(&mut fail, a, ov);
        if k >= 50 {
            stacked_cut += 1;
            continue;
        }
        let p = seg.get(&a).map(|(p, q)| [(p.x + q.x) * 0.5, (p.y + q.y) * 0.5]);
        defects.push(defect(g, "CLASH", "MEP_STACKED_RUN", DefectSeverity::Warning, vec![a, b], lvl, p, format!("{:.0} mm 겹침", ov), "0 mm".into(), format!("같은 계통 #{a}와 #{b}가 {:.0} mm 겹쳐 있습니다 (겹친 길이를 한 번 불합격으로 셈).", ov), duplicate_repair(proj, a, b)));
    }

    // 2d 2.1 (verdict-0): runs going along inside a wall
    let mut in_wall = 0usize;
    for (id, wall, lvl, along, crit, depth) in runs_in_walls(proj, cfg.clash_tolerance_mm) {
        let p = seg.get(&id).map(|(p, q)| [(p.x + q.x) * 0.5, (p.y + q.y) * 0.5]);
        if crit {
            add(&mut fail, id, along);
            in_wall += 1;
        }
        let name = match proj.get(id).map(|e| &e.kind) {
            Some(Kind::Duct { .. }) => "덕트",
            Some(Kind::Tray { .. }) => "트레이",
            _ => "배관",
        };
        defects.push(defect(g, "CLASH", "RUN_IN_WALL", if crit { DefectSeverity::Critical } else { DefectSeverity::Warning }, vec![id, wall], lvl, p, format!("벽 속 {along:.0} mm"), "직각 관통".into(), format!("{name} #{id}가 벽 #{wall} 속을 {along:.0} mm 지납니다 (깊이 {depth:.1} mm){}", if crit { " (벽보다 굵거나 벽 면 밖으로 나옴)".to_string() } else { format!(" (벽 안에 드는 가는 {name})") }), None));
    }
    let clashes=engineering_clashes(proj,cfg);
    let mut hard = 0usize;
    // 2d 2.4 (verdict-5): what a cut list leaves out still counts by storey and element
    let mut cut_crit: Vec<(Vec<u64>, usize)> = Vec::new();
    for c in clashes {
        let ids: Vec<u64> = [c.a, c.b].iter().filter_map(|w| if let Who::Own(id) = w { Some(*id) } else { None }).collect();
        if ids.len() == 2 && pairs.contains(&(ids[0], ids[1])) {
            continue;
        }
        hard += 1;
        let mut on_run = false;
        let shape = |id| proj.get(id).and_then(|e| body_of(proj, e)).map(|b| b.quad.0);
        let overlap = match (shape(ids[0]), shape(ids[1])) {
            (Some(x), Some(y)) => clip(&x, &y),
            _ => Vec::new(),
        };
        for &id in &ids {
            if let Some((a, b)) = seg.get(&id) {
                let l = a.dist(*b).max(1.0);
                let (ux, uy) = ((b.x - a.x) / l, (b.y - a.y) / l);
                let (lo, hi) = overlap.iter().map(|v| v.x * ux + v.y * uy).fold((f32::INFINITY, f32::NEG_INFINITY), |(a,b),v| (a.min(v), b.max(v)));
                let along = hi - lo;
                add(&mut fail, id, along.max(1.0));
                on_run = true;
            }
        }
        // two bodies with no run: what they overlap fails, as fixtures in a box do
        if !on_run {
            extra += (c.hi[0] - c.lo[0]).max(c.hi[1] - c.lo[1]).max(1.0);
        }
        if hard > 20 {
            cut_crit.push((ids.clone(), c.level));
        }
        if hard <= 20 {
            let mid = c.middle();
            // CROSSING may legitimately skip two equal-priority or parallel runs.
            // Move the nearer face beyond the other body plus the requested gap.
            let hint = if let Some(id) = ids.iter().copied().find(|&id| proj.get(id).is_some_and(|e| {
                e.cat()!=crate::model::Cat::Column && !e.note.starts_with("RISER ") && !e.note.starts_with("TIE_IN")
            })) {
                let bounds=|id|shape(id).map(|q|q.iter().fold(([f32::INFINITY;2],[f32::NEG_INFINITY;2]),|(mut lo,mut hi),p|{
                    lo[0]=lo[0].min(p.x);lo[1]=lo[1].min(p.y);hi[0]=hi[0].max(p.x);hi[1]=hi[1].max(p.y);(lo,hi)
                }));
                let other=if ids[0]==id{ids[1]}else{ids[0]};
                if let (Some((a,b)),Some((x,y)))=(bounds(id),bounds(other)){
                    let gap=cfg.min_clearance_mm;
                    let moves=[("dx",x[0]-b[0]-gap),("dx",y[0]-a[0]+gap),("dy",x[1]-b[1]-gap),("dy",y[1]-a[1]+gap)];
                    let (axis,d)=moves.iter().min_by(|a,b|a.1.abs().total_cmp(&b.1.abs())).unwrap();
                    format!("MOVE id={id} {axis}={d}")
                }else{String::new()}
            } else {
                String::new()
            };
            // stage 2B fix 0: two pieces of one system that cross mid-span have no joint
            // there; say how to join them (a drawing may mean them joined)
            let crossing = ids.len() == 2
                && match (proj.get(ids[0]), proj.get(ids[1]), seg.get(&ids[0]), seg.get(&ids[1])) {
                    (Some(x), Some(y), Some(&(a, b)), Some(&(c2, d2))) => crate::mepeng::service_key(&x.kind) == crate::mepeng::service_key(&y.kind) && crate::model::seg_intersect(a, b, c2, d2).is_some(),
                    _ => false,
                };
            let mut fix = if crossing { format!(": #{}와 #{}가 주관을 가로지르지만 이음이 없음: 가지 끝을 주관에 붙이거나 나누세요", ids[0], ids[1]) } else { String::new() };
            // 2c 1.3: a pair on two storeys says which storey each is on
            if let [x, y] = ids[..] {
                if let (Some(ex), Some(ey)) = (proj.get(x), proj.get(y)) {
                    if ex.level != ey.level {
                        fix.push_str(&format!(" ({}, {})", body_label(proj, x), body_label(proj, y)));
                    }
                }
            }
            // equipment and fixtures by what they are (no group name with a list in it)
            let word = |w: &Who, gr: ClashGroup| match (w, gr) {
                (Who::Own(id), ClashGroup::Equip | ClashGroup::Fixture) => proj.get(*id).map_or(gr.name(), |e| body_word(&e.kind)),
                _ => gr.name(),
            };
            let mut d = defect(g, "CLASH", "CLASH_HARD_3D", DefectSeverity::Critical, ids.clone(), c.level, Some([mid[0], mid[1]]), format!("{:.1}mm", c.depth), format!("<= {:.1}mm", cfg.clash_tolerance_mm.max(10.0)), format!("{} vs {} 3D 간섭 발생 (침투 깊이 {:.1}mm){fix}", word(&c.a, c.groups.0), word(&c.b, c.groups.1), c.depth), Some(hint));
            // stage 5 O9: the BCF viewpoint needs the height and the overlap
            d.z_mm = Some(mid[2]);
            d.overlap_mm = Some(c.depth);
            defects.push(d);
        }
    }
    if hard > 20 {
        // scoring-5: a note, not one more defect; the rest is counted below
        defects.push(defect(g, "CLASH", "CLASH_HARD_3D", DefectSeverity::Info, vec![], 0, None, format!("{hard}건"), "0".into(), format!("3D 간섭 {hard}건 중 20건만 따로 적음"), None));
    }

    // reference boxes in absolute heights
    let tol = cfg.clash_tolerance_mm.max(0.0);
    let mut linked = 0usize;
    let mut fixture_hits = 0usize;
    for e in &proj.elements {
        // fix-5a2 7: the obstacles this run already clashed with, and the longest length
        // in one of their boxes (a diffuser's face and neck are one element)
        let mut hit_names: BTreeMap<String, f32> = BTreeMap::new();
        let elev = proj.levels.get(e.level).map_or(0.0, |l| l.elev);
        let run = match &e.kind {
            Kind::Duct { a, b, w, h, z, .. } => Some((*a, *b, w * 0.5, h * 0.5, *z, "덕트")),
            Kind::Pipe { a, b, dia, z, .. } => Some((*a, *b, dia * 0.5, dia * 0.5, *z, "배관")),
            Kind::Tray { a, b, w, h, z, .. } => Some((*a, *b, w * 0.5, h * 0.5, *z, "트레이")),
            _ => None,
        };
        // a ceiling: horizontal ducts and pipes only (risers and drops pass)
        if let (Some((a, b, hw, hz, z, label)), true) = (run, matches!(e.kind, Kind::Duct { .. } | Kind::Pipe { .. })) {
            for (ci, (cmin, cmax)) in coverings.iter().enumerate() {
                let l = reference_length(a, b, hw, (elev + z - hz, elev + z + hz), &(*cmin, *cmax), tol);
                if l > 0.0 {
                    linked += 1;
                    add(&mut fail, e.id, l);
                    if linked > 20 {
                        cut_crit.push((vec![e.id], e.level));
                    }
                    if linked <= 20 {
                        defects.push(defect(g, "CLASH", "REF_CLASH", DefectSeverity::Critical, vec![e.id], e.level, Some([(a.x + b.x) * 0.5, (a.y + b.y) * 0.5]), format!("ref_covering#{ci}, {l:.0} mm"), "0 linked clashes".into(), format!("참조 IFC 천장 #{ci}을 {label} #{}가 수평으로 지남", e.id), None));
                    }
                }
            }
        }
        let fixture = match &e.kind {
            // turned outlines (rot in radians, code-2)
            Kind::Equip { p, w, d, h, rot, .. } => Some((*p, crate::mepnet::rect_quad(*p, w * 0.5, d * 0.5, *rot), (*w).max(*d), 0.0, *h, "장비")),
            Kind::Panel { p, w, d, h, rot, .. } => Some((*p, crate::mepnet::rect_quad(*p, w * 0.5, d * 0.5, *rot), (*w).max(*d), 0.0, *h, "분전반")),
            Kind::Terminal { p, size, z, .. } => Some((*p, crate::mepnet::rect_quad(*p, size * 0.5, size * 0.5, 0.0), *size, z - 50.0, z + 50.0, "디퓨저")),
            Kind::Sprinkler { p, z } => Some((*p, crate::mepnet::rect_quad(*p, 50.0, 50.0, 0.0), 100.0, z - 50.0, z + 50.0, "헤드")),
            Kind::Light { p, w, d, z, rot } => Some((*p, crate::mepnet::rect_quad(*p, w * 0.5, d * 0.5, *rot), (*w).max(*d), z - 50.0, z + 50.0, "조명")),
            _ => None,
        };
        for (ob_idx, (omin, omax)) in ref_obstacles.iter().enumerate() {
            // 2d 4.2: a slab whose top is within 200 mm of the storey floor: what stands
            // on the floor (equipment, panels, floor pipes) is not a clash, only noted
            if is_slab(&(*omin, *omax)) && (omax[2] - elev).abs() <= 200.0 {
                let bottom = match (&run, &fixture) {
                    (Some((_, _, _, hz, z, _)), _) => elev + z - hz,
                    (None, Some((_, _, _, z0, _, _))) => elev + z0,
                    _ => f32::MAX,
                };
                if bottom <= omax[2] + 0.5 && body_of(proj, e).is_some_and(|body| body.z1 > omax[2] + tol) {
                    let over = |a0: f32, a1: f32, b0: f32, b1: f32| a1.min(b1) - a0.max(b0) > tol;
                    let foot = match (&run, &fixture) {
                        (Some((a, b, hw, _, _, _)), _) => clip_len(*a, *b, *hw, omin[0], omax[0], omin[1], omax[1]) > 0.0,
                        (None, Some((p, _, size, _, _, _))) => over(p.x - size * 0.5, p.x + size * 0.5, omin[0], omax[0]) && over(p.y - size * 0.5, p.y + size * 0.5, omin[1], omax[1]),
                        _ => false,
                    };
                    if foot {
                        on_slab.push((e.id, e.level, omax[2] - elev));
                    }
                    continue;
                }
            }
            let (ox0, ox1) = (omin[0].min(omax[0]) + tol, omin[0].max(omax[0]) - tol);
            let (oy0, oy1) = (omin[1].min(omax[1]) + tol, omin[1].max(omax[1]) - tol);
            let (oz0, oz1) = (omin[2].min(omax[2]) + tol, omin[2].max(omax[2]) - tol);
            if let Some((a, b, hw, hz, z, label)) = run {
                let l = reference_length(a, b, hw, (elev + z - hz, elev + z + hz), &(*omin, *omax), tol);
                if l > 0.0 {
                    if let Some(prev) = hit_names.get_mut(&ob_name(ob_idx)) {
                        add(&mut fail, e.id, (l - *prev).max(0.0));
                        *prev = prev.max(l);
                        continue;
                    }
                    hit_names.insert(ob_name(ob_idx), l);
                    linked += 1;
                    add(&mut fail, e.id, l);
                    if linked > 20 {
                        cut_crit.push((vec![e.id], e.level));
                    }
                    if linked <= 20 {
                        defects.push(defect(g, "CLASH", "REF_CLASH", DefectSeverity::Critical, vec![e.id], e.level, Some([(a.x + b.x) * 0.5, (a.y + b.y) * 0.5]), format!("{}, {l:.0} mm", ob_name(ob_idx)), "0 linked clashes".into(), format!("{} #{} 간섭: {}", label, e.id, ob_name(ob_idx)), None));
                    }
                }
            } else if let Some((p, quad, size, z0, z1, label)) = &fixture {
                let ob = crate::mepnet::box_quad(ox0, oy0, ox1, oy1);
                let hit = ox0 < ox1 && oy0 < oy1 && crate::mepnet::quads_overlap(quad, &ob, 0.0) && elev + z1 > oz0 && elev + z0 < oz1;
                if hit {
                    fixture_hits += 1;
                    extra += *size;
                    if fixture_hits > 20 {
                        cut_crit.push((vec![e.id], e.level));
                    }
                    if fixture_hits <= 20 {
                        defects.push(defect(g, "CLASH", "REF_CLASH", DefectSeverity::Critical, vec![e.id], e.level, Some([p.x, p.y]), ob_name(ob_idx), "0 linked clashes".into(), format!("{} #{} 간섭: {}", label, e.id, ob_name(ob_idx)), None));
                    }
                    break;
                }
            }
        }
    }

    if linked + fixture_hits > linked.min(20) + fixture_hits.min(20) {
        defects.push(defect(g, "CLASH", "REF_CLASH", DefectSeverity::Info, vec![], 0, None, format!("{}건", linked + fixture_hits), "0".into(), format!("참조 상자 간섭 {}건 중 {}건만 따로 적음", linked + fixture_hits, linked.min(20) + fixture_hits.min(20)), None));
    }
    let cut = hard.saturating_sub(20) + linked.saturating_sub(20) + fixture_hits.saturating_sub(20);
    // vertical links (not model elements) through runs of other systems
    if !on_slab.is_empty() {
        on_slab.sort_by_key(|x| x.0);
        on_slab.dedup_by_key(|x| x.0);
        let d = on_slab.iter().map(|x| x.2).fold(0.0f32, |a, b| if b.abs() > a.abs() { b } else { a });
        defects.push(defect(g, "CLASH", "REF_SLAB_AT_FLOOR", DefectSeverity::Info, on_slab.iter().map(|x| x.0).collect(), on_slab[0].1, None, format!("{}개", on_slab.len()), "200 mm".into(), format!("참조 바닥판 윗면이 층 바닥과 {d:.0} mm 차이: 그 위의 장비, 분전반, 바닥 배관 {}개는 간섭으로 세지 않음", on_slab.len()), None));
    }
    // risers and drops pass through slabs
    let not_slabs: Vec<([f32; 3], [f32; 3])> = ref_obstacles.iter().filter(|b| !is_slab(b)).copied().collect();
    let blocked = crate::mepnet::blocked_links(proj, links, tol, &not_slabs);
    for b in &blocked {
        extra += b.link.len_mm().max(1.0);
        let mut ids = vec![b.link.run];
        ids.extend(b.link.fixture);
        ids.extend(b.by.id());
        defects.push(defect(g, "CLASH", "VERTICAL_LINK_BLOCKED", DefectSeverity::Critical, ids, b.link.level, Some([b.link.p.x, b.link.p.y]), format!("{:.0}-{:.0}mm", b.link.z_bot, b.link.z_top), "0".into(), format!(
            "{} #{}의 수직 구간({:.0} x {:.0}, 높이 {:.0}~{:.0} mm, 모델 요소 아님)이 {}에 막힘",
            b.link.class.label(), b.link.run, b.link.w, b.link.h, b.link.z_bot, b.link.z_top, b.by.label_in(proj, names)
        ), None));
    }
    // a lower duct of the same system partly over a diffuser neck: reported only
    let shadowed = crate::mepnet::shadowed_links(proj, links, tol);
    for (l, by) in &shadowed {
        defects.push(defect(g, "CLASH", "VERTICAL_LINK_SHADOWED", DefectSeverity::Warning, vec![l.run, *by], l.level, Some([l.p.x, l.p.y]), format!("#{by}"), "0".into(), format!("{} #{}의 수직 구간을 같은 계통 아래쪽 덕트 #{}가 일부 덮습니다.", l.class.label(), l.run, by), None));
    }
    // runs through the riser of another system between levels
    let through = crate::mepnet::runs_through_risers(proj, tol);
    for &(lvl, id, stub) in &through {
        let l = seg.get(&id).map_or(1.0, |(a, b)| a.dist(*b).max(1.0));
        add(&mut fail, id, l);
        defects.push(defect(g, "CLASH", "RISER_BLOCKED", DefectSeverity::Critical, vec![id, stub], lvl, seg.get(&id).map(|(a, b)| [(a.x + b.x) * 0.5, (a.y + b.y) * 0.5]), format!("입상 #{stub}"), "0".into(), format!("{} #{id}가 다른 계통 층간 입상(#{stub}) 자리를 지납니다.", proj.level_name(lvl)), None));
    }
    // 2c 2.2: risers that go down through storeys with no stub of theirs: what is in the
    // way is critical, as in a model made at once; the rest is where to carry them on
    // 2d 2.3 (input-0): a riser column between storeys through a reference box
    let mut riser_boxes = 0usize;
    let mut box_seen: BTreeSet<(usize, usize)> = BTreeSet::new();
    for (lvl, id, class, q, (lo, hi)) in crate::mepnet::riser_columns(proj) {
        let elev = proj.levels.get(lvl).map_or(0.0, |l| l.elev);
        let (x0, x1) = (q.0.iter().map(|p| p.x).fold(f32::MAX, f32::min), q.0.iter().map(|p| p.x).fold(f32::MIN, f32::max));
        let (y0, y1) = (q.0.iter().map(|p| p.y).fold(f32::MAX, f32::min), q.0.iter().map(|p| p.y).fold(f32::MIN, f32::max));
        let (z0, z1) = (elev + lo, elev + hi);
        for (k, b) in ref_obstacles.iter().enumerate().filter(|(_, b)| !is_slab(b)) {
            let over = |a0: f32, a1: f32, b0: f32, b1: f32| a1.min(b1) - a0.max(b0) > tol;
            if over(x0, x1, b.0[0], b.1[0]) && over(y0, y1, b.0[1], b.1[1]) && over(z0, z1, b.0[2], b.1[2]) {
                riser_boxes += 1;
                box_seen.insert((lvl, k));
                add(&mut fail, id, (z1.min(b.1[2]) - z0.max(b.0[2])).max(1.0));
                defects.push(defect(g, "CLASH", "RISER_BLOCKED", DefectSeverity::Critical, vec![id], lvl, Some([(x0 + x1) * 0.5, (y0 + y1) * 0.5]), ob_name(k), "0".into(), format!("{}가 {} {} 입상 #{id}의 층간 자리를 막습니다.", ob_name(k), proj.level_name(lvl), class.label()), None));
            }
        }
    }
    // 2e 2.3: a riser goes on in the way its load runs only (down to the lowest storey
    // when fed from below or a drain, to the source storey otherwise; not checked when no
    // way is known); critical on a run's storeys, a warning for one drawn by hand
    let path_boxes: Vec<([f32; 3], [f32; 3])> = ref_obstacles.iter().filter(|b| !is_slab(b)).copied().collect();
    let mut to_carry: BTreeMap<(usize, bool), Vec<(String, u64, Option<String>)>> = BTreeMap::new();
    let mut riser_way = 0usize;
    // 2e 2.3: blocked: the riser decides (a run's riser is critical wherever it is
    // blocked); not carried on: the storey to pass decides (a storey a run made with the
    // system is critical, any other storey a warning: work left, not a fault)
    for gp in gaps {
        let gr = &groups[gp.group];
        // 2g 3.2: a run found with the runs crossing a riser between storeys is said once
        if gp.stubbed && gp.by.as_ref().and_then(|b| b.id()).is_some_and(|id| through.iter().any(|t| t.0 == gp.level && t.1 == id)) {
            continue;
        }
        if let (true, Some(crate::mepnet::Blocker::Obstacle(k))) = (gp.stubbed, &gp.by) {
            if path_boxes.get(*k).and_then(|b| ref_obstacles.iter().position(|x| x == b)).is_some_and(|r| box_seen.contains(&(gp.level, r))) {
                continue;
            }
        }
        let crit = if gp.by.is_some() { run_riser(gr) } else { in_table(gp.level, gr.class) };
        let sev = if crit { DefectSeverity::Critical } else { DefectSeverity::Warning };
        let stub = gp.stub_id;
        match &gp.by {
            Some(by) => {
                let what = match by {
                    crate::mepnet::Blocker::Obstacle(k) => path_boxes.get(*k).and_then(|b| ref_obstacles.iter().position(|x| x == b)).map_or_else(|| by.label(), ob_name),
                    crate::mepnet::Blocker::Column(id) => format!("{} 기둥 #{id}", proj.level_name(gp.level)),
                    crate::mepnet::Blocker::Fixture(id, k) => format!("{} {} #{id}", proj.level_name(gp.level), k.label()),
                    _ => format!("{} {}", proj.level_name(gp.level), by.label()),
                };
                let mut ids = vec![stub];
                if let Some(id) = by.id() {
                    if crit {
                        add(&mut fail, id, seg.get(&id).map_or(1.0, |(a, b)| a.dist(*b).max(1.0)));
                    }
                    ids.insert(0, id);
                }
                let below = proj.levels.get(gp.level).zip(proj.levels.get(gr.stubs[0].level)).is_some_and(|(a, b)| a.elev < b.elev);
                riser_way += 1;
                defects.push(defect(g, "CLASH", "RISER_BLOCKED", sev, ids, gp.level, Some([gp.at.x, gp.at.y]), format!("입상 #{stub}"), "0".into(), format!("{what}가 {}이 {} 자리를 지납니다.", gr.name(proj), if below { "내려갈" } else { "올라갈" }), None));
            }
            // 2g 3.7: the system by name, and the command that carries it on
            None => {
                let mut repair = None;
                let args = match gr.class {
                    crate::mepnet::RunClass::Pipe(p) => format!("PIPE sys={}", crate::planscript::pipe_sys_word(p)),
                    crate::mepnet::RunClass::Duct(crate::model::DuctSys::Supply) => "DUCT".into(),
                    // 4C W2: RISER makes power trays only, so no command is offered for communication
                    crate::mepnet::RunClass::Tray(crate::model::TraySys::Comm) => String::new(),
                    crate::mepnet::RunClass::Tray(_) => "TRAY".into(),
                    _ => String::new(),
                };
                let mut cmd = if args.is_empty() { String::new() } else {
                    format!(" RISER at=({},{}) kind={args}",gp.at.x,gp.at.y)
                };
                if !cmd.is_empty() {
                    if let Some(s) = gr.stubs.iter().find(|s| s.id == gp.stub_id) {
                        // Explicitly select the real destination above a shared landing.
                        let cols = proj.storey_columns();
                        let next = proj.storeys_next(gp.level, true);
                        let unique = cols.iter().filter(|c| c.contains(&gp.level) && c.contains(&s.level)).count() == 1;
                        if next.len() != 1 {
                            if unique {
                                cmd.push_str(&format!(" to={}", s.level));
                            } else {
                                cmd.clear();
                            }
                        }
                        // The repair may be applied with an unrelated floor active.
                        // Only expose one unambiguous, adjacent leg. Never pick a
                        // tower for the other side or round onto another stub.
                        if cols.len() > 1 && unique && next.contains(&s.level) {
                            let lv = &proj.levels[gp.level];
                            if !lv.name.is_empty() && !lv.name.contains(['"', '\r', '\n', '#', '='])
                                && proj.levels.iter().filter(|l| l.name.eq_ignore_ascii_case(&lv.name)
                                    && (l.elev-lv.elev).abs() <= 0.5).count()==1 {
                                repair = Some(format!("LEVEL \"{}\" at={}\nRISER at=({},{}) kind={} to={}",
                                    lv.name,lv.elev,gp.at.x,gp.at.y,args,s.level));
                            }
                        }
                    }
                }
                to_carry.entry((gp.level, crit)).or_default().push((format!("{} ({:.0},{:.0}){}", gr.kind_name(), gp.at.x, gp.at.y, if cmd.is_empty() { String::new() } else { format!(":{cmd}") }), stub, repair))
            }
        }
    }
    for ((l, crit), at) in &to_carry {
        let sev = if *crit { DefectSeverity::Critical } else { DefectSeverity::Warning };
        let ids: Vec<u64> = at.iter().map(|x| x.1).collect();
        // 2e 2.5: a connection of the riser, scored with the connections
        defects.push(defect(BimGateId::MepConnectivity, "CONN", "RISER_NOT_CONTINUED", sev, ids, *l, None, format!("{}개", at.len()), "0".into(), format!("{}에 입상 {}개를 이어야 함 {}", proj.level_name(*l), at.len(), at.iter().map(|x| x.0.as_str()).collect::<Vec<_>>().join(", ")), if at.len()==1 { at[0].2.clone() } else { None }));
    }
    // runs above the storey
    let mut over = 0usize;
    for e in &proj.elements {
        let top = match &e.kind {
            Kind::Duct { h, z, .. } | Kind::Tray { h, z, .. } => z + h * 0.5,
            Kind::Pipe { dia, z, .. } => z + dia * 0.5,
            _ => continue,
        };
        let Some(lv) = proj.levels.get(e.level) else { continue };
        if lv.height > 0.0 && top > lv.height + 1.0 {
            over += 1;
            if let Some((a, b)) = seg.get(&e.id) {
                add(&mut fail, e.id, a.dist(*b).max(1.0));
            }
            defects.push(defect(g, "CLASH", "RUN_OVER_STOREY", DefectSeverity::Critical, vec![e.id], e.level, seg.get(&e.id).map(|(a, b)| [(a.x + b.x) * 0.5, (a.y + b.y) * 0.5]), format!("윗면 {top:.0} mm"), format!("<= 층고 {:.0} mm", lv.height), format!("#{}의 윗면이 층고를 넘습니다.", e.id), None));
        }
    }
    let run_total: f32 = seg.values().map(|(a, b)| a.dist(*b)).sum();
    let link_len: f32 = links.iter().map(|l| l.len_mm()).sum();
    let total = run_total + link_len;
    let failed: f32 = fail.iter().map(|(id, l)| l.min(seg.get(id).map_or(*l, |(a, b)| a.dist(*b)))).sum::<f32>() + extra;
    if total <= 0.0 && failed <= 0.0 {
        return Item::not_evaluated("덕트, 배관, 트레이 없음");
    }
    let reason = format!(
        "불합격 길이 {:.1} m / 전체 {:.1} m (선형 {:.1} m + 수직 구간 {}곳 {:.1} m): 간섭 {}건, 같은 계통 겹침 {}건, 참조 상자 {}건, 장애물 안 장비와 기구 {}건, 막힌 수직 구간 {}건, 덮인 목 {}건, 입상 자리 {}건, 층고 초과 {}건, 벽 속 {}건, 참조 상자 속 입상 {}건, 막힌 입상 구간 {}건",
        failed / 1000.0,
        total / 1000.0,
        run_total / 1000.0,
        links.len(),
        link_len / 1000.0,
        hard,
        stacked.len(),
        linked,
        fixture_hits,
        blocked.len(),
        shadowed.len(),
        through.len(),
        over,
        in_wall,
        riser_boxes,
        riser_way
    );
    let ratio = if failed > 0.0 { (1.0 - failed / total.max(1.0)).min(0.999) } else { 1.0 };
    // every cut clash is critical: counted in the total and the critical count (scoring-5)
    Item { hidden: cut + stacked_cut, hidden_crit: cut, cut_crit, ..Item::ratio(ratio, reason, defects) }
}

// ---------------------------------------------------------------------------
// G4: duct velocity and room supply air
// ---------------------------------------------------------------------------

fn eval_duct_vel(proj: &Project, cfg: &BimCheckConfig) -> Item {
    let g = BimGateId::DuctAirflow;
    let lim = airflow::Limits { v_max: cfg.duct_max_velocity_ms, r_max: cfg.duct_max_friction_pa_m, ..airflow::Limits::default() };
    let res = airflow::compute(proj, &lim);
    if res.ducts.is_empty() {
        return Item::not_evaluated("덕트 없음");
    }
    // ducts to a tie-in carry air from outside the model: their airflow is not known here
    let outside: BTreeSet<u64> = proj.elements.iter().filter(|e| e.note.starts_with("TIE_IN")).map(|e| e.id).collect();
    let mut defects = Vec::new();
    let (mut total, mut bad, mut skipped) = (0.0f32, 0.0f32, 0usize);
    let mut omitted = 0.0;
    let mut unresolved = BTreeSet::new();
    let mut unfed = Vec::new();
    for d in &res.ducts {
        if matches!(d.trace_state,airflow::State::Unfed|airflow::State::Undetermined) {
            omitted += d.ends.0.dist(d.ends.1);
            if d.trace_state == airflow::State::Unfed {
                unfed.push(d.id);
            } else {
                unresolved.insert(d.id);
            }
            continue;
        }
        if d.state == airflow::State::NoAir && outside.contains(&d.id) {
            skipped += 1;
            continue;
        }
        let len = d.ends.0.dist(d.ends.1);
        total += len;
        let mid = Some([(d.ends.0.x + d.ends.1.x) * 0.5, (d.ends.0.y + d.ends.1.y) * 0.5]);
        // An old routing tag still permits a local velocity check. It never
        // proves that the downstream terminals are still installed.
        let missing = d.trace_state == airflow::State::NoAir && d.state != d.trace_state
            && proj.get(d.id).is_some_and(|e| e.note.starts_with("AUTOROUTE "));
        if missing {
            defects.push(defect(g, "DUCT_VEL", "DUCT_NO_AIR", DefectSeverity::Warning, vec![d.id], d.level, mid, "자동 경로 말단 없음".into(), "디퓨저 연결".into(), format!("덕트 #{} 뒤에 디퓨저가 없습니다. 기존 Q 태그는 유속 검토에만 사용합니다.", d.id), None));
        }
        match d.state {
            airflow::State::Fast | airflow::State::Lossy => {
                bad += len;
                defects.push(defect(g, "DUCT_VEL", "DUCT_OVER_LIMIT", DefectSeverity::Warning, vec![d.id], d.level, mid, format!("{} {:.1} CMH, v={:.2}m/s r={:.2}Pa/m",d.basis(),d.flow,d.v,d.r), format!("v<={:.1}m/s r<={:.1}Pa/m", cfg.duct_max_velocity_ms, cfg.duct_max_friction_pa_m), format!("덕트 #{} 유속/마찰 기준 초과 ({})", d.id, d.state.name()), Some("AUTOSIZE".to_string())));
            }
            airflow::State::NoAir => {
                bad += len;
                defects.push(defect(g, "DUCT_VEL", "DUCT_NO_AIR", DefectSeverity::Warning, vec![d.id], d.level, mid, "풍량 없음".into(), "> 0 CMH".into(), format!("덕트 #{} 뒤에 디퓨저가 없고 설계 풍량이 없습니다.", d.id), None));
            }
            _ if missing => bad += len,
            _ => {}
        }
    }
    // A capacity cut bounds the score, never counts a guessed number of bad metres.
    let mut detail = String::new();
    if res.parallel_design {
        detail.push_str(" · 단일 공급원의 병렬 입상은 설계용 분담 가정값");
    }
    let (mut wanted, mut possible) = (0.0, 0.0);
    for net in &res.bounds {
        let text = net.description();
        let ids: Vec<_> = net.ids.iter().copied().filter(|id| unresolved.contains(id)).collect();
        if net.short() {
            defects.push(defect(g, "DUCT_VEL", "DUCT_CAPACITY_SHORT", DefectSeverity::Warning,
                net.ids.clone(), net.level, None, text.clone(),
                format!("풍속 ≤ {} m/s, 마찰 ≤ {} Pa/m", lim.v_max, lim.r_max),
                "덕트망이 기준 안에서 연결된 말단의 수요를 모두 공급할 수 없습니다.".into(), None));
            detail.push_str(" · DUCT_CAPACITY_SHORT");
        }
        if !ids.is_empty() {
            defects.push(defect(g, "DUCT_VEL", "DUCT_FLOW_UNDETERMINED", DefectSeverity::Info,
                ids, net.level, None, "개별 유량 미평가".into(), "운전 조건과 분담 필요".into(),
                "다중 공급 또는 순환 경로의 분담이 미정입니다. 개별 풍속과 마찰은 평가에서 제외했습니다.".into(), None));
        }
        detail.push_str(&format!(" · {text}"));
        wanted += net.demand;
        possible += net.both;
    }
    if !unresolved.is_empty() || !unfed.is_empty() {
        detail.push_str(&format!(" · 분담 미정 {}개, 공급원 없음 {}개, 총 {:.1} m는 개별 평가와 ESP·NC에서 제외", unresolved.len(), unfed.len(), omitted / 1000.0));
    }
    let short = wanted - possible > 1e-7;
    let cap = if short { (possible / wanted) as f32 } else { 1.0 };
    if short {
        detail.push_str(&format!(" · 길이 적합률과 공급 가능 비율 상한 {possible:.3}/{wanted:.3} 중 낮은 값 적용"));
    }
    // tests-16: no length to judge is not a pass. An independently proven
    // shortfall still counts if every individual split is undetermined.
    if !(total > 0.0) {
        let reason = format!("평가할 덕트 길이 0 (덕트 {}개, 건물 밖 연결 덕트 {skipped}개 제외){detail}", res.ducts.len());
        return if short { Item::ratio(cap, reason, defects) } else { Item { defects, ..Item::not_evaluated(reason) } };
    }
    let esp = airflow::esp_for(proj,&res);
    let reason = format!(
        "기준 안 덕트 {:.1} m / {:.1} m (덕트 {}개, 공기 없는 덕트는 불합격, 건물 밖 연결 덕트 {skipped}개 제외; ESP {} 예비값 - 말단/필터 {:.0} Pa 고정, 국부손실계수 {:.2}, 여유율 {:.2} 가정; 최대 NC {} 간이식, 점수 제외)",
        (total - bad) / 1000.0,
        total / 1000.0,
        res.ducts.len(),
        esp.required_esp_pa.map_or_else(||"풍량 없음 또는 경로 미확인".into(),|x|format!("{x:.1} Pa")),
        esp.terminal_filter_pa,
        airflow::ESP_FITTING_ZETA,
        airflow::ESP_SAFETY_FACTOR,
        if esp.acoustics.is_empty() {"해당 없음".into()} else {format!("{:.1}",esp.peak_nc)}
    );
    let by_length = if bad > 0.0 { (1.0 - bad / total).min(0.999) } else { 1.0 };
    Item::ratio(by_length.min(cap), reason + &detail, defects)
}

/// Sum of `min(installed, required)` over sum of required supply air: `rooms` are
/// `(installed, required)` in CMH.
pub fn air_supply_ratio(rooms: &[(f32, f32)]) -> f32 {
    let req: f32 = rooms.iter().map(|r| r.1).sum();
    if req <= 0.0 {
        return 1.0;
    }
    rooms.iter().map(|(inst, r)| inst.min(*r)).sum::<f32>() / req
}

/// 2f 1.4: every room of `proj` (the caller keeps the storeys scored for ducts).
fn eval_air_supply(proj: &Project) -> Item {
    let g = BimGateId::DuctAirflow;
    let mut pairs = Vec::new();
    let mut defects = Vec::new();
    let mut mech = 0usize;
    let mut assumed = Vec::new();
    for row in crate::hvacload::room_airflow_rows(proj) {
        if row.usage == crate::hvacload::RoomUsageKind::Mechanical { mech += 1; continue; }
        let (req,inst)=(row.supply_cmh,row.installed_cmh);
        let Some(e)=proj.get(row.room_id) else {continue};
        let Kind::Room{a,b,name,..}=&e.kind else {continue};
        let (x0,x1,y0,y1)=(a.x,b.x,a.y,b.y);
        if row.usage_assumed_office {assumed.push(name.as_str());}
        if req<=0. {continue}
        if inst + 0.05 < req {
            defects.push(defect(g, "AIR_SUPPLY", "AIR_SUPPLY_SHORT", DefectSeverity::Warning, vec![e.id], e.level, Some([(x0 + x1) * 0.5, (y0 + y1) * 0.5]), format!("{inst:.1} CMH"), format!(">= {req:.1} CMH (가정 부하)"), format!("실 {name}의 디퓨저 풍량 {inst:.1} CMH가 필요 급기량 {req:.1} CMH보다 적습니다."), None));
        }
        pairs.push((inst, req));
    }
    if pairs.is_empty() {
        return Item::not_evaluated(format!("급기량을 볼 실 없음 (기계실 {mech}개 제외)"));
    }
    let ratio = if defects.is_empty() { 1.0 } else { air_supply_ratio(&pairs).min(0.999) };
    let req: f32 = pairs.iter().map(|p| p.1).sum();
    let inst: f32 = pairs.iter().map(|p| p.0.min(p.1)).sum();
    let installed: f32 = pairs.iter().map(|p|p.0).sum::<f32>() + 0.;
    let unknown=if assumed.is_empty(){String::new()}else{format!(", 용도 모름, 오피스로 계산 {}개 ({})",assumed.len(),assumed.join(", "))};
    Item::ratio(ratio, format!("실 {}개: 합 min(설치, 필요) {inst:.1} / 필요 {req:.1} CMH, 설치 {installed:.1} CMH (실 용도별 가정 부하, 기계실 {mech}개 제외{unknown})", pairs.len()), defects)
}

// ---------------------------------------------------------------------------
// G5: pipes with a flow tag
// ---------------------------------------------------------------------------

fn eval_pipe_hyd(proj: &Project, cfg: &BimCheckConfig) -> Item {
    let g = BimGateId::HydronicPiping;
    let hcfg = mepeng::HydronicConfig { max_velocity_ms: cfg.pipe_max_velocity_ms, max_friction_pa_m: cfg.pipe_max_friction_pa_m, ..mepeng::HydronicConfig::default() };
    let report = mepeng::analyze_hydronics(proj, &hcfg);
    let mismatch: BTreeMap<u64, (u64, f32, f32)> = mepeng::chw_mismatches(proj).into_iter().map(|(ahu, chw, pipe, q)| (pipe, (ahu, chw, q))).collect();
    let mut defects = Vec::new();
    let (mut total, mut bad) = (0.0f32, 0.0f32);
    let mut untagged_over = 0usize;
    for row in &report.rows {
        if !row.flow_from_tag {
            if row.status == mepeng::CheckStatus::Over {
                untagged_over += 1;
            }
            continue;
        }
        let len = row.length_m;
        total += len;
        let mut failed = false;
        if row.status == mepeng::CheckStatus::Over {
            failed = true;
            defects.push(defect(g, "PIPE_HYD", "PIPE_HYDRONIC_OVER", DefectSeverity::Warning, vec![row.id], row.level, None, format!("v={:.2}m/s p={:.0}Pa/m", row.velocity_ms, row.friction_pa_m), format!("v<={:.1}m/s p<={:.0}Pa/m", cfg.pipe_max_velocity_ms, cfg.pipe_max_friction_pa_m), format!("배관 #{} 수리 기준 초과 (권장 관경 DN{:.0})", row.id, row.recommended_dn), Some("HYDRONICS apply".to_string())));
        }
        if let Some((ahu, chw, q)) = mismatch.get(&row.id) {
            failed = true;
            defects.push(defect(g, "PIPE_HYD", "AHU_CHW_MISMATCH", DefectSeverity::Warning, vec![*ahu, row.id], row.level, None, format!("{q:.1} LPM"), format!("{chw:.1} LPM"), format!("AHU #{ahu}의 CHW {chw:.1} LPM과 들어가는 냉온수 공급 배관 #{}의 Q {q:.1} LPM이 다릅니다 (태그는 경로를 만들 때의 값).", row.id), None));
        }
        if failed {
            bad += len;
        }
    }
    let drains = proj.elements.iter().filter(|e| matches!(&e.kind, Kind::Pipe { a, b, sys: crate::model::PipeSys::Sanitary, .. } if a.dist(*b) >= 500.0) && !e.note.to_ascii_uppercase().contains("SLOPE")).count();
    let tail = format!(
        "{}, 태그 없는 관의 초과 {untagged_over}건과 구배 표기 없는 오수/배수관 {drains}개는 참고 (점수 제외)",
        mepeng::hydronic_basis(&report)
    );
    // No partial path totals when a system lacks a flow or an internal diameter.
    let crit = mepeng::analyze_critical_index_runs(proj, &hcfg);
    let tdh = format!(
        "최대 TDH {} 예비값 - 미입력 유량은 설계 유량 아님, 유량 없음 또는 규격 미상 계통 제외, 폐회로 장비 손실 35 kPa, 국부 손실 35% 가정, 밸브 설정 미확인 {}개. {}",
        crit.max_tdh_m.map_or_else(||"해당 없음".into(),|x|format!("{x:.2} mAq")),
        crit.balancing_valves.len(),crit.notes.join(", ")
    );
    if total <= 0.0 {
        return Item::not_evaluated(format!("Q 태그가 있는 배관 없음 ({tail}; 참고: {tdh})"));
    }
    let reason = format!(
        "Q 태그 배관 중 합격 {:.1} m / {:.1} m ({tail}; {tdh})",
        total - bad,
        total
    );
    Item::ratio(if bad > 0.0 { (1.0 - bad / total).min(0.999) } else { 1.0 }, reason, defects)
}

// ---------------------------------------------------------------------------
// G6: trays, sleeves, panels
// ---------------------------------------------------------------------------

fn eval_tray(proj: &Project, cfg: &BimCheckConfig, conn: &crate::mepnet::Connectivity) -> Item {
    let g = BimGateId::TrayAndSleeves;
    let tray_cfg = mepeng::TrayConfig::default();
    let rep = mepeng::analyze_cable_trays(proj, &tray_cfg);
    if rep.rows.is_empty() {
        return Item::not_evaluated("트레이 없음");
    }
    let no_panel: BTreeSet<u64> = conn.tray_no_panel.iter().flat_map(|(_, ids)| ids.iter().copied()).collect();
    let mut defects = Vec::new();
    let (mut total, mut bad) = (0.0f32, 0.0f32);
    for row in &rep.rows {
        total += row.length_m;
        let mut failed = no_panel.contains(&row.id);
        if row.fill_pct > cfg.tray_max_fill_pct {
            failed = true;
            let source = if row.area_from_tag { "A 태그 케이블 단면적" } else { "가정 케이블 단면적" };
            let measured = format!("{}% ({source} {} mm2 기준)", row.fill_pct, row.cable_area_mm2);
            defects.push(defect(g, "TRAY", "TRAY_OVERFILL", DefectSeverity::Critical, vec![row.id], row.level, None, measured, format!("<= {}%", cfg.tray_max_fill_pct), format!("케이블 트레이 #{} 충전율 초과 (권장 폭 {:.0}mm)", row.id, row.recommended_width_mm), Some(format!("SET id={} w={}",row.id,row.recommended_width_mm))));
        }
        if failed {
            bad += row.length_m;
        }
    }
    // TRAY_NO_PANEL itself is a gate 2 (CONN) defect; here the trays only fail.
    // 4C W6 rule E13: only the fill and the panel; the voltage drop is the KEC circuits'
    // and is scored once, by KEC
    let reason = format!(
        "합격 {:.1} m / {:.1} m (채움과 분전반 연결만 봄; {}, 과충전 {}, 예비값 - A 태그 없는 트레이의 케이블 단면적 {:.0} mm2 가정, 분전반 미연결 {}개는 불합격)",
        total - bad,
        total,
        mepeng::tray_basis(&rep, tray_cfg.cable_area_mm2),
        rep.over_count,
        tray_cfg.cable_area_mm2,
        no_panel.len()
    );
    Item::ratio(if bad > 0.0 { (1.0 - bad / total.max(1e-6)).min(0.999) } else { 1.0 }, reason, defects)
}

fn eval_bwo(proj: &Project, cfg: &BimCheckConfig) -> Item {
    let g = BimGateId::TrayAndSleeves;
    let openings = mepeng::wall_sleeves(proj, cfg.bwo_margin_mm);
    let markers: Vec<(u64, usize, P2, Option<(u64, Vec<u64>)>, Option<(f32, f32)>)> = proj
        .elements
        .iter()
        .filter_map(|e| match &e.kind {
            Kind::Text { p, s, .. } if s.contains("BWO") => Some((e.id, e.level, *p, mepeng::bwo_marker_ids(&e.note), sleeve_size(s))),
            _ => None,
        })
        .collect();
    let thick: std::collections::HashMap<u64, f32> = proj.elements.iter().filter_map(|e| match &e.kind {
        Kind::Wall { t, .. } => Some((e.id, *t)),
        _ => None,
    }).collect();
    let mut defects = Vec::new();
    let mut covered = 0usize;
    let margin = cfg.bwo_margin_mm.max(0.0);
    let mut used = std::collections::BTreeSet::new();
    for group in &openings {
        let op = &group.op;
        let named = |ids: &Option<(u64, Vec<u64>)>| matches!(ids, Some((w, ss)) if *w == op.wall_id && group.services.iter().any(|id| ss.contains(id)));
        // scoring-9: the marker that names the crossing must also sit at it (within
        // the wall thickness + 100 mm) and be at least the section the service has now
        let reach = thick.get(&op.wall_id).copied().unwrap_or(0.0) + 100.0;
        let (sw, sh) = (op.width_mm - 2.0 * margin, op.height_mm - 2.0 * margin);
        // scoring-13: a marker without numbers too, and one with no readable size is no sleeve
        let big = |size: &Option<(f32, f32)>| size.is_some_and(|(w, h)| w + 0.5 >= sw && h + 0.5 >= sh);
        let fits = |p: &P2, size: &Option<(f32, f32)>| p.dist(op.center) <= reach && big(size);
        // A single annotation cannot validate two separated elevations.
        // Prefer a named sleeve to a nearby unnumbered annotation.
        let found = markers.iter().filter(|(id, lvl, p, ids, size)| {
            *lvl == op.level && !used.contains(id)
                && match ids {
                    Some(_) => named(ids) && fits(p, size),
                    None => p.dist(op.center) <= 250.0 && big(size),
                }
        }).min_by(|a,b| a.3.is_none().cmp(&b.3.is_none())
            .then(a.2.dist(op.center).total_cmp(&b.2.dist(op.center))).then(a.0.cmp(&b.0)));
        let stale = markers.iter().find(|(_, lvl, _, ids, _)| *lvl == op.level && named(ids));
        if let Some((id, ..)) = found {
            used.insert(*id);
            covered += 1;
        } else if let Some((mid, _, p, _, size)) = stale {
            let got = size.map_or("크기 없음".to_string(), |(w, h)| format!("{w:.0}x{h:.0}"));
            defects.push(defect(g, "BWO", "BWO_STALE_SLEEVE", DefectSeverity::Warning, vec![*mid, op.wall_id, op.service_id], op.level, Some([op.center.x, op.center.y]), format!("거리 {:.0} mm, 구멍 {got}", p.dist(op.center)), format!("거리 <= {reach:.0} mm, 구멍 >= {sw:.0}x{sh:.0}"), format!("BWO 표식 #{mid}이 벽체 #{} 관통 설비 #{}의 지금 위치나 단면과 맞지 않습니다.", op.wall_id, op.service_id), proj.get(*mid).filter(|e| mepeng::managed_bwo(e)).map(|_| format!("AUTO_SLEEVES margin={:.0}", cfg.bwo_margin_mm))));
        } else {
            defects.push(defect(g, "BWO", "BWO_MISSING_SLEEVE", DefectSeverity::Warning, vec![op.wall_id, op.service_id], op.level, Some([op.center.x, op.center.y]), "missing".into(), "0 missing".into(), format!("벽체 #{} 관통 설비 #{}의 BWO 슬리브 누락 ({})", op.wall_id, op.service_id, op.label), Some(format!("AUTO_SLEEVES margin={:.0}", cfg.bwo_margin_mm))));
        }
    }
    let mut orphans = 0usize;
    for (id, lvl, p, ids, _) in &markers {
        let Some((w, ss)) = ids else { continue };
        let missing = proj.get(*w).is_none() || ss.iter().any(|s| proj.get(*s).is_none());
        if missing {
            orphans += 1;
            defects.push(defect(g, "BWO", "BWO_ORPHAN_MARKER", DefectSeverity::Warning, vec![*id], *lvl, Some([p.x, p.y]), format!("wall #{w}"), "있는 벽과 설비".into(), format!("BWO 표식 #{id}이 가리키는 벽 #{w} 또는 설비가 없습니다."), proj.get(*id).filter(|e| mepeng::managed_bwo(e)).map(|_| format!("DELETE id={id}"))));
        }
    }
    let den = openings.len() + orphans;
    if den == 0 {
        return Item::not_evaluated("벽을 지나는 덕트, 배관, 트레이 없음");
    }
    Item::ratio(covered as f32 / den as f32, format!("표식 있는 관통 {covered} / (관통 {} + 고아 표식 {orphans})", openings.len()), defects)
}

/// Opening size on a sleeve marker: `BWO-D 500x400` or `BWO-P DN150`.
fn sleeve_size(s: &str) -> Option<(f32, f32)> {
    let size = s.split_whitespace().nth(1)?;
    if let Some(dn) = size.strip_prefix("DN") {
        let d: f32 = dn.parse().ok()?;
        return Some((d, d));
    }
    let (w, h) = size.split_once('x')?;
    Some((w.parse().ok()?, h.parse().ok()?))
}

fn eval_kec(proj: &Project) -> Item {
    let g = BimGateId::TrayAndSleeves;
    let rep = crate::kecpanel::evaluate_kec_project(proj, None);
    let levels: BTreeSet<usize> = rep.panels.iter().map(|p| p.level).collect();
    if !rep.panels.iter().any(|p| !p.virtual_panel) {
        return Item::not_evaluated(format!("모델에 분전반 없음 (부하가 있는 층 {}개)", levels.len()));
    }
    let mut defects = Vec::new();
    let (mut ok, mut all) = (0usize, 0usize);
    // scoring-13: name the circuits that fail, with value and limit
    let mut fails: Vec<String> = Vec::new();
    // 4C W6b: trays of a level without a panel fed over a riser from another level's
    // panel (computed once, only when such a level has loads)
    let mut riser_fed: Option<Vec<(u64, usize, crate::mepeng::TrayRiserFeed)>> = None;
    for &l in &levels {
        let real: Vec<&crate::kecpanel::KecPanelSchedule> = rep.panels.iter().filter(|p| p.level == l && !p.virtual_panel).collect();
        if real.is_empty() {
            all += 1;
            let fed = riser_fed.get_or_insert_with(|| crate::mepeng::riser_fed_trays(proj, &crate::mepnet::tray_feeds(proj, None), &crate::mepeng::tray_circuits(&rep)));
            let virt = rep.panels.iter().find(|p| p.level == l && p.virtual_panel).map_or_else(String::new, |p| format!(" {}", p.panel_tag));
            let far = fed.iter().filter(|(_, lv, _)| *lv == l).fold(None::<&(u64, usize, crate::mepeng::TrayRiserFeed)>, |best, x| match best {
                Some(b) if b.2.path_m >= x.2.path_m => Some(b),
                _ => Some(x),
            });
            let message = match far {
                Some((tray, _, f)) => format!(
                    "{} 부하에 모델 분전반이 없습니다. 이 층 부하는 가상 분전반{virt}에서 잰 짧은 길이로 계산했습니다. 이 층 트레이는 {}(최장 트레이 #{tray})이며, 이 경로의 전압강하는 어디에서도 검토하지 않았습니다({}).",
                    proj.level_name(l),
                    f.text(),
                    crate::mepeng::TRAY_DROP_UNREVIEWED
                ),
                None => format!("{} 부하에 모델 분전반이 없습니다 (가상 분전반으로 계산).", proj.level_name(l)),
            };
            defects.push(defect(g, "KEC", "KEC_NO_PANEL", DefectSeverity::Warning, vec![], l, None, "가상 분전반".into(), "모델 분전반".into(), message, None));
            continue;
        }
        for p in real {
            // 4C W3: a panel with no circuit (NO_LOAD) has nothing to check
            if p.no_load {
                continue;
            }
            all += 1;
            if p.kec_status == crate::kecpanel::KecCheckStatus::OkOnAssumedValues {
                ok += 1;
            } else {
                let mut bad: Vec<String> = Vec::new();
                let sel = |name: &str, s: &crate::kecpanel::BreakerSelection| -> Option<String> {
                    if s.kec_ok && s.protection_coord_ok {
                        return None;
                    }
                    Some(if s.sc_check == "NG_ASSUMED" {
                        // 4C W4: the fault level at the breaker's place
                        let isc = s.isc_ka.unwrap_or(0.0);
                        format!("{name} 차단용량 {} kA < 단락전류 {isc:.2} kA (필요 차단용량 {isc:.2} kA 이상)", s.short_circuit_ka)
                    } else if s.out_of_range {
                        format!("{name} 전류 {:.1} A가 차단기 표(800AT)를 넘음 (OUT_OF_RANGE)", s.design_current_a)
                    } else if s.cable_mm2 <= 0.0 {
                        format!("{name} 케이블 없음 (차단기 {} A)", s.at_a)
                    } else if s.voltage_drop_pct > s.allowed_drop_pct {
                        format!("{name} 전압강하 {:.2}% > {:.2}%", s.voltage_drop_pct, s.allowed_drop_pct)
                    } else if !s.protection_coord_ok {
                        format!("{name} 차단기 {} A, 설계 전류 {:.1} A, 허용 전류 {:.1} A (보호 협조 안 맞음)", s.at_a, s.design_current_a, s.allowable_iz_a)
                    } else {
                        format!("{name} KEC 기준 안 맞음 (차단기 {} A, 케이블 {} mm2)", s.at_a, s.cable_text())
                    })
                };
                bad.extend(sel("간선", &p.main_breaker));
                bad.extend(p.branches.iter().filter_map(|b| sel(&format!("{} 회로", b.circuit_name), &b.selection)));
                if bad.is_empty() {
                    bad.push(format!("최대 전압강하 {:.2}%", p.max_total_drop_pct));
                }
                fails.push(format!("{} {}: {}", proj.level_name(l), p.panel_tag, bad.join(", ")));
                defects.push(defect(g, "KEC", "KEC_PANEL_NG", DefectSeverity::Warning, p.panel_id.into_iter().collect(), l, None, format!("최대 전압강하 {:.2}%, 간선 {:.1} m, 수요 {:.1} kW", p.max_total_drop_pct, p.feeder_length_m, p.total_demand_kw), "KEC 기준 (가정값)".into(), format!("L{} 분전반 {}이(가) 가정값 기준 KEC 검토를 넘지 못합니다: {}", l + 1, p.panel_tag, bad.join(", ")), None));
            }
        }
    }
    // 4C W4 rule E7: an incomer of 800AT or less that fails is one more failing unit;
    // above 800AT it is an item to confirm (owner decision): no unit, no deduction
    if let Some(inc) = &rep.incomer {
        if inc.violation {
            all += 1;
            let why = if inc.cable_mm2.is_none() { "케이블 없음".to_string() } else { format!("차단용량 {} kA < 단락전류 {:.2} kA (필요 차단용량 {:.2} kA 이상)", inc.icu_ka.unwrap_or(0), inc.isc_ka.unwrap_or(0.0), inc.isc_ka.unwrap_or(0.0)) };
            fails.push(format!("인입 {} AT: {why}", inc.at_text()));
            defects.push(defect(g, "KEC", "KEC_INCOMER_NG", DefectSeverity::Warning, vec![], 0, None, format!("인입 {:.1} A, {} AT, {why}", inc.ib_a, inc.at_text()), "KEC 기준 (가정값)".into(), format!("건물 인입이 가정값 기준 KEC 검토를 넘지 못합니다: {why}"), None));
        }
        if let Some(c) = &inc.confirm {
            defects.push(defect(g, "KEC", "KEC_SUPPLY_CONFIRM", DefectSeverity::Info, vec![], 0, None, format!("인입 {:.1} A", inc.ib_a), "800AT".into(), c.clone(), None));
        }
    }
    // 4C W4: run-record values that cannot be used are one failing unit each
    for e in &rep.input_errors {
        all += 1;
        fails.push(format!("실행 기록 {e}"));
        defects.push(defect(g, "KEC", "KEC_INPUT_ERROR", DefectSeverity::Warning, vec![], 0, None, e.clone(), "실행 기록 값 범위".into(), format!("KEC 입력 확인: {e}"), None));
    }
    let ratio = ok as f32 / all.max(1) as f32;
    // 4C W3: every model panel has its own schedule and its own assumed outlet circuit
    // 4C W3b: feeder lengths and branch lengths said apart (the feeder is not a circuit)
    let feeder_count = |basis: &str| rep.panels.iter().filter(|p| p.feeder_length_basis == basis).count();
    let feeders: Vec<String> = [
        (crate::kecpanel::FEEDER_MDB_TRACED, "트레이 추적"),
        (crate::kecpanel::FEEDER_MDB_MANHATTAN, "|dx|+|dy| 추정"),
        (crate::kecpanel::FEEDER_ASSUMED_10M, "가정 10 m+층 높이"),
    ]
    .iter()
    .filter_map(|(b, w)| Some(feeder_count(b)).filter(|n| *n > 0).map(|n| format!("{w} {n}면")))
    .collect();
    let feeders = if feeders.is_empty() { String::new() } else { format!(", 간선 길이는 {}", feeders.join("·")) };
    let only = format!(
        "{feeders}, 분기 길이는 전력 트레이 추적 {}회로·|dx|+|dy| 추정 {}회로, 가정 콘센트는 분전반마다 1회로",
        rep.panels.iter().flat_map(|p| &p.branches).filter(|b| b.length_basis == crate::kecpanel::LENGTH_TRAY_TRACED).count(),
        rep.panels.iter().flat_map(|p| &p.branches).filter(|b| b.length_basis == crate::kecpanel::LENGTH_MANHATTAN).count()
    );
    Item::ratio(
        if ok < all { ratio.min(0.999) } else { ratio },
        format!(
            "{}합격한 분전반 {ok} / (모델 분전반 + 분전반 없는 부하 층) {all} (부하, 역률, 수용률은 가정값{only})",
            if fails.is_empty() { String::new() } else { format!("{}; ", fails.join("; ")) }
        ),
        defects,
    )
}

// ---------------------------------------------------------------------------
// G7: IFC round trip and budget
// ---------------------------------------------------------------------------

fn eval_ifc_rt(proj: &Project) -> Item {
    let g = BimGateId::OpenBimAndBudget;
    match openbim::roundtrip_compare(proj) {
        Err(err) => Item::ratio(0.0, format!("IFC4 왕복 읽기 실패: {err}"), vec![defect(g, "IFC_RT", "IFC_ROUNDTRIP_ERR", DefectSeverity::Critical, vec![], 0, None, "error".into(), "valid IFC4".into(), format!("IFC4 왕복 파싱 실패: {}", err), None)]),
        Ok(rt) if rt.compared == 0 => Item::not_evaluated("IFC로 내보낼 요소 없음"),
        Ok(rt) => {
            let mut defects = Vec::new();
            if rt.matched < rt.compared {
                let ids: Vec<u64> = rt.differs.iter().take(50).map(|d| d.0).collect();
                defects.push(defect(g, "IFC_RT", "IFC_ROUNDTRIP_MISMATCH", DefectSeverity::Warning, ids, 0, None, format!("{} / {}", rt.matched, rt.compared), format!("{} / {}", rt.compared, rt.compared), format!("IFC4 왕복 뒤 요소 {}개가 다르거나 사라짐 ({})", rt.compared - rt.matched, rt.why_summary()), None));
            }
            Item::ratio(rt.matched as f32 / rt.compared as f32, format!("요소별 일치 {} / {} ({}; 비교 안 함 {}개)", rt.matched, rt.compared, rt.why_summary(), rt.skipped), defects)
        }
    }
}

/// Budget ratio: 1 at or below the budget, falling linearly to 0 at `+max_delta_pct`.
/// Returns `(ratio, delta %)`.
pub fn budget_ratio(estimate: f64, budget: f64, max_delta_pct: f64) -> (f32, f64) {
    let delta = (estimate - budget) / budget * 100.0;
    let r = if delta <= 0.0 { 1.0 } else { (1.0 - delta / max_delta_pct.max(1e-9)).clamp(0.0, 1.0) };
    (r as f32, delta)
}

fn eval_budget(proj: &Project, full: &Project, levels: Option<&[usize]>, cfg: &BimCheckConfig, estimate: &dyn Fn(&Project, Option<&[usize]>) -> f64, whole: &dyn Fn() -> f64) -> Item {
    let g = BimGateId::OpenBimAndBudget;
    let Some(budget) = cfg.target_budget_krw.filter(|b| *b > 0.0) else {
        return Item::not_applicable("예산 없음 (예산 비교 안 함)");
    };
    let est = estimate(proj, levels);
    // scoring-18: nothing to price is not a budget met
    if !(est > 0.0) {
        return Item::not_evaluated(format!("견적할 요소 없음 (예산 {budget:.0}원과 비교 못 함)"));
    }
    let (ratio, delta) = budget_ratio(est, budget, cfg.max_budget_delta_pct);
    // scoring-14: a difference that rounds to 0.00% is given in won
    let over = if delta != 0.0 && format!("{:.2}", delta.abs()) == "0.00" { format!("{:+.0}원", est - budget) } else { format!("{delta:+.2}%") };
    let mut defects = Vec::new();
    if delta > 0.0 {
        defects.push(defect(g, "BUDGET", "BUDGET_EXCEEDED", DefectSeverity::Critical, vec![], 0, None, format!("{:.0} KRW ({over})", est), format!("<= {:.0} KRW", budget), format!("예상 공사비가 목표 예산보다 {} 많습니다 (내장 단가 기준).", over.trim_start_matches('+')), None));
    }
    let ratio = if delta > 0.0 { ratio.min(0.999) } else { ratio };
    // scoring-12: scoring some levels of a bigger model, say which and what the
    // building costs
    let scope = match levels {
        Some(r) if full.elements.iter().any(|e| !r.contains(&e.level)) => {
            let whole = whole();
            format!("대상 층 {} ", storey_names(full, r))
                + &format!("공사비 {est:.0}원 / 예산 {budget:.0}원 ({over}, 내장 단가 기준, +{:.0}%에서 0). 층간 입상은 하단 층에 계상. 건물 전체 공사비 {whole:.0}원 (예산 비교에 쓰지 않음)", cfg.max_budget_delta_pct)
        }
        _ => format!("공사비 {est:.0}원 / 예산 {budget:.0}원 ({over}, 내장 단가 기준, +{:.0}%에서 0)", cfg.max_budget_delta_pct),
    };
    Item::ratio(ratio, scope, defects)
}

// ---------------------------------------------------------------------------
// G8: fire protection
// ---------------------------------------------------------------------------

fn eval_nfpc(proj: &Project, cfg: &BimCheckConfig) -> Item {
    let g = BimGateId::FireProtection;
    let rep = crate::nfpc::evaluate_project_nfpc103(proj, cfg.fire_supply_mpa);
    let Some(ratio) = rep.score() else {
        return Item::not_evaluated(rep.summary_line());
    };
    let defects = rep
        .checks
        .iter()
        .filter(|c| {
            c.verdict == "fail"
                || c.verdict == "preliminary" && (c.code != "NFPC_PRESSURE_LOW" || rep.shortfall_expected)
        })
        .map(|c| {
            let level = c
                .element_ids
                .first()
                .and_then(|&id| proj.get(id))
                .map_or(0, |e| e.level);
            defect(
                g,
                "NFPC",
                &c.code,
                if c.verdict == "fail" {
                    DefectSeverity::Critical
                } else {
                    DefectSeverity::Warning
                },
                c.element_ids.clone(),
                level,
                None,
                c.measured.clone(),
                c.limit.clone(),
                format!("{} {}", c.measured, c.basis),
                None,
            )
        })
        .collect();
    Item::ratio(ratio, rep.summary_line(), defects)
}

#[cfg(test)]
use crate::coverage::coverage_cells;
fn eval_coverage(proj: &Project) -> Item {
    let c = crate::coverage::sprinkler_coverage(proj);
    let (hit, all) = c.totals();
    if c.heads == 0 {
        return Item::not_evaluated("헤드 없음");
    }
    // A level left for review is reported once, at the wall that caused it;
    // its zones are not separate problem spots.
    let review_defects = || {
        c.reviews.iter().map(|r| {
            defect(
                BimGateId::FireProtection,
                "COVERAGE",
                "SPRINKLER_COVERAGE_GAP",
                DefectSeverity::Warning,
                r.ids.clone(),
                r.level,
                r.at.map(|p| [p.x, p.y]),
                "확인 필요".into(),
                "2100 mm, 내화구조 2300 mm".into(),
                r.message.clone(),
                None,
            )
        })
    };
    if all == 0. {
        // Still unevaluated (no score), but a level that could not be resolved
        // is named rather than passed over in silence.
        let mut it = Item::not_evaluated("헤드 포용을 볼 구획 없음");
        for r in &c.reviews {
            it.reason.push_str(", ");
            it.reason.push_str(&r.message);
        }
        it.defects.extend(review_defects());
        return it;
    }
    let reviewed = |l: usize| c.reviews.iter().any(|r| r.level == l);
    let mut defects: Vec<BimDefect> = c
        .zones
        .iter()
        .filter(|z| z.verdict != "pass" && !(z.verdict == "needs_review" && reviewed(z.level)))
        .map(|z| {
            let pt = z.gap.unwrap_or(z.farthest);
            defect(
                BimGateId::FireProtection,
                "COVERAGE",
                "SPRINKLER_COVERAGE_GAP",
                DefectSeverity::Warning,
                vec![],
                z.level,
                Some([pt.x, pt.y]),
                format!("{:.2}%", 100. * z.covered_m2 / z.area_m2),
                "2100 mm, 내화구조 2300 mm".into(),
                z.distance_note(),
                None,
            )
        })
        .collect();
    defects.extend(review_defects());
    // Heads that no zone holds earn no credit: the ratio is scaled by the share
    // of heads to check that were checked (no zone at all stays unevaluated,
    // above). Heads in rooms left out by name are left out of both counts.
    let share = c.checked_share();
    let mut reason = c.note(proj);
    if share < 1. {
        reason.push_str(&format!(", 점검 못한 헤드 {}/{}개는 점수에서 뺌", c.missed_heads(), c.target_heads()));
    }
    Item::ratio((hit / all * share) as f32, reason, defects)
}

// ---------------------------------------------------------------------------
// Serialization & Repair Digest / Markdown Report
// ---------------------------------------------------------------------------

/// Serialize scorecard to pretty-printed JSON.
pub fn scorecard_to_json(card: &BimScorecard) -> String {
    serde_json::to_string_pretty(&scorecard_value(card)).unwrap_or_else(|_| "{}".to_string())
}

pub(crate) fn scorecard_value(card:&BimScorecard)->serde_json::Value{
    fn global(rows:&mut serde_json::Value){
        for d in rows.as_array_mut().into_iter().flatten(){
            if matches!(d["code"].as_str(),Some("BUDGET_EXCEEDED"|"IFC_ROUNDTRIP_ERR"|"IFC_ROUNDTRIP_LOSS"|"NFPC_PRESSURE_LOW")){
                d["level"]=serde_json::Value::Null;
            }
        }
    }
    let mut v=serde_json::to_value(card).unwrap_or_default();
    global(&mut v["defects"]);
    for g in v["gates"].as_array_mut().into_iter().flatten(){global(&mut g["defects"]);}
    v
}

/// Produce a compact digest of defects and PlanScript repair hints for CLI repair loops.
pub fn defect_digest_for_repair(card: &BimScorecard, max_items: usize) -> String {
    let mut out = String::new();
    let _ = writeln!(out, "{}, Total Defects: {} (정보 {}건)", card.headline(), card.defect_total, card.info_count());
    for (i, d) in card.defects.iter().take(max_items).enumerate() {
        let _ = writeln!(out, "{}. [{}][{}/{}] {} (ids={:?}, measured={}, threshold={})", i + 1, d.severity.label(), d.gate.code(), d.check, d.message, d.element_ids, d.measured, d.threshold);
        if let Some(hint) = &d.suggested_planscript {
            let _ = writeln!(out, "   suggested_planscript: {}", hint);
        }
    }
    out
}

/// Markdown table of the items.
pub fn checks_table_md(card: &BimScorecard) -> String {
    let mut md = String::from("| 게이트 | 항목 | 근거 | 점수 / 배점 | ratio | 이유 |\n| :--- | :--- | :--- | ---: | ---: | :--- |\n");
    for c in &card.checks {
        let _ = writeln!(md, "| {} | {} {} | {} | {:.2} / {:.0} | {:.3} | {} |", c.gate.code(), c.code, c.title, c.basis.label(), c.score, c.weight, c.ratio, crate::brief::md_cell(&c.reason));
    }
    md
}

/// Render the verification report (`bim-verification-report.md`): verdict and reasons,
/// the two numbers, critical counts, the issues, the inputs used, then the items.
pub fn format_run_report_md(project_name: &str, card: &BimScorecard, issues: &[PipelineIssue], inputs: Option<&crate::brief::ResolvedBrief>, proj: &Project) -> String {
    let mut md = String::new();
    let cell = crate::brief::md_cell;
    let _ = writeln!(md, "# BIM 품질 검증 리포트: {}", cell(project_name));
    let _ = writeln!(md);
    let _ = writeln!(md, "- **판정**: {}", card.verdict.label());
    for r in &card.verdict_reasons {
        let _ = writeln!(md, "  - {}", cell(r));
    }
    let _ = writeln!(md, "- **품질 점수**: {:.1} / 100 (등급 {})", card.total_score, card.grade_label());
    let _ = writeln!(md, "- **모델 값으로 확인한 비율**: {:.1}% (나머지는 가정값으로 계산했거나 평가 안 됨)", card.model_basis_pct);
    // 1.2: the verdict counts what the model shows now; what the run met is listed below
    let _ = writeln!(md, "- **심각 결함**: {}건, 전체 결함 {}건, 정보 {}건 (지금 모델에서 셈), **실행 때의 심각 문제**: {}건", card.critical_defects(), card.defect_total, card.info_count(), issues.iter().filter(|i| i.critical).count());
    if !issues.is_empty() {
        let _ = writeln!(md);
        let _ = writeln!(md, "## 문제 목록");
        let _ = writeln!(md);
        for i in issues {
            let _ = writeln!(md, "- {}", cell(&i.line(proj)));
        }
    }
    if let Some(r) = inputs {
        let _ = writeln!(md);
        let _ = writeln!(md, "## 사용한 입력");
        let _ = writeln!(md);
        md.push_str(&r.input_table_md_in(proj));
    }
    let _ = writeln!(md);
    let _ = writeln!(md, "## 항목별 점수 (8개 게이트, 14개 항목)");
    let _ = writeln!(md);
    md.push_str(&checks_table_md(card));
    if !card.defects.is_empty() {
        let _ = writeln!(md);
        let _ = writeln!(md, "## 주요 결함 목록");
        let _ = writeln!(md);
        for d in &card.defects {
            let _ = writeln!(md, "- [{}][{}/{}] {} ({} / 기준: {})", d.severity.label(), d.gate.code(), d.check, cell(&d.message), cell(&d.measured), cell(&d.threshold));
        }
    }
    if !card.repair_planscript_hints.is_empty() {
        let _ = writeln!(md);
        let _ = writeln!(md, "## 권장 PlanScript 수정 힌트");
        let _ = writeln!(md);
        for h in &card.repair_planscript_hints {
            let _ = writeln!(md, "- `{}`", h);
        }
    }
    md
}

/// The report without a brief or issues (BIMCHECK, MCP).
pub fn format_verification_report_md(project_name: &str, card: &BimScorecard) -> String {
    format_run_report_md(project_name, card, &[], None, &Project::blank())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn complete_model_ifc_and_same_storey_fixture() {
        let mut q=Project::blank();
        for l in [0,1] {
            q.add(l,Kind::Wall{a:p2(0.0,0.0),b:p2(3000.0,0.0),t:200.0,h:3000.0,wt:crate::model::WallType::Int200});
        }
        let cfg=BimCheckConfig::default();
        q.levels[0].name="B1".into();
        q.levels[1].name="1F".into();
        let c=evaluate_gates(&GateInput{levels:Some((0..1).into()),..GateInput::plain(&q,&cfg)});
        assert!(c.check("IFC_RT").unwrap().reason.contains("2 / 2"),"{:?}",c.check("IFC_RT"));
        q.elements.clear();
        let col=q.add(1,Kind::Column{p:p2(0.0,0.0),w:500.0,d:500.0,h:3900.0});
        assert_eq!(body_label(&q,col),format!("1F 기둥 #{col}"));
        q.elements.clear();
        q.add(0,Kind::Duct{a:p2(-1000.0,0.0),b:p2(1000.0,0.0),w:400.0,h:400.0,z:2700.0,sys:DuctSys::Supply});
        q.add(0,Kind::Light{p:p2(0.0,0.0),w:400.0,d:400.0,z:2700.0,rot:0.0});
        let c=evaluate_gates(&GateInput::plain(&q,&cfg));
        assert!(!c.defects.iter().any(|d|d.code=="CLASH_HARD_3D"));
    }

    #[test]
    fn cross_storey_sprinkler_clearance() {
        let mut p = Project::blank();
        p.levels[1].elev = 3850.0;
        p.add(1, Kind::Sprinkler { p: p2(0.0, 0.0), z: 2700.0 });
        let id = p.add(0, Kind::Pipe { a: p2(-500.0, 0.0), b: p2(500.0, 0.0), dia: 100.0, z: 6400.0, sys: crate::model::PipeSys::Fire });
        let (gap, name) = clearance_of(&p, id, &[], &[], &[]).unwrap();
        assert!((gap - (150.0 - 114.3 / 2.0)).abs() < 0.01, "{name} {gap}");
    }

    #[test]
    fn crossing_lengths_and_fixture_clearance() {
        let mut p = Project::blank();
        let z = p.levels[1].elev + 200.0;
        p.add(0, Kind::Sprinkler { p: p2(0.0, 0.0), z: z - 140.0 });
        let duct = p.add(1, Kind::Duct { a: p2(-500.0, 0.0), b: p2(500.0, 0.0), w: 400.0, h: 300.0, z: 350.0, sys: DuctSys::Supply });
        let gap = clearance_of(&p, duct, &[], &[], &[]).unwrap().0;
        let mut scores = vec![];
        for deg in [0f32, 15.0, 30.0, 45.0] {
            let mut p = Project::blank();
            let (s, c) = deg.to_radians().sin_cos();
            for (dir, sys) in [(p2(c,s), DuctSys::Supply), (p2(-s,c), DuctSys::Return)] {
                p.add(0, Kind::Duct { a: dir * -5000.0, b: dir * 5000.0, w: 400.0, h: 300.0, z: 3000.0, sys });
            }
            let card = evaluate_gates(&GateInput::plain(&p, &BimCheckConfig::default()));
            let c = card.checks.iter().find(|c| c.code == "CLASH").unwrap();
            scores.push((c.ratio, c.reason.clone()));
        }
        assert!(scores.iter().all(|(v, _)| (*v - 0.96).abs() < 0.0001) && (gap-20.0).abs()<0.01, "{scores:?} gap={gap}");
    }

    /// 2e 3.4 (reach-3): the gap of a run is to the partners of the pair table on every
    /// storey, named as the clash lines name them: a 1F pump it overlaps is 0 mm off, a
    /// box of the brief is `브리프 장애물 1`; an air handler its duct ends at is not one.
    #[test]
    fn clearances_use_the_pair_table() {
        let mut p = Project::blank();
        let pump = p.add(0, Kind::Equip { p: p2(5_000.0, 0.0), w: 1_000.0, d: 1_000.0, h: 7_000.0, rot: 0.5, et: crate::model::EquipType::Pump, name: "P".into() });
        let l2 = p.levels.len().min(1);
        let pipe = p.add(l2, Kind::Pipe { a: p2(0.0, 0.0), b: p2(10_000.0, 0.0), dia: 100.0, z: 2_500.0, sys: PipeSys::ColdWater });
        assert_eq!(clearance_of(&p, pipe, &[], &[], &[]), Some((0.0, format!("1층 장비 #{pump}"))));
        let mut base=Project::blank();
        base.levels[0].name="1F".into();
        base.levels[1].name="2F".into();
        base.levels[0].height=3900.0;
        base.levels[1].elev=3900.0;
        let pipe_at=|p:&mut Project,l,z|p.add(l,Kind::Pipe {a:p2(0.0,0.0),b:p2(10000.0,0.0),dia:100.0,z,sys:PipeSys::ColdWater});
        let mut a=base.clone();
        let col=a.add(0,Kind::Column{p:p2(3000.0,0.0),w:500.0,d:500.0,h:3900.0});
        let id=pipe_at(&mut a,1,150.0);
        let (gap,label)=clearance_of(&a,id,&[],&[],&[]).unwrap();
        assert!((gap-92.85).abs()<0.01 && label==format!("1F 기둥 #{col}"),"{gap} {label}");
        for (k,z,want) in [
            (Kind::Column{p:p2(3000.0,500.0),w:500.0,d:500.0,h:3900.0},3000.0,250.0),
            (Kind::Duct{a:p2(0.0,2000.0),b:p2(10000.0,2000.0),w:400.0,h:300.0,z:3000.0,sys:DuctSys::Supply},3000.0,1800.0),
            (Kind::Equip{p:p2(4000.0,0.0),w:1000.0,d:1000.0,h:300.0,rot:0.0,et:crate::model::EquipType::Fcu,name:"FCU".into()},3400.0,3400.0-crate::model::EquipType::Fcu.base()-300.0),
        ] {
            let mut q=base.clone();
            q.add(0,k);
            let id=pipe_at(&mut q,0,z);
            let gap=clearance_of(&q,id,&[],&[],&[]).unwrap().0;
            assert!((gap-(want-57.15)).abs()<0.01,"{gap} {want}");
        }
        // a 2F duct ending at a 2F air handler: not its partner; a brief box 300 mm above
        let mut q = Project::blank();
        q.add(1, Kind::Equip { p: p2(-1_000.0, 0.0), w: 2_000.0, d: 1_000.0, h: 3_000.0, rot: 0.0, et: crate::model::EquipType::Ahu, name: "AHU".into() });
        let duct = q.add(1, Kind::Duct { a: p2(0.0, 0.0), b: p2(6_000.0, 0.0), w: 400.0, h: 300.0, z: 2_000.0, sys: DuctSys::Supply });
        let elev = q.levels[1].elev;
        let bx = ([1_000.0f32, -200.0, elev + 2_450.0], [2_000.0f32, 200.0, elev + 2_600.0]);
        let mut rb = crate::brief::ResolvedBrief::default();
        rb.brief.ref_obstacles = vec![bx];
        let (gap, near) = clearance_of(&q, duct, &[bx], &obstacle_names(1, Some(&rb)), &[]).unwrap();
        assert_eq!(near, "브리프 장애물 1");
        assert!((gap - 300.0).abs() < 0.5, "{gap}");
    }

    /// fix-5a2 7: a diffuser of a reference IFC is two items (face and neck), so two
    /// boxes; a duct crossing both is one clash with that one element, and the boxes are
    /// named by the element. Two diffusers are still two clashes.
    #[test]
    fn f7_a_duct_through_the_face_and_neck_of_one_reference_diffuser_is_one_clash() {
        let dir = std::env::temp_dir().join(format!("pb-f7-dedupe-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut r = Project::blank();
        r.add(0, Kind::Terminal { p: p2(3_000.0, 3_000.0), size: 600.0, flow: 300.0, z: 2_700.0, sys: DuctSys::Supply });
        r.add(0, Kind::Terminal { p: p2(6_000.0, 3_000.0), size: 600.0, flow: 300.0, z: 2_700.0, sys: DuctSys::Supply });
        std::fs::write(dir.join("t.ifc"), crate::openbim::export_ifc4(&r, "t")).unwrap();
        let mut rb = crate::brief::parse_brief_bytes(br#"{"ref_ifc_path":"t.ifc"}"#).unwrap();
        crate::brief::finish_references(&mut rb, Some(&dir), None).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        let boxes = rb.brief.ref_obstacles.clone();
        assert_eq!((boxes.len(), rb.ifc_boxes), (4, 4), "{boxes:?}");
        // the two boxes of the first diffuser, lower then upper
        let mut first: Vec<_> = boxes.iter().filter(|b| b.0[0] < 4_000.0).copied().collect();
        first.sort_by(|a, b| a.0[2].total_cmp(&b.0[2]));
        assert_eq!(first.len(), 2);
        let seam = first[0].1[2];
        assert!((seam - first[1].0[2]).abs() < 0.5, "{first:?}");
        let names = |q: &Project| -> Vec<String> {
            let card = evaluate_gates(&GateInput { proj: q, cfg: &BimCheckConfig::default(), obstacles: &boxes, table: None, levels: None, brief: Some(&rb), issues: &[] });
            card.defects.iter().filter(|d| d.code == "REF_CLASH" && d.severity == DefectSeverity::Critical).map(|d| d.message.clone()).collect()
        };
        // through both boxes of the first diffuser only
        let mut q = Project::blank();
        q.add(0, Kind::Duct { a: p2(1_000.0, 3_000.0), b: p2(4_500.0, 3_000.0), w: 200.0, h: 100.0, z: seam, sys: DuctSys::Supply });
        let one = names(&q);
        assert_eq!(one.len(), 1, "{one:?}");
        // on to the second diffuser: another element, another clash, another name
        let mut q = Project::blank();
        q.add(0, Kind::Duct { a: p2(1_000.0, 3_000.0), b: p2(8_000.0, 3_000.0), w: 200.0, h: 100.0, z: seam, sys: DuctSys::Supply });
        let two = names(&q);
        assert_eq!(two.len(), 2, "{two:?}");
        assert_ne!(two[0], two[1], "{two:?}");
        assert!(two.iter().any(|m| m.contains("참조 IFC 장애물 1")) && two.iter().any(|m| m.contains("참조 IFC 장애물 2")), "{two:?}");
        // 5A-3 (review, later 6): the measured value names the same obstacle as the
        // message; the second diffuser's boxes are 2 and 3 (0-based), its element is 2
        let card = evaluate_gates(&GateInput { proj: &q, cfg: &BimCheckConfig::default(), obstacles: &boxes, table: None, levels: None, brief: Some(&rb), issues: &[] });
        let mut seen = vec![];
        for d in card.defects.iter().filter(|d| d.code == "REF_CLASH" && d.severity == DefectSeverity::Critical) {
            let name = d.message.rsplit(": ").next().unwrap();
            assert!(d.measured.starts_with(&format!("{name}, ")) && d.measured.ends_with(" mm"), "{} / {}", d.message, d.measured);
            seen.push(name.to_string());
        }
        seen.sort();
        assert_eq!(seen, ["참조 IFC 장애물 1", "참조 IFC 장애물 2"]);
        // a diffuser of the model at the second reference diffuser: the fixture branch
        let mut q2 = Project::blank();
        q2.add(0, Kind::Terminal { p: p2(6_000.0, 3_000.0), size: 600.0, flow: 300.0, z: seam, sys: DuctSys::Supply });
        let card = evaluate_gates(&GateInput { proj: &q2, cfg: &BimCheckConfig::default(), obstacles: &boxes, table: None, levels: None, brief: Some(&rb), issues: &[] });
        let hits: Vec<(String, String)> = card.defects.iter().filter(|d| d.code == "REF_CLASH" && d.severity == DefectSeverity::Critical).map(|d| (d.message.rsplit(": ").next().unwrap().to_string(), d.measured.clone())).collect();
        assert_eq!(hits, [("참조 IFC 장애물 2".to_string(), "참조 IFC 장애물 2".to_string())]);
        // the run record keeps whose box is whose
        let t = crate::runtable::RunTable::single(&q, &rb, &crate::autobim::run_storeys(&q, 0, 1, false), &[]);
        let mut by_name = t.obstacle_names(4);
        by_name.dedup();
        assert_eq!(by_name, ["참조 IFC 장애물 1", "참조 IFC 장애물 2"]);
    }

    /// 2c 1.3: record boxes are named by where they came from, 1-based.
    #[test]
    fn record_boxes_are_named_by_source() {
        let mut rb = crate::brief::ResolvedBrief::default();
        let bx = ([0.0f32, 0.0, 0.0], [1.0f32, 1.0, 1.0]);
        rb.brief.ref_obstacles = vec![bx; 3];
        rb.ifc_boxes = 1;
        rb.brief.external_obstacles = vec![crate::autobim::ExternalObstacle { level: 0, cx: 0.0, cy: 0.0, hw: 1.0, hd: 1.0 }];
        assert_eq!(obstacle_names(5, Some(&rb)), ["브리프 장애물 1", "브리프 장애물 2", "참조 IFC 장애물 1", "브리프 평면 장애물 1", "이전 실행 장애물 1"]);
        assert_eq!(obstacle_names(1, None), ["참조 장애물 1"]);
    }
    use crate::model::{p2, DuctSys, PipeSys, WallType};

    /// Every item at ratio 1 with the given codes left out (not applicable).
    fn full_marks(left_out: &[&str]) -> Vec<CheckScore> {
        CHECKS
            .iter()
            .map(|(code, title, gate, weight, basis)| {
                let na = left_out.contains(code);
                CheckScore {
                    code: code.to_string(),
                    title: title.to_string(),
                    gate: *gate,
                    weight: *weight,
                    basis: if na { CheckBasis::NotApplicable } else { *basis },
                    ratio: if na { 0.0 } else { 1.0 },
                    score: if na { 0.0 } else { *weight },
                    reason: String::new(),
                }
            })
            .collect()
    }

    fn duct(p: &mut Project, level: usize, a: (f32, f32), b: (f32, f32), z: f32) -> u64 {
        p.add(level, Kind::Duct { a: p2(a.0, a.1), b: p2(b.0, b.1), w: 400.0, h: 300.0, z, sys: DuctSys::Supply })
    }

    #[test]
    fn nearby_terminals_keep_the_warning_without_deleting_a_demand() {
        let supply = "TERMINAL pos=(0,0,2700) sys=sa flow=600";
        let ret = "TERMINAL pos=(0,0,2700) sys=ra flow=400";
        for (first, second, warn) in [
            (supply, ret, true), (ret, supply, true), (supply, supply, true),
            (supply, "TERMINAL pos=(49,0,2700) sys=sa flow=400", true),
            (supply, "TERMINAL pos=(50,0,2700) sys=ra flow=400", true),
            (supply, "TERMINAL pos=(51,0,2700) sys=ra flow=400", false),
        ] {
            let result = crate::planscript::preview_script(&Project::blank(), 0, &format!("{first}\n{second}"));
            assert_eq!((result.ok_count, result.err_count), (2, 0));
            let p = result.proj;
            let card = evaluate_bim_gates(&p, &BimCheckConfig::default());
            let hits: Vec<_> = card.defects.iter().filter(|d| d.code == "ARCH_DUPLICATE").collect();
            assert_eq!(hits.len(), usize::from(warn));
            if warn {
                assert_eq!(hits[0].severity, DefectSeverity::Warning);
                assert!(hits[0].suggested_planscript.is_none());
            }
            assert!(!card.repair_planscript_hints.iter().any(|s| s.contains("DELETE")));
            if first == ret || second == ret {
                for (sys, q) in [(DuctSys::Supply, 600.), (DuctSys::Return, 400.)] {
                    assert!(p.elements.iter().any(|e| matches!(e.kind,
                        Kind::Terminal { sys: s, flow, .. } if s == sys && flow == q)));
                }
            }
        }
        // Other point kinds retain their existing repair policy.
        let mut p = Project::blank();
        let head = |p: &mut Project| p.add(0, Kind::Sprinkler { p: p2(0., 0.), z: 2700. });
        let (a, b) = (head(&mut p), head(&mut p));
        assert_eq!(duplicate_repair(&p, a, b), Some(format!("DELETE id={b}")));
    }

    /// scoring-2, -6: duplicates are pieces that really overlap on one line, and
    /// rooms, doors and windows copied in place.
    #[test]
    fn duplicates_overlap_on_one_line_or_sit_in_place() {
        let ids = |p: &Project| {
            let wall_of = p.elements.iter().filter_map(|e| if let Kind::Wall { a, b, t, .. } = &e.kind { Some((e.id, (e.level, *a, *b, *t))) } else { None }).collect();
            duplicates(p, &wall_of).into_iter().map(|d| (d.0, d.1)).collect::<Vec<_>>()
        };
        // joined 50 mm tray pieces (the 60x30 m case): no duplicate
        let mut p = Project::blank();
        let tray = |p: &mut Project, a: f32, b: f32| p.add(0, Kind::Tray { a: p2(a, 10_100.0), b: p2(b, 10_100.0), w: 300.0, h: 100.0, z: 3000.0, sys: crate::model::TraySys::Power });
        tray(&mut p, 23_250.0, 23_200.0);
        tray(&mut p, 23_200.0, 23_150.0);
        tray(&mut p, 23_150.0, 20_000.0);
        assert!(ids(&p).is_empty(), "{:?}", ids(&p));
        // a piece lying over half of a shorter one is; a little overlap is not
        let mut p = Project::blank();
        let a = duct(&mut p, 0, (0.0, 0.0), (10_000.0, 0.0), 2800.0);
        let b = duct(&mut p, 0, (9_000.0, 20.0), (13_000.0, 20.0), 2800.0);
        assert!(ids(&p).is_empty(), "1000 of 4000 mm");
        let c = duct(&mut p, 0, (12_000.0, 0.0), (5_000.0, 0.0), 2800.0);
        // each duplicate once, against the first piece it lies on
        assert_eq!(ids(&p), vec![(a, c)]);
        let _ = b;
        // other system, other height range or 60 mm aside: not a duplicate
        let mut p = Project::blank();
        duct(&mut p, 0, (0.0, 0.0), (10_000.0, 0.0), 2800.0);
        p.add(0, Kind::Duct { a: p2(0.0, 0.0), b: p2(10_000.0, 0.0), w: 400.0, h: 300.0, z: 2800.0, sys: DuctSys::Return });
        duct(&mut p, 0, (0.0, 0.0), (10_000.0, 0.0), 2400.0);
        duct(&mut p, 0, (0.0, 60.0), (10_000.0, 60.0), 2800.0);
        duct(&mut p, 1, (0.0, 0.0), (10_000.0, 0.0), 2800.0);
        assert!(ids(&p).is_empty(), "{:?}", ids(&p));
        // slanted copies, also across the direction wrap
        for ang in [0.3f32, -0.18, -0.1801, 1.5707] {
            let mut p = Project::blank();
            let (c, s) = (ang.cos(), ang.sin());
            let a = duct(&mut p, 0, (0.0, 0.0), (8000.0 * c, 8000.0 * s), 2800.0);
            let b = duct(&mut p, 0, (8000.0 * c - 10.0 * s, 8000.0 * s + 10.0 * c), (-10.0 * s, 10.0 * c), 2800.0);
            assert_eq!(ids(&p), vec![(a, b)], "angle {ang}");
        }
        // pipes: same system on one line
        let mut p = Project::blank();
        let a = p.add(0, Kind::Pipe { a: p2(0.0, 0.0), b: p2(0.0, 5000.0), dia: 100.0, z: 3000.0, sys: PipeSys::Fire });
        let b = p.add(0, Kind::Pipe { a: p2(0.0, 1000.0), b: p2(0.0, 4000.0), dia: 100.0, z: 3000.0, sys: PipeSys::Fire });
        assert_eq!(ids(&p), vec![(a, b)]);
        // doors and windows on one wall within 50 mm, rooms with both corners within 50 mm
        let mut p = Project::blank();
        let w = p.add(0, Kind::Wall { a: p2(0.0, 0.0), b: p2(10_000.0, 0.0), t: 200.0, h: 4000.0, wt: WallType::Int200 });
        let w2 = p.add(0, Kind::Wall { a: p2(0.0, 5000.0), b: p2(10_000.0, 5000.0), t: 200.0, h: 4000.0, wt: WallType::Int200 });
        let d1 = p.add(0, Kind::Door { host: w, d: 2000.0, w: 900.0, h: 2100.0, flip: false });
        let d2 = p.add(0, Kind::Door { host: w, d: 2040.0, w: 900.0, h: 2100.0, flip: false });
        p.add(0, Kind::Door { host: w, d: 2100.0, w: 900.0, h: 2100.0, flip: false });
        p.add(0, Kind::Door { host: w2, d: 2000.0, w: 900.0, h: 2100.0, flip: false });
        p.add(0, Kind::Window { host: w, d: 2000.0, w: 900.0, h: 1200.0, sill: 900.0 });
        let n1 = p.add(0, Kind::Window { host: w, d: 6000.0, w: 1500.0, h: 1200.0, sill: 900.0 });
        let n2 = p.add(0, Kind::Window { host: w, d: 6000.0, w: 1500.0, h: 1200.0, sill: 900.0 });
        let r1 = p.add(0, Kind::Room { a: p2(0.0, 0.0), b: p2(5000.0, 5000.0), name: "사무실".into(), num: "101".into() });
        let r2 = p.add(0, Kind::Room { a: p2(5030.0, 4980.0), b: p2(20.0, 30.0), name: "사무실".into(), num: "102".into() });
        p.add(0, Kind::Room { a: p2(0.0, 0.0), b: p2(5000.0, 4900.0), name: "창고".into(), num: "103".into() });
        p.add(1, Kind::Room { a: p2(0.0, 0.0), b: p2(5000.0, 5000.0), name: "사무실".into(), num: "201".into() });
        let mut got = ids(&p);
        got.sort_unstable();
        assert_eq!(got, vec![(d1, d2), (n1, n2), (r1, r2)]);
        // and in the score
        let card = evaluate_bim_gates(&p, &BimCheckConfig::default());
        assert_eq!(card.defects.iter().filter(|d| d.code == "ARCH_DUPLICATE").count(), 3);
    }

    /// scoring-10: with no brief, rooms with no duct, diffuser or AHU on their storey
    /// ask for no air.
    #[test]
    fn supply_air_is_not_scored_without_air_systems() {
        let mut p = Project::blank();
        p.add(0, Kind::Room { a: p2(0.0, 0.0), b: p2(6000.0, 5000.0), name: "사무실 1".into(), num: "101".into() });
        p.add(0, Kind::Pipe { a: p2(0.0, 1000.0), b: p2(6000.0, 1000.0), dia: 50.0, z: 3200.0, sys: PipeSys::Fire });
        let card = evaluate_bim_gates(&p, &BimCheckConfig::default());
        let air = card.checks.iter().find(|c| c.code == "AIR_SUPPLY").unwrap();
        assert_eq!(air.basis, CheckBasis::NotEvaluated, "{}", air.reason);
        assert!(air.reason.contains("덕트, 디퓨저, AHU 없음"), "{}", air.reason);
        assert!(!card.defects.iter().any(|d| d.code == "AIR_SUPPLY_SHORT"));
        // a duct on the storey: scored as before
        duct(&mut p, 0, (0.0, 2000.0), (6000.0, 2000.0), 3000.0);
        let card = evaluate_bim_gates(&p, &BimCheckConfig::default());
        let air = card.checks.iter().find(|c| c.code == "AIR_SUPPLY").unwrap();
        assert!(air.basis.evaluated() && air.ratio < 1.0, "{}", air.reason);
        assert!(card.defects.iter().any(|d| d.code == "AIR_SUPPLY_SHORT"));
    }

    /// scoring-13, -14: unnumbered sleeve markers are sized too; no `-0.0`, no
    /// `-0.00점 (1.00)`, items by lost points, a budget 1 won over in won.
    #[test]
    fn small_scoring_items() {
        // empty model: 0.0, not -0.0
        let card = evaluate_bim_gates(&Project::blank(), &BimCheckConfig::default());
        assert!(card.total_score.is_sign_positive() && card.evaluated_weight.is_sign_positive() && card.model_basis_pct.is_sign_positive(), "{} {} {}", card.total_score, card.evaluated_weight, card.model_basis_pct);
        assert!(!scorecard_to_json(&card).contains("-0.0"));
        // lost points with enough decimals
        let c = |code: &str, w: f32, r: f32, basis: CheckBasis| CheckScore { code: code.into(), title: String::new(), gate: BimGateId::ArchSpace, weight: w, basis, ratio: r, score: w * r, reason: "x".into() };
        assert_eq!(loss_text(&c("COVERAGE", 6.0, 19145.0 / 19153.0, CheckBasis::Assumed)), ("0.0025".to_string(), "0.9996".to_string()));
        assert_eq!(loss_text(&c("TRAY", 4.0, 0.5, CheckBasis::Assumed)), ("2.00".to_string(), "0.50".to_string()));
        // below half: the larger loss first, with the points
        let (_, why) = verdict_for(&[c("TRAY", 4.0, 0.0, CheckBasis::Assumed), c("COVERAGE", 6.0, 0.19, CheckBasis::Assumed), c("ARCH_GEOM", 15.0, 1.0, CheckBasis::Model)], &[], None);
        assert_eq!(why[1], "COVERAGE -4.86점 (0.19): x", "{why:?}");
        assert_eq!(why[2], "TRAY -4.00점 (0.00): x", "{why:?}");
        // a budget 1 won over: +1원, not +0.00%
        let mut p = Project::blank();
        duct(&mut p, 0, (0.0, 0.0), (10_000.0, 0.0), 2800.0);
        let est = kestimate::compute_korean_estimate(&p, &kestimate::EstimateConfig::default()).summary.grand_total;
        let cfg = BimCheckConfig { target_budget_krw: Some(est - 1.0), ..BimCheckConfig::default() };
        let card = evaluate_bim_gates(&p, &cfg);
        let b = card.checks.iter().find(|c| c.code == "BUDGET").unwrap();
        assert!(b.reason.contains("(+1원,") && !b.reason.contains("0.00%"), "{}", b.reason);
        assert!(card.verdict_reasons.iter().all(|r| !r.contains("-0.00점") && !r.contains("(1.00)")), "{:?}", card.verdict_reasons);
        // an unnumbered marker too small for the duct is no sleeve; one big enough is
        for (text, ok) in [("BWO-D DN20", false), ("BWO-D 크기", false), ("BWO-D 1200x600", true)] {
            let mut p = Project::blank();
            p.add(0, Kind::Wall { a: p2(0.0, 0.0), b: p2(10_000.0, 0.0), t: 200.0, h: 4000.0, wt: WallType::Int200 });
            p.add(0, Kind::Duct { a: p2(5000.0, -2000.0), b: p2(5000.0, 2000.0), w: 1000.0, h: 400.0, z: 2800.0, sys: DuctSys::Supply });
            p.add(0, Kind::Text { p: p2(5000.0, 0.0), s: text.into(), size: 200.0 });
            let card = evaluate_bim_gates(&p, &BimCheckConfig::default());
            let bwo = card.checks.iter().find(|c| c.code == "BWO").unwrap();
            assert_eq!(bwo.ratio >= 1.0, ok, "{text}: {}", bwo.reason);
            assert_eq!(card.defects.iter().any(|d| d.code == "BWO_MISSING_SLEEVE"), !ok, "{text}");
        }
    }

    /// 5.2: a reference ceiling blocks only horizontal ducts and pipes; diffusers,
    /// heads and trays in it, and runs above or below it, pass.
    #[test]
    fn a_reference_ceiling_blocks_only_horizontal_runs() {
        let cov = [([0.0, 0.0, 2700.0], [6000.0, 6000.0, 2720.0])];
        let refs = |p: &Project| -> Vec<String> {
            eval_clash(p, &BimCheckConfig::default(), &[], &[], &cov, &[], &[], &[], &[], &|_, _| false).defects.iter().filter(|d| d.code == "REF_CLASH").map(|d| d.message.clone()).collect()
        };
        let mut p = Project::blank();
        p.add(0, Kind::Terminal { p: p2(3000.0, 3000.0), size: 600.0, flow: 300.0, z: 2710.0, sys: DuctSys::Supply });
        p.add(0, Kind::Sprinkler { p: p2(1000.0, 1000.0), z: 2710.0 });
        p.add(0, Kind::Tray { a: p2(0.0, 2000.0), b: p2(5000.0, 2000.0), w: 300.0, h: 100.0, z: 2710.0, sys: crate::model::TraySys::Power });
        duct(&mut p, 0, (0.0, 4000.0), (5000.0, 4000.0), 3000.0); // above
        duct(&mut p, 0, (0.0, 5000.0), (5000.0, 5000.0), 2400.0); // below
        assert_eq!(refs(&p), Vec::<String>::new());
        let d = duct(&mut p, 0, (0.0, 3000.0), (5000.0, 3000.0), 2700.0);
        p.add(0, Kind::Pipe { a: p2(1000.0, 0.0), b: p2(1000.0, 5000.0), dia: 100.0, z: 2710.0, sys: PipeSys::ColdWater });
        let got = refs(&p);
        assert_eq!(got.len(), 2, "{got:?}");
        assert!(got[0].contains(&format!("덕트 #{d}")) && got[0].contains("천장 #0") && got[1].contains("배관"), "{got:?}");
    }

    /// tests-8 (P07), 4C W6: the tray has no voltage drop of its own any more (was
    /// TRAY_VDROP_OVER "가정 전류/저항 기준" by 63 A and 1.15 ohm/km on 400 m of tray). The
    /// tray shows the KEC circuit that passes it with the largest total / limit, and that
    /// circuit is judged by KEC (KEC_PANEL_NG when over), never by the tray.
    #[test]
    fn tray_drop_is_the_kec_circuit_scored_by_kec() {
        let mut p = Project::blank();
        p.add(0, Kind::Panel { p: p2(0.0, 0.0), w: 600.0, d: 300.0, h: 1800.0, rot: 0.0, name: "EP".into() });
        let tray = p.add(0, Kind::Tray { a: p2(0.0, 0.0), b: p2(400_000.0, 0.0), w: 300.0, h: 100.0, z: 3650.0, sys: crate::model::TraySys::Power });
        let card = evaluate_bim_gates(&p, &BimCheckConfig::default());
        assert!(!card.defects.iter().any(|d| d.code == "TRAY_VDROP_OVER"));
        let rows = crate::mepeng::analyze_cable_trays(&p, &Default::default()).rows;
        assert_eq!(rows.iter().find(|r| r.id == tray).unwrap().drop_text(), crate::mepeng::TRAY_NO_CIRCUIT);
        // an AHU at the far end on a stub: its circuit passes the tray
        p.add(0, Kind::Tray { a: p2(400_000.0, 0.0), b: p2(400_000.0, 1_100.0), w: 150.0, h: 100.0, z: 3650.0, sys: crate::model::TraySys::Power });
        let ahu = p.add(0, Kind::Equip { p: p2(400_000.0, 1_500.0), w: 600.0, d: 600.0, h: 1600.0, rot: 0.0, et: crate::model::EquipType::Ahu, name: "AHU-1".into() });
        let i = p.index_of(ahu).unwrap();
        p.elements[i].note = "KW=15 V=380 PH=3 PF=0.85".into();
        let kec = crate::kecpanel::evaluate_kec_project(&p, None);
        let b = kec.panels.iter().flat_map(|s| s.branches.iter()).find(|b| b.tray_ids.contains(&tray)).expect("the AHU circuit passes the tray");
        let rows = crate::mepeng::analyze_cable_trays(&p, &Default::default()).rows;
        let w = rows.iter().find(|r| r.id == tray).unwrap().worst_circuit.clone().expect("a circuit passes");
        assert_eq!((w.total_drop_pct, w.limit_pct), (b.selection.voltage_drop_pct, b.selection.allowed_drop_pct), "{w:?}");
        assert!(w.name.starts_with("EP C") && w.name.contains(&b.circuit_name), "{}", w.name);
        let card = evaluate_bim_gates(&p, &BimCheckConfig::default());
        assert!(!card.defects.iter().any(|d| d.code == "TRAY_VDROP_OVER"));
        let kec_ng = card.defects.iter().any(|d| d.code == "KEC_PANEL_NG");
        assert_eq!(kec_ng, b.selection.voltage_drop_pct > b.selection.allowed_drop_pct, "{:?}", card.defects.iter().map(|d| (&d.code, &d.message)).collect::<Vec<_>>());
        // KEC sizes the cable to the limit (4.20 % / 5.50 % here), so the circuit is not NG;
        // the drop is large and still not the tray's
        assert!(!kec_ng && w.ratio() > 0.5, "{w:?}");
    }

    /// B9: weights 100 (model 57, assumed 43), gates 12, 12, 16, 16, 8, 14, 10, 12.
    #[test]
    fn gate_weights_sum_to_100() {
        let sum: f32 = BimGateId::ALL.iter().map(|g| g.weight()).sum();
        assert!((sum - 100.0).abs() < 1e-4, "expected 100.0, got {}", sum);
        let per: Vec<f32> = BimGateId::ALL.iter().map(|g| g.weight()).collect();
        assert_eq!(per, vec![12.0, 12.0, 16.0, 16.0, 8.0, 14.0, 10.0, 12.0]);
        let model: f32 = CHECKS.iter().filter(|c| c.4 == CheckBasis::Model).map(|c| c.3).sum();
        let assumed: f32 = CHECKS.iter().filter(|c| c.4 == CheckBasis::Assumed).map(|c| c.3).sum();
        assert_eq!((model, assumed), (57.0, 43.0));
    }

    /// Dispatch 1.1 hand calculations: quality and model basis share.
    #[test]
    fn quality_and_model_basis_hand_calcs() {
        let pct = |left_out: &[&str]| {
            let (q, _, _, m) = aggregate(&full_marks(left_out));
            (format!("{q:.1}"), format!("{m:.1}"))
        };
        assert_eq!(pct(&[]), ("100.0".into(), "57.0".into()));
        assert_eq!(pct(&["BUDGET"]), ("100.0".into(), "60.0".into()));
        assert_eq!(pct(&["TRAY"]), ("100.0".into(), "59.4".into()));
        assert_eq!(pct(&["BRIEF_MATCH", "BUDGET"]), ("100.0".into(), "57.3".into()));
        // not evaluated: 0 points, still in the denominator, not in the model share
        let mut c = full_marks(&[]);
        let i = c.iter().position(|c| c.code == "CLASH").unwrap();
        c[i].basis = CheckBasis::NotEvaluated;
        c[i].score = 0.0;
        let (q, ev, ap, m) = aggregate(&c);
        assert_eq!((q, ev, ap, format!("{m:.1}")), (84.0, 84.0, 100.0, "41.0".to_string()));
    }

    /// Verdict order: Fail, NotEvaluated, Incomplete, Conditional, Pass.
    #[test]
    fn verdict_order() {
        let all = full_marks(&[]);
        assert_eq!(verdict_for(&all, &[], Some(90.0)).0, Verdict::Conditional);
        let model_only: Vec<CheckScore> = full_marks(&[]).into_iter().map(|mut c| {
            if c.basis == CheckBasis::Assumed {
                c.basis = CheckBasis::NotApplicable;
                c.score = 0.0;
            }
            c
        }).collect();
        assert_eq!(verdict_for(&model_only, &[], Some(90.0)).0, Verdict::Pass);
        let mut inc = full_marks(&[]);
        inc[0].basis = CheckBasis::NotEvaluated;
        inc[0].score = 0.0;
        let (incomplete, reasons) = verdict_for(&inc, &[], Some(90.0));
        assert_eq!(incomplete, Verdict::Incomplete);
        assert!(!reasons.iter().any(|s| s.contains("판정은 조건부")), "{reasons:?}");
        assert_eq!(verdict_for(&all, &[], Some(100.5)).0, Verdict::Fail);
        // 1.3: with no brief there is no target to miss
        assert_eq!(verdict_for(&all, &[], None).0, Verdict::Conditional);
        let (_, why) = verdict_for(&all, &[], None);
        assert!(!why.iter().any(|w| w.contains("목표")), "{why:?}");
        let none: Vec<CheckScore> = full_marks(&[]).into_iter().map(|mut c| {
            c.basis = CheckBasis::NotEvaluated;
            c.score = 0.0;
            c
        }).collect();
        assert_eq!(verdict_for(&none, &[], Some(90.0)).0, Verdict::NotEvaluated);
        assert_eq!([Verdict::Pass, Verdict::Conditional, Verdict::Incomplete, Verdict::NotEvaluated, Verdict::Fail].map(|v| v.exit_code()), [0, 3, 3, 3, 2]);
    }

    #[test]
    fn empty_project_is_not_evaluated() {
        let proj = Project::blank();
        let card = evaluate_bim_gates(&proj, &BimCheckConfig::default());
        assert_eq!(card.gates.len(), 8);
        assert_eq!(card.checks.len(), 14);
        assert_eq!(card.total_score, 0.0);
        assert_eq!(card.grade, "-");
        assert_eq!(card.verdict, Verdict::NotEvaluated);
        assert_eq!(card.model_basis_pct, 0.0);
        assert!(!card.all_passed);
    }

    fn defective_project() -> Project {
        let mut proj = Project::blank();
        // Orphan door (no wall near it)
        proj.add(0, Kind::Door { host: 0, d: 0.0, w: 900.0, h: 2100.0, flip: false });
        // Overfilled cable tray (200x50 = 10000mm2 vs default 12000mm2 cable area -> 120%)
        proj.add(0, Kind::Tray { a: p2(0.0, 0.0), b: p2(4000.0, 0.0), w: 200.0, h: 50.0, z: 2500.0, sys: crate::model::TraySys::Power });
        // Wall crossed by pipe without BWO marker
        proj.add(0, Kind::Wall { a: p2(2000.0, -1000.0), b: p2(2000.0, 1000.0), t: 200.0, h: 3000.0, wt: WallType::Part100 });
        proj.add(0, Kind::Pipe { a: p2(0.0, 0.0), b: p2(4000.0, 0.0), dia: 100.0, z: 2500.0, sys: PipeSys::ColdWater });
        // Duct clashing with pipe
        proj.add(0, Kind::Duct { a: p2(1000.0, -500.0), b: p2(1000.0, 500.0), w: 300.0, h: 200.0, z: 2500.0, sys: DuctSys::Supply });
        proj
    }

    #[test]
    fn advertised_repairs_clear_the_named_problem() {
        let mut samples = vec![defective_project()];
        for text in [
            "DUCT a=(0,0) b=(4000,0) z=2800; DUCT a=(2000,-2000) b=(2000,2000) z=2900",
            "DUCT a=(0,0) b=(4000,0); COLUMN pos=(2000,0)",
            "EQUIP type=ahu pos=(0,0); DUCT from=(0,0) to=(5000,0) z=2800 w=300 h=200; TERMINAL pos=(5000,0) flow=1800 z=2800",
            "PIPE from=(0,0) to=(1000,0) dn=15 sys=hws note=\"Q=1000LPM\"",
            "WALL a=(0,0) b=(4000,0); WALL a=(0,0) b=(4000,0)",
            "DUCT a=(0,0) b=(4000,0); DUCT a=(0,0) b=(4000,0)",
        ] {
            let init = crate::planscript::preview_script(&Project::blank(),0,text);
            assert_eq!(init.err_count,0,"{text}");
            samples.push(init.proj);
        }
        let mut seen = std::collections::BTreeSet::new();
        for p in &samples {
            let cfg = BimCheckConfig::default();
            for d in evaluate_bim_gates(p,&cfg).defects {
                let Some(script) = d.suggested_planscript.as_deref() else { continue };
                let test = crate::planscript::preview_script(p,d.level,script);
                assert_eq!(test.err_count,0,"{} {script}",d.code);
                assert!(test.ok_count>0);
                let next = evaluate_bim_gates(&test.proj,&cfg);
                assert!(!next.defects.iter().any(|x|x.code==d.code && x.element_ids==d.element_ids),
                    "{} {:?} still present after {script}",d.code,d.element_ids);
                seen.insert(d.code);
            }
        }
        for code in ["CLASH_HARD_3D","BWO_MISSING_SLEEVE","DUCT_OVER_LIMIT","PIPE_HYDRONIC_OVER","TRAY_OVERFILL","ARCH_DUP_WALL"] {
            assert!(seen.contains(code),"{code}");
        }
    }

    #[test]
    fn defective_project_loses_points_and_reports_hints() {
        let proj = defective_project();
        let cfg = BimCheckConfig {
            target_budget_krw: Some(1.0), // Force budget exceeded
            ..BimCheckConfig::default()
        };
        let card = evaluate_bim_gates(&proj, &cfg);
        assert!(card.total_score < 90.0);
        assert_eq!(card.verdict, Verdict::Fail);
        assert!(!card.all_passed);
        assert!(!card.defects.is_empty());
        assert!(!card.repair_planscript_hints.is_empty());
        // The tray fill comes from an assumed cable area; the defect says so.
        let tray = card.defects.iter().find(|d| d.code == "TRAY_OVERFILL").expect("tray overfill");
        assert!(tray.measured.contains("가정 케이블 단면적"), "{}", tray.measured);
        // A configured budget is compared: any overrun is critical and the item says so.
        let b = card.check("BUDGET").unwrap();
        assert_eq!(b.basis, CheckBasis::Assumed);
        assert!(b.reason.contains("예산 1원"), "{}", b.reason);
        assert!(card.defects.iter().any(|d| d.code == "BUDGET_EXCEEDED" && d.severity == DefectSeverity::Critical));
    }

    /// Dispatch 1.2: an item has a defect exactly when its ratio is below 1.
    #[test]
    fn defects_and_ratios_agree() {
        let mut overlap = Project::blank();
        duct(&mut overlap, 0, (0.0, 0.0), (10_000.0, 0.0), 2800.0);
        duct(&mut overlap, 0, (0.0, 0.0), (10_000.0, 0.0), 2800.0);
        let mut clean = Project::blank();
        clean.add(0, Kind::Equip { p: p2(0.0, 0.0), w: 800.0, d: 600.0, h: 1000.0, rot: 0.0, et: crate::model::EquipType::Ahu, name: "AHU-1".into() });
        clean.add(0, Kind::Terminal { p: p2(3000.0, 0.0), size: 600.0, flow: 400.0, z: 2800.0, sys: DuctSys::Supply });
        duct(&mut clean, 0, (0.0, 0.0), (3000.0, 0.0), 2800.0);
        let cfg = BimCheckConfig { target_budget_krw: Some(1.0), ..BimCheckConfig::default() };
        for (name, p) in [("defective", defective_project()), ("overlap", overlap), ("clean", clean)] {
            let card = evaluate_bim_gates(&p, &cfg);
            for c in card.checks.iter().filter(|c| c.basis.evaluated()) {
                let has = card.defects.iter().any(|d| d.check == c.code);
                assert_eq!(has, c.ratio < 1.0, "{name} {}: ratio {} defects {has} ({})", c.code, c.ratio, c.reason);
            }
            for d in &card.defects {
                assert!(CHECKS.iter().any(|c| c.0 == d.check), "{name}: defect {} has no item ({:?})", d.code, d.check);
            }
        }
    }

    #[test]
    fn scorecard_json_roundtrip_contains_required_fields() {
        let proj = Project::blank();
        let card = evaluate_bim_gates(&proj, &BimCheckConfig::default());
        let json = scorecard_to_json(&card);
        let v: serde_json::Value = serde_json::from_str(&json).expect("valid json");
        assert!(v.get("total_score").is_some());
        assert!(v.get("grade").is_some());
        assert!(v.get("all_passed").is_some());
        assert!(v.get("verdict").is_some());
        assert!(v.get("model_basis_pct").is_some());
        assert_eq!(v["gates"].as_array().map(|a| a.len()), Some(8));
        assert_eq!(v["checks"].as_array().map(|a| a.len()), Some(14));
    }

    /// A scorecard saved before stage 2 B (7 gates, no items or verdict) still reads.
    #[test]
    fn old_seven_gate_scorecard_still_reads() {
        let old = r#"{"total_score":97.5,"grade":"A","all_passed":true,"gates":[{"gate":"ArchSpace","title":"t","weight":15.0,"score":15.0,"passed":true,"summary":"s","defects":[{"gate":"ArchSpace","code":"X","severity":"Warning","element_ids":[1],"level":0,"position_mm":null,"measured":"m","threshold":"t","message":"msg","suggested_planscript":null}]}],"defects":[],"repair_planscript_hints":[]}"#;
        let card: BimScorecard = serde_json::from_str(old).expect("old scorecard");
        assert_eq!(card.total_score, 97.5);
        assert!(card.checks.is_empty());
        assert_eq!(card.verdict, Verdict::NotEvaluated);
        assert_eq!(card.gates[0].defects[0].check, "");
    }

    #[test]
    fn digest_and_markdown_report_format_correctly() {
        let mut proj = Project::blank();
        proj.add(0, Kind::Wall { a: p2(0.0, 0.0), b: p2(0.0, 0.0), t: 200.0, h: 3000.0, wt: crate::model::WallType::Int200 });
        let card = evaluate_bim_gates(&proj, &BimCheckConfig::default());
        let digest = defect_digest_for_repair(&card, 1);
        assert!(digest.contains("suggested_planscript"));
        let md = format_verification_report_md("TestProject", &card);
        assert!(md.contains("TestProject"));
        // the verdict and both numbers come first, then the item table
        let first = md.find("판정").expect("verdict");
        let table = md.find("| 항목").expect("item table");
        assert!(first < table, "{md}");
        assert!(md.contains("품질 점수") && md.contains("모델 값으로 확인한 비율"), "{md}");
        assert!(md.contains(&card.grade_label()), "{md}");
        assert!(!md.contains("78.5") && !md.contains("7대 게이트"), "{md}");
    }

    #[test]
    fn ref_obstacles_trigger_ref_clash_and_penalty() {
        let mut proj = Project::blank();
        duct(&mut proj, 0, (0.0, 0.0), (4000.0, 0.0), 2800.0);
        let ref_obs = [([1500.0, -300.0, 2600.0], [2500.0, 300.0, 3000.0])];
        let card = evaluate_bim_gates_with_obstacles(&proj, &BimCheckConfig::default(), &ref_obs);
        assert!(card.defects.iter().any(|d| d.code == "REF_CLASH"));
        assert!(!card.all_passed);
        assert!(card.check("CLASH").unwrap().ratio < 1.0);
    }

    /// B9: boxes are in absolute height; a level-2 duct (elev 4000, z 2800 = 6800 mm)
    /// hits a 6600~7000 box, the same duct on level 1 does not.
    /// tests-2..7 (gate 3 vertical checks), by hand:
    /// - a diffuser at 2700 under a supply duct z 3200 h 300: its drop runs 3050 down to
    ///   2700 at (2000, 1000); a DN100 pipe at z 2900 (2850..2950) across that spot blocks
    ///   it (1 VERTICAL_LINK_BLOCKED, critical). The same pipe at z 2500 is under the drop.
    /// - a DN100 pipe at z 2980 on a 3000 mm storey has its top at 3030: 1 RUN_OVER_STOREY;
    ///   at z 2940 its top is 2990, none.
    /// - a duct riser at (8000, 1000) on both levels and a pipe on level 1 through that
    ///   spot: 1 RISER_BLOCKED.
    #[test]
    fn gate_three_vertical_checks_by_hand() {
        let count = |script: &str, code: &str| {
            let mut base = Project::blank();
            base.levels.truncate(2);
            base.levels[0].height = 3000.0;
            let prev = crate::planscript::preview_script(&base, 0, script);
            assert_eq!(prev.err_count, 0, "{:?}", prev.outcomes);
            let card = evaluate_bim_gates(&prev.proj, &BimCheckConfig::default());
            let hits: Vec<_> = card.defects.iter().filter(|d| d.code == code).collect();
            assert!(hits.iter().all(|d| d.severity == DefectSeverity::Critical), "{hits:?}");
            hits.len()
        };
        let drop = "TERMINAL pos=(2000,1000) z=2700 flow=300
DUCT a=(0,1000) b=(4000,1000) w=400 h=300 z=3200 sys=supply
";
        assert_eq!(count(&format!("{drop}PIPE a=(2000,0) b=(2000,2000) dn=100 z=2900 sys=cold"), "VERTICAL_LINK_BLOCKED"), 1);
        assert_eq!(count(&format!("{drop}PIPE a=(2000,0) b=(2000,2000) dn=100 z=2500 sys=cold"), "VERTICAL_LINK_BLOCKED"), 0);
        assert_eq!(count("PIPE a=(0,0) b=(3000,0) dn=100 z=2980 sys=cold", "RUN_OVER_STOREY"), 1);
        assert_eq!(count("PIPE a=(0,0) b=(3000,0) dn=100 z=2940 sys=cold", "RUN_OVER_STOREY"), 0);
        let riser = "RISER at=(8000,1000) to=1 kind=duct
";
        assert_eq!(count(&format!("{riser}PIPE a=(8100,0) b=(8100,3000) dn=50 z=1500 sys=cold"), "RISER_BLOCKED"), 1);
        assert_eq!(count(&format!("{riser}PIPE a=(9500,0) b=(9500,3000) dn=50 z=1500 sys=cold"), "RISER_BLOCKED"), 0);
    }

    #[test]
    fn ref_clash_uses_the_level_elevation() {
        let ref_obs = [([1500.0, -300.0, 6600.0], [2500.0, 300.0, 7000.0])];
        let mut up = Project::blank();
        duct(&mut up, 1, (0.0, 0.0), (4000.0, 0.0), 2800.0);
        let card = evaluate_bim_gates_with_obstacles(&up, &BimCheckConfig::default(), &ref_obs);
        assert!(card.defects.iter().any(|d| d.code == "REF_CLASH"), "{:?}", card.defects);
        let mut down = Project::blank();
        duct(&mut down, 0, (0.0, 0.0), (4000.0, 0.0), 2800.0);
        let card = evaluate_bim_gates_with_obstacles(&down, &BimCheckConfig::default(), &ref_obs);
        assert!(!card.defects.iter().any(|d| d.code == "REF_CLASH"), "{:?}", card.defects);
    }

    /// B9: two 10 m ducts on top of each other score CLASH 8.0 / 16.
    #[test]
    fn fully_overlapping_ducts_score_half_the_clash_item() {
        let mut p = Project::blank();
        duct(&mut p, 0, (0.0, 0.0), (10_000.0, 0.0), 2800.0);
        duct(&mut p, 0, (0.0, 0.0), (10_000.0, 0.0), 2800.0);
        let card = evaluate_bim_gates(&p, &BimCheckConfig::default());
        let c = card.check("CLASH").unwrap();
        assert_eq!(format!("{:.1}/{:.0}", c.score, c.weight), "8.0/16", "{}", c.reason);
    }

    /// B9: a room 4.2 m square with one head in the middle is covered pi/4 = 0.785.
    #[test]
    fn coverage_of_a_room_with_one_central_head() {
        let (hit, all) = coverage_cells(0.0, 0.0, 4200.0, 4200.0, &[p2(2100.0, 2100.0)]);
        let r = hit as f32 / all as f32;
        assert!((r - 0.785).abs() <= 0.03, "{hit}/{all} = {r}");
        let mut p = Project::blank();
        p.add(0, Kind::Room { a: p2(0.0, 0.0), b: p2(4200.0, 4200.0), name: "R".into(), num: "1".into() });
        p.add(0, Kind::Sprinkler { p: p2(2100.0, 2100.0), z: 2700.0 });
        let card = evaluate_bim_gates(&p, &BimCheckConfig::default());
        let c = card.check("COVERAGE").unwrap();
        assert!((c.ratio - 0.785).abs() <= 0.03, "{}", c.reason);
    }

    /// B9: every element including the fire system and the room must now return.
    #[test]
    fn ifc_roundtrip_of_five_elements_is_complete() {
        let mut p = Project::blank();
        let w = p.add(0, Kind::Wall { a: p2(0.0, 0.0), b: p2(6000.0, 0.0), t: 200.0, h: 3000.0, wt: WallType::Int200 });
        let _ = w;
        p.add(0, Kind::Door { host: 1, d: 2000.0, w: 900.0, h: 2100.0, flip: false });
        p.add(0, Kind::Pipe { a: p2(0.0, 2000.0), b: p2(4000.0, 2000.0), dia: 50.0, z: 2600.0, sys: PipeSys::ColdWater });
        p.add(0, Kind::Pipe { a: p2(0.0, 3000.0), b: p2(4000.0, 3000.0), dia: 65.0, z: 2600.0, sys: PipeSys::Fire });
        p.add(0, Kind::Room { a: p2(0.0, 0.0), b: p2(6000.0, 4000.0), name: "R".into(), num: "1".into() });
        let card = evaluate_bim_gates(&p, &BimCheckConfig::default());
        let c = card.check("IFC_RT").unwrap();
        assert_eq!(format!("{:.1}/{:.0}", c.score, c.weight), "5.0/5", "{}", c.reason);
        assert!(c.reason.contains("5 / 5"));
    }

    /// tests-11 (301): a door and a window on a wall along y keep their place through
    /// IFC4 (the old export put them at [d, 0] along x).
    #[test]
    fn openings_on_a_wall_along_y_survive_ifc() {
        let mut p = Project::blank();
        let w = p.add(0, Kind::Wall { a: p2(5000.0, 1000.0), b: p2(5000.0, 6000.0), t: 200.0, h: 3000.0, wt: WallType::Int200 });
        p.add(0, Kind::Door { host: w, d: 1000.0, w: 900.0, h: 2100.0, flip: false });
        p.add(0, Kind::Window { host: w, d: 3000.0, w: 1200.0, h: 1200.0, sill: 900.0 });
        let rt = openbim::roundtrip_compare(&p).unwrap();
        assert_eq!((rt.matched, rt.compared), (3, 3), "{}", rt.why_summary());
        let back = openbim::import_ifc(&openbim::export_ifc4(&p, "t")).unwrap();
        let (host, d) = back.elements.iter().find_map(|e| match e.kind { Kind::Door { host, d, .. } => Some((host, d)), _ => None }).unwrap();
        let (at, dir, _, _) = back.host_frame(host, d).unwrap();
        assert!(at.dist(p2(5000.0, 2000.0)) < 1.0 && (dir.y - 1.0).abs() < 1e-4 && dir.x.abs() < 1e-4, "{at:?} {dir:?}");
    }

    #[test]
    fn overlapping_budget_scopes_restart_from_the_full_model() {
        let mut p = Project::blank();
        p.push_level_at("3F".into(), 8000., 4000.);
        for level in [2, 0, 1] {
            p.add(level, Kind::Tray { a: p2(0., 0.), b: p2(1000. * (1 + level) as f32, 0.), w: 200., h: 100., z: 3000., sys: crate::model::TraySys::Power });
        }
        let cfg = kestimate::EstimateConfig::default();
        for _ in 0..2 {
            let shares: Vec<_> = [vec![2, 0], vec![0, 1, 2], vec![1], vec![1, 2], vec![0, 2]].into_iter()
                .enumerate().map(|(i, levels)| {
                    let mut part = p.clone();
                    part.elements.retain(|e| levels.contains(&e.level));
                    let amount = Some(kestimate::estimate_with_risers(&part, &cfg, &p).summary.grand_total);
                    BudgetShare { levels, amount, from: i.to_string() }
                }).collect();
            let combined = eval_budgets(&p, &p.run_table, Some(&shares), None, &Default::default(), None);
            assert!(combined.defects.is_empty(), "{}", combined.reason);
            for share in &shares {
                let cost = share.amount.unwrap();
                assert!(combined.reason.contains(&format!("공사비 {cost:.0}원 / 예산 {cost:.0}원")), "{}", combined.reason);
            }
            p.elements.reverse();
        }
    }

    #[test]
    fn budget_shares_keep_their_links_and_reprice_edits() {
        use crate::model::PipeSys;
        let mut p = Project::blank();
        let mut heads = Vec::new();
        for l in 0..2 {
            p.add(l, Kind::Pipe { a: p2(0., 0.), b: p2(4000., 0.), dia: 50., z: 3600., sys: PipeSys::Fire });
            heads.push(p.add(l, Kind::Sprinkler { p: p2(2000., 0.), z: 2700. + l as f32 * 400. }));
            let stub = p.add(l, Kind::Pipe { a: p2(0., 500.), b: p2(200., 500.), dia: 80., z: 2800., sys: PipeSys::HwSupply });
            p.get_mut(stub).unwrap().note = "RISER 1F->2F HW-S OUT=200,500 END=B".into();
        }
        let bill = |p: &Project| {
            let cfg = kestimate::EstimateConfig::default();
            let vertical = crate::mepnet::vertical_links(p);
            assert_eq!(vertical.len(), 2);
            assert_eq!(crate::mepnet::riser_links(p).len(), 1);
            let mut amounts = Vec::new();
            let mut shares = Vec::new();
            for l in [1, 0] {
                let mut floor = p.clone();
                floor.elements.retain(|e| e.level == l);
                let independent = kestimate::estimate_with_risers(&floor, &cfg, p);
                let total = independent.summary.grand_total;
                amounts.push(total);
                shares.push(BudgetShare { levels: vec![l], amount: Some(total), from: l.to_string() });
            }
            let whole = kestimate::compute_korean_estimate(p, &cfg).summary.grand_total;
            for source in [Some(vertical.as_slice()), None] {
                let item = eval_budgets(p, &p.run_table, Some(&shares), None, &Default::default(), source);
                for amount in &amounts {
                    assert!(item.reason.contains(&format!("공사비 {amount:.0}원 / 예산 {amount:.0}원")), "{}", item.reason);
                }
                assert_eq!(item.reason.matches(&format!("건물 전체 공사비 {whole:.0}원")).count(), 2);
                assert!(item.defects.is_empty());
                assert!(matches!(item.outcome, Outcome::Ratio(x) if x == 1.));
            }
            amounts
        };
        let original = bill(&p);
        let Kind::Sprinkler { z, .. } = &mut p.get_mut(heads[1]).unwrap().kind else { unreachable!() };
        *z -= 300.;
        let edited = bill(&p);
        assert!(edited[0] > original[0]);
        assert_eq!(edited[1], original[1]);
        p.elements.reverse();
        assert_eq!(bill(&p), edited);
    }

    /// Dispatch 1.1: budget 192,823,861 against 180,000,000 is +7.12%, ratio 0.288, 1.44
    /// points; 1,100 CMH where 1,608.1 is needed is 0.684, 5.47 points.
    #[test]
    fn budget_and_air_supply_hand_calcs() {
        let (r, d) = budget_ratio(192_823_861.0, 180_000_000.0, 10.0);
        assert_eq!((format!("{d:.2}"), format!("{r:.3}"), format!("{:.2}", 5.0 * r)), ("7.12".into(), "0.288".into(), "1.44".into()));
        assert_eq!(budget_ratio(170_000_000.0, 180_000_000.0, 10.0).0, 1.0);
        assert_eq!(budget_ratio(200_000_000.0, 180_000_000.0, 10.0).0, 0.0);
        let a = air_supply_ratio(&[(1100.0, 1608.1)]);
        assert_eq!((format!("{a:.3}"), format!("{:.2}", 8.0 * a)), ("0.684".into(), "5.47".into()));
    }

    /// code-2: a turned AHU (rot in radians). 2600 x 1200 at (10000, 10000) turned 90
    /// degrees spans x 9400..10600, y 8700..11300. A reference box at x 10700..11500 is
    /// clear of it (it was a clash read unturned, x to 11300); one at y 11000..11500 hits
    /// it. At 30 degrees the corner (10000 + 1300 cos 30 - 600 sin 30, ..) = (10826, 11170)
    /// reaches into a box at x 10700..10900, y 11000..11300.
    #[test]
    fn turned_fixtures_clash_with_their_real_outline() {
        let clash = |rot: f32, ob: ([f32; 3], [f32; 3])| {
            let mut p = Project::blank();
            p.add(0, Kind::Equip { p: p2(10000.0, 10000.0), w: 2600.0, d: 1200.0, h: 1600.0, rot, et: crate::model::EquipType::Ahu, name: "AHU-1".into() });
            let card = evaluate_bim_gates_with_obstacles(&p, &BimCheckConfig::default(), &[ob]);
            card.defects.iter().filter(|d| d.code == "REF_CLASH").count()
        };
        let q = std::f32::consts::FRAC_PI_2;
        assert_eq!(clash(q, ([10700.0, 9000.0, 0.0], [11500.0, 11000.0, 1000.0])), 0);
        assert_eq!(clash(0.0, ([10700.0, 9000.0, 0.0], [11500.0, 11000.0, 1000.0])), 1);
        assert_eq!(clash(q, ([9500.0, 11000.0, 0.0], [10500.0, 11500.0, 1000.0])), 1);
        assert_eq!(clash(0.0, ([9500.0, 11000.0, 0.0], [10500.0, 11500.0, 1000.0])), 0);
        let s30 = std::f32::consts::FRAC_PI_6;
        assert_eq!(clash(s30, ([10700.0, 11000.0, 0.0], [10900.0, 11300.0, 1000.0])), 1);
        assert_eq!(clash(0.0, ([10700.0, 11000.0, 0.0], [10900.0, 11300.0, 1000.0])), 0);
        // the chilled-water tag check uses the same outline: a pipe ending at
        // (10000, 11250) is in the turned AHU, one ending at (11400, 10000) 800 mm off it
        for (end, n) in [(p2(10000.0, 11250.0), 1), (p2(11400.0, 10000.0), 0)] {
            let mut p = Project::blank();
            let ahu = p.add(0, Kind::Equip { p: p2(10000.0, 10000.0), w: 2600.0, d: 1200.0, h: 1600.0, rot: q, et: crate::model::EquipType::Ahu, name: "AHU-1".into() });
            p.get_mut(ahu).unwrap().note = "CHW=100LPM".into();
            let pipe = p.add(0, Kind::Pipe { a: end, b: p2(end.x, end.y + 5000.0), dia: 65.0, z: 2800.0, sys: PipeSys::HwSupply });
            p.get_mut(pipe).unwrap().note = "AUTOROUTE Q=50LPM".into();
            assert_eq!(crate::mepeng::chw_mismatches(&p).len(), n, "{end:?}");
        }
    }

    /// Dispatch 2.5: gate 2 of the three built-in examples, pinned. HEAD had only open
    /// ends and isolated runs (school 8 open ends, office 4 + 2 isolated, office-plan.dxf
    /// 1 + 1). Added since, each checked against the model:
    /// - school L2: 40 supply and 10 return diffusers have ducts but no AHU or duct riser
    ///   on L2 (the AHU is on L1 and nothing goes up), so nothing feeds them.
    /// - school trays #274/#275 and #602/#603: the tray ends at y 6400, 250 mm from the
    ///   panel's face (y 6150), and 1800 mm above its top; it touches no panel.
    /// - school #257/#585: the fire mains have no other run on them, only heads; HEAD
    ///   joined one end to a run of another system lying within 150 mm.
    /// - office #58 and office-plan.dxf #86: trays touching nothing (HEAD: isolated too).
    /// - office-plan.dxf 6 diffusers: branches #81 to #83 cross the mains at y 7000 in
    ///   mid-span with no end on them (no tee), so they are not joined; #80 is joined
    ///   by the main's end within 150 mm, and #84 ends on the main.
    /// - MEP_NO_SOURCE: chilled-water runs with no riser, pump or chiller on the level.
    #[test]
    fn built_in_examples_gate_two_is_pinned() {
        let dxf = crate::examples::drawing("office-plan.dxf").expect("office-plan.dxf");
        let cases: [(&str, Project, f32, &[(&str, DefectSeverity, usize)]); 3] = [
            (
                "school",
                crate::sample::sample_project(),
                0.736,
                &[
                    ("MEP_UNSERVED", DefectSeverity::Critical, 40),
                    ("MEP_UNSERVED", DefectSeverity::Critical, 10),
                    ("TRAY_NO_PANEL", DefectSeverity::Critical, 2),
                    ("TRAY_NO_PANEL", DefectSeverity::Critical, 2),
                    ("MEP_ISOLATED_RUN", DefectSeverity::Warning, 1),
                    ("MEP_ISOLATED_RUN", DefectSeverity::Warning, 1),
                    ("MEP_NO_SOURCE", DefectSeverity::Info, 0),
                    ("MEP_NO_SOURCE", DefectSeverity::Info, 0),
                    ("MEP_OPEN_END", DefectSeverity::Info, 1),
                    ("MEP_OPEN_END", DefectSeverity::Info, 1),
                    ("MEP_OPEN_END", DefectSeverity::Info, 1),
                    ("MEP_OPEN_END", DefectSeverity::Info, 1),
                    ("MEP_OPEN_END", DefectSeverity::Info, 1),
                    ("MEP_OPEN_END", DefectSeverity::Info, 1),
                    ("MEP_OPEN_END", DefectSeverity::Info, 1),
                    ("MEP_OPEN_END", DefectSeverity::Info, 1),
                ],
            ),
            (
                "office",
                crate::examples::office_project(),
                0.765,
                &[
                    ("TRAY_NO_PANEL", DefectSeverity::Critical, 1),
                    ("MEP_ISOLATED_RUN", DefectSeverity::Warning, 1),
                    ("MEP_ISOLATED_RUN", DefectSeverity::Warning, 1),
                    ("MEP_NO_SOURCE", DefectSeverity::Info, 0),
                    ("MEP_OPEN_END", DefectSeverity::Info, 1),
                    ("MEP_OPEN_END", DefectSeverity::Info, 1),
                    ("MEP_OPEN_END", DefectSeverity::Info, 1),
                    ("MEP_OPEN_END", DefectSeverity::Info, 1),
                ],
            ),
            (
                "office-plan.dxf",
                crate::examples::build_all(&dxf, "office-plan.dxf"),
                0.296,
                &[
                    ("MEP_UNSERVED", DefectSeverity::Critical, 6),
                    ("TRAY_NO_PANEL", DefectSeverity::Critical, 1),
                    ("MEP_ISOLATED_RUN", DefectSeverity::Warning, 1),
                ],
            ),
        ];
        for (name, p, ratio, want) in cases {
            let card = evaluate_bim_gates(&p, &BimCheckConfig::default());
            let c = card.check("CONN").expect("CONN");
            assert!((c.ratio - ratio).abs() < 0.0005, "{name}: CONN {} ({})", c.ratio, c.reason);
            let got: Vec<(&str, DefectSeverity, usize)> = card.defects.iter().filter(|d| d.check == "CONN").map(|d| (d.code.as_str(), d.severity, d.element_ids.len())).collect();
            assert_eq!(got, want.to_vec(), "{name}");
        }
        // the unserved school diffusers are those on L2, the office-plan ones #68 to #73
        let school = evaluate_bim_gates(&crate::sample::sample_project(), &BimCheckConfig::default());
        assert!(school.defects.iter().filter(|d| d.code == "MEP_UNSERVED").all(|d| d.level == 1));
        let plan = evaluate_bim_gates(&crate::examples::build_all(&dxf, "office-plan.dxf"), &BimCheckConfig::default());
        let un = plan.defects.iter().find(|d| d.code == "MEP_UNSERVED").expect("unserved");
        assert_eq!(un.element_ids, vec![68, 69, 70, 71, 72, 73]);
        // stage 2B fix 0: the branches #80 to #83 cross the main mid-span with no joint; the
        // clash says how to join them
        let cross: Vec<Vec<u64>> = plan.defects.iter().filter(|d| d.code == "CLASH_HARD_3D" && d.message.ends_with("주관을 가로지르지만 이음이 없음: 가지 끝을 주관에 붙이거나 나누세요")).map(|d| d.element_ids.clone()).collect();
        assert_eq!(cross, vec![vec![78, 83], vec![79, 82], vec![79, 81], vec![79, 80]]);
    }


    /// B9: the clean model scores 41/89 = 46.07: walls, sleeves, pipes, trays, panels,
    /// rooms and heads are missing, so those items are not evaluated. Its diffuser is at
    /// the duct centre (z 2800, section 2600..3000). Under the 2.2 height rule only a
    /// section wholly below the fixture fails to touch, so it is served: CONN = (duct 1/1)
    /// x (1 - 0 open ends / (2 x 1 run)) = 1.000 and the total is the same 46.07 as with
    /// the diffuser at the duct bottom (part A gave 0.333 and 37.08 with the old
    /// above-only rule). A duct wholly below the diffuser (z 2300, top 2500) is unserved:
    /// CONN = 0/1 x 1 = 0.
    #[test]
    fn clean_sized_model_scores_what_it_has() {
        let mut old = Project::blank();
        old.add(0, Kind::Equip { p: p2(0.0, 0.0), w: 800.0, d: 600.0, h: 1000.0, rot: 0.0, et: crate::model::EquipType::Ahu, name: "AHU-1".into() });
        old.add(0, Kind::Terminal { p: p2(3000.0, 0.0), size: 600.0, flow: 400.0, z: 2800.0, sys: DuctSys::Supply });
        old.add(0, Kind::Duct { a: p2(0.0, 0.0), b: p2(3000.0, 0.0), w: 600.0, h: 400.0, z: 2800.0, sys: DuctSys::Supply });
        let card = evaluate_bim_gates(&old, &BimCheckConfig::default());
        let conn = card.check("CONN").unwrap();
        assert_eq!(format!("{:.3} {:.2}", conn.ratio, card.total_score), "1.000 46.07", "{}", conn.reason);
        let mut low = Project::blank();
        low.add(0, Kind::Equip { p: p2(0.0, 0.0), w: 800.0, d: 600.0, h: 1000.0, rot: 0.0, et: crate::model::EquipType::Ahu, name: "AHU-1".into() });
        low.add(0, Kind::Terminal { p: p2(3000.0, 0.0), size: 600.0, flow: 400.0, z: 2800.0, sys: DuctSys::Supply });
        low.add(0, Kind::Duct { a: p2(0.0, 0.0), b: p2(3000.0, 0.0), w: 600.0, h: 400.0, z: 2300.0, sys: DuctSys::Supply });
        let card = evaluate_bim_gates(&low, &BimCheckConfig::default());
        let conn = card.check("CONN").unwrap();
        assert!(conn.ratio < 1e-6 && card.verdict == Verdict::Fail, "{}", conn.reason);
        assert!(card.defects.iter().any(|d| d.code == "MEP_UNSERVED" && d.severity == DefectSeverity::Critical));
        let mut proj = Project::blank();
        proj.add(0, Kind::Equip { p: p2(0.0, 0.0), w: 800.0, d: 600.0, h: 1000.0, rot: 0.0, et: crate::model::EquipType::Ahu, name: "AHU-1".into() });
        proj.add(0, Kind::Terminal { p: p2(3000.0, 0.0), size: 600.0, flow: 400.0, z: 2600.0, sys: DuctSys::Supply });
        proj.add(0, Kind::Duct { a: p2(0.0, 0.0), b: p2(3000.0, 0.0), w: 600.0, h: 400.0, z: 2800.0, sys: DuctSys::Supply });
        let card = evaluate_bim_gates(&proj, &BimCheckConfig::default());
        let rows: Vec<String> = card.checks.iter().map(|c| format!("{} {:?} {:.2} {}", c.code, c.basis, c.ratio, c.reason)).collect();
        assert_eq!(format!("{:.2}", card.total_score), "46.07", "{rows:#?}");
        assert_eq!(format!("{:.2}", card.model_basis_pct), "46.07", "{rows:#?}");
        // 1.3: with no brief there is no target, so 46.07 is not a fail by itself: the
        // items not evaluated make it incomplete
        assert_eq!(card.verdict, Verdict::Incomplete, "{:?}", card.verdict_reasons);
        assert_eq!(card.grade_label(), "F (미완)");
    }
}

pub(crate) fn engineering_clashes(proj:&Project,cfg:&BimCheckConfig)->Vec<clash::Clash>{
    let skip = BTreeSet::new();
    let own = clash::own_solids(proj, &skip);
    // 2e 3.1: the pair table. Pieces, fixtures and equipment against each other and
    // columns; a piece and a fixture only on two storeys; fixtures never with each other;
    // a piece's own equipment, joined pieces and touches within 10 mm are left out
    let group_a: BTreeSet<ClashGroup> = [ClashGroup::Duct, ClashGroup::Pipe, ClashGroup::Tray, ClashGroup::Equip, ClashGroup::Fixture].into_iter().collect();
    let mut group_b = group_a.clone();
    group_b.insert(ClashGroup::Column);
    let (found, _) = clash::find(&own, &[], &group_a, &group_b, cfg.clash_tolerance_mm.max(crate::clash::CONTACT_MM));
    let level_of = |w: &Who| match w {
        Who::Own(id) => proj.get(*id).map(|e| e.level),
        _ => None,
    };
    found
        .into_iter()
        .filter(|c| {
            let piece = |g: ClashGroup| matches!(g, ClashGroup::Duct | ClashGroup::Pipe | ClashGroup::Tray);
            match c.groups {
                (ClashGroup::Fixture, ClashGroup::Fixture) => false,
                (x, ClashGroup::Fixture) | (ClashGroup::Fixture, x) if piece(x) => level_of(&c.a) != level_of(&c.b),
                _ => true,
            }
        })
        .collect()
}
