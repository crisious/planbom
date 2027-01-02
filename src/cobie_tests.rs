//! Stage 5 O6, O7, O8: COBie tests. The sheets are read back from the exported JSON
//! and CSV and checked here with this file's own small reader, not with the
//! product's `check_cobie`, so a fault in the product check cannot hide a fault
//! in the export. The values come from `p-s5-openbim-tests.txt` 11 to 16.
//!
//! The COBie basis is secondary: the official NBIMS-US COBie text was not
//! available. The columns come from the ERDC COBie-US 2.4 template copy and the
//! checks from the public COBie QC rules (COBieRules.sch).

use crate::model::{p2, CobieInfo, DuctSys, Kind, Level, PipeSys, Project, TraySys};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

const ON: &str = "2027-01-05T09:30:00Z";

fn sheets(p: &Project, name: &str) -> (Value, Value) {
    let (summary, json) = crate::openbim::export_cobie24_json(p, name, ON);
    let v: Value = serde_json::from_str(&json).unwrap();
    (serde_json::to_value(&summary).unwrap(), v["sheets"].clone())
}

fn rows<'a>(s: &'a Value, sheet: &str) -> Vec<&'a serde_json::Map<String, Value>> {
    s[sheet].as_array().unwrap_or_else(|| panic!("no sheet {sheet}")).iter().map(|r| r.as_object().unwrap()).collect()
}

fn col<'a>(r: &'a serde_json::Map<String, Value>, c: &str) -> &'a str {
    r.get(c).and_then(Value::as_str).unwrap_or_else(|| panic!("no column {c} in {r:?}"))
}

fn norm(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase()
}

/// This file's own reference check: every name a row points at is a row of the
/// sheet it names, the keys are unique, no cell is empty, and the cells that may
/// not be `n/a` in either stage are filled (the long list of decision 6).
fn faults(s: &Value) -> Vec<String> {
    let mut out = Vec::new();
    let names = |sheet: &str| -> BTreeSet<String> { rows(s, sheet).iter().map(|r| norm(col(r, "Name"))).collect() };
    for sheet in ["Contact", "Facility", "Floor", "Space", "Zone", "Type", "Component", "System", "Connection", "Attribute"] {
        for (i, r) in rows(s, sheet).iter().enumerate() {
            for (c, v) in r.iter() {
                if v.as_str().is_none_or(|v| v.trim().is_empty()) {
                    out.push(format!("{sheet} {i} {c}: empty"));
                }
            }
        }
    }
    let contacts: BTreeSet<String> = rows(s, "Contact").iter().map(|r| norm(col(r, "Email"))).collect();
    let floors = names("Floor");
    let spaces = names("Space");
    let types = names("Type");
    let comps = names("Component");
    let mut check = |sheet: &str, c: &str, set: &BTreeSet<String>, list: bool| {
        for (i, r) in rows(s, sheet).iter().enumerate() {
            let v = col(r, c);
            let parts: Vec<&str> = if list { v.split(',').map(str::trim).collect() } else { vec![v] };
            for p in parts {
                if !set.contains(&norm(p)) {
                    out.push(format!("{sheet} {i} {c}: '{p}' not found"));
                }
            }
        }
    };
    check("Space", "FloorName", &floors, false);
    check("Zone", "SpaceNames", &spaces, true);
    check("Component", "TypeName", &types, false);
    check("Component", "Space", &spaces, true);
    check("System", "ComponentNames", &comps, true);
    check("Connection", "RowName1", &comps, false);
    check("Connection", "RowName2", &comps, false);
    for sheet in ["Facility", "Floor", "Space", "Zone", "Type", "Component", "System", "Connection", "Attribute"] {
        for (i, r) in rows(s, sheet).iter().enumerate() {
            let by = col(r, "CreatedBy");
            if by != "n/a" && !contacts.contains(&norm(by)) {
                out.push(format!("{sheet} {i} CreatedBy: not a contact"));
            }
        }
    }
    for (i, r) in rows(s, "Attribute").iter().enumerate() {
        let target = names(col(r, "SheetName"));
        if !target.contains(&norm(col(r, "RowName"))) {
            out.push(format!("Attribute {i} RowName: '{}' not in {}", col(r, "RowName"), col(r, "SheetName")));
        }
    }
    for (i, r) in rows(s, "Component").iter().enumerate() {
        let n = col(r, "Space").split(',').count();
        let opening = matches!(col(r, "ExtObject"), "IfcDoor" | "IfcWindow");
        if n > if opening { 2 } else { 1 } {
            out.push(format!("Component {i}: {n} spaces"));
        }
    }
    // keys (COBieRules.sch): Name, System Name+Category+ComponentNames, Attribute Name+SheetName+RowName
    for sheet in ["Facility", "Floor", "Space", "Type", "Component", "Connection"] {
        let mut seen = BTreeSet::new();
        for r in rows(s, sheet) {
            if !seen.insert(norm(col(r, "Name"))) {
                out.push(format!("{sheet}: duplicate name {}", col(r, "Name")));
            }
        }
    }
    let mut seen = BTreeSet::new();
    for r in rows(s, "Attribute") {
        if !seen.insert((norm(col(r, "Name")), norm(col(r, "SheetName")), norm(col(r, "RowName")))) {
            out.push(format!("Attribute: duplicate {}", col(r, "Name")));
        }
    }
    // decision 6: n/a cannot be used in these cells at any stage (CreatedBy, CreatedOn,
    // Contact and SiteName are the person's values and counted as incomplete instead)
    let no_na: &[(&str, &[&str])] = &[
        ("Facility", &["Name", "Category", "ProjectName", "LinearUnits", "AreaUnits", "VolumeUnits", "CurrencyUnit", "AreaMeasurement"]),
        ("Floor", &["Name", "Category"]),
        ("Space", &["Name", "Category", "FloorName", "Description"]),
        ("Zone", &["Name", "Category", "SpaceNames"]),
        ("Type", &["Name", "Category", "AssetType"]),
        ("Component", &["Name", "TypeName", "Space", "Description"]),
        ("System", &["Name", "Category", "ComponentNames"]),
        ("Connection", &["Name", "ConnectionType", "SheetName", "RowName1", "RowName2", "PortName1", "PortName2"]),
        ("Attribute", &["Name", "Category"]),
    ];
    for (sheet, cols) in no_na {
        for (i, r) in rows(s, sheet).iter().enumerate() {
            for c in *cols {
                if col(r, c).trim().eq_ignore_ascii_case("n/a") {
                    out.push(format!("{sheet} {i} {c}: n/a"));
                }
            }
        }
    }
    for (i, r) in rows(s, "Connection").iter().enumerate() {
        if !matches!(col(r, "ConnectionType"), "Control" | "Flow" | "Return" | "Supply" | "Structural") {
            out.push(format!("Connection {i}: type {}", col(r, "ConnectionType")));
        }
    }
    out
}

