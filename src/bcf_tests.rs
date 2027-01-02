//! Stage 5 O9: BCF 2.1 export. These tests read the written archive with their
//! own small ZIP and XML readers, not with the product's reader, and check the
//! numbers against hand calculations (work order tests 17 and 18).

use crate::model::*;
use serde_json::json;

/// The entries of a stored (method 0) ZIP, by their local headers.
fn entries(zip: &[u8]) -> Vec<(String, Vec<u8>)> {
    let mut out = vec![];
    let mut i = 0;
    while i + 30 <= zip.len() && zip[i..i + 4] == *b"PK\x03\x04" {
        let u16at = |k: usize| u16::from_le_bytes([zip[k], zip[k + 1]]) as usize;
        let u32at = |k: usize| u32::from_le_bytes([zip[k], zip[k + 1], zip[k + 2], zip[k + 3]]) as usize;
        assert_eq!(u16at(i + 8), 0, "only stored entries are expected");
        let (size, nl, el) = (u32at(i + 18), u16at(i + 26), u16at(i + 28));
        let name = String::from_utf8(zip[i + 30..i + 30 + nl].to_vec()).unwrap();
        let start = i + 30 + nl + el;
        out.push((name, zip[start..start + size].to_vec()));
        i = start + size;
    }
    out
}

fn text(e: &(String, Vec<u8>)) -> String {
    String::from_utf8(e.1.clone()).unwrap()
}

/// The first `<name ...>...</name>` (or `<name .../>`) element of `xml`, whole.
fn element<'a>(xml: &'a str, name: &str) -> Option<&'a str> {
    let mut from = 0;
    loop {
        let at = from + xml[from..].find(&format!("<{name}"))?;
        let after = xml[at + 1 + name.len()..].chars().next()?;
        if !matches!(after, ' ' | '>' | '/' | '\n' | '\r' | '\t') {
            from = at + 1;
            continue;
        }
        let head_end = at + xml[at..].find('>')?;
        if xml[..head_end].ends_with('/') {
            return Some(&xml[at..=head_end]);
        }
        // the matching close tag: the same name may be nested (Comment in Comment)
        let close = format!("</{name}>");
        let mut depth = 1;
        let mut k = head_end + 1;
        while depth > 0 {
            let next_close = k + xml[k..].find(&close)?;
            let next_open = xml[k..next_close].match_indices(&format!("<{name}")).map(|(o, _)| k + o).find(|&o| {
                let c = xml[o + 1 + name.len()..].chars().next();
                let end = o + xml[o..].find('>').unwrap();
                matches!(c, Some(' ' | '>' | '\n')) && !xml[..end].ends_with('/')
            });
            match next_open {
                Some(o) => {
                    depth += 1;
                    k = o + 1;
                }
                None => {
                    depth -= 1;
                    k = next_close + close.len();
                }
            }
        }
        return Some(&xml[at..k]);
    }
}

fn inner<'a>(xml: &'a str, name: &str) -> Option<&'a str> {
    let e = element(xml, name)?;
    if e.ends_with("/>") && !e.contains(&format!("</{name}>")) {
        return Some("");
    }
    Some(&e[e.find('>')? + 1..e.len() - name.len() - 3])
}

fn attr(xml: &str, name: &str, a: &str) -> Option<String> {
    let e = element(xml, name)?;
    let head = &e[..e.find('>')?];
    let k = head.find(&format!(" {a}=\""))? + a.len() + 3;
    Some(head[k..k + head[k..].find('"')?].to_string())
}

/// The names of the direct children of the first `parent`, in order.
fn children(xml: &str, parent: &str) -> Vec<String> {
    let body = inner(xml, parent).unwrap_or_else(|| panic!("no {parent} in {xml}"));
    let mut out = vec![];
    let mut depth = 0i32;
    let mut rest = body;
    while let Some(lt) = rest.find('<') {
        rest = &rest[lt + 1..];
        let gt = rest.find('>').unwrap();
        let tag = &rest[..gt];
        if tag.starts_with('/') {
            depth -= 1;
        } else if !tag.starts_with('?') && !tag.starts_with('!') {
            if depth == 0 {
                out.push(tag.split([' ', '/', '\n']).next().unwrap().to_string());
            }
            if !tag.ends_with('/') {
                depth += 1;
            }
        }
        rest = &rest[gt + 1..];
    }
    out
}

