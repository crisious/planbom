//! Stage 5 O10: reading BCF 2.1 files. The files here are written by hand in
//! the shapes other programs write (work order tests 19 to 23, and five
//! foreign shapes); numbers are checked against hand calculations.

use crate::model::*;
use crate::openbim::{import_bcf, BcfCamera};

fn zip(entries: &[(&str, &str)]) -> Vec<u8> {
    let e: Vec<(&str, &[u8])> = entries.iter().map(|(n, t)| (*n, t.as_bytes())).collect();
    crate::ziputil::build_stored_zip(&e, None).unwrap()
}

const VERSION: &str = r#"<?xml version="1.0" encoding="UTF-8"?><Version VersionId="2.1"><DetailedVersion>2.1</DetailedVersion></Version>"#;
const G: &str = "11111111-2222-4333-8444-555555555555";

fn vp(guid: &str, sel: &[&str]) -> String {
    let s: String = sel.iter().map(|g| format!("<Component IfcGuid=\"{g}\"/>")).collect();
    let s = if s.is_empty() { String::new() } else { format!("<Selection>{s}</Selection>") };
    format!(r#"<?xml version="1.0" encoding="UTF-8"?><VisualizationInfo Guid="{guid}"><Components>{s}<Visibility DefaultVisibility="true"/></Components><PerspectiveCamera><CameraViewPoint><X>12.5</X><Y>2.5</Y><Z>4.8</Z></CameraViewPoint><CameraDirection><X>-0.630141</X><Y>0.630141</Y><Z>-0.453701</Z></CameraDirection><CameraUpVector><X>-0.319</X><Y>0.319</Y><Z>0.892</Z></CameraUpVector><FieldOfView>60</FieldOfView></PerspectiveCamera></VisualizationInfo>"#)
}

/// Test 19. pitch = asin(0.453701) = 0.4709, yaw = atan2(-0.630141, 0.630141) = -pi/4.
/// D = sqrt(2.5^2+2.5^2+1.8^2) = 3.96737 m, seen width 2*3.96737*tan 30 = 4.58112 m,
/// 800 / 4581.12 = 0.17463 px/mm. The box middle (10, 5, 3) m is on the line of sight.
#[test]
fn o10_bcf_camera_to_the_3d_view() {
    let cam = BcfCamera::Perspective { pos: [12.5, 2.5, 4.8], dir: [-0.630141, 0.630141, -0.453701], up: [0.0, 0.0, 1.0], fov_deg: 60.0 };
    let c = crate::openbim::cam3d_of_bcf(&cam, Some(([9000.0, 4000.0, 2000.0], [11000.0, 6000.0, 4000.0])), 800.0, 600.0);
    assert!((c.yaw + 0.7854).abs() < 1e-4, "{}", c.yaw);
    assert!((c.pitch - 0.4709).abs() < 1e-4, "{}", c.pitch);
    assert!((c.target.x - 10000.0).abs() < 1.0 && (c.target.y - 5000.0).abs() < 1.0 && (c.target.z - 3000.0).abs() < 1.0, "{:?}", c.target);
    assert!((c.scale - 0.17463).abs() < 1e-4, "{}", c.scale);
    // no element: 10 m in front of the camera
    let c = crate::openbim::cam3d_of_bcf(&cam, None, 800.0, 600.0);
    assert!((c.target.x - (12500.0 - 6301.41)).abs() < 1.0 && (c.target.z - (4800.0 - 4537.01)).abs() < 1.0, "{:?}", c.target);
    // orthogonal: 600 px high over 3 m is 0.2 px/mm
    let o = BcfCamera::Orthogonal { pos: [12.5, 2.5, 4.8], dir: [-0.630141, 0.630141, -0.453701], up: [0.0, 0.0, 1.0], view_to_world_scale: 3.0 };
    assert!((crate::openbim::cam3d_of_bcf(&o, None, 800.0, 600.0).scale - 0.2).abs() < 1e-5);
}

/// Test 20: looking straight down with up (0, 1, 0): pitch pi/2 kept to the
/// view's 1.55 (5A-3), yaw atan2(-1, 0) = -pi/2, and the screen right is
/// (-sin y, cos y, 0) = (1, 0, 0).
#[test]
fn o10_camera_looking_straight_down() {
    let cam = BcfCamera::Perspective { pos: [0.0, 0.0, 10.0], dir: [0.0, 0.0, -1.0], up: [0.0, 1.0, 0.0], fov_deg: 60.0 };
    let c = crate::openbim::cam3d_of_bcf(&cam, None, 800.0, 600.0);
    assert!((c.pitch - 1.55).abs() < 1e-6 && (c.yaw + 1.5708).abs() < 1e-4, "{} {}", c.pitch, c.yaw);
    let r = c.right();
    assert!((r.x - 1.0).abs() < 1e-5 && r.y.abs() < 1e-5 && r.z.abs() < 1e-5, "{r:?}");
    // the screen up stays on the side of the file's up (0, 1, 0)
    assert!(c.up().y > 0.99, "{:?}", c.up());
}

/// 5A-3 (review, later 5): looking straight up with up (0, 1, 0). The camera
/// looks along +z, so the screen right is dir x up = (0,0,1) x (0,1,0) = (-1, 0, 0),
/// yaw = atan2(1, 0) = pi/2, and the pitch -pi/2 is kept to the view's -1.5.
/// The old yaw -pi/2 turned the picture by pi. A slanting view that is too
/// steep is kept to the range too, with its yaw as it was.
#[test]
fn o10_camera_looking_straight_up_is_not_turned() {
    let cam = BcfCamera::Perspective { pos: [0.0, 0.0, 0.0], dir: [0.0, 0.0, 1.0], up: [0.0, 1.0, 0.0], fov_deg: 60.0 };
    let c = crate::openbim::cam3d_of_bcf(&cam, None, 800.0, 600.0);
    assert!((c.pitch + 1.5).abs() < 1e-6 && (c.yaw - 1.5708).abs() < 1e-4, "{} {}", c.pitch, c.yaw);
    let r = c.right();
    assert!((r.x + 1.0).abs() < 1e-5 && r.y.abs() < 1e-5, "{r:?}");
    assert!(c.up().y > 0.99, "{:?}", c.up());
    // the same up from the app's own export (3D view at pitch -1.5) reads back the same
    let back = crate::view3d::Cam3d { yaw: 1.2, pitch: -1.5, target: crate::view3d::v3(0., 0., 0.), scale: 0.1 };
    let issue = crate::openbim::issue_of_view(&Project::blank(), &back, 600.0, &[], "t.ifc");
    let again = crate::openbim::cam3d_of_bcf(issue.camera.as_ref().unwrap(), None, 800.0, 600.0);
    assert!((again.yaw - 1.2).abs() < 1e-3 && (again.pitch + 1.5).abs() < 1e-3, "{} {}", again.yaw, again.pitch);
    let steep = BcfCamera::Perspective { pos: [0.0, 0.0, 0.0], dir: [0.001, 0.0, 0.9999995], up: [-1.0, 0.0, 0.0], fov_deg: 60.0 };
    let s = crate::openbim::cam3d_of_bcf(&steep, None, 800.0, 600.0);
    assert!((s.pitch + 1.5).abs() < 1e-6 && (s.yaw.abs() - std::f32::consts::PI).abs() < 1e-3, "{} {}", s.pitch, s.yaw);
}

/// Test 21: three viewpoints, two comments (the first `<Comment />`, on v1), the
/// title in character references, and only a document has a description.
/// 48176 = BC30 = 배, 44288 = AD00 = 관, 0x41 = A.
#[test]
fn o10_several_viewpoints_and_an_empty_comment() {
    let markup = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?><Markup><Topic Guid="{G}" TopicType="Issue" TopicStatus="Open"><Title>&#48176;&#44288; &#x41;</Title><CreationDate>2026-12-01T10:00:00Z</CreationDate><CreationAuthor>a@example.com</CreationAuthor><DocumentReference isExternal="true"><ReferencedDocument>x.pdf</ReferencedDocument><Description>DOCDESC</Description></DocumentReference></Topic>
<Comment Guid="c1"><Date>2026-12-01T10:00:00Z</Date><Author>a</Author><Comment /><Viewpoint Guid="v1"/></Comment>
<Comment Guid="c2"><Date>2026-12-02T10:00:00Z</Date><Author>b</Author><Comment>두 번째</Comment></Comment>
<Viewpoints Guid="v1"><Viewpoint>viewpoint.bcfv</Viewpoint></Viewpoints><Viewpoints Guid="v2"><Viewpoint>v2.bcfv</Viewpoint></Viewpoints><Viewpoints Guid="v3"><Viewpoint>v3.bcfv</Viewpoint></Viewpoints></Markup>"#
    );
    let f = zip(&[("bcf.version", VERSION), (&format!("{G}/markup.bcf"), &markup), (&format!("{G}/viewpoint.bcfv"), &vp("v1", &[])), (&format!("{G}/v2.bcfv"), &vp("v2", &[])), (&format!("{G}/v3.bcfv"), &vp("v3", &[]))]);
    let imp = import_bcf(&f).unwrap();
    assert_eq!(imp.topics.len(), 1);
    let t = &imp.topics[0];
    assert_eq!(t.viewpoints.iter().map(|v| v.guid.as_str()).collect::<Vec<_>>(), ["v1", "v2", "v3"]);
    assert!(t.viewpoints.iter().all(|v| v.camera.is_some()));
    assert_eq!(t.comments.len(), 2);
    assert_eq!((t.comments[0].comment.as_str(), t.comments[0].viewpoint_guid.as_str()), ("", "v1"));
    assert_eq!((t.comments[1].comment.as_str(), t.comments[1].viewpoint_guid.as_str()), ("두 번째", ""));
    assert_eq!(t.title, "배관 A");
    assert_eq!(t.description, "");
    assert!(imp.warnings.is_empty(), "{:?}", imp.warnings);
}