fn incomplete(summary: &Value) -> Vec<String> {
    summary["incomplete"].as_array().map(|a| a.iter().map(|v| v.as_str().unwrap().to_string()).collect()).unwrap_or_default()
}

/// Test 11: the space of a point, the two spaces of a door and the unassigned space.
#[test]
fn o6_space_of_points_doors_and_unassigned() {
    let mut p = Project::blank();
    p.guid = crate::openbim::fresh_project_guid("t11");
    p.levels = vec![Level { name: "1F".into(), elev: 0., height: 4000. }];
    p.add(0, Kind::Room { a: p2(0., 0.), b: p2(6000., 4000.), name: "사무실, A".into(), num: "101".into() });
    p.add(0, Kind::Room { a: p2(6000., 0.), b: p2(10000., 4000.), name: "사무실, A".into(), num: "102".into() });
    let d1 = p.add(0, Kind::Terminal { p: p2(2500., 1000.), size: 600., flow: 300., z: 2700., sys: DuctSys::Supply });
    let d2 = p.add(0, Kind::Terminal { p: p2(7000., 2000.), size: 600., flow: 300., z: 2700., sys: DuctSys::Supply });
    let d3 = p.add(0, Kind::Terminal { p: p2(12000., 1000.), size: 600., flow: 300., z: 2700., sys: DuctSys::Supply });
    let wall = p.add(0, Kind::Wall { a: p2(6000., 0.), b: p2(6000., 4000.), t: 200., h: 3000., wt: crate::model::WallType::Int200 });
    let door = p.add(0, Kind::Door { host: wall, d: 2000., w: 900., h: 2100., flip: false });
    p.cobie = CobieInfo { email: "a@example.com".into(), company: "C".into(), phone: "010".into(), category: "Designer".into(), site_name: "S".into(), ..Default::default() };
    let (summary, s) = sheets(&p, "T");
    let comp = rows(&s, "Component");
    let space_of = |id: u64| {
        let g = crate::openbim::element_guid_of(&p, id);
        comp.iter().find(|r| col(r, "ExtIdentifier") == g).map(|r| col(r, "Space").to_string()).unwrap_or_else(|| panic!("no component {id}"))
    };
    assert_eq!(space_of(d1), "101");
    assert_eq!(space_of(d2), "102");
    assert_eq!(space_of(d3), "1F-UNASSIGNED");
    assert_eq!(space_of(door), "101, 102");
    let sp = rows(&s, "Space");
    assert_eq!(sp.len(), 3, "{sp:?}");
    let area = |n: &str| col(sp.iter().find(|r| col(r, "Name") == n).unwrap(), "GrossArea").to_string();
    assert_eq!((area("101"), area("102"), area("1F-UNASSIGNED")), ("24.00".into(), "16.00".into(), "n/a".into()));
    let un = sp.iter().find(|r| col(r, "Name") == "1F-UNASSIGNED").unwrap();
    assert_eq!(col(un, "Description"), "실에 들지 않은 요소");
    let a = sp.iter().find(|r| col(r, "Name") == "101").unwrap();
    // the comma of the room name is a space; the name itself stays in the Description
    assert_eq!((col(a, "Description"), col(a, "RoomTag")), ("사무실, A", "101"));
    assert!(faults(&s).is_empty(), "{:?}", faults(&s));
    assert_eq!(summary["problems"], 0, "{summary}");
    assert!(incomplete(&summary).is_empty(), "{summary}");
    // walls are not managed assets
    assert!(comp.iter().all(|r| col(r, "ExtObject") != "IfcWall"));
}

/// Test 12: the same room number on two floors.
#[test]
fn o6_same_room_number_on_two_floors() {
    let mut p = Project::blank();
    p.levels = vec![Level { name: "1F".into(), elev: 0., height: 4000. }, Level { name: "2F".into(), elev: 4000., height: 4000. }];
    p.add(0, Kind::Room { a: p2(0., 0.), b: p2(5000., 5000.), name: "사무실".into(), num: "101".into() });
    p.add(1, Kind::Room { a: p2(0., 0.), b: p2(5000., 5000.), name: "사무실".into(), num: "101".into() });
    let l1 = p.add(0, Kind::Light { p: p2(1000., 1000.), w: 600., d: 600., z: 2700., rot: 0. });
    let l2 = p.add(1, Kind::Light { p: p2(1000., 1000.), w: 600., d: 600., z: 2700., rot: 0. });
    // a name used twice on one floor gets the element id after the floor name
    p.add(1, Kind::Room { a: p2(6000., 0.), b: p2(9000., 5000.), name: "창고".into(), num: "".into() });
    p.add(1, Kind::Room { a: p2(9000., 0.), b: p2(12000., 5000.), name: "창고".into(), num: "".into() });
    let (_, s) = sheets(&p, "T");
    let names: Vec<String> = rows(&s, "Space").iter().map(|r| col(r, "Name").to_string()).collect();
    assert!(names.contains(&"1F 101".to_string()) && names.contains(&"2F 101".to_string()), "{names:?}");
    assert_eq!(names.iter().filter(|n| n.starts_with("2F 창고 #")).count(), 2, "{names:?}");
    let comp = rows(&s, "Component");
    let sp = |id: u64| comp.iter().find(|r| col(r, "ExtIdentifier") == crate::openbim::element_guid_of(&p, id)).map(|r| col(r, "Space").to_string()).unwrap();
    assert_eq!((sp(l1), sp(l2)), ("1F 101".into(), "2F 101".into()));
    assert!(faults(&s).is_empty(), "{:?}", faults(&s));
}

