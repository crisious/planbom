//! Stage 5 O6, O7, O8: the COBie 2.4 sheets (10 sheets) made from one column table
//! per sheet, and the check that reads the same tables.
//!
//! Basis (secondary sources only; the official NBIMS-US COBie text was not
//! available): the columns and their order are those of the ERDC COBie-US 2.4
//! template (a copy in xBimTeam/XbimExchange), the check follows the public
//! COBie QC rules (vdubya/CobieQcReporter COBieRules.sch and
//! COBieRules_Functions.xsl), the managed-asset list follows the COBieLiteUK
//! default filters. Where a cell may not be `n/a` is the long list of stage 5
//! decision 6, split into cells needed at both stages and at one stage only.
//!
//! The email of the contact is personal data. It is written in the COBie cells
//! (Contact.Email, every CreatedBy) and nowhere else: the summary, the problem
//! list and every message name the cell, never its value.

use crate::mepnet::RunClass;
use crate::model::{DuctSys, Element, EquipType, Kind, Level, PipeSys, Project, P2};
use std::collections::{BTreeMap, HashMap};

pub const NA: &str = "n/a";

/// The stage a COBie file is checked for (decision 6).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stage {
    Design,
    Construction,
}

/// What a column needs. A key column is also required.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Need {
    /// `n/a` allowed
    Opt,
    /// part of the row's key; never `n/a`
    Key,
    /// never `n/a`
    NoNa,
    /// never `n/a` at this stage (decision 6: needed at one stage only)
    NoNaAt(Stage),
    /// a name of a row of the sheet, never `n/a`
    Ref(&'static str),
    /// a name of a row of the sheet, or `n/a`
    RefOrNa(&'static str),
    /// names of rows of the sheet, split at `,`; never `n/a`
    RefList(&'static str),
    /// a name of a row of the sheet named in the row's SheetName
    RowRef,
    /// `YYYY-MM-DDTHH:MM:SS`, optionally `Z`; never `n/a`
    Date,
    /// a number not below 0, or `n/a`
    Num,
}

#[derive(Clone, Copy, Debug)]
pub struct Col {
    pub name: &'static str,
    pub need: Need,
    /// part of the row's key (the QC rules' keys: Name, and for Zone, System and
    /// Attribute also Category or SheetName and RowName)
    pub key: bool,
}

const fn c(name: &'static str, need: Need) -> Col {
    Col { name, need, key: matches!(need, Need::Key) }
}

/// A key column that is also a reference.
const fn kc(name: &'static str, need: Need) -> Col {
    Col { name, need, key: true }
}

use Need::*;
use Stage::*;

const BY: Col = c("CreatedBy", Ref("Contact"));
const ON: Col = c("CreatedOn", Date);

pub const CONTACT: &[Col] = &[
    c("Email", Key), BY, ON, c("Category", NoNa), c("Company", NoNa), c("Phone", NoNa),
    c("ExternalSystem", Opt), c("ExternalObject", Opt), c("ExternalIdentifier", Opt), c("Department", Opt),
    c("OrganizationCode", Opt), c("GivenName", Opt), c("FamilyName", Opt), c("Street", Opt), c("PostalBox", Opt),
    c("Town", Opt), c("StateRegion", Opt), c("PostalCode", Opt), c("Country", Opt),
];
pub const FACILITY: &[Col] = &[
    c("Name", Key), BY, ON, c("Category", NoNa), c("ProjectName", NoNa), c("SiteName", NoNa), c("LinearUnits", NoNa),
    c("AreaUnits", NoNa), c("VolumeUnits", NoNa), c("CurrencyUnit", NoNa), c("AreaMeasurement", NoNa),
    c("ExternalSystem", Opt), c("ExternalProjectObject", Opt), c("ExternalProjectIdentifier", Opt),
    c("ExternalSiteObject", Opt), c("ExternalSiteIdentifier", Opt), c("ExternalFacilityObject", Opt),
    c("ExternalFacilityIdentifier", Opt), c("Description", Opt), c("ProjectDescription", Opt),
    c("SiteDescription", Opt), c("Phase", Opt),
];
pub const FLOOR: &[Col] = &[
    c("Name", Key), BY, ON, c("Category", NoNa), c("ExtSystem", Opt), c("ExtObject", Opt), c("ExtIdentifier", Opt),
    c("Description", Opt), c("Elevation", Opt), c("Height", Num),
];
pub const SPACE: &[Col] = &[
    c("Name", Key), BY, ON, c("Category", NoNa), c("FloorName", Ref("Floor")), c("Description", NoNa),
    c("ExtSystem", Opt), c("ExtObject", Opt), c("ExtIdentifier", Opt), c("RoomTag", Opt), c("UsableHeight", Num),
    c("GrossArea", Num), c("NetArea", Num),
];
pub const ZONE: &[Col] = &[
    c("Name", Key), BY, ON, c("Category", Key), kc("SpaceNames", RefList("Space")), c("ExtSystem", Opt),
    c("ExtObject", Opt), c("ExtIdentifier", Opt), c("Description", Opt),
];
pub const TYPE: &[Col] = &[
    c("Name", Key), BY, ON, c("Category", NoNa), c("Description", Opt), c("AssetType", NoNa),
    c("Manufacturer", NoNaAt(Construction)), c("ModelNumber", Opt), c("WarrantyGuarantorParts", NoNaAt(Construction)),
    c("WarrantyDurationParts", Num), c("WarrantyGuarantorLabor", NoNaAt(Construction)), c("WarrantyDurationLabor", Num),
    c("WarrantyDurationUnit", NoNaAt(Construction)), c("ExtSystem", Opt), c("ExtObject", Opt), c("ExtIdentifier", Opt),
    c("ReplacementCost", Num), c("ExpectedLife", Num), c("DurationUnit", NoNaAt(Construction)),
    c("WarrantyDescription", Opt), c("NominalLength", Num), c("NominalWidth", Num), c("NominalHeight", Num),
    c("ModelReference", Opt), c("Shape", Opt), c("Size", Opt), c("Color", Opt), c("Finish", Opt), c("Grade", Opt),
    c("Material", Opt), c("Constituents", Opt), c("Features", Opt), c("AccessibilityPerformance", Opt),
    c("CodePerformance", Opt), c("SustainabilityPerformance", Opt),
];
pub const COMPONENT: &[Col] = &[
    c("Name", Key), BY, ON, c("TypeName", Ref("Type")), c("Space", RefList("Space")), c("Description", NoNa),
    c("ExtSystem", Opt), c("ExtObject", Opt), c("ExtIdentifier", Opt), c("SerialNumber", Opt),
    c("InstallationDate", NoNaAt(Construction)), c("WarrantyStartDate", NoNaAt(Construction)), c("TagNumber", Opt),
    c("BarCode", Opt), c("AssetIdentifier", Opt),
];
pub const SYSTEM: &[Col] = &[
    c("Name", Key), BY, ON, c("Category", Key), kc("ComponentNames", RefList("Component")), c("ExtSystem", Opt),
    c("ExtObject", Opt), c("ExtIdentifier", Opt), c("Description", Opt),
];
pub const CONNECTION: &[Col] = &[
    c("Name", Key), BY, ON, c("ConnectionType", NoNa), c("SheetName", NoNa), c("RowName1", RowRef),
    c("RowName2", RowRef), c("RealizingElement", Opt), c("PortName1", NoNa), c("PortName2", NoNa),
    c("ExtSystem", Opt), c("ExtObject", Opt), c("ExtIdentifier", Opt), c("Description", Opt),
];
pub const ATTRIBUTE: &[Col] = &[
    c("Name", Key), BY, ON, c("Category", NoNa), c("SheetName", Key), kc("RowName", RowRef), c("Value", Opt),
    c("Unit", Opt), c("ExtSystem", Opt), c("ExtObject", Opt), c("ExtIdentifier", Opt), c("Description", Opt),
    c("AllowedValues", Opt),
];

/// ConnectionType pick list of the template.
pub const CONNECTION_TYPES: [&str; 5] = ["Control", "Flow", "Return", "Supply", "Structural"];

/// One sheet: its column table and rows in column order.
#[derive(Clone, Debug)]
pub struct Sheet {
    pub name: &'static str,
    pub cols: &'static [Col],
    pub rows: Vec<Vec<String>>,
}

impl Sheet {
    fn new(name: &'static str, cols: &'static [Col]) -> Self {
        Sheet { name, cols, rows: Vec::new() }
    }
    /// A row from `(column, value)` pairs; a column not given is `n/a`, an empty value is `n/a`.
    fn push(&mut self, cells: &[(&str, String)]) {
        let mut row = vec![NA.to_string(); self.cols.len()];
        for (k, v) in cells {
            let i = self.col(k).unwrap_or_else(|| panic!("COBie {} has no column {k}", self.name));
            let v = v.trim();
            row[i] = if v.is_empty() { NA.to_string() } else { v.to_string() };
        }
        self.rows.push(row);
    }
    pub fn col(&self, name: &str) -> Option<usize> {
        self.cols.iter().position(|c| c.name == name)
    }
    pub fn headers(&self) -> Vec<&'static str> {
        self.cols.iter().map(|c| c.name).collect()
    }
    pub fn cell(&self, row: usize, name: &str) -> Option<&str> {
        Some(self.rows.get(row)?.get(self.col(name)?)?.as_str())
    }
}

/// What is wrong with a cell.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub enum ProblemKind {
    /// the row's key is the key of an earlier row
    Duplicate,
    /// a name that is no row of the sheet
    Missing(&'static str),
    /// `n/a` or empty where a value is needed
    NotAllowedNa,
    /// not `YYYY-MM-DDTHH:MM:SS`
    BadDate,
    /// not a number, or below 0
    BadNumber,
    /// not a ConnectionType of the pick list
    NotInList,
    /// more spaces than a component may have (2 for a door or window, else 1)
    TooManySpaces,
}

/// One fault: the cell, never its value (it may be the email).
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct CobieProblem {
    pub sheet: &'static str,
    pub row: usize,
    pub column: &'static str,
    pub kind: ProblemKind,
}

impl CobieProblem {
    /// Korean text for the screen and reports (without the cell's value).
    pub fn text(&self) -> String {
        let what = match &self.kind {
            ProblemKind::Duplicate => "이름이 겹침".to_string(),
            ProblemKind::Missing(s) => format!("{s} 시트에 없는 이름"),
            ProblemKind::NotAllowedNa => "n/a를 쓸 수 없는 칸".to_string(),
            ProblemKind::BadDate => "날짜 형식이 아님".to_string(),
            ProblemKind::BadNumber => "0 이상의 수가 아님".to_string(),
            ProblemKind::NotInList => "목록에 없는 값".to_string(),
            ProblemKind::TooManySpaces => "실이 너무 많음".to_string(),
        };
        format!("{} {}행 {}: {what}", self.sheet, self.row + 1, self.column)
    }
    /// A value only a person can give (contact, site, clock): counted as incomplete, not a fault.
    pub fn is_user_value(&self) -> bool {
        self.kind == ProblemKind::NotAllowedNa && (self.sheet == "Contact" || matches!(self.column, "CreatedBy" | "CreatedOn") || (self.sheet, self.column) == ("Facility", "SiteName"))
    }
}

/// Names are compared lower-case with the white space made single (the QC rules use
/// `normalize-space(lower-case(..))`).
pub fn norm(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase()
}

fn is_na(v: &str) -> bool {
    v.trim().is_empty() || v.trim().eq_ignore_ascii_case(NA)
}

fn is_date(v: &str) -> bool {
    let b = v.trim().strip_suffix('Z').unwrap_or(v.trim()).as_bytes();
    b.len() == 19
        && b.iter().enumerate().all(|(i, c)| match i {
            4 | 7 => *c == b'-',
            10 => *c == b'T',
            13 | 16 => *c == b':',
            _ => c.is_ascii_digit(),
        })
}

/// Stage 5 O7: duplicate keys, names that point at no row, `n/a` where a value is
/// needed (at `stage`), dates and numbers below 0, and the ConnectionType list.
pub fn check_cobie(sheets: &[Sheet], stage: Stage) -> Vec<CobieProblem> {
    let mut out = Vec::new();
    let names: HashMap<&str, std::collections::HashSet<String>> = sheets
        .iter()
        .map(|s| {
            let key = s.col(if s.name == "Contact" { "Email" } else { "Name" });
            (s.name, s.rows.iter().filter_map(|r| key.map(|k| norm(&r[k]))).collect())
        })
        .collect();
    let has = |sheet: &str, v: &str| names.get(sheet).is_some_and(|set| set.contains(&norm(v)));
    for s in sheets {
        let keys: Vec<usize> = s.cols.iter().enumerate().filter(|(_, c)| c.key).map(|(i, _)| i).collect();
        let mut seen = std::collections::HashSet::new();
        for (ri, row) in s.rows.iter().enumerate() {
            let mut p = |column: &'static str, kind| out.push(CobieProblem { sheet: s.name, row: ri, column, kind });
            if !keys.is_empty() && !seen.insert(keys.iter().map(|&k| norm(&row[k])).collect::<Vec<_>>()) {
                p(s.cols[keys[0]].name, ProblemKind::Duplicate);
            }
            for (ci, col) in s.cols.iter().enumerate() {
                let v = row.get(ci).map(String::as_str).unwrap_or("");
                let na = is_na(v);
                match col.need {
                    Opt => {}
                    Key | NoNa => {
                        if na {
                            p(col.name, ProblemKind::NotAllowedNa);
                        }
                    }
                    NoNaAt(st) => {
                        if na && st == stage {
                            p(col.name, ProblemKind::NotAllowedNa);
                        }
                    }
                    Ref(sheet) => {
                        if na {
                            p(col.name, ProblemKind::NotAllowedNa);
                        } else if !has(sheet, v) {
                            p(col.name, ProblemKind::Missing(sheet));
                        }
                    }
                    RefOrNa(sheet) => {
                        if !na && !has(sheet, v) {
                            p(col.name, ProblemKind::Missing(sheet));
                        }
                    }
                    RefList(sheet) => {
                        if na {
                            p(col.name, ProblemKind::NotAllowedNa);
                        } else if v.split(',').any(|n| !has(sheet, n.trim())) {
                            p(col.name, ProblemKind::Missing(sheet));
                        }
                    }
                    RowRef => {
                        let target = s.col("SheetName").map(|k| row[k].as_str()).unwrap_or("");
                        let sheet = sheets.iter().find(|t| t.name.eq_ignore_ascii_case(target.trim())).map(|t| t.name);
                        if na {
                            p(col.name, ProblemKind::NotAllowedNa);
                        } else if !sheet.is_some_and(|t| has(t, v)) {
                            p(col.name, ProblemKind::Missing(sheet.unwrap_or("SheetName")));
                        }
                    }
                    Date => {
                        if na {
                            p(col.name, ProblemKind::NotAllowedNa);
                        } else if !is_date(v) {
                            p(col.name, ProblemKind::BadDate);
                        }
                    }
                    Num => {
                        if !na && !v.trim().parse::<f64>().is_ok_and(|x| x >= 0.) {
                            p(col.name, ProblemKind::BadNumber);
                        }
                    }
                }
            }
            if s.name == "Connection" {
                if let Some(k) = s.col("ConnectionType") {
                    if !is_na(&row[k]) && !CONNECTION_TYPES.contains(&row[k].trim()) {
                        p("ConnectionType", ProblemKind::NotInList);
                    }
                }
            }
        }
    }
    // the QC rule: a door or window may be in up to two spaces, anything else in one
    if let Some(s) = sheets.iter().find(|s| s.name == "Component") {
        if let (Some(sp), Some(obj)) = (s.col("Space"), s.col("ExtObject")) {
            for (ri, row) in s.rows.iter().enumerate() {
                let max = if matches!(row[obj].as_str(), "IfcDoor" | "IfcWindow") { 2 } else { 1 };
                if !is_na(&row[sp]) && row[sp].split(',').count() > max {
                    out.push(CobieProblem { sheet: s.name, row: ri, column: "Space", kind: ProblemKind::TooManySpaces });
                }
            }
        }
    }
    out
}

/// Summary of one export (shown on screen, in PlanScript COBIE, MCP and the delivery
/// report). No cell values: the contact's email is never in it.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, Default)]
pub struct Cobie24Summary {
    pub facility_name: String,
    pub contact_count: usize,
    pub floor_count: usize,
    pub space_count: usize,
    pub zone_count: usize,
    pub type_count: usize,
    pub component_count: usize,
    pub system_count: usize,
    pub connection_count: usize,
    pub attribute_count: usize,
    /// faults of the export itself (0 is the goal)
    pub problems: usize,
    /// the first faults, as text without cell values
    pub problem_list: Vec<String>,
    /// values only a person can give (contact, SiteName, the time)
    pub incomplete: Vec<String>,
    /// `완성` or `COBie 미완성`
    pub status: String,
    /// elements that are not managed assets (walls, columns, and the duct, pipe and
    /// tray pieces unless they are asked for)
    pub components_left_out: usize,
    /// joints of the connection graph with an end that is not a component
    pub connections_left_out: usize,
    /// cells that are filled at handover (construction stage)
    pub construction_cells: usize,
}

/// The short code of a kind, the same in every language.
fn code(k: &Kind) -> &'static str {
    match k {
        Kind::Wall { .. } => "WALL",
        Kind::Column { .. } => "COL",
        Kind::Door { .. } => "DOOR",
        Kind::Window { .. } => "WIN",
        Kind::Duct { .. } => "DUCT",
        Kind::Pipe { .. } => "PIPE",
        Kind::Tray { .. } => "TRAY",
        Kind::Terminal { .. } => "DIFF",
        Kind::Sprinkler { .. } => "SPK",
        Kind::Light { .. } => "LGT",
        Kind::Equip { .. } => "EQP",
        Kind::Panel { .. } => "PNL",
        _ => "ITEM",
    }
}