/// Test 22: everything in an `outer/` folder, with a Documents folder beside.
#[test]
fn o10_outer_folder_and_documents() {
    let markup = format!(
        r#"<Markup><Topic Guid="{G}"><Title>바깥 폴더</Title><CreationDate>2026-12-01T10:00:00Z</CreationDate><CreationAuthor>a</CreationAuthor></Topic><Comment Guid="c1"><Date>d</Date><Author>a</Author><Comment>1</Comment></Comment><Comment Guid="c2"><Date>d</Date><Author>a</Author><Comment>2</Comment></Comment></Markup>"#
    );
    let f = zip(&[("outer/bcf.version", VERSION), (&format!("outer/{G}/markup.bcf"), &markup), ("outer/Documents/a.pdf", "%PDF-1.4"), ("outer/Documents/markup.txt", "x")]);
    let imp = import_bcf(&f).unwrap();
    assert_eq!(imp.topics.len(), 1);
    assert_eq!(imp.topics[0].title, "바깥 폴더");
    assert_eq!(imp.topics[0].comments.len(), 2);
    assert_eq!(imp.version, "2.1");
}

/// Test 23: one GUID of this model and one it does not have; and a topic of another project.
#[test]
fn o10_elements_the_model_does_not_have() {
    let mut p = Project::blank();
    let id = p.add(0, Kind::Duct { a: p2(0., 0.), b: p2(3000., 0.), w: 400., h: 300., z: 2800., sys: DuctSys::Supply });
    p.ensure_guid();
    let mine = crate::openbim::element_guid_of(&p, id);
    let markup = format!(r#"<Markup><Header><File IfcProject="{}"><Filename>m.ifc</Filename></File></Header><Topic Guid="{G}"><Title>t</Title></Topic><Viewpoints Guid="v1"><Viewpoint>viewpoint.bcfv</Viewpoint></Viewpoints></Markup>"#, p.guid);
    let f = zip(&[("bcf.version", VERSION), (&format!("{G}/markup.bcf"), &markup), (&format!("{G}/viewpoint.bcfv"), &vp("v1", &[&mine, "0000000000000000000000"]))]);
    let t = &import_bcf(&f).unwrap().topics[0];
    let (found, notes) = crate::openbim::bcf_attach(&p, t, 0);
    assert_eq!(found, [id]);
    assert_eq!(notes, ["이 모델에 없는 요소 1개"]);
    // GUIDs are told apart by case
    let mut lower = t.clone();
    lower.viewpoints[0].selection = vec![mine.to_lowercase()];
    if mine.to_lowercase() != mine {
        assert!(crate::openbim::bcf_attach(&p, &lower, 0).0.is_empty());
    }
    let mut other = t.clone();
    other.ifc_project = "1111111111111111111111".into();
    assert!(crate::openbim::bcf_attach(&p, &other, 0).1.contains(&"다른 프로젝트의 이슈일 수 있음".to_string()));
}

/// A file PlanBOM writes reads back with the same elements, viewpoints and comments.
#[test]
fn o10_our_file_reads_back_the_same() {
    let mut p = Project::blank();
    p.levels[0].elev = 2000.0;
    let a = p.add(0, Kind::Duct { a: p2(0., 0.), b: p2(4000., 0.), w: 400., h: 300., z: 800., sys: DuctSys::Supply });
    let b = p.add(0, Kind::Duct { a: p2(2000., -2000.), b: p2(2000., 2000.), w: 400., h: 300., z: 900., sys: DuctSys::Return });
    p.ensure_guid();
    let card = crate::bimcheck::evaluate_bim_gates(&p, &Default::default());
    let issues = crate::openbim::issues_from_defects(&p, &card.defects, "m.ifc");
    assert!(issues.iter().any(|i| i.camera.is_some() && !i.comments.is_empty()), "{issues:?}");
    let imp = import_bcf(&crate::openbim::export_bcf_zip(&issues).unwrap()).unwrap();
    assert_eq!(imp.version, "2.1");
    assert!(imp.warnings.is_empty(), "{:?}", imp.warnings);
    assert_eq!(imp.topics.len(), issues.len());
    for i in &issues {
        let t = imp.topics.iter().find(|t| t.guid == i.topic_guid).expect("same topic GUID");
        assert_eq!((t.title.as_str(), t.topic_type.as_str(), t.priority.as_str(), t.ifc_project.as_str()), (i.title.as_str(), i.topic_type.as_str(), i.priority.as_str(), p.guid.as_str()));
        assert_eq!(t.comments.iter().map(|c| (c.author.clone(), c.comment.clone())).collect::<Vec<_>>(), i.comments);
        assert_eq!(t.viewpoints.len(), usize::from(i.camera.is_some()));
        if let (Some(v), Some(cam)) = (t.viewpoints.first(), &i.camera) {
            assert_eq!(v.selection, i.selection_guids);
            assert!(t.comments.iter().all(|c| c.viewpoint_guid == v.guid));
            let (BcfCamera::Perspective { pos: p1, dir: d1, .. }, Some(BcfCamera::Perspective { pos: p2, dir: d2, .. })) = (cam, &v.camera) else { panic!() };
            assert!((0..3).all(|k| (p1[k] - p2[k]).abs() < 1e-4 && (d1[k] - d2[k]).abs() < 1e-5));
        }
    }
    let (found, notes) = crate::openbim::bcf_attach(&p, imp.topics.iter().find(|t| !t.viewpoints.is_empty()).unwrap(), 0);
    assert!(notes.is_empty(), "{notes:?}");
    assert!(found.iter().all(|id| [a, b].contains(id)) && !found.is_empty());
}

/// Five shapes other programs write.
#[test]
fn o10_five_shapes_other_programs_write() {
    // 1. an older layout: no Viewpoints in the markup, only viewpoint.bcfv and snapshot.png
    let png = [&b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR\0\0\0\x10\0\0\0\x10"[..], &[8, 2, 0, 0, 0]].concat();
    let m1 = format!(r#"<?xml version="1.0" encoding="UTF-8"?><Markup><Topic Guid="{G}"><Title>old</Title></Topic></Markup>"#);
    let mut e: Vec<(String, Vec<u8>)> = vec![("bcf.version".into(), br#"<Version VersionId="2.0"/>"#.to_vec()), (format!("{G}/markup.bcf"), m1.into_bytes()), (format!("{G}/viewpoint.bcfv"), vp("v1", &["0123456789ABCDEFGHIJKL"]).into_bytes()), (format!("{G}/snapshot.png"), png.clone())];
    let refs: Vec<(&str, &[u8])> = e.iter().map(|(n, b)| (n.as_str(), b.as_slice())).collect();
    let imp = import_bcf(&crate::ziputil::build_stored_zip(&refs, None).unwrap()).unwrap();
    let t = &imp.topics[0];
    assert_eq!((t.viewpoints.len(), t.viewpoints[0].selection.len(), t.viewpoints[0].snapshot.len()), (1, 1, png.len()));
    assert!(imp.warnings.iter().any(|w| w.contains("2.1만 확인함")), "{:?}", imp.warnings);

    // 2. namespace prefixes, a BOM, CRLF, xsi attributes and labels
    let m2 = format!("\u{FEFF}<?xml version=\"1.0\" encoding=\"utf-8\"?>\r\n<bcf:Markup xmlns:bcf=\"http://x\" xmlns:xsi=\"http://www.w3.org/2001/XMLSchema-instance\">\r\n<bcf:Topic Guid=\"{G}\" TopicType=\"Clash\" TopicStatus=\"Active\">\r\n<bcf:Title>prefixed</bcf:Title>\r\n<bcf:Labels>MEP</bcf:Labels><bcf:Labels>L2</bcf:Labels>\r\n<bcf:ModifiedDate>2026-12-03T00:00:00+09:00</bcf:ModifiedDate><bcf:AssignedTo>b@example.com</bcf:AssignedTo></bcf:Topic>\r\n</bcf:Markup>");
    let t = &import_bcf(&zip(&[("bcf.version", VERSION), (&format!("{G}/markup.bcf"), &m2)])).unwrap().topics[0];
    assert_eq!((t.title.as_str(), t.topic_type.as_str(), t.status.as_str()), ("prefixed", "Clash", "Active"));
    assert_eq!(t.labels, ["MEP", "L2"]);
    assert_eq!((t.modified_date.as_str(), t.assigned_to.as_str()), ("2026-12-03T00:00:00+09:00", "b@example.com"));

    // 3. an orthogonal camera, several files in the Header, a viewpoint file of its own name
    let m3 = format!(r#"<Markup><Header><File IfcProject="0AAAAAAAAAAAAAAAAAAAAA" isExternal="true"><Filename>a.ifc</Filename></File><File><Filename>b.ifc</Filename></File></Header><Topic Guid="{G}"><Title>ortho</Title></Topic><Viewpoints Guid="v9"><Viewpoint>Viewpoint_v9.bcfv</Viewpoint><Snapshot>Snapshot_v9.png</Snapshot></Viewpoints></Markup>"#);
    let v3 = r#"<VisualizationInfo Guid="v9"><Components><Visibility DefaultVisibility="false"><Exceptions><Component IfcGuid="0123456789ABCDEFGHIJKL"/></Exceptions></Visibility></Components><OrthogonalCamera><CameraViewPoint><X>1</X><Y>2</Y><Z>3</Z></CameraViewPoint><CameraDirection><X>0</X><Y>0</Y><Z>-1</Z></CameraDirection><CameraUpVector><X>0</X><Y>1</Y><Z>0</Z></CameraUpVector><ViewToWorldScale>25.5</ViewToWorldScale></OrthogonalCamera></VisualizationInfo>"#;
    let imp = import_bcf(&zip(&[("bcf.version", VERSION), (&format!("{G}/markup.bcf"), &m3), (&format!("{G}/Viewpoint_v9.bcfv"), v3)])).unwrap();
    let t = &imp.topics[0];
    assert_eq!(t.ifc_project, "0AAAAAAAAAAAAAAAAAAAAA");
    let v = &t.viewpoints[0];
    assert_eq!((v.visibility_default, v.exceptions.len(), v.snapshot.len()), (Some(false), 1, 0));
    assert!(matches!(v.camera, Some(BcfCamera::Orthogonal { view_to_world_scale, .. }) if (view_to_world_scale - 25.5).abs() < 1e-9));

    // 4. CDATA and comments in the text, single quotes, two topics
    let m4 = |g: &str, title: &str| format!("<Markup><!-- made by X --><Topic Guid='{g}'><Title><![CDATA[{title} <&>]]></Title><Description>a &amp; b</Description></Topic></Markup>");
    let g2 = "22222222-2222-4333-8444-555555555555";
    let imp = import_bcf(&zip(&[("bcf.version", VERSION), (&format!("{G}/markup.bcf"), &m4(G, "첫")), (&format!("{g2}/markup.bcf"), &m4(g2, "둘"))])).unwrap();
    assert_eq!(imp.topics.iter().map(|t| t.title.as_str()).collect::<Vec<_>>(), ["첫 <&>", "둘 <&>"]);
    assert_eq!(imp.topics[0].description, "a & b");

    // 5. deflated entries inside a folder, as some programs zip a folder
    use std::io::Write;
    let deflate = |b: &[u8]| {
        let mut d = flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::default());
        d.write_all(b).unwrap();
        d.finish().unwrap()
    };
    let files = [("proj/bcf.version".to_string(), VERSION.as_bytes().to_vec()), (format!("proj/{G}/markup.bcf"), m1_deflated_markup().into_bytes()), (format!("proj/{G}/viewpoint.bcfv"), vp("v1", &[]).into_bytes())];
    let mut out = vec![];
    let mut central = vec![];
    for (name, data) in &files {
        let c = deflate(data);
        let crc = crate::ziputil::crc32_ieee(data);
        let off = out.len() as u32;
        let head = |sig: &[u8], central: bool| {
            let mut h = sig.to_vec();
            if central {
                h.extend_from_slice(&20u16.to_le_bytes());
            }
            for v in [20u16, 0, 8, 0, 33] {
                h.extend_from_slice(&v.to_le_bytes());
            }
            for v in [crc, c.len() as u32, data.len() as u32] {
                h.extend_from_slice(&v.to_le_bytes());
            }
            h.extend_from_slice(&(name.len() as u16).to_le_bytes());
            h.extend_from_slice(&0u16.to_le_bytes());
            if central {
                for v in [0u16, 0, 0] {
                    h.extend_from_slice(&v.to_le_bytes());
                }
                h.extend_from_slice(&0u32.to_le_bytes());
                h.extend_from_slice(&off.to_le_bytes());
            }
            h.extend_from_slice(name.as_bytes());
            h
        };
        out.extend(head(b"PK\x03\x04", false));
        out.extend(&c);
        central.extend(head(b"PK\x01\x02", true));
    }
    let cd_off = out.len() as u32;
    out.extend(&central);
    out.extend_from_slice(b"PK\x05\x06\0\0\0\0");
    out.extend_from_slice(&(files.len() as u16).to_le_bytes());
    out.extend_from_slice(&(files.len() as u16).to_le_bytes());
    out.extend_from_slice(&(central.len() as u32).to_le_bytes());
    out.extend_from_slice(&cd_off.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    let imp = import_bcf(&out).unwrap();
    assert_eq!((imp.topics.len(), imp.topics[0].title.as_str(), imp.topics[0].viewpoints.len(), imp.version.as_str()), (1, "deflated", 1, "2.1"));
    e.clear();
}

fn m1_deflated_markup() -> String {
    format!(r#"<Markup><Topic Guid="{G}"><Title>deflated</Title></Topic><Viewpoints Guid="v1"><Viewpoint>viewpoint.bcfv</Viewpoint></Viewpoints></Markup>"#)
}

/// Limits: nesting, DOCTYPE entities, text length, picture size, and no topic.
#[test]
fn o10_limits_of_a_bcf_file() {
    let g2 = "22222222-2222-4333-8444-555555555555";
    let deep = format!("<Markup><Topic Guid=\"{g2}\"><Title>{}x{}</Title></Topic></Markup>", "<a>".repeat(70), "</a>".repeat(70));
    let ent = format!("<!DOCTYPE Markup [<!ENTITY e \"EXPANDED\">]><Markup><Topic Guid=\"{G}\"><Title>&e;{}</Title></Topic><Viewpoints Guid=\"v1\"><Viewpoint>viewpoint.bcfv</Viewpoint><Snapshot>snapshot.png</Snapshot></Viewpoints></Markup>", "가".repeat(600));
    let big = [&b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR\0\0\x23\x28\0\0\0\x10"[..], &[8, 2, 0, 0, 0]].concat();
    let e: Vec<(String, Vec<u8>)> = vec![
        ("bcf.version".into(), VERSION.as_bytes().to_vec()),
        (format!("{g2}/markup.bcf"), deep.into_bytes()),
        (format!("{G}/markup.bcf"), ent.into_bytes()),
        (format!("{G}/viewpoint.bcfv"), vp("v1", &[]).into_bytes()),
        (format!("{G}/snapshot.png"), big),
    ];
    let refs: Vec<(&str, &[u8])> = e.iter().map(|(n, b)| (n.as_str(), b.as_slice())).collect();
    let imp = import_bcf(&crate::ziputil::build_stored_zip(&refs, None).unwrap()).unwrap();
    assert_eq!(imp.topics.len(), 1, "the too deep markup is left out");
    let t = &imp.topics[0];
    assert!(t.title.starts_with("&e;") && !t.title.contains("EXPANDED"));
    assert_eq!(t.title.chars().count(), crate::openbim::BCF_MAX_TITLE);
    assert!(t.viewpoints[0].snapshot.is_empty(), "9000 px wide is too wide");
    let w = imp.warnings.join(" | ");
    assert!(w.contains("깊음") && w.contains("500자") && w.contains("8192"), "{w}");
    // no markup.bcf folder at all
    assert!(import_bcf(&zip(&[("bcf.version", VERSION), ("Documents/a.txt", "x")])).unwrap_err().contains("이슈가 없음"));
}

/// 5A-3 (review, must fix): `&` and then a character of more than one byte made
/// `unescape` cut that character in two and panic. The review's three strings,
/// and `&` before Hangul, a Latin accent, U+FFFD, U+FFFF and an emoji at each
/// place up to past the 12 bytes looked at for `;`.
#[test]
fn f5a3_amp_before_a_wide_character_reads_without_a_panic() {
    use crate::xmlmini::{parse, unescape};
    assert_eq!(parse("<a>&amp;가나다라마바사</a>").unwrap().text, "&가나다라마바사");
    assert_eq!(parse("<a>&가나다라마바사</a>").unwrap().text, "&가나다라마바사");
    assert_eq!(parse("<a t=\"&가나다라마바\"/>").unwrap().attr("t"), Some("&가나다라마바"));
    for pre in 0..14 {
        for ch in ["가", "é", "\u{FFFD}", "\u{FFFF}", "😀"] {
            let raw = format!("&{}{}", "a".repeat(pre), ch.repeat(6));
            assert_eq!(unescape(&raw), raw, "{pre} {ch}");
            let named = format!("&amp;{}{}&lt;", "a".repeat(pre), ch.repeat(6));
            assert_eq!(unescape(&named), format!("&{}{}<", "a".repeat(pre), ch.repeat(6)), "{pre} {ch}");
        }
    }
    // a reference still ends at its `;`
    assert_eq!(unescape("&#48176;&#x1F600;&amp;"), "배😀&");
}

/// 5A-3: the review's two files, as written (stored here, deflated there; the
/// markup bytes are the same). 28: a valid BCF 2.1 title `전기&amp;통신실 확인`;
/// 16: a bare `&` before Hangul in an attribute and the title, kept as written.
#[test]
fn f5a3_the_review_files_16_and_28_read() {
    let v28 = r#"<?xml version="1.0" encoding="UTF-8"?><Version VersionId="2.1"><DetailedVersion>2.1</DetailedVersion></Version>"#;
    let m28 = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<Markup><Topic Guid=\"000005a3-0000-4000-8000-00000000001f\" TopicType=\"Clash\" TopicStatus=\"Open\"><Title>전기&amp;통신실 확인</Title><CreationDate>2026-12-31T00:00:00Z</CreationDate><CreationAuthor>rv</CreationAuthor></Topic></Markup>";
    let imp = import_bcf(&zip(&[("bcf.version", v28), ("000005a3-0000-4000-8000-00000000001f/markup.bcf", m28)])).unwrap();
    assert_eq!(imp.topics.len(), 1);
    assert_eq!(imp.topics[0].title, "전기&통신실 확인");
    let m16 = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<Markup><Topic Guid=\"000005a3-0000-4000-8000-000000000011\" TopicType=\"Issue\" TopicStatus=\"&가나다라마\"><Title>R&가나다라마바 배관</Title><CreationDate>2026-12-31T00:00:00Z</CreationDate><CreationAuthor>rv</CreationAuthor></Topic></Markup>";
    let imp = import_bcf(&zip(&[("bcf.version", &format!("{v28}\n")), ("000005a3-0000-4000-8000-000000000011/markup.bcf", m16)])).unwrap();
    assert_eq!(imp.topics.len(), 1);
    assert_eq!((imp.topics[0].status.as_str(), imp.topics[0].title.as_str()), ("&가나다라마", "R&가나다라마바 배관"));
}

/// 5A-3: titles, descriptions, comments and storey names with `&`, `<`, `>`,
/// quotes, Hangul and emoji are written and read back the same; a room name of
/// the same kind comes back from IFC and stays in the COBie Space.
#[test]
fn f5a3_text_with_amp_lt_hangul_and_emoji_round_trips() {
    let words = ["전기&통신실 <B1> 확인 🔌", "a&b<c>d\"e'f 가&나", "&amp; 그대로 😀&#48176;", "&가나다라마바사아자차", "R&é\u{FFFD}😀😀😀"];
    let issues: Vec<crate::openbim::BcfIssue> = words
        .iter()
        .enumerate()
        .map(|(i, w)| crate::openbim::BcfIssue {
            topic_guid: crate::openbim::deterministic_uuid(&format!("f5a3-{i}")),
            title: w.to_string(),
            priority: "Normal".into(),
            status: "Open".into(),
            description: format!("설명 {w}"),
            author: format!("{w}@example.com"),
            level_name: format!("층 {w}"),
            overlap_mm: None,
            topic_type: "Issue".into(),
            point_mm: None,
            camera: Some(crate::openbim::bcf_camera_for_box([0.0; 3], [1000.0; 3])),
            selection_guids: vec![],
            snapshot_png: vec![],
            comments: vec![(w.to_string(), format!("의견 {w}"))],
            ifc_project: String::new(),
            ifc_file: format!("{w}.ifc"),
        })
        .collect();
    let imp = import_bcf(&crate::openbim::export_bcf_zip(&issues).unwrap()).unwrap();
    assert_eq!(imp.topics.len(), words.len());
    for (t, w) in imp.topics.iter().zip(words) {
        assert_eq!(t.title, w);
        assert!(t.description.starts_with(&format!("설명 {w}")), "{:?}", t.description);
        assert_eq!(t.author, format!("{w}@example.com"));
        assert_eq!(t.comments.len(), 1);
        assert_eq!((t.comments[0].author.as_str(), t.comments[0].comment.as_str()), (w, format!("의견 {w}").as_str()));
    }
    // a room name through IFC, and into COBie
    let mut p = Project::blank();
    p.levels = vec![Level { name: "1F".into(), elev: 0., height: 4000. }];
    for (i, w) in words.iter().enumerate() {
        let x = i as f32 * 5000.;
        p.add(0, Kind::Room { a: p2(x, 0.), b: p2(x + 4000., 4000.), name: w.to_string(), num: format!("{}-{i}", w.chars().take(3).collect::<String>()) });
    }
    let back = crate::openbim::import_ifc(&crate::openbim::export_ifc4(&p, "t")).unwrap();
    let rooms = |q: &Project| -> Vec<(String, String)> {
        let mut v: Vec<(String, String)> = q.elements.iter().filter_map(|e| if let Kind::Room { name, num, .. } = &e.kind { Some((name.clone(), num.clone())) } else { None }).collect();
        v.sort();
        v
    };
    assert_eq!(rooms(&back), rooms(&p));
    let (_, json) = crate::openbim::export_cobie24_json(&p, "t", "2027-01-05T09:30:00Z");
    let v: serde_json::Value = serde_json::from_str(&json).unwrap();
    let mut desc: Vec<String> = v["sheets"]["Space"].as_array().unwrap().iter().map(|r| r["Description"].as_str().unwrap().to_string()).collect();
    desc.sort();
    let mut want: Vec<String> = words.iter().map(|w| w.to_string()).collect();
    want.sort();
    assert_eq!(desc, want);
}

/// 5A-3 (review, later 2 and 12): when no topic is left, the error says why
/// (too deep, a password, a UTF-16 file); a file with no markup.bcf at all
/// keeps the old words.
#[test]
fn f5a3_no_topic_left_tells_why() {
    let deep = format!("<Markup><Topic Guid=\"{G}\"><Title>{}x{}</Title></Topic></Markup>", "<a>".repeat(70), "</a>".repeat(70));
    let e = import_bcf(&zip(&[("bcf.version", VERSION), (&format!("{G}/markup.bcf"), &deep)])).unwrap_err();
    assert!(e.contains("이슈가 없음") && e.contains("뺀 까닭") && e.contains("깊음"), "{e}");
    // a password: bit 0 of the flags, in the local and the central header
    let mut z = zip(&[("bcf.version", VERSION), (&format!("{G}/markup.bcf"), "<Markup><Topic Guid=\"g\"><Title>t</Title></Topic></Markup>")]);
    for sig in [[0x50u8, 0x4b, 0x03, 0x04], [0x50, 0x4b, 0x01, 0x02]] {
        let at: Vec<usize> = (0..z.len() - 4).filter(|&i| z[i..i + 4] == sig).collect();
        for i in at {
            z[i + if sig[2] == 3 { 6 } else { 8 }] |= 1;
        }
    }
    let e = import_bcf(&z).unwrap_err();
    assert!(e.contains("뺀 까닭") && e.contains("암호"), "{e}");
    // UTF-16 markup (with and without the byte order mark)
    let text = format!("<?xml version=\"1.0\" encoding=\"UTF-16\"?><Markup><Topic Guid=\"{G}\"><Title>t</Title></Topic></Markup>");
    let le: Vec<u8> = text.encode_utf16().flat_map(|u| u.to_le_bytes()).collect();
    for bytes in [[&[0xFFu8, 0xFE][..], &le].concat(), le.clone()] {
        let e: Vec<(String, Vec<u8>)> = vec![("bcf.version".into(), VERSION.as_bytes().to_vec()), (format!("{G}/markup.bcf"), bytes)];
        let refs: Vec<(&str, &[u8])> = e.iter().map(|(n, b)| (n.as_str(), b.as_slice())).collect();
        let err = import_bcf(&crate::ziputil::build_stored_zip(&refs, None).unwrap()).unwrap_err();
        assert!(err.contains("UTF-16 글은 읽지 않음") && !err.contains("따옴표"), "{err}");
    }
    assert_eq!(import_bcf(&zip(&[("bcf.version", VERSION), ("Documents/a.txt", "x")])).unwrap_err(), "BCF 이슈가 없음 (markup.bcf가 있는 폴더 없음)");
}

/// 5A-3 (review, later 3): a BCF 3.0 topic keeps its comments and viewpoints
/// under Topic (Comments/Comment, Viewpoints/ViewPoint) and its labels in
/// Labels/Label; they are read as the 2.1 ones are.
#[test]
fn f5a3_bcf30_comments_viewpoints_and_labels_are_read() {
    let v = "00000000-0000-4000-8000-0000000000aa";
    let m = format!(r#"<?xml version="1.0" encoding="UTF-8"?><Markup><Header><Files><File IfcProject="0YvctVUKr0kugbFTf53O9L" IsExternal="true"><Filename>m.ifc</Filename></File></Files></Header><Topic Guid="{G}" TopicType="Issue" TopicStatus="Open"><Title>3.0</Title><CreationDate>2026-12-31T00:00:00Z</CreationDate><CreationAuthor>rv</CreationAuthor><Labels><Label>L1</Label><Label>L2</Label></Labels><Comments><Comment Guid="c1"><Date>2026-12-31T00:00:00Z</Date><Author>a</Author><Comment>3.0 댓글</Comment><Viewpoint Guid="{v}"/></Comment></Comments><Viewpoints><ViewPoint Guid="{v}"><Viewpoint>{v}.bcfv</Viewpoint></ViewPoint></Viewpoints></Topic></Markup>"#);
    let ver = r#"<?xml version="1.0"?><Version VersionId="3.0"/>"#;
    let imp = import_bcf(&zip(&[("bcf.version", ver), (&format!("{G}/markup.bcf"), &m), (&format!("{G}/{v}.bcfv"), &vp(v, &["3cUkl32yn9qRSPvBJVyWYp"]))])).unwrap();
    let t = &imp.topics[0];
    assert_eq!(t.labels, ["L1", "L2"]);
    assert_eq!(t.comments.len(), 1);
    assert_eq!((t.comments[0].comment.as_str(), t.comments[0].viewpoint_guid.as_str()), ("3.0 댓글", v));
    assert_eq!(t.viewpoints.len(), 1);
    assert_eq!(t.viewpoints[0].guid, v);
    assert_eq!(t.viewpoints[0].selection, ["3cUkl32yn9qRSPvBJVyWYp"]);
    assert!(t.viewpoints[0].camera.is_some());
    assert!(imp.warnings.iter().any(|w| w.contains("2.1만 확인함 (이 파일: 3.0)")), "{:?}", imp.warnings);
}

/// 5A-3 (review, later 14, mutants N23, N25, N26, N29): a camera with NaN or an
/// infinity is no camera; a viewpoint named with a folder is not looked up
/// even when that file is there; a markup.bcf whose root is not Markup is left
/// out; CDATA is kept as written (`&amp;` stays).
#[test]
fn f5a3_guards_of_the_reader_hold() {
    for bad in ["NaN", "inf", "-inf", "1e999"] {
        let v = vp("v1", &[]).replacen("<X>12.5</X>", &format!("<X>{bad}</X>"), 1);
        let m = format!(r#"<Markup><Topic Guid="{G}"><Title>t</Title></Topic><Viewpoints Guid="v1"><Viewpoint>viewpoint.bcfv</Viewpoint></Viewpoints></Markup>"#);
        let imp = import_bcf(&zip(&[("bcf.version", VERSION), (&format!("{G}/markup.bcf"), &m), (&format!("{G}/viewpoint.bcfv"), &v)])).unwrap();
        assert!(imp.topics[0].viewpoints[0].camera.is_none(), "{bad}");
    }
    let m = format!(r#"<Markup><Topic Guid="{G}"><Title>t</Title></Topic><Viewpoints Guid="v1"><Viewpoint>sub/v.bcfv</Viewpoint></Viewpoints><Viewpoints Guid="v2"><Viewpoint>sub\v.bcfv</Viewpoint></Viewpoints></Markup>"#);
    let imp = import_bcf(&zip(&[("bcf.version", VERSION), (&format!("{G}/markup.bcf"), &m), (&format!("{G}/sub/v.bcfv"), &vp("v1", &["3cUkl32yn9qRSPvBJVyWYp"]))])).unwrap();
    let vps = &imp.topics[0].viewpoints;
    assert_eq!(vps.len(), 2);
    assert!(vps.iter().all(|v| v.camera.is_none() && v.selection.is_empty()), "{vps:?}");
    let g2 = "22222222-2222-4333-8444-555555555555";
    let odd = format!(r#"<Other><Topic Guid="{g2}"><Title>odd</Title></Topic></Other>"#);
    let good = format!(r#"<Markup><Topic Guid="{G}"><Title>good</Title><Description><![CDATA[a &amp; b <c>]]></Description></Topic></Markup>"#);
    let imp = import_bcf(&zip(&[("bcf.version", VERSION), (&format!("{g2}/markup.bcf"), &odd), (&format!("{G}/markup.bcf"), &good)])).unwrap();
    assert_eq!(imp.topics.iter().map(|t| t.title.as_str()).collect::<Vec<_>>(), ["good"]);
    assert!(imp.warnings.iter().any(|w| w.contains("최상위가 Other라 뺌")), "{:?}", imp.warnings);
    assert_eq!(imp.topics[0].description, "a &amp; b <c>");
}

/// merge 5A+171 (5A-3b review, later 1, mutant M501): a camera from another program
/// whose line of sight does not cross the elements' box (beside it, above it) is not
/// pulled into the box: no panic (`clamp` with t0 > t1) and the target stays where the
/// box middle projects on the line. pos (0, 0, 10) m looking along +x, box
/// 5..6 m x 5..6 m x 0..1 m: middle (5500, 5500, 500) mm, along = 5500 mm, so the
/// target is (5500, 0, 10000) mm.
#[test]
fn m16_a_line_of_sight_missing_the_box_keeps_its_target() {
    let bx = Some(([5000.0, 5000.0, 0.0], [6000.0, 6000.0, 1000.0]));
    let side = BcfCamera::Perspective { pos: [0.0, 0.0, 10.0], dir: [1.0, 0.0, 0.0], up: [0.0, 0.0, 1.0], fov_deg: 60.0 };
    let c = crate::openbim::cam3d_of_bcf(&side, bx, 800.0, 600.0);
    assert!((c.target.x - 5500.0).abs() < 1.0 && c.target.y.abs() < 1.0 && (c.target.z - 10000.0).abs() < 1.0, "{:?}", c.target);
    // the same with a slanting line that passes above the box, and an orthogonal camera
    let d = [0.6f64, 0.8, 0.0];
    let over = BcfCamera::Orthogonal { pos: [0.0, 0.0, 3.0], dir: d, up: [0.0, 0.0, 1.0], view_to_world_scale: 3.0 };
    let o = crate::openbim::cam3d_of_bcf(&over, bx, 800.0, 600.0);
    let along = 5500.0 * 0.6 + 5500.0 * 0.8;
    assert!((o.target.x as f64 - along * 0.6).abs() < 1.0 && (o.target.y as f64 - along * 0.8).abs() < 1.0 && (o.target.z - 3000.0).abs() < 1.0, "{:?}", o.target);
}

/// merge 5A+171 (5A-3b review, later 2, mutants M505 and M506): six reasons show five
/// and ` 외 1건`; a 3.0 file with no markup.bcf at all keeps the old words (the version
/// notice is not a reason).
#[test]
fn m16_no_topic_reasons_count_and_version_notice() {
    let deep = |g: &str| format!("<Markup><Topic Guid=\"{g}\"><Title>{}x{}</Title></Topic></Markup>", "<a>".repeat(70), "</a>".repeat(70));
    let names: Vec<String> = (1..=6).map(|i| format!("00000000-0000-4000-8000-00000000000{i}/markup.bcf")).collect();
    let texts: Vec<String> = (1..=6).map(|i| deep(&format!("g{i}"))).collect();
    let mut entries: Vec<(&str, &str)> = vec![("bcf.version", VERSION)];
    entries.extend(names.iter().zip(&texts).map(|(n, t)| (n.as_str(), t.as_str())));
    let e = import_bcf(&zip(&entries)).unwrap_err();
    assert!(e.contains("뺀 까닭") && e.ends_with(" 외 1건"), "{e}");
    assert_eq!(e.matches("깊음").count(), 5, "{e}");
    let ver = r#"<?xml version="1.0"?><Version VersionId="3.0"/>"#;
    assert_eq!(import_bcf(&zip(&[("bcf.version", ver), ("Documents/a.txt", "x")])).unwrap_err(), "BCF 이슈가 없음 (markup.bcf가 있는 폴더 없음)");
}

/// 5A later (review 5A-3b, 8-4): only bcf.version is UTF-16. The topic reads, and
/// the version warning says the file was UTF-16 instead of "no version". A file
/// with no bcf.version still says "버전 없음".
#[test]
fn later_5a_a_utf16_bcf_version_is_told() {
    let m = format!("<Markup><Topic Guid=\"{G}\"><Title>t</Title></Topic></Markup>");
    let ver: Vec<u8> = r#"<?xml version="1.0" encoding="UTF-16"?><Version VersionId="2.1"/>"#.encode_utf16().flat_map(|u| u.to_le_bytes()).collect();
    for v in [[&[0xFFu8, 0xFE][..], &ver].concat(), ver.clone()] {
        let e: Vec<(String, Vec<u8>)> = vec![("bcf.version".into(), v), (format!("{G}/markup.bcf"), m.as_bytes().to_vec())];
        let refs: Vec<(&str, &[u8])> = e.iter().map(|(n, b)| (n.as_str(), b.as_slice())).collect();
        let imp = import_bcf(&crate::ziputil::build_stored_zip(&refs, None).unwrap()).unwrap();
        assert_eq!(imp.topics.len(), 1);
        assert!(imp.warnings.iter().any(|w| w == "2.1만 확인함 (이 파일: bcf.version이 UTF-16이라 읽지 못함)"), "{:?}", imp.warnings);
        assert!(!imp.warnings.iter().any(|w| w.contains("버전 없음")), "{:?}", imp.warnings);
    }
    let imp = import_bcf(&zip(&[(&format!("{G}/markup.bcf"), &m)])).unwrap();
    assert!(imp.warnings.iter().any(|w| w == "2.1만 확인함 (이 파일: 버전 없음)"), "{:?}", imp.warnings);
}