/// Test 13: tags, commas in tags and a panel without a mark. Test 14: duct and
/// tray of the same size are two types, with language-free names.
#[test]
fn o6_component_names_and_types() {
    let mut p = Project::blank();
    while p.next_id < 5 {
        p.add(0, Kind::Text { p: p2(0., 0.), s: "x".into(), size: 2.5 });
    }
    let a = p.add(0, Kind::Duct { a: p2(0., 0.), b: p2(3000., 0.), w: 400., h: 300., z: 3000., sys: DuctSys::Supply });
    let b = p.add(0, Kind::Duct { a: p2(0., 2000.), b: p2(3000., 2000.), w: 400., h: 300., z: 3000., sys: DuctSys::Supply });
    assert_eq!((a, b), (5, 6));
    for id in [a, b] {
        p.get_mut(id).unwrap().mark = "A,1".into();
    }
    p.add(0, Kind::Tray { a: p2(0., 4000.), b: p2(3000., 4000.), w: 400., h: 300., z: 3200., sys: TraySys::Power });
    p.add(0, Kind::Pipe { a: p2(0., 6000.), b: p2(3000., 6000.), dia: 100., z: 2800., sys: PipeSys::ColdWater });
    while p.next_id < 37 {
        p.add(0, Kind::Text { p: p2(0., 0.), s: "x".into(), size: 2.5 });
    }
    let panel = p.add(0, Kind::Panel { p: p2(500., 500.), w: 600., d: 200., h: 1800., rot: 0., name: "EP-101".into() });
    assert_eq!(panel, 37);
    p.cobie.include_segments = true;
    let (summary, s) = sheets(&p, "T");
    let comp = rows(&s, "Component");
    let by_name = |n: &str| comp.iter().find(|r| col(r, "Name") == n).unwrap_or_else(|| panic!("no {n}: {comp:?}"));
    assert_eq!(col(by_name("EP-101"), "TagNumber"), "EP-101");
    assert_eq!(col(by_name("A 1 (5)"), "TagNumber"), "A,1");
    // 5A-3 (review, later 8), rule 6 (1): the tag as written stays in the Description;
    // a tag that needed no change adds nothing
    assert!(col(by_name("A 1 (5)"), "Description").ends_with(" - original name: A,1"), "{:?}", by_name("A 1 (5)"));
    assert!(!col(by_name("EP-101"), "Description").contains("original name"), "{:?}", by_name("EP-101"));
    by_name("A 1 (6)");
    let types: BTreeSet<String> = rows(&s, "Type").iter().map(|r| col(r, "Name").to_string()).collect();
    for t in ["DUCT-400x300", "TRAY-400x300", "PIPE-D100"] {
        assert!(types.contains(t), "{types:?}");
    }
    assert!(types.iter().all(|t| t.is_ascii()), "type names do not depend on the language: {types:?}");
    let sys = rows(&s, "System");
    let supply = sys.iter().find(|r| col(r, "Name") == "Supply").unwrap();
    let members: Vec<&str> = col(supply, "ComponentNames").split(',').map(str::trim).collect();
    assert_eq!(members, ["A 1 (5)", "A 1 (6)"]);
    assert!(faults(&s).is_empty(), "{:?}", faults(&s));
    assert_eq!(summary["problems"], 0, "{summary}");
    // a tag is a SpoolTag attribute of runs only; a panel name is not a spool tag
    let spool: Vec<&str> = rows(&s, "Attribute").iter().filter(|r| col(r, "Name") == "SpoolTag").map(|r| col(r, "RowName")).collect();
    assert_eq!(spool, ["A 1 (5)", "A 1 (6)"]);
    assert!(rows(&s, "Attribute").iter().all(|r| col(r, "Category") == "Requirement"));
    // by default only managed assets: the runs and their types are left out
    p.cobie.include_segments = false;
    let (_, s) = sheets(&p, "T");
    let names: Vec<&str> = rows(&s, "Component").iter().map(|r| col(r, "Name")).collect();
    assert_eq!(names, ["EP-101"]);
    assert!(rows(&s, "Type").iter().all(|r| !col(r, "Name").starts_with("DUCT")));
}

/// Test 15: no contact is made up; the email is written in the file only.
#[test]
fn o8_contact_absent_and_present() {
    let mut p = crate::sample::sample_project();
    p.guid = crate::openbim::fresh_project_guid("t15");
    let (summary, s) = sheets(&p, "T");
    assert_eq!(rows(&s, "Contact").len(), 0);
    let text = serde_json::to_string(&s).unwrap();
    assert!(!text.contains('@'), "no address is made up");
    for sheet in ["Facility", "Floor", "Component"] {
        assert!(rows(&s, sheet).iter().all(|r| col(r, "CreatedBy") == "n/a"), "{sheet}");
    }
    let inc = incomplete(&summary);
    assert!(inc.iter().any(|m| m.contains("연락처")) && inc.iter().any(|m| m.contains("SiteName")), "{inc:?}");
    assert_eq!(summary["problems"], 0, "{summary}");
    p.cobie = CobieInfo { email: "a@example.com".into(), company: "회사".into(), phone: "02-000-0000".into(), category: "Designer".into(), site_name: String::new(), ..Default::default() };
    let (summary, s) = sheets(&p, "T");
    assert_eq!(rows(&s, "Contact").len(), 1);
    for sheet in ["Facility", "Floor", "Component"] {
        assert!(rows(&s, sheet).iter().all(|r| col(r, "CreatedBy") == "a@example.com"), "{sheet}");
    }
    let inc = incomplete(&summary);
    assert!(!inc.iter().any(|m| m.contains("연락처")), "{inc:?}");
    assert!(inc.iter().any(|m| m.contains("SiteName")), "{inc:?}");
    assert!(!summary.to_string().contains('@'), "the summary never holds the email: {summary}");
    // a malformed address is not written
    p.cobie.email = "not-an-address".into();
    let (summary, s) = sheets(&p, "T");
    assert_eq!(rows(&s, "Contact").len(), 0);
    assert!(incomplete(&summary).iter().any(|m| m.contains("연락처")));
    assert!(!summary.to_string().contains("not-an-address"));
}