/// The IFC entity the element is written as (stage 5 O3 table).
fn ifc_object(k: &Kind) -> &'static str {
    match k {
        Kind::Door { .. } => "IfcDoor",
        Kind::Window { .. } => "IfcWindow",
        Kind::Duct { .. } => "IfcDuctSegment",
        Kind::Pipe { .. } => "IfcPipeSegment",
        Kind::Tray { .. } => "IfcCableCarrierSegment",
        Kind::Terminal { .. } => "IfcAirTerminal",
        Kind::Sprinkler { .. } => "IfcFireSuppressionTerminal",
        Kind::Light { .. } => "IfcLightFixture",
        Kind::Panel { .. } => "IfcElectricDistributionBoard",
        Kind::Equip { et, .. } => match et {
            EquipType::Ahu | EquipType::Fcu => "IfcUnitaryEquipment",
            EquipType::Fan => "IfcFan",
            EquipType::Pump => "IfcPump",
            EquipType::Chiller => "IfcChiller",
            EquipType::Custom(_) => "IfcBuildingElementProxy",
        },
        Kind::Wall { .. } => "IfcWall",
        Kind::Column { .. } => "IfcColumn",
        _ => NA,
    }
}

/// `{code}-{size}`: DUCT-1000x400, TRAY-150x100, PIPE-D100 (O8 (3)).
fn type_key(k: &Kind) -> String {
    let n = |v: f32| format!("{v:.0}");
    let s = match k {
        Kind::Duct { w, h, .. } | Kind::Tray { w, h, .. } => format!("{}x{}", n(*w), n(*h)),
        Kind::Pipe { dia, .. } => format!("D{}", n(*dia)),
        Kind::Door { w, h, .. } | Kind::Window { w, h, .. } => format!("{}x{}", n(*w), n(*h)),
        // a supply diffuser and a return grille of one size are two products
        Kind::Terminal { size, sys, .. } => format!("{}-{}", n(*size), sys.code()),
        Kind::Sprinkler { .. } => "K80".to_string(),
        Kind::Light { w, d, .. } => format!("{}x{}", n(*w), n(*d)),
        Kind::Equip { et, w, d, h, .. } => format!("{}-{}x{}x{}", et.code(), n(*w), n(*d), n(*h)),
        Kind::Panel { w, d, h, .. } => format!("{}x{}x{}", n(*w), n(*d), n(*h)),
        Kind::Column { w, d, .. } => format!("{}x{}", n(*w), n(*d)),
        Kind::Wall { wt, .. } => wt.code().to_string(),
        _ => String::new(),
    };
    format!("{}-{s}", code(k))
}

