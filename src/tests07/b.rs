//! 07b: a fixture stub whose fixture centre is within 50 mm of the parent outline is part
//! of the parent for the fitting count. Expected fittings are counted by hand from the
//! coordinates; every case is checked under renumbering, storage order, direction,
//! translation and rotation.
use crate::mepnet::{fitting_graph, pipe_graph, RunClass};
use crate::model::{p2, DuctSys, Kind, Project, P2};

pub(super) fn fits(p: &Project) -> Vec<String> {
    let mut v: Vec<String> = crate::fabspool::analyze_fab_spools(p).pieces.iter()
        .filter(|x| x.tag.starts_with("F-")).map(|x| format!("{} {}", x.kind, x.spec)).collect();
    v.sort();
    v
}

pub(super) fn cost(p: &Project) -> f64 {
    crate::kestimate::compute_korean_estimate(p, &Default::default()).summary.grand_total
}

/// Renumbered (IDs reversed), reversed storage order, flipped runs, moved, and rotated
/// copies (15 degrees, 90 degrees, 33 degrees far from the origin).
pub(super) fn variants(p: &Project) -> Vec<(&'static str, Project)> {
    let place = |deg: f64, off: (f64, f64)| {
        let (s, c) = deg.to_radians().sin_cos();
        let f = |q: &mut P2| {
            let (x, y) = (q.x as f64, q.y as f64);
            *q = p2((x * c - y * s + off.0) as f32, (x * s + y * c + off.1) as f32);
        };
        let mut m = p.clone();
        for e in &mut m.elements {
            match &mut e.kind {
                Kind::Pipe { a, b, .. } | Kind::Tray { a, b, .. } | Kind::Duct { a, b, .. } => { f(a); f(b); }
                Kind::Equip { p, rot, .. } | Kind::Panel { p, rot, .. } | Kind::Light { p, rot, .. } => { f(p); *rot += deg.to_radians() as f32; }
                Kind::Terminal { p, .. } | Kind::Sprinkler { p, .. } => f(p),
                _ => {}
            }
        }
        m
    };
    let mut renum = p.clone();
    let ids: Vec<u64> = renum.elements.iter().map(|e| e.id).collect();
    for (e, id) in renum.elements.iter_mut().zip(ids.iter().rev()) {
        e.id = *id;
    }
    let mut order = p.clone();
    order.elements.reverse();
    let mut flip = p.clone();
    for e in &mut flip.elements {
        if let Kind::Pipe { a, b, .. } | Kind::Tray { a, b, .. } | Kind::Duct { a, b, .. } = &mut e.kind {
            std::mem::swap(a, b);
        }
    }
    vec![("base", p.clone()), ("renumber", renum), ("order", order), ("flip", flip), ("move", place(0., (123456.7, -98765.4))),
        ("rot15", place(15., (0., 0.))), ("rot90", place(90., (0., 0.))), ("big33", place(33., (250000., 180000.)))]
}

/// Same fittings everywhere; the same bill within 3 won (f32 lengths of moved copies).
pub(super) fn check(p: &Project, want: &[&str]) {
    let c0 = cost(p);
    for (name, m) in variants(p) {
        assert_eq!(fits(&m), want, "{name}");
        assert!((cost(&m) - c0).abs() <= 3., "{name} {} {c0}", cost(&m));
    }
}

/// A 150x100 tray main (0,0)-(2000,0) at 3650 and a stub from (1000,0) to a 600x600 light
/// at (1000,y). The light centre is y - 75 mm outside the tray edge.
fn tray(y: f32) -> Project {
    let mut p = Project::blank();
    p.add(0, Kind::Tray { a: p2(0., 0.), b: p2(2000., 0.), w: 150., h: 100., z: 3650., sys: crate::model::TraySys::Power });
    p.add(0, Kind::Tray { a: p2(1000., 0.), b: p2(1000., y), w: 150., h: 100., z: 3650., sys: crate::model::TraySys::Power });
    p.add(0, Kind::Light { p: p2(1000., y), w: 600., d: 600., z: 2800., rot: 0. });
    p
}

/// The 3-storey #659/#660 corner: a 200x200 duct main (0,0)-(0,2933) at 3300 ends in a
/// 200x200 stub to a diffuser (neck 250) at (-l,2933). The diffuser centre is l - 100 mm
/// outside the main.
fn duct(l: f32) -> Project {
    let mut p = Project::blank();
    p.add(0, Kind::Duct { a: p2(0., 0.), b: p2(0., 2933.), w: 200., h: 200., z: 3300., sys: DuctSys::Supply });
    p.add(0, Kind::Duct { a: p2(0., 2933.), b: p2(-l, 2933.), w: 200., h: 200., z: 3300., sys: DuctSys::Supply });
    p.add(0, Kind::Terminal { p: p2(-l, 2933.), size: 600., flow: 550., z: 2800., sys: DuctSys::Supply });
    p
}