/// Test 16: the name given to the ZIP is the name of every file in it.
#[test]
fn o7_facility_name_in_csv_zip_and_json() {
    let p = crate::sample::sample_project();
    let zip = crate::openbim::export_cobie24_zip(&p, "X, \"1\"", ON).unwrap();
    let files: BTreeMap<String, Vec<u8>> = crate::ziputil::extract_zip_entries(&zip).unwrap().into_iter().collect();
    let fac = String::from_utf8(files["cobie_Facility.csv"].clone()).unwrap();
    let line = fac.trim_start_matches('\u{feff}').lines().nth(1).unwrap();
    assert!(line.starts_with("\"X, \"\"1\"\"\","), "{line}");
    let json: Value = serde_json::from_slice(&files["cobie-2.4.json"]).unwrap();
    assert_eq!(json["sheets"]["Facility"][0]["Name"], "X, \"1\"");
    let csvs: Vec<&String> = files.keys().filter(|k| k.ends_with(".csv")).collect();
    assert_eq!(csvs.len(), 10, "{csvs:?}");
    for sheet in ["Contact", "Facility", "Floor", "Space", "Zone", "Type", "Component", "System", "Connection", "Attribute"] {
        assert!(files.contains_key(&format!("cobie_{sheet}.csv")), "{sheet}");
    }
}

/// Values 36 to 38: the column order of each sheet.
#[test]
fn o7_column_order_of_the_template() {
    let mut p = crate::sample::sample_project();
    p.cobie = CobieInfo { email: "a@example.com".into(), company: "C".into(), phone: "1".into(), category: "Designer".into(), site_name: "S".into(), ..Default::default() };
    p.add(0, Kind::Room { a: p2(0., 0.), b: p2(3000., 3000.), name: "R".into(), num: "1".into() });
    let csvs = crate::openbim::export_cobie24_csvs(&p, "T", ON);
    let head = |sheet: &str| -> String {
        let f = &csvs.iter().find(|(n, _)| *n == format!("cobie_{sheet}.csv")).unwrap().1;
        f.trim_start_matches('\u{feff}').lines().next().unwrap().to_string()
    };
    assert_eq!(head("Contact"), "Email,CreatedBy,CreatedOn,Category,Company,Phone,ExternalSystem,ExternalObject,ExternalIdentifier,Department,OrganizationCode,GivenName,FamilyName,Street,PostalBox,Town,StateRegion,PostalCode,Country");
    assert_eq!(head("Facility"), "Name,CreatedBy,CreatedOn,Category,ProjectName,SiteName,LinearUnits,AreaUnits,VolumeUnits,CurrencyUnit,AreaMeasurement,ExternalSystem,ExternalProjectObject,ExternalProjectIdentifier,ExternalSiteObject,ExternalSiteIdentifier,ExternalFacilityObject,ExternalFacilityIdentifier,Description,ProjectDescription,SiteDescription,Phase");
    assert_eq!(head("Floor"), "Name,CreatedBy,CreatedOn,Category,ExtSystem,ExtObject,ExtIdentifier,Description,Elevation,Height");
    assert_eq!(head("Space"), "Name,CreatedBy,CreatedOn,Category,FloorName,Description,ExtSystem,ExtObject,ExtIdentifier,RoomTag,UsableHeight,GrossArea,NetArea");
    assert_eq!(head("Zone"), "Name,CreatedBy,CreatedOn,Category,SpaceNames,ExtSystem,ExtObject,ExtIdentifier,Description");
    assert_eq!(head("Type"), "Name,CreatedBy,CreatedOn,Category,Description,AssetType,Manufacturer,ModelNumber,WarrantyGuarantorParts,WarrantyDurationParts,WarrantyGuarantorLabor,WarrantyDurationLabor,WarrantyDurationUnit,ExtSystem,ExtObject,ExtIdentifier,ReplacementCost,ExpectedLife,DurationUnit,WarrantyDescription,NominalLength,NominalWidth,NominalHeight,ModelReference,Shape,Size,Color,Finish,Grade,Material,Constituents,Features,AccessibilityPerformance,CodePerformance,SustainabilityPerformance");
    assert_eq!(head("Component"), "Name,CreatedBy,CreatedOn,TypeName,Space,Description,ExtSystem,ExtObject,ExtIdentifier,SerialNumber,InstallationDate,WarrantyStartDate,TagNumber,BarCode,AssetIdentifier");
    assert_eq!(head("System"), "Name,CreatedBy,CreatedOn,Category,ComponentNames,ExtSystem,ExtObject,ExtIdentifier,Description");
    assert_eq!(head("Connection"), "Name,CreatedBy,CreatedOn,ConnectionType,SheetName,RowName1,RowName2,RealizingElement,PortName1,PortName2,ExtSystem,ExtObject,ExtIdentifier,Description");
    assert_eq!(head("Attribute"), "Name,CreatedBy,CreatedOn,Category,SheetName,RowName,Value,Unit,ExtSystem,ExtObject,ExtIdentifier,Description,AllowedValues");
}