fn is_asset(k: &Kind) -> bool {
    matches!(k, Kind::Door { .. } | Kind::Window { .. } | Kind::Equip { .. } | Kind::Panel { .. } | Kind::Terminal { .. } | Kind::Sprinkler { .. } | Kind::Light { .. })
}

fn is_segment(k: &Kind) -> bool {
    matches!(k, Kind::Duct { .. } | Kind::Pipe { .. } | Kind::Tray { .. })
}

/// A name for lists: commas and line breaks become spaces (the lists are split at `,`).
fn clean(s: &str) -> String {
    s.replace([',', '\n', '\r'], " ").split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The system code of O4 (heads are in `Fire`, a communication tray in `TrayComm`).
fn system_code(k: &Kind) -> Option<&'static str> {
    Some(match k {
        Kind::Duct { sys, .. } | Kind::Terminal { sys, .. } => sys.code(),
        Kind::Pipe { sys, .. } => sys.code(),
        Kind::Sprinkler { .. } => PipeSys::Fire.code(),
        Kind::Tray { sys, .. } => if sys.is_power() { "Tray" } else { "TrayComm" },
        _ => return None,
    })
}

fn connection_type(c: RunClass) -> &'static str {
    match c {
        RunClass::Duct(DuctSys::Supply) | RunClass::Pipe(PipeSys::HwSupply) => "Supply",
        RunClass::Duct(DuctSys::Return) | RunClass::Pipe(PipeSys::HwReturn) => "Return",
        _ => "Flow",
    }
}