fn xyz(xml: &str, name: &str) -> [f64; 3] {
    let e = inner(xml, name).unwrap_or_else(|| panic!("no {name}"));
    ["X", "Y", "Z"].map(|k| inner(e, k).unwrap().trim().parse().unwrap())
}

fn close(a: [f64; 3], b: [f64; 3], tol: f64) -> bool {
    (0..3).all(|i| (a[i] - b[i]).abs() <= tol)
}

fn defect(extra: serde_json::Value) -> crate::bimcheck::BimDefect {
    let mut v = json!({
        "gate": "ClashClearance", "code": "CLASH_HARD_3D", "severity": "Critical", "element_ids": [], "level": 0,
        "position_mm": null, "measured": "200.0mm", "threshold": "<= 10.0mm", "message": "덕트 vs 건축 3D 간섭",
        "suggested_planscript": null, "check": "CLASH"
    });
    for (k, x) in extra.as_object().unwrap() {
        v[k] = x.clone();
    }
    serde_json::from_value(v).unwrap()
}

fn zip_of(p: &Project, d: &[crate::bimcheck::BimDefect]) -> Vec<(String, Vec<u8>)> {
    entries(&crate::openbim::export_bcf_zip(&crate::openbim::issues_from_defects(p, d, "t.ifc")).unwrap())
}

fn one(es: &[(String, Vec<u8>)], end: &str) -> String {
    let hits: Vec<_> = es.iter().filter(|e| e.0.ends_with(end)).collect();
    assert_eq!(hits.len(), 1, "{end}: {:?}", es.iter().map(|e| &e.0).collect::<Vec<_>>());
    text(hits[0])
}

/// The duct of test 17: box middle (10000, 5000, 3000) mm, size 2000x400x300,
/// on a level at 2000 mm (so z counts the level height).
fn duct_model() -> (Project, u64) {
    let mut p = Project::blank();
    p.levels[0].elev = 2000.0;
    let id = p.add(0, Kind::Duct { a: p2(9000., 5000.), b: p2(11000., 5000.), w: 400., h: 300., z: 1000., sys: DuctSys::Supply });
    p.ensure_guid();
    (p, id)
}

/// Test 17. R = sqrt(1000^2+200^2+150^2) = 1030.776, D = 3R = 3092.33 mm,
/// 2.5/3.9674 = 0.63014, 1.8/3.9674 = 0.45370.
#[test]
fn o9_camera_looks_at_the_duct_box() {
    let (p, id) = duct_model();
    let es = zip_of(&p, &[defect(json!({"element_ids": [id], "position_mm": [10000.0, 5000.0], "z_mm": 3000.0}))]);
    let v = one(&es, "/viewpoint.bcfv");
    let cam = inner(&v, "PerspectiveCamera").expect("a perspective camera");
    let pos = xyz(cam, "CameraViewPoint");
    let dir = xyz(cam, "CameraDirection");
    let up = xyz(cam, "CameraUpVector");
    assert!(close(pos, [11.9486, 3.0514, 4.4030], 1e-3), "{pos:?}");
    assert!(close(dir, [-0.6301, 0.6301, -0.4537], 1e-3), "{dir:?}");
    let dot: f64 = (0..3).map(|i| up[i] * dir[i]).sum();
    assert!(dot.abs() < 1e-4 && up[2] > 0.5, "up {up:?} is not at right angles to the direction");
    assert_eq!(inner(cam, "FieldOfView").unwrap().trim(), "60");
    assert_eq!(children(&v, "Components"), ["Selection", "Visibility"]);
    assert_eq!(v.matches("<Visibility").count(), 1);
    assert_eq!(attr(&v, "Visibility", "DefaultVisibility").as_deref(), Some("true"));
    let sel = inner(&v, "Selection").unwrap();
    assert_eq!(sel.matches("<Component ").count(), 1);
    assert_eq!(attr(sel, "Component", "IfcGuid"), Some(crate::openbim::element_guid_of(&p, id)));
    let m = one(&es, "/markup.bcf");
    assert_eq!(attr(&m, "Topic", "TopicType").as_deref(), Some("Clash"));
    assert!(!es.iter().any(|e| e.0.ends_with(".png")), "no picture was drawn, so none is written");
    assert!(!m.contains("<Snapshot"));
}