/// O8 (5), decision 3: connections are the stage-4 graph's joints between two
/// components, with the IFC port names; supply and return by system.
#[test]
fn o8_connections_are_the_graph_joints_with_ifc_port_names() {
    let mut p = Project::blank();
    p.guid = crate::openbim::fresh_project_guid("conn");
    // three ducts of one system meet at (4000,0): three pairs, six ports
    p.add(0, Kind::Duct { a: p2(0., 0.), b: p2(4000., 0.), w: 400., h: 300., z: 3000., sys: DuctSys::Supply });
    p.add(0, Kind::Duct { a: p2(4000., 0.), b: p2(4000., 3000.), w: 400., h: 300., z: 3000., sys: DuctSys::Supply });
    p.add(0, Kind::Duct { a: p2(4000., 0.), b: p2(4000., -3000.), w: 400., h: 300., z: 3000., sys: DuctSys::Supply });
    p.add(0, Kind::Pipe { a: p2(0., 5000.), b: p2(3000., 5000.), dia: 50., z: 2800., sys: PipeSys::HwReturn });
    p.add(0, Kind::Pipe { a: p2(3000., 5000.), b: p2(6000., 5000.), dia: 50., z: 2800., sys: PipeSys::HwReturn });
    p.add(0, Kind::Pipe { a: p2(0., 7000.), b: p2(3000., 7000.), dia: 50., z: 2800., sys: PipeSys::ColdWater });
    p.add(0, Kind::Pipe { a: p2(3000., 7000.), b: p2(6000., 7000.), dia: 50., z: 2800., sys: PipeSys::ColdWater });
    p.cobie.include_segments = true;
    let joints = crate::mepnet::joints(&p);
    let pairs: BTreeSet<(u64, u64)> = joints.iter().map(|j| (j.a.min(j.b), j.a.max(j.b))).collect();
    assert_eq!(pairs.len(), 5, "{joints:?}");
    let (summary, s) = sheets(&p, "T");
    let conn = rows(&s, "Connection");
    assert_eq!(conn.len(), pairs.len(), "{conn:?}");
    assert_eq!(summary["connection_count"], 5);
    let comp = rows(&s, "Component");
    let id_of = |name: &str| -> u64 {
        let g = col(comp.iter().find(|r| col(r, "Name") == name).unwrap(), "ExtIdentifier");
        p.elements.iter().find(|e| crate::openbim::element_guid(&p, e) == g).unwrap().id
    };
    let mut got = BTreeSet::new();
    let mut ports = BTreeSet::new();
    let ifc = crate::openbim::export_ifc4(&p, "T");
    for r in &conn {
        let (a, b) = (id_of(col(r, "RowName1")), id_of(col(r, "RowName2")));
        got.insert((a.min(b), a.max(b)));
        let want = match p.get(a).unwrap().kind {
            Kind::Duct { .. } => "Supply",
            Kind::Pipe { sys: PipeSys::HwReturn, .. } => "Return",
            _ => "Flow",
        };
        assert_eq!(col(r, "ConnectionType"), want, "{r:?}");
        assert_eq!(col(r, "RealizingElement"), "n/a");
        for (id, port) in [(a, col(r, "PortName1")), (b, col(r, "PortName2"))] {
            assert!(ports.insert((id, port.to_string())), "port {port} of {id} in two connections");
            assert!(ifc.contains(&format!(",'{port}',$,$,#")), "IFC has no port {port}");
        }
    }
    assert_eq!(got, pairs);
    assert!(faults(&s).is_empty(), "{:?}", faults(&s));
    // without the run pieces there is no component at either end: no connection
    p.cobie.include_segments = false;
    let (summary, s) = sheets(&p, "T");
    assert_eq!(rows(&s, "Connection").len(), 0);
    assert_eq!(summary["connections_left_out"], 5, "{summary}");
}

/// O8 (7): a zone per `ZONE=` value of the room notes; Facility units.
#[test]
fn o8_zones_and_facility_units() {
    let mut p = Project::blank();
    let r1 = p.add(0, Kind::Room { a: p2(0., 0.), b: p2(4000., 4000.), name: "A".into(), num: "101".into() });
    let r2 = p.add(0, Kind::Room { a: p2(4000., 0.), b: p2(8000., 4000.), name: "B".into(), num: "102".into() });
    p.add(0, Kind::Room { a: p2(8000., 0.), b: p2(12000., 4000.), name: "C".into(), num: "103".into() });
    p.get_mut(r1).unwrap().note = "ZONE=1 FZ=2".into();
    p.get_mut(r2).unwrap().note = "ZONE=1".into();
    let (_, s) = sheets(&p, "T");
    let z = rows(&s, "Zone");
    assert_eq!(z.len(), 1, "{z:?}");
    assert_eq!((col(z[0], "Category"), col(z[0], "SpaceNames")), ("Ventilation Zone", "101,102"));
    let f = rows(&s, "Facility");
    assert_eq!((col(f[0], "VolumeUnits"), col(f[0], "AreaMeasurement"), col(f[0], "LinearUnits")), ("cubicmeters", "Room rectangle", "millimeters"));
    assert!(faults(&s).is_empty(), "{:?}", faults(&s));
}

/// The IDs of floors and spaces are the IFC GlobalIds of the same model.
#[test]
fn o7_ext_identifiers_are_the_ifc_guids() {
    let mut p = crate::sample::sample_project();
    p.guid = crate::openbim::fresh_project_guid("ext");
    p.add(0, Kind::Room { a: p2(0., 0.), b: p2(3000., 3000.), name: "R".into(), num: "1".into() });
    let ifc = crate::openbim::export_ifc4(&p, "T");
    let (_, s) = sheets(&p, "T");
    for sheet in ["Floor", "Space", "Component"] {
        for r in rows(&s, sheet).into_iter().filter(|r| !col(r, "Name").ends_with("-UNASSIGNED")) {
            let g = col(r, "ExtIdentifier");
            assert!(crate::openbim::valid_ifc_guid(g), "{sheet}: {g}");
            let obj = col(r, "ExtObject").to_uppercase();
            assert!(ifc.contains(&format!("={obj}('{g}'")), "{sheet}: {obj} {g} not in the IFC");
        }
    }
    let f = rows(&s, "Facility")[0];
    for (o, i) in [("ExternalProjectObject", "ExternalProjectIdentifier"), ("ExternalSiteObject", "ExternalSiteIdentifier"), ("ExternalFacilityObject", "ExternalFacilityIdentifier")] {
        assert!(ifc.contains(&format!("={}('{}'", col(f, o).to_uppercase(), col(f, i))), "{o}");
    }
}

/// Rule 6 (4): a room inside a room. The smaller one holds the element, whatever
/// the order of the rooms; outside the small room the big one does.
#[test]
fn o6_the_smallest_room_holds_the_point() {
    let mut p = Project::blank();
    p.guid = crate::openbim::fresh_project_guid("nested");
    p.levels = vec![Level { name: "1F".into(), elev: 0., height: 4000. }];
    p.add(0, Kind::Room { a: p2(0., 0.), b: p2(10000., 8000.), name: "홀".into(), num: "100".into() });
    p.add(0, Kind::Room { a: p2(2000., 0.), b: p2(4000., 3000.), name: "창고".into(), num: "105".into() });
    let inside = p.add(0, Kind::Terminal { p: p2(3000., 1000.), size: 600., flow: 300., z: 2700., sys: DuctSys::Supply });
    let outside = p.add(0, Kind::Terminal { p: p2(8000., 6000.), size: 600., flow: 300., z: 2700., sys: DuctSys::Supply });
    let (_, s) = sheets(&p, "T");
    let comp = rows(&s, "Component");
    let space_of = |id: u64| {
        let g = crate::openbim::element_guid_of(&p, id);
        comp.iter().find(|r| col(r, "ExtIdentifier") == g).map(|r| col(r, "Space").to_string()).unwrap()
    };
    assert_eq!((space_of(inside), space_of(outside)), ("105".to_string(), "100".to_string()));
}