fn rect(a: P2, b: P2) -> (f32, f32, f32, f32) {
    (a.x.min(b.x), a.y.min(b.y), a.x.max(b.x), a.y.max(b.y))
}

/// Stage 5 O6 (4): the rooms an element is in. A run by its middle, an opening by the
/// points `t/2 + 100 mm` either side of its wall (up to two rooms), anything else by
/// its insertion point. Of the rooms of the same level holding the point (1 mm on the
/// edge counts) the smallest, then the lowest id.
pub fn space_of(proj: &Project, rooms: &[&Element], el: &Element) -> Vec<u64> {
    let pts: Vec<P2> = match &el.kind {
        Kind::Door { host, d, .. } | Kind::Window { host, d, .. } => match proj.host_frame(*host, *d) {
            Some((c, dir, t, _)) => {
                let n = crate::model::p2(-dir.y, dir.x) * (t * 0.5 + 100.);
                vec![c + n, c - n]
            }
            None => vec![],
        },
        _ => match el.ends() {
            Some((a, b)) => vec![(a + b) * 0.5],
            None => el.point().into_iter().collect(),
        },
    };
    let mut out = Vec::new();
    for p in pts {
        let best = rooms
            .iter()
            .filter(|r| r.level == el.level)
            .filter_map(|r| match &r.kind {
                Kind::Room { a, b, .. } => {
                    let (x0, y0, x1, y1) = rect(*a, *b);
                    (p.x >= x0 - 1. && p.x <= x1 + 1. && p.y >= y0 - 1. && p.y <= y1 + 1.).then_some(((x1 - x0) as f64 * (y1 - y0) as f64, r.id))
                }
                _ => None,
            })
            .min_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
        if let Some((_, id)) = best {
            if !out.contains(&id) {
                out.push(id);
            }
        }
    }
    out
}