/// Test 18: a budget defect has no element and no place, so no viewpoint.
#[test]
fn o9_defect_without_place_has_no_viewpoint() {
    let (p, _) = duct_model();
    let es = zip_of(&p, &[defect(json!({"code": "BUDGET_OVER", "gate": "OpenBimAndBudget", "severity": "Warning", "message": "예산 초과", "suggested_planscript": ""}))]);
    let names: Vec<&String> = es.iter().map(|e| &e.0).collect();
    assert_eq!(names.iter().filter(|n| n.ends_with("/markup.bcf")).count(), 1, "{names:?}");
    assert!(!names.iter().any(|n| n.ends_with(".bcfv") || n.ends_with(".png")), "{names:?}");
    let m = one(&es, "/markup.bcf");
    assert!(!m.contains("<Viewpoints") && !m.contains("<Viewpoint "), "{m}");
    assert!(!m.contains("(fix: )") && !m.contains("(fix:"), "{m}");
    assert_eq!(attr(&m, "Topic", "TopicType").as_deref(), Some("Issue"));
}

/// markup.xsd: Markup = Header?, Topic, Comment*, Viewpoints*; Topic in its
/// sequence; Comment = Date, Author, Comment, Viewpoint?; Header/File names the IFC.
#[test]
fn o9_markup_follows_the_schema_order() {
    let (p, id) = duct_model();
    let es = zip_of(&p, &[defect(json!({"element_ids": [id], "position_mm": [10000.0, 5000.0], "z_mm": 3000.0, "suggested_planscript": "MOVE id=1 dz=400"}))]);
    let m = one(&es, "/markup.bcf");
    assert_eq!(children(&m, "Markup"), ["Header", "Topic", "Comment", "Viewpoints"], "{m}");
    assert_eq!(children(&m, "Topic"), ["Title", "Priority", "Index", "CreationDate", "CreationAuthor", "Description"], "{m}");
    assert_eq!(children(&m, "Comment"), ["Date", "Author", "Comment", "Viewpoint"], "{m}");
    assert_eq!(children(&m, "Viewpoints"), ["Viewpoint"], "{m}");
    assert_eq!(attr(&m, "File", "IfcProject").as_deref(), Some(p.guid.as_str()));
    assert_eq!(inner(&m, "Filename"), Some("t.ifc"));
    let vp = attr(&m, "Viewpoints", "Guid").unwrap();
    assert_eq!(attr(inner(&m, "Comment").unwrap(), "Viewpoint", "Guid"), Some(vp.clone()));
    assert_eq!(attr(&one(&es, "/viewpoint.bcfv"), "VisualizationInfo", "Guid"), Some(vp));
    assert!(inner(&m, "Description").unwrap().contains("(fix: MOVE id=1 dz=400)"));
    let date = inner(&m, "CreationDate").unwrap();
    assert!(date.len() >= 20 && date.as_bytes()[4] == b'-' && date.contains('T'), "{date}");
    let version = one(&es, "bcf.version");
    assert_eq!(attr(&version, "Version", "VersionId").as_deref(), Some("2.1"));
}