/// Rule 7: the product's own check, given sheets broken by hand, finds a repeated
/// key and a name that is no row of the sheet it names.
#[test]
fn o7_the_check_finds_a_repeated_key_and_a_name_of_no_row() {
    use crate::cobie::{check_cobie, ProblemKind, Stage};
    let mut p = Project::blank();
    p.guid = crate::openbim::fresh_project_guid("broken");
    p.levels = vec![Level { name: "1F".into(), elev: 0., height: 4000. }];
    p.add(0, Kind::Room { a: p2(0., 0.), b: p2(6000., 4000.), name: "사무실".into(), num: "101".into() });
    p.add(0, Kind::Terminal { p: p2(1000., 1000.), size: 600., flow: 300., z: 2700., sys: DuctSys::Supply });
    p.cobie = CobieInfo { email: "a@example.com".into(), company: "C".into(), phone: "010".into(), category: "Designer".into(), site_name: "S".into(), ..Default::default() };
    let (_, mut sheets) = crate::cobie::collect_cobie24_sheets(&p, "T", ON);
    let kinds = |sheets: &[crate::cobie::Sheet]| check_cobie(sheets, Stage::Design).into_iter().map(|x| (x.sheet, x.column, x.kind)).collect::<Vec<_>>();
    assert!(kinds(&sheets).is_empty(), "{:?}", kinds(&sheets));
    let floor = sheets.iter_mut().find(|s| s.name == "Floor").unwrap();
    let again = floor.rows[0].clone();
    floor.rows.push(again);
    let space = sheets.iter_mut().find(|s| s.name == "Space").unwrap();
    let k = space.col("FloorName").unwrap();
    space.rows[0][k] = "없는 층".into();
    let after = kinds(&sheets);
    assert!(after.contains(&("Floor", "Name", ProblemKind::Duplicate)), "{after:?}");
    assert!(after.contains(&("Space", "FloorName", ProblemKind::Missing("Floor"))), "{after:?}");
    assert_eq!(after.len(), 2, "{after:?}");
}

/// 5A-3 (review, later 7): a room with neither a name nor a number is the Space
/// `SPACE-{id}`, as a Component without a tag is `{code}-{id}`, and what stands in
/// it points at that name, which is its Description too. Only the user can give
/// the name: incomplete, not a fault of the file. A mark of a comma and a line
/// break only is kept in the Component's Description (review, later 8).
#[test]
fn f5a3_a_room_without_name_or_number_gets_a_stand_in_name() {
    let mut p = Project::blank();
    p.guid = crate::openbim::fresh_project_guid("f5a3-7");
    p.levels = vec![Level { name: "1F".into(), elev: 0., height: 4000. }];
    p.cobie = CobieInfo { email: "a@example.com".into(), company: "C".into(), phone: "010".into(), category: "Designer".into(), site_name: "S".into(), ..Default::default() };
    let room = p.add(0, Kind::Room { a: p2(0., 0.), b: p2(5000., 5000.), name: "".into(), num: " ".into() });
    p.add(0, Kind::Room { a: p2(6000., 0.), b: p2(9000., 5000.), name: " ".into(), num: "B2".into() });
    let light = p.add(0, Kind::Light { p: p2(1000., 1000.), w: 600., d: 600., z: 2700., rot: 0. });
    let odd = p.add(0, Kind::Light { p: p2(2000., 1000.), w: 600., d: 600., z: 2700., rot: 0. });
    p.get_mut(odd).unwrap().mark = ",\n".into();
    // merge 5A+171 (5A-3b review, M511): a mark with only a line break taken out
    let nl = p.add(0, Kind::Light { p: p2(3000., 1000.), w: 600., d: 600., z: 2700., rot: 0. });
    p.get_mut(nl).unwrap().mark = "B\n2".into();
    let (summary, s) = sheets(&p, "T");
    let sp = rows(&s, "Space");
    let want = format!("SPACE-{room}");
    let r = sp.iter().find(|r| col(r, "Name") == want).unwrap_or_else(|| panic!("{sp:?}"));
    assert_eq!((col(r, "Description"), col(r, "RoomTag")), (want.as_str(), "n/a"));
    // a number without a name: the number is the name and the Description
    let b2 = sp.iter().find(|r| col(r, "Name") == "B2").unwrap_or_else(|| panic!("{sp:?}"));
    assert_eq!(col(b2, "Description"), "B2");
    let comp = rows(&s, "Component");
    let of = |id: u64| comp.iter().find(|r| col(r, "ExtIdentifier") == crate::openbim::element_guid_of(&p, id)).unwrap_or_else(|| panic!("no {id}"));
    assert_eq!(col(of(light), "Space"), want);
    // a mark of only a comma and a line break: the name stands in, the mark is kept
    assert_eq!(col(of(odd), "Name"), format!("LGT-{odd}"));
    assert!(col(of(odd), "Description").ends_with(" - original name: ,"), "{:?}", of(odd));
    assert_eq!(col(of(nl), "TagNumber"), "B\n2", "{:?}", of(nl));
    assert!(col(of(nl), "Description").contains(" - original name: B"), "{:?}", of(nl));
    assert!(faults(&s).is_empty(), "{:?}", faults(&s));
    assert_eq!(summary["problems"], 0, "{summary}");
    assert_eq!(incomplete(&summary), ["이름 없는 실 2개 (Space.Description에 Space 이름을 씀)"], "{summary}");
    assert_eq!(summary["status"], "COBie 미완성");
}