/// Light 25 mm outside the tray edge (the 3-storey case) and on the 50 mm limit: the drop
/// leaves the main, one tee. 60 mm outside: the stub stays, a tee and an elbow.
#[test]
fn stub07b_light_near_a_tray_drops_from_the_tray() {
    check(&tray(100.), &["티(T) 150x100"]);
    check(&tray(125.), &["티(T) 150x100"]);
    check(&tray(135.), &["엘보 90도 150x100", "티(T) 150x100"]);
}

/// Diffuser 25 mm outside the main end (#660) and on the 50 mm limit: the neck drops
/// from the main, one reducing elbow 250x250 x 200x200 instead of that and a 200x200
/// elbow. 200 mm outside (a real duct, like #648): both elbows stay.
#[test]
fn stub07b_diffuser_near_a_duct_end_drops_from_the_main() {
    check(&duct(125.), &["이경 엘보 90도 250x250 x 200x200"]);
    check(&duct(150.), &["이경 엘보 90도 250x250 x 200x200"]);
    check(&duct(300.), &["엘보 90도 200x200", "이경 엘보 90도 250x250 x 200x200"]);
}

/// The stub stays in the drawn network: lengths, pressure, fire and hydraulic checks read
/// pipe_graph, where it is an edge; only the fitting graph merges it.
#[test]
fn stub07b_only_the_fitting_graph_merges_the_stub() {
    let p = tray(100.);
    let stub = p.elements[1].id;
    assert!(pipe_graph(&p, RunClass::Tray(crate::model::TraySys::Power)).edges.iter().any(|e| e.id == stub && !e.vertical));
    assert!(!fitting_graph(&p, RunClass::Tray(crate::model::TraySys::Power)).edges.iter().any(|e| e.id == stub && !e.vertical));
    let d = duct(125.);
    let stub = d.elements[1].id;
    let class = RunClass::Duct(DuctSys::Supply);
    assert!(pipe_graph(&d, class).edges.iter().any(|e| e.id == stub && !e.vertical));
    assert!(!fitting_graph(&d, class).edges.iter().any(|e| e.id == stub && !e.vertical));
}

/// A 150x100 tray L-corner at (2000,0) and a light whose centre is `d` mm outside the
/// tray edge, east of the corner (along the x leg) or south of it, with a stub from the
/// corner to the light. `d` = None: the light hangs directly under the corner, no stub.
fn tray_corner(d: Option<f32>, east: bool) -> Project {
    let mut p = Project::blank();
    p.add(0, Kind::Tray { a: p2(0., 0.), b: p2(2000., 0.), w: 150., h: 100., z: 3650., sys: crate::model::TraySys::Power });
    p.add(0, Kind::Tray { a: p2(2000., 0.), b: p2(2000., 2000.), w: 150., h: 100., z: 3650., sys: crate::model::TraySys::Power });
    let to = match d {
        None => p2(2000., 0.),
        Some(d) if east => p2(2075. + d, 0.),
        Some(d) => p2(2000., -75. - d),
    };
    if d.is_some() {
        p.add(0, Kind::Tray { a: p2(2000., 0.), b: to, w: 150., h: 100., z: 3650., sys: crate::model::TraySys::Power });
    }
    p.add(0, Kind::Light { p: to, w: 600., d: 600., z: 2800., rot: 0. });
    p
}

/// Rule 2 treats an absorbed fixture as hanging directly from the main, so rule 1 applies
/// as for a light directly under the corner: the elbow between the tray legs and the drop
/// tee. Light under the corner, 30 mm and 50 mm out (absorbed): elbow + tee. 60 mm out
/// (a real stub): a tee at the corner and an elbow at the light, two fittings as well.
#[test]
fn stub07b_absorbed_corner_stub_is_a_corner_drop() {
    let two = ["엘보 90도 150x100", "티(T) 150x100"];
    check(&tray_corner(None, true), &two);
    for d in [30., 50., 60.] {
        for east in [true, false] {
            check(&tray_corner(Some(d), east), &two);
        }
    }
}

/// The limit is exactly 50 mm: 50.0 mm out is absorbed and 50.1 mm is not, at the origin,
/// moved far away, rotated 15 degrees and rotated 33 degrees far away (check runs all).
#[test]
fn stub07b_limit_is_50_mm_in_every_placement() {
    check(&tray(125.), &["티(T) 150x100"]);
    check(&tray(125.1), &["엘보 90도 150x100", "티(T) 150x100"]);
    check(&duct(150.), &["이경 엘보 90도 250x250 x 200x200"]);
    check(&duct(150.1), &["엘보 90도 200x200", "이경 엘보 90도 250x250 x 200x200"]);
}