/// Rule 9 (8): the same issue keeps its GUID when its words change.
#[test]
fn o9_issue_guid_keeps_when_the_words_change() {
    let (mut p, id) = duct_model();
    let other = p.add(0, Kind::Duct { a: p2(0., 0.), b: p2(3000., 0.), w: 400., h: 300., z: 1000., sys: DuctSys::Supply });
    let guid = |p: &Project, d: crate::bimcheck::BimDefect| crate::openbim::issues_from_defects(p, &[d], "t.ifc")[0].topic_guid.clone();
    let a = guid(&p, defect(json!({"element_ids": [id], "message": "첫 문구"})));
    assert_eq!(a, guid(&p, defect(json!({"element_ids": [id], "message": "다른 문구", "measured": "1mm"}))));
    assert_ne!(a, guid(&p, defect(json!({"element_ids": [other]}))));
    assert_ne!(a, guid(&p, defect(json!({"element_ids": [id], "code": "DUCT_OVER_LIMIT"}))));
    p.guid = "0000000000000000000001".into();
    assert_ne!(a, guid(&p, defect(json!({"element_ids": [id]}))));
    // two issues alike in every key still get two GUIDs
    let two = crate::openbim::issues_from_defects(&p, &[defect(json!({})), defect(json!({}))], "t.ifc");
    assert_ne!(two[0].topic_guid, two[1].topic_guid);
}

/// Rule 9 (9): 60 defects give 50 issues and the note says so.
#[test]
fn o9_sixty_defects_are_cut_to_fifty() {
    let (p, _) = duct_model();
    let es = zip_of(&p, &vec![defect(json!({"code": "BUDGET_OVER"})); 60]);
    assert_eq!(es.iter().filter(|e| e.0.ends_with("/markup.bcf")).count(), 50);
    assert!(crate::openbim::bcf_cut_note(60).unwrap().contains("전체 60개 중 50개"));
    assert_eq!(crate::openbim::bcf_cut_note(50), None);
}

/// A long message: the title is cut to 200 characters ending in `...`, and the
/// Description keeps every character (found on b80x50-10f, a 500+ character message).
#[test]
fn o9_a_long_message_keeps_a_short_title() {
    let (p, _) = duct_model();
    let long = "가나다라마".repeat(120);
    let es = zip_of(&p, &[defect(json!({"code": "BUDGET_OVER", "message": long}))]);
    let m = one(&es, "/markup.bcf");
    let title = inner(&m, "Title").unwrap();
    assert_eq!(title.chars().count(), 200, "{title}");
    assert!(title.starts_with("[BUDGET_OVER] 가나다라마") && title.ends_with("..."), "{title}");
    assert!(inner(&m, "Description").unwrap().contains(&long));
}

/// Rule 9 (4): a place and no element: the camera looks at that point, z at
/// the level height. 2 m away: 2000*0.630140 = 1260.28, 2000*0.453701 = 907.40.
#[test]
fn o9_a_point_only_defect_looks_at_the_point() {
    let mut p = Project::blank();
    p.levels[0].elev = 3000.0;
    p.ensure_guid();
    let es = zip_of(&p, &[defect(json!({"code": "SPACE_GAP", "position_mm": [1000.0, 2000.0]}))]);
    let v = one(&es, "/viewpoint.bcfv");
    let pos = xyz(&v, "CameraViewPoint");
    assert!(close(pos, [2.26028, 0.73972, 3.90740], 1e-3), "{pos:?}");
    assert!(!v.contains("<Selection"), "no element, no Selection: {v}");
}