/// 5A-3 (review, later 14): the places the review's mutants N01, N03 and N05 found
/// untested. A point 0.5 mm left of a room's low x edge is in it (1 mm is given);
/// two rooms of the same area both holding a point give it to the lower id; a
/// room with two `ZONE=` is in both zones.
#[test]
fn f5a3_space_edges_ties_and_two_zones() {
    let mut p = Project::blank();
    p.levels = vec![Level { name: "1F".into(), elev: 0., height: 4000. }];
    p.add(0, Kind::Room { a: p2(0., 0.), b: p2(4000., 4000.), name: "A".into(), num: "101".into() });
    p.add(0, Kind::Room { a: p2(2000., 6000.), b: p2(6000., 10000.), name: "B".into(), num: "102".into() });
    p.add(0, Kind::Room { a: p2(0., 6000.), b: p2(4000., 10000.), name: "C".into(), num: "103".into() });
    let edge = p.add(0, Kind::Terminal { p: p2(-0.5, 2000.), size: 600., flow: 300., z: 2700., sys: DuctSys::Supply });
    let out = p.add(0, Kind::Terminal { p: p2(-1.5, 2000.), size: 600., flow: 300., z: 2700., sys: DuctSys::Supply });
    let tie = p.add(0, Kind::Terminal { p: p2(3000., 8000.), size: 600., flow: 300., z: 2700., sys: DuctSys::Supply });
    let r1 = p.elements.iter().find(|e| matches!(&e.kind, Kind::Room { num, .. } if num == "101")).unwrap().id;
    p.get_mut(r1).unwrap().note = "ZONE=Z1 ZONE=Z2".into();
    let (_, s) = sheets(&p, "T");
    let comp = rows(&s, "Component");
    let space = |id: u64| col(comp.iter().find(|r| col(r, "ExtIdentifier") == crate::openbim::element_guid_of(&p, id)).unwrap(), "Space").to_string();
    assert_eq!(space(edge), "101");
    assert_eq!(space(out), "1F-UNASSIGNED");
    // 102 (id 2) and 103 (id 3) are both 16 m2: the lower id
    assert_eq!(space(tie), "102");
    let zones: Vec<(String, String)> = rows(&s, "Zone").iter().map(|z| (col(z, "Name").to_string(), col(z, "SpaceNames").to_string())).collect();
    assert_eq!(zones, [("ZONE-Z1".to_string(), "101".to_string()), ("ZONE-Z2".to_string(), "101".to_string())]);
}

/// 5A-3 (review, later 14): each rule of the product's check, one cell at a time
/// (mutants N07 to N11): a number below 0, a date that is only a day, the second
/// name of a list that is no row, a light in two spaces (a door may be in two),
/// and a name written in other letter case is the same name.
#[test]
fn f5a3_the_check_finds_each_fault_of_one_cell() {
    use crate::cobie::{check_cobie, ProblemKind, Stage};
    let mut p = Project::blank();
    p.guid = crate::openbim::fresh_project_guid("one-cell");
    p.levels = vec![Level { name: "1F".into(), elev: 0., height: 4000. }];
    p.add(0, Kind::Room { a: p2(0., 0.), b: p2(6000., 4000.), name: "사무실".into(), num: "R101".into() });
    p.add(0, Kind::Room { a: p2(6000., 0.), b: p2(12000., 4000.), name: "창고".into(), num: "R102".into() });
    p.add(0, Kind::Terminal { p: p2(1000., 1000.), size: 600., flow: 300., z: 2700., sys: DuctSys::Supply });
    p.add(0, Kind::Terminal { p: p2(2000., 1000.), size: 600., flow: 300., z: 2700., sys: DuctSys::Supply });
    let wall = p.add(0, Kind::Wall { a: p2(6000., 0.), b: p2(6000., 4000.), t: 200., h: 3000., wt: crate::model::WallType::Int200 });
    p.add(0, Kind::Door { host: wall, d: 2000., w: 900., h: 2100., flip: false });
    p.cobie = CobieInfo { email: "a@example.com".into(), company: "C".into(), phone: "010".into(), category: "Designer".into(), site_name: "S".into(), ..Default::default() };
    let (_, base) = crate::cobie::collect_cobie24_sheets(&p, "T", ON);
    let kinds = |sheets: &[crate::cobie::Sheet]| check_cobie(sheets, Stage::Design).into_iter().map(|x| (x.sheet, x.column, x.kind)).collect::<Vec<_>>();
    assert!(kinds(&base).is_empty(), "{:?}", kinds(&base));
    let with = |sheet: &str, row: usize, c: &str, v: &str| {
        let mut s = base.clone();
        let sh = s.iter_mut().find(|x| x.name == sheet).unwrap();
        let k = sh.col(c).unwrap();
        sh.rows[row][k] = v.to_string();
        kinds(&s)
    };
    let comp = base.iter().find(|x| x.name == "Component").unwrap();
    let light_row = comp.rows.iter().position(|r| r[comp.col("ExtObject").unwrap()] == "IfcAirTerminal").unwrap();
    let door_row = comp.rows.iter().position(|r| r[comp.col("ExtObject").unwrap()] == "IfcDoor").unwrap();
    let first = comp.rows[light_row][comp.col("Name").unwrap()].clone();
    let type_name = comp.rows[light_row][comp.col("TypeName").unwrap()].clone();
    // N07: below 0, and 0 itself is a number
    assert_eq!(with("Space", 0, "GrossArea", "-1"), [("Space", "GrossArea", ProblemKind::BadNumber)]);
    assert!(with("Space", 0, "GrossArea", "0").is_empty());
    // N08: a day without the time
    assert_eq!(with("Floor", 0, "CreatedOn", "2027-01-05"), [("Floor", "CreatedOn", ProblemKind::BadDate)]);
    assert_eq!(with("Floor", 0, "CreatedOn", "2027-01-05T09:30:00Z:"), [("Floor", "CreatedOn", ProblemKind::BadDate)]);
    // N09: the second name of a list
    let sys_row = base.iter().find(|x| x.name == "System").unwrap().rows.iter().position(|r| r.iter().any(|c| c.contains(&first))).unwrap();
    assert_eq!(with("System", sys_row, "ComponentNames", &format!("{first}, 없는 요소")), [("System", "ComponentNames", ProblemKind::Missing("Component"))]);
    // N10: a diffuser in two spaces is a fault; a door in the same two is not
    assert_eq!(with("Component", light_row, "Space", "R101, R102"), [("Component", "Space", ProblemKind::TooManySpaces)]);
    assert!(with("Component", door_row, "Space", "R101, R102").is_empty());
    // N11: other letter case and spaces are the same name
    assert!(with("Component", light_row, "TypeName", &format!("  {}  ", type_name.to_lowercase())).is_empty());
    assert!(with("Component", light_row, "Space", "r101").is_empty());
}