/// The levels the IFC file is written with (one default level for a project without any).
pub(crate) fn ifc_levels(proj: &Project) -> Vec<Level> {
    if proj.levels.is_empty() {
        vec![Level { name: "Level 1".into(), elev: 0.0, height: 4000.0 }]
    } else {
        proj.levels.clone()
    }
}

/// Stage 5 O7: the 10 sheets and their summary, from one pass. Every file format
/// (JSON, CSV, ZIP) is made from this result.
pub fn collect_cobie24_sheets(proj: &Project, project_name: &str, created_on: &str) -> (Cobie24Summary, Vec<Sheet>) {
    let info = &proj.cobie;
    let email = info.valid_email().map(str::to_string);
    let by = email.clone().unwrap_or_else(|| NA.to_string());
    let on = if created_on.trim().is_empty() { NA.to_string() } else { created_on.trim().to_string() };
    let base = |more: &[(&'static str, String)]| -> Vec<(&'static str, String)> {
        let mut v = vec![("CreatedBy", by.clone()), ("CreatedOn", on.clone())];
        v.extend_from_slice(more);
        v
    };
    let facility_name = if project_name.trim().is_empty() { proj.name.trim().to_string() } else { project_name.trim().to_string() };
    let levels = ifc_levels(proj);
    let level_name = |l: usize| levels.get(l).map(|x| x.name.clone());

    // Contact: the person's row only; none is made up
    let mut contact = Sheet::new("Contact", CONTACT);
    if let Some(e) = &email {
        contact.push(&base(&[("Email", e.clone()), ("Category", info.category.clone()), ("Company", info.company.clone()), ("Phone", info.phone.clone()), ("ExternalSystem", "PlanBOM".into())]));
    }

    // Facility, with the IDs of the IFC project, site and building
    let [pg, sg, bg] = crate::openbim::ifc_spatial_guids(proj, project_name);
    let mut facility = Sheet::new("Facility", FACILITY);
    facility.push(&base(&[
        ("Name", facility_name.clone()), ("Category", "Building".into()), ("ProjectName", facility_name.clone()),
        ("SiteName", info.site_name.clone()), ("LinearUnits", "millimeters".into()), ("AreaUnits", "squaremeters".into()),
        ("VolumeUnits", "cubicmeters".into()), ("CurrencyUnit", "KRW".into()), ("AreaMeasurement", "Room rectangle".into()),
        ("ExternalSystem", "PlanBOM".into()), ("ExternalProjectObject", "IfcProject".into()), ("ExternalProjectIdentifier", pg),
        ("ExternalSiteObject", "IfcSite".into()), ("ExternalSiteIdentifier", sg), ("ExternalFacilityObject", "IfcBuilding".into()),
        ("ExternalFacilityIdentifier", bg), ("Description", "Exported from PlanBOM COBie 2.4".into()),
    ]));

    let mut floor = Sheet::new("Floor", FLOOR);
    for (i, l) in levels.iter().enumerate() {
        floor.push(&base(&[
            ("Name", l.name.clone()), ("Category", "Floor".into()), ("ExtSystem", "PlanBOM".into()),
            ("ExtObject", "IfcBuildingStorey".into()), ("ExtIdentifier", crate::openbim::storey_guid(proj, i, &l.name)),
            ("Elevation", format!("{:.0}", l.elev)), ("Height", format!("{:.0}", l.height)),
        ]));
    }

    // Space names (O6 (2)): the number, else the name; a name used twice gets the floor
    // name in front, then the id behind. 5A-3 (review, later 7): a room with neither
    // gets `SPACE-{id}`, as a Component without a tag gets `{code}-{id}`. A room
    // without a name has that Space name as its Description; the user left the
    // name out, so it is told as incomplete, not counted as a fault of the file
    let rooms: Vec<&Element> = proj.elements.iter().filter(|e| matches!(e.kind, Kind::Room { .. })).collect();
    let floor_of = |e: &Element| level_name(e.level).unwrap_or_else(|| format!("Level {}", e.level + 1));
    let given: HashMap<u64, String> = rooms
        .iter()
        .map(|r| match &r.kind {
            Kind::Room { name, num, .. } => (r.id, clean(if num.trim().is_empty() { name } else { num })),
            _ => unreachable!(),
        })
        .collect();
    // 5A later (review 5A-3b, 8-3): a stand-in name never takes a name the user
    // gave. When `SPACE-{id}` is already a user's name, the stand-in becomes
    // `SPACE-{id}-2` (then -3, ...); the user's name stays as it is.
    let mut taken: std::collections::HashSet<String> = given.values().filter(|n| !n.is_empty()).map(|n| norm(n)).collect();
    let mut space_name: HashMap<u64, String> = HashMap::new();
    for r in &rooms {
        let n = &given[&r.id];
        let name = if !n.is_empty() {
            n.clone()
        } else {
            let mut s = format!("SPACE-{}", r.id);
            let mut k = 2;
            while taken.contains(&norm(&s)) {
                s = format!("SPACE-{}-{k}", r.id);
                k += 1;
            }
            taken.insert(norm(&s));
            s
        };
        space_name.insert(r.id, name);
    }
    for pass in 0..2 {
        let mut count: HashMap<String, usize> = HashMap::new();
        for r in &rooms {
            *count.entry(norm(&space_name[&r.id])).or_default() += 1;
        }
        for r in &rooms {
            if count[&norm(&space_name[&r.id])] > 1 {
                let n = space_name[&r.id].clone();
                space_name.insert(r.id, if pass == 0 { format!("{} {n}", clean(&floor_of(r))) } else { format!("{n} #{}", r.id) });
            }
        }
    }
    let unnamed = rooms.iter().filter(|r| matches!(&r.kind, Kind::Room { name, .. } if name.trim().is_empty())).count();
    let mut space = Sheet::new("Space", SPACE);
    let mut zones: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for r in &rooms {
        let Kind::Room { a, b, name, num } = &r.kind else { continue };
        let (x0, y0, x1, y1) = rect(*a, *b);
        let area = (x1 - x0) as f64 * (y1 - y0) as f64 / 1e6;
        space.push(&base(&[
            ("Name", space_name[&r.id].clone()), ("Category", "Space".into()), ("FloorName", floor_of(r)),
            ("Description", crate::openbim::with_user_note(if name.trim().is_empty() { space_name[&r.id].clone() } else { name.trim().to_string() }, &r.note)), ("ExtSystem", "PlanBOM".into()),
            ("ExtObject", "IfcSpace".into()), ("ExtIdentifier", crate::openbim::element_guid(proj, r)), ("RoomTag", num.clone()),
            ("GrossArea", format!("{area:.2}")),
        ]));
        for z in r.note.split_whitespace().filter_map(|w| w.strip_prefix("ZONE=")).filter(|z| !z.is_empty()) {
            zones.entry(z.to_string()).or_default().push(space_name[&r.id].clone());
        }
    }

    // Components: managed assets (and the run pieces when asked for)
    let wanted = |e: &Element| is_asset(&e.kind) || (info.include_segments && is_segment(&e.kind));
    let comps: Vec<&Element> = proj.elements.iter().filter(|e| wanted(e)).collect();
    let left_out = proj.elements.iter().filter(|e| !matches!(e.kind, Kind::Room { .. } | Kind::Grid { .. } | Kind::Dim { .. } | Kind::Text { .. }) && !wanted(e)).count();
    let tag_of = |e: &Element| -> String {
        let m = e.mark.trim();
        if !m.is_empty() {
            return m.to_string();
        }
        match &e.kind {
            Kind::Equip { name, .. } | Kind::Panel { name, .. } => name.trim().to_string(),
            _ => String::new(),
        }
    };
    let mut comp_name: HashMap<u64, String> = comps
        .iter()
        .map(|e| {
            let t = clean(&tag_of(e));
            (e.id, if t.is_empty() { format!("{}-{}", code(&e.kind), e.id) } else { t })
        })
        .collect();
    let mut count: HashMap<String, usize> = HashMap::new();
    for e in &comps {
        *count.entry(norm(&comp_name[&e.id])).or_default() += 1;
    }
    for e in &comps {
        if count[&norm(&comp_name[&e.id])] > 1 {
            let n = format!("{} ({})", comp_name[&e.id], e.id);
            comp_name.insert(e.id, n);
        }
    }
    let mut unassigned: BTreeMap<usize, String> = BTreeMap::new();
    let mut types: BTreeMap<String, &Element> = BTreeMap::new();
    let mut component = Sheet::new("Component", COMPONENT);
    let mut systems: BTreeMap<&'static str, Vec<String>> = BTreeMap::new();
    let mut attribute = Sheet::new("Attribute", ATTRIBUTE);
    let mut level_faults = 0usize;
    for e in &comps {
        let name = comp_name[&e.id].clone();
        let in_rooms = space_of(proj, &rooms, e);
        let spaces = if in_rooms.is_empty() {
            if e.level >= levels.len() {
                level_faults += 1;
            }
            let n = format!("{}-UNASSIGNED", clean(&floor_of(e)));
            unassigned.insert(e.level, n.clone());
            n
        } else {
            in_rooms.iter().map(|id| space_name[id].clone()).collect::<Vec<_>>().join(", ")
        };
        let tk = type_key(&e.kind);
        types.entry(tk.clone()).or_insert(e);
        let tag = tag_of(e);
        // 5A-3 (review, later 8), rule 6 (1): a tag whose commas or line breaks were
        // taken out of the name is kept as written in the Description
        let desc = crate::openbim::cobie_description(e);
        let desc = if clean(&tag) != tag { format!("{desc} - original name: {tag}") } else { desc };
        component.push(&base(&[
            ("Name", name.clone()), ("TypeName", tk), ("Space", spaces), ("Description", desc),
            ("ExtSystem", "PlanBOM".into()), ("ExtObject", ifc_object(&e.kind).into()), ("ExtIdentifier", crate::openbim::element_guid(proj, e)),
            ("TagNumber", tag.clone()),
        ]));
        if let Some(s) = system_code(&e.kind) {
            systems.entry(s).or_default().push(name.clone());
        }
        let attr = |sheet: &mut Sheet, n: &str, v: String, unit: &str, what: &str| {
            sheet.push(&base(&[("Name", n.into()), ("Category", "Requirement".into()), ("SheetName", "Component".into()), ("RowName", name.clone()), ("Value", v), ("Unit", unit.into()), ("ExtSystem", "PlanBOM".into()), ("Description", what.into())]));
        };
        if let Kind::Terminal { flow, .. } = &e.kind {
            // same rule as the IFC property set: no row when the model has no airflow
            if *flow > 0.0 {
                attr(&mut attribute, "DesignFlow", format!("{flow:.1}"), "CMH", "Air terminal design flow");
            }
        }
        for (key, a, what) in crate::openbim::COBIE_TAG_ATTRS {
            if let Some((v, unit)) = crate::mepeng::note_val_unit(&e.note, key) {
                attr(&mut attribute, a, format!("{v}"), if unit.is_empty() { "count" } else { unit }, what);
            }
        }
        // a spool tag belongs to a run piece only
        if is_segment(&e.kind) && !e.mark.trim().is_empty() {
            attr(&mut attribute, "SpoolTag", e.mark.trim().to_string(), "tag", "Element mark / spool identifier");
        }
    }
    for (l, n) in &unassigned {
        space.push(&base(&[
            ("Name", n.clone()), ("Category", "Space".into()), ("FloorName", level_name(*l).unwrap_or_else(|| format!("Level {}", l + 1))),
            ("Description", "실에 들지 않은 요소".into()), ("ExtSystem", "PlanBOM".into()),
        ]));
    }

    let mut zone = Sheet::new("Zone", ZONE);
    for (z, members) in &zones {
        zone.push(&base(&[("Name", format!("ZONE-{}", clean(z))), ("Category", "Ventilation Zone".into()), ("SpaceNames", members.join(",")), ("ExtSystem", "PlanBOM".into()), ("Description", format!("ZONE={z}"))]));
    }

    let mut ty = Sheet::new("Type", TYPE);
    for (k, e) in &types {
        let cat = format!("{:?}", e.cat());
        ty.push(&base(&[
            ("Name", k.clone()), ("Category", cat), ("Description", format!("{} {}", e.family_name(), e.type_name()).trim().to_string()),
            ("AssetType", "Fixed".into()), ("ExtSystem", "PlanBOM".into()),
        ]));
    }

    let mut system = Sheet::new("System", SYSTEM);
    for (s, members) in &systems {
        system.push(&base(&[
            ("Name", s.to_string()), ("Category", crate::openbim::system_predefined(s).to_string()), ("ComponentNames", members.join(",")),
            ("ExtSystem", "PlanBOM".into()), ("ExtObject", "IfcDistributionSystem".into()), ("Description", format!("System {s}")),
        ]));
    }

    // Connections: the joints of the stage-4 graph with the IFC port names (decision 3)
    let mut connection = Sheet::new("Connection", CONNECTION);
    let mut conn_left_out = 0;
    for jp in crate::openbim::joint_ports(proj) {
        let (Some(n1), Some(n2)) = (comp_name.get(&jp.joint.a), comp_name.get(&jp.joint.b)) else {
            conn_left_out += 1;
            continue;
        };
        connection.push(&base(&[
            ("Name", format!("CONN-{:04}", connection.rows.len() + 1)), ("ConnectionType", connection_type(jp.joint.class).into()),
            ("SheetName", "Component".into()), ("RowName1", n1.clone()), ("RowName2", n2.clone()), ("PortName1", jp.port_a.clone()),
            ("PortName2", jp.port_b.clone()), ("ExtSystem", "PlanBOM".into()), ("ExtObject", "IfcRelConnectsPorts".into()),
            ("ExtIdentifier", jp.rel_guid.clone()), ("Description", jp.joint.class.label().to_string()),
        ]));
    }

    let sheets = vec![contact, facility, floor, space, zone, ty, component, system, connection, attribute];
    let found = check_cobie(&sheets, Stage::Design);
    let construction = check_cobie(&sheets, Stage::Construction).len().saturating_sub(found.len());
    let mut incomplete: Vec<String> = Vec::new();
    let mut note = |m: &str| {
        if !incomplete.iter().any(|x| x == m) {
            incomplete.push(m.to_string());
        }
    };
    if unnamed > 0 {
        note(&format!("이름 없는 실 {unnamed}개 (Space.Description에 Space 이름을 씀)"));
    }
    if email.is_none() {
        note(if info.email.trim().is_empty() { "연락처 이메일 없음 (Contact, CreatedBy)" } else { "연락처 이메일 형식이 맞지 않음 (Contact, CreatedBy)" });
    }
    for p in found.iter().filter(|p| p.is_user_value()) {
        match (p.sheet, p.column) {
            ("Facility", "SiteName") => note("SiteName 없음 (Facility)"),
            (_, "CreatedOn") => note("내보낸 시각 없음 (CreatedOn)"),
            ("Contact", "Company") => note("연락처 회사 없음 (Contact.Company)"),
            ("Contact", "Phone") => note("연락처 전화 없음 (Contact.Phone)"),
            ("Contact", "Category") => note("연락처 분류 없음 (Contact.Category)"),
            _ => {}
        }
    }
    let mut problems: Vec<String> = found.iter().filter(|p| !p.is_user_value()).map(CobieProblem::text).collect();
    if level_faults > 0 {
        problems.push(format!("층 번호가 층 목록 밖인 요소 {level_faults}개"));
    }
    let count = |n: &str| sheets.iter().find(|s| s.name == n).map_or(0, |s| s.rows.len());
    let summary = Cobie24Summary {
        facility_name,
        contact_count: count("Contact"),
        floor_count: count("Floor"),
        space_count: count("Space"),
        zone_count: count("Zone"),
        type_count: count("Type"),
        component_count: count("Component"),
        system_count: count("System"),
        connection_count: count("Connection"),
        attribute_count: count("Attribute"),
        problems: problems.len(),
        problem_list: problems.into_iter().take(20).collect(),
        status: if incomplete.is_empty() { "완성".into() } else { "COBie 미완성".into() },
        incomplete,
        components_left_out: left_out,
        connections_left_out: conn_left_out,
        construction_cells: construction,
    };
    (summary, sheets)
}

impl Cobie24Summary {
    /// One line for the screen, PlanScript and reports.
    pub fn line(&self) -> String {
        let mut s = format!(
            "COBie 10 sheets: spaces {}, types {}, components {}, systems {}, connections {}; problems {}",
            self.space_count, self.type_count, self.component_count, self.system_count, self.connection_count, self.problems
        );
        if !self.incomplete.is_empty() {
            s.push_str(&format!("; {}: {}", self.status, self.incomplete.join(", ")));
        }
        s
    }
}