/// The clash window: each clash is an issue on its two elements, and the camera
/// looks at the clash box (5A-3). Duct A x 0..4000, y -200..200, z 2650..2950;
/// duct B x 1800..2200, y -2000..2000, z 2750..3050. Clash box x 1800..2200,
/// y -200..200, z 2750..2950: middle (2000, 0, 2850), R = sqrt(200^2+200^2+100^2)
/// = 300, 3R = 900 is under the 2 m least distance, so D = 2000 mm.
#[test]
fn o9_clash_window_issue_looks_at_the_clash() {
    let mut p = Project::blank();
    let a = p.add(0, Kind::Duct { a: p2(0., 0.), b: p2(4000., 0.), w: 400., h: 300., z: 2800., sys: DuctSys::Supply });
    let b = p.add(0, Kind::Duct { a: p2(2000., -2000.), b: p2(2000., 2000.), w: 400., h: 300., z: 2900., sys: DuctSys::Return });
    p.ensure_guid();
    let own = crate::clash::own_solids(&p, &Default::default());
    let (found, _) = crate::clash::find(&own, &[], &crate::clash::ClashUi::default().a, &crate::clash::ClashUi::default().b, 10.0);
    assert_eq!(found.len(), 1);
    let issues = crate::openbim::issues_from_clashes(&p, &found, "t.ifc");
    let es = entries(&crate::openbim::export_bcf_zip(&issues).unwrap());
    let v = one(&es, "/viewpoint.bcfv");
    let sel = inner(&v, "Selection").unwrap();
    let mut guids: Vec<String> = sel.split("IfcGuid=\"").skip(1).map(|s| s[..s.find('"').unwrap()].to_string()).collect();
    guids.sort();
    let mut want = vec![crate::openbim::element_guid_of(&p, a), crate::openbim::element_guid_of(&p, b)];
    want.sort();
    assert_eq!(guids, want);
    let pos = xyz(&v, "CameraViewPoint");
    let dir = xyz(&v, "CameraDirection");
    let d = 2.0;
    assert!(close(pos, [2.0 + d * 0.630140, -d * 0.630140, 2.85 + d * 0.453701], 2e-3), "{pos:?}");
    // the clash point (2000, 0, 2850) mm is on the line of sight
    let m = found[0].middle();
    let to = [m[0] as f64 / 1000.0 - pos[0], m[1] as f64 / 1000.0 - pos[1], m[2] as f64 / 1000.0 - pos[2]];
    let along: f64 = (0..3).map(|i| to[i] * dir[i]).sum();
    let off: f64 = (0..3).map(|i| (to[i] - along * dir[i]).powi(2)).sum::<f64>().sqrt();
    assert!(along > 0.0 && off < 0.01, "the clash is {off} m off the line of sight");
}

/// 5A-3 (review, later 1): a 20 m wall x 0..20000 and a 500 x 500 column at
/// x 19000 clash near the wall's end, far from the wall's middle (x 10000). The
/// camera looks at the clash box x 18750..19250, y -100..100, z 0..3000: middle
/// (19000, 0, 1500), R = sqrt(250^2+100^2+1500^2) = 1523.98, D = 3R = 4571.9 mm.
/// The box of the two whole elements would put the middle 9 m away.
#[test]
fn o9_clash_camera_looks_at_the_clash_box_not_the_long_wall() {
    let mut p = Project::blank();
    p.add(0, Kind::Wall { a: p2(0., 0.), b: p2(20000., 0.), t: 200., h: 3000., wt: WallType::Int200 });
    p.add(0, Kind::Column { p: p2(19000., 0.), w: 500., d: 500., h: 3000. });
    p.ensure_guid();
    let own = crate::clash::own_solids(&p, &Default::default());
    let g = |x: crate::clash::Group| [x].into_iter().collect::<std::collections::BTreeSet<_>>();
    let (found, _) = crate::clash::find(&own, &[], &g(crate::clash::Group::Wall), &g(crate::clash::Group::Column), 10.0);
    assert_eq!(found.len(), 1);
    let c = &found[0];
    let m = c.middle();
    assert!((m[0] - 19000.).abs() < 1. && m[1].abs() < 1. && (m[2] - 1500.).abs() < 1., "{m:?}");
    let issues = crate::openbim::issues_from_clashes(&p, &found, "t.ifc");
    let es = entries(&crate::openbim::export_bcf_zip(&issues).unwrap());
    let v = one(&es, "/viewpoint.bcfv");
    let pos = xyz(&v, "CameraViewPoint");
    let dir = xyz(&v, "CameraDirection");
    let to = [0, 1, 2].map(|i| m[i] as f64 / 1000.0 - pos[i]);
    let along: f64 = (0..3).map(|i| to[i] * dir[i]).sum();
    let off: f64 = (0..3).map(|i| (to[i] - along * dir[i]).powi(2)).sum::<f64>().sqrt();
    assert!(off < 0.01, "the clash is {off} m off the line of sight");
    // the distance comes from the clash box: 3R, over the 2 m least distance
    assert!((along - 4.5719).abs() < 0.01, "distance {along} m");
    let d = 4.5719;
    assert!(close(pos, [19.0 + d * 0.630140, -d * 0.630140, 1.5 + d * 0.453701], 0.01), "{pos:?}");
    // 5A-3b: opened again, the target stays in the two elements' box. The middle
    // of that box (10000, 0, 1500) brought onto this line of sight is
    // (15427, 3573, -1073), outside it; the line is inside the box for
    // 4174..4970 mm from the camera (the y = +-250 faces), so the target is 4970 mm
    // along, about (18749, 250, 1319).
    let ids: Vec<u64> = p.elements.iter().map(|e| e.id).collect();
    let bx = crate::openbim::bcf_elements_box(&p, &ids).unwrap();
    let c3 = crate::openbim::cam3d_of_bcf(issues[0].camera.as_ref().unwrap(), Some(bx), 800.0, 600.0);
    let t = [c3.target.x, c3.target.y, c3.target.z];
    assert!((0..3).all(|k| t[k] >= bx.0[k] - 1.0 && t[k] <= bx.1[k] + 1.0), "target {t:?} outside {bx:?}");
    assert!((t[0] - 18749.).abs() < 5. && (t[1] - 250.).abs() < 5. && (t[2] - 1319.).abs() < 5., "{t:?}");
}