/// 5A-3 (review, later 14, mutant N13): an email with a second `@` is not an email.
#[test]
fn f5a3_an_email_with_two_at_signs_is_not_taken() {
    let e = |s: &str| CobieInfo { email: s.into(), ..Default::default() }.valid_email().map(str::to_string);
    assert_eq!(e(" a@example.com "), Some("a@example.com".into()));
    assert_eq!(e("a@b@example.com"), None);
    assert_eq!(e("a@example.com@"), None);
    assert_eq!(e("a.b@ex@example.com"), None);
    // the contact row then says so, and the file holds no made-up address
    let mut p = Project::blank();
    p.cobie = CobieInfo { email: "a@b@example.com".into(), ..Default::default() };
    let (summary, s) = sheets(&p, "T");
    assert!(incomplete(&summary).iter().any(|m| m.contains("형식이 맞지 않음")), "{summary}");
    assert!(rows(&s, "Contact").iter().all(|r| col(r, "Email") != "a@b@example.com"));
}

/// 5A-3b (README): a name that starts with `=`, `+`, `-` or `@` goes into the
/// CSV as it is, so a spreadsheet may read it as a formula. The README says so.
#[test]
fn f5a3_a_name_like_a_formula_goes_into_the_csv_as_it_is() {
    let mut p = Project::blank();
    p.levels = vec![Level { name: "1F".into(), elev: 0., height: 4000. }];
    p.cobie = CobieInfo { email: "a@example.com".into(), company: "C".into(), phone: "1".into(), category: "Designer".into(), site_name: "S".into(), ..Default::default() };
    let names = ["=1+2", "+A1", "-B2", "@C3"];
    for (i, n) in names.iter().enumerate() {
        let x = i as f32 * 4000.;
        p.add(0, Kind::Room { a: p2(x, 0.), b: p2(x + 3000., 3000.), name: (*n).into(), num: String::new() });
    }
    let csvs = crate::openbim::export_cobie24_csvs(&p, "T", ON);
    let space = &csvs.iter().find(|(n, _)| n == "cobie_Space.csv").unwrap().1;
    for n in names {
        assert!(space.lines().any(|l| l.starts_with(&format!("{n},"))), "{n} not as it is in {space}");
    }
}

/// 5A later (review 5A-3b, 8-3): the stand-in name of a room without a name or
/// number gives way to a name the user gave. Rooms: #r without a name (1F, in
/// zone Z1, with a light in it), one the user named `SPACE-{r}` (1F) and one
/// named `SPACE-{r}-2` (2F). The user's names stay; the stand-in is
/// `SPACE-{r}-3`, and the Component and the Zone name that. Two rooms the user
/// named `Lab` on 1F keep the old way: `1F Lab #id`.
#[test]
fn later_5a_a_stand_in_name_gives_way_to_a_user_name() {
    let mut p = Project::blank();
    p.levels = vec![Level { name: "1F".into(), elev: 0., height: 4000. }, Level { name: "2F".into(), elev: 4000., height: 4000. }];
    p.cobie = CobieInfo { email: "a@example.com".into(), company: "C".into(), phone: "010".into(), category: "Designer".into(), site_name: "S".into(), ..Default::default() };
    let r = p.add(0, Kind::Room { a: p2(0., 0.), b: p2(5000., 5000.), name: "".into(), num: "".into() });
    p.get_mut(r).unwrap().note = "ZONE=Z1".into();
    let u1 = p.add(0, Kind::Room { a: p2(6000., 0.), b: p2(9000., 5000.), name: format!("SPACE-{r}"), num: "".into() });
    let u2 = p.add(1, Kind::Room { a: p2(0., 0.), b: p2(5000., 5000.), name: format!("space-{r}-2"), num: "".into() });
    let l1 = p.add(0, Kind::Room { a: p2(10000., 0.), b: p2(12000., 2000.), name: "Lab".into(), num: "".into() });
    let l2 = p.add(0, Kind::Room { a: p2(13000., 0.), b: p2(15000., 2000.), name: "Lab".into(), num: "".into() });
    let light = p.add(0, Kind::Light { p: p2(1000., 1000.), w: 600., d: 600., z: 2700., rot: 0. });
    let (summary, s) = sheets(&p, "T");
    let sp = rows(&s, "Space");
    let name_of = |id: u64| col(sp.iter().find(|x| col(x, "ExtIdentifier") == crate::openbim::element_guid_of(&p, id)).unwrap_or_else(|| panic!("{sp:?}")), "Name").to_string();
    let stand_in = format!("SPACE-{r}-3");
    assert_eq!(name_of(r), stand_in);
    assert_eq!(name_of(u1), format!("SPACE-{r}"));
    assert_eq!(name_of(u2), format!("space-{r}-2"));
    assert_eq!((name_of(l1), name_of(l2)), (format!("1F Lab #{l1}"), format!("1F Lab #{l2}")));
    let mine = sp.iter().find(|x| col(x, "Name") == stand_in).unwrap();
    assert!(col(mine, "Description").starts_with(&stand_in), "{mine:?}");
    let comp = rows(&s, "Component");
    let lit = comp.iter().find(|x| col(x, "ExtIdentifier") == crate::openbim::element_guid_of(&p, light)).unwrap();
    assert_eq!(col(lit, "Space"), stand_in);
    let zones: Vec<(String, String)> = rows(&s, "Zone").iter().map(|z| (col(z, "Name").to_string(), col(z, "SpaceNames").to_string())).collect();
    assert_eq!(zones, [("ZONE-Z1".to_string(), stand_in.clone())]);
    let names: BTreeSet<String> = sp.iter().map(|x| col(x, "Name").to_lowercase()).collect();
    assert_eq!(names.len(), sp.len(), "{sp:?}");
    assert!(faults(&s).is_empty(), "{:?}", faults(&s));
    assert_eq!(summary["problems"], 0, "{summary}");
}