/// Rule 9 (10): the 3D view is a parallel projection, so its viewpoint is an
/// OrthogonalCamera. yaw -0.7854, pitch 0.4709: the eye direction is
/// (0.89117*0.70711, -0.89117*0.70711, 0.45370) = (0.63015, -0.63015, 0.45370).
/// 600 px high at 0.2 px/mm is 3000 mm, 3 m.
#[test]
fn o9_current_3d_view_is_orthogonal() {
    let (p, id) = duct_model();
    let cam = crate::view3d::Cam3d { yaw: -0.7854, pitch: 0.4709, target: crate::view3d::v3(10000., 5000., 3000.), scale: 0.2 };
    let issue = crate::openbim::issue_of_view(&p, &cam, 600.0, &[id], "t.ifc");
    let es = entries(&crate::openbim::export_bcf_zip(&[issue]).unwrap());
    let v = one(&es, "/viewpoint.bcfv");
    assert!(!v.contains("PerspectiveCamera"), "{v}");
    let cam = inner(&v, "OrthogonalCamera").expect("an orthogonal camera");
    assert!(close(xyz(cam, "CameraDirection"), [-0.63015, 0.63015, -0.45370], 1e-3));
    assert!(close(xyz(cam, "CameraViewPoint"), [16.3015, -1.3015, 7.5370], 2e-3), "{:?}", xyz(cam, "CameraViewPoint"));
    let up = xyz(cam, "CameraUpVector");
    assert!(close(up, [-0.45370 * 0.70711, 0.45370 * 0.70711, 0.89117], 1e-3), "{up:?}");
    let s: f64 = inner(cam, "ViewToWorldScale").unwrap().trim().parse().unwrap();
    assert!((s - 3.0).abs() < 1e-3, "{s}");
    assert_eq!(attr(inner(&v, "Selection").unwrap(), "Component", "IfcGuid"), Some(crate::openbim::element_guid_of(&p, id)));
}

/// 5A-3 (review, later 14, mutants N19 and N22): an element named three times
/// is selected once; the same issue on another storey has a GUID of its own,
/// which does not change when the first storey's issue comes or goes.
#[test]
fn f5a3_selection_once_and_a_storey_keeps_its_issue_guid() {
    let (mut p, id) = duct_model();
    p.levels.push(Level { name: "2F".into(), elev: 6000., height: 4000. });
    let issues = crate::openbim::issues_from_defects(&p, &[defect(json!({"element_ids": [id, id, id]}))], "t.ifc");
    assert_eq!(issues[0].selection_guids, [crate::openbim::element_guid_of(&p, id)]);
    let on = |l: usize| defect(json!({"level": l, "position_mm": [1000.0, 1000.0]}));
    let alone = crate::openbim::issues_from_defects(&p, &[on(1)], "t.ifc")[0].topic_guid.clone();
    let both = crate::openbim::issues_from_defects(&p, &[on(0), on(1)], "t.ifc");
    assert_eq!(both[1].topic_guid, alone);
    assert_ne!(both[0].topic_guid, both[1].topic_guid);
}
