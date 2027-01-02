//! Pure Rust ISO 10303-21 STEP (AP214 / AUTOMOTIVE_DESIGN) 3D CAD exporter.
//!
//! Works identically on desktop and `wasm32` with zero external dependencies.
//! Exports both parametric `PartMesh` solids and full `Project` 3D architectural/MEP
//! models using `FACETED_BREP` + `CLOSED_SHELL` + `POLY_LOOP` + `CARTESIAN_POINT`
//! in millimetres (`SI_UNIT(.MILLI.,.METRE.)`).

use crate::model::{DuctSys, EquipType, Kind, PipeSys, Project};
use crate::parts::PartMesh;
use std::collections::{BTreeMap, HashMap};
use std::fmt::Write as _;

struct StepWriter {
    next_id: u32,
    data: String,
}

impl StepWriter {
    fn new() -> Self {
        Self { next_id: 1, data: String::new() }
    }

    fn push(&mut self, body: &str) -> u32 {
        let id = self.next_id;
        self.next_id += 1;
        let _ = writeln!(self.data, "#{id} = {body};");
        id
    }

    fn point(&mut self, p: [f32; 3], label: &str) -> u32 {
        let x = p[0] as f64;
        let y = p[1] as f64;
        let z = p[2] as f64;
        self.push(&format!("CARTESIAN_POINT('{label}',({x:.4},{y:.4},{z:.4}))"))
    }

    fn direction(&mut self, d: [f64; 3], label: &str) -> u32 {
        self.push(&format!(
            "DIRECTION('{label}',({:.6},{:.6},{:.6}))",
            d[0], d[1], d[2]
        ))
    }

    fn sanitize(name: &str) -> String {
        if name.is_empty() { "PART".into() } else { crate::p21::encode(name) }
    }

    fn header(name: &str) -> String {
        let clean = Self::sanitize(name);
        let stamp = crate::openbim::export_time_stamp_now().unwrap_or_default();
        format!(
            "ISO-10303-21;\n\
HEADER;\n\
FILE_DESCRIPTION(('PlanBOM 3D CAD STEP export'),'2;1');\n\
FILE_NAME('{clean}.step','{stamp}',('PlanBOM'),('PlanBOM'),'PlanBOM stepout.rs','PlanBOM','');\n\
FILE_SCHEMA(('AUTOMOTIVE_DESIGN {{ 1 0 10303 214 1 1 1 1 }}'));\n\
ENDSEC;\n\
DATA;\n"
        )
    }

    /// Add a `FACETED_BREP` from outward faces (each a planar loop, counter-clockwise seen
    /// from outside). Points closer than 0.001 mm are written once. Returns the solid's id.
    fn add_solid(&mut self, faces: &[Vec<[f32; 3]>], name: &str) -> Option<u32> {
        let clean = Self::sanitize(name);
        let mut seen: HashMap<[i64; 3], u32> = HashMap::new();
        let mut face_ids = Vec::with_capacity(faces.len());
        for f in faces {
            let mut ids: Vec<u32> = Vec::with_capacity(f.len());
            let mut pts: Vec<[f64; 3]> = Vec::with_capacity(f.len());
            for p in f {
                let key = [(p[0] as f64 * 1000.0).round() as i64, (p[1] as f64 * 1000.0).round() as i64, (p[2] as f64 * 1000.0).round() as i64];
                let id = match seen.get(&key) {
                    Some(id) => *id,
                    None => {
                        let id = self.point(*p, "");
                        seen.insert(key, id);
                        id
                    }
                };
                if ids.last() != Some(&id) && !(ids.len() + 1 == f.len() && ids.first() == Some(&id)) {
                    ids.push(id);
                    pts.push([p[0] as f64, p[1] as f64, p[2] as f64]);
                }
            }
            if ids.len() < 3 {
                continue;
            }
            // Newell's normal holds for any planar loop
            let mut n = [0.0f64; 3];
            for i in 0..pts.len() {
                let (a, b) = (pts[i], pts[(i + 1) % pts.len()]);
                n[0] += (a[1] - b[1]) * (a[2] + b[2]);
                n[1] += (a[2] - b[2]) * (a[0] + b[0]);
                n[2] += (a[0] - b[0]) * (a[1] + b[1]);
            }
            let nl = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
            if nl <= 1e-9 {
                continue;
            }
            let n = [n[0] / nl, n[1] / nl, n[2] / nl];
            // along the first edge, less its part along the normal
            let e = [pts[1][0] - pts[0][0], pts[1][1] - pts[0][1], pts[1][2] - pts[0][2]];
            let k = e[0] * n[0] + e[1] * n[1] + e[2] * n[2];
            let r = [e[0] - k * n[0], e[1] - k * n[1], e[2] - k * n[2]];
            let rl = (r[0] * r[0] + r[1] * r[1] + r[2] * r[2]).sqrt();
            let r = if rl > 1e-9 { [r[0] / rl, r[1] / rl, r[2] / rl] } else if n[2].abs() < 0.9 { [0.0, 0.0, 1.0] } else { [1.0, 0.0, 0.0] };
            let n_id = self.direction(n, "");
            let r_id = self.direction(r, "");
            let ax_id = self.push(&format!("AXIS2_PLACEMENT_3D('',#{},#{n_id},#{r_id})", ids[0]));
            let pl_id = self.push(&format!("PLANE('',#{ax_id})"));
            let refs = ids.iter().map(|i| format!("#{i}")).collect::<Vec<_>>().join(",");
            let loop_id = self.push(&format!("POLY_LOOP('',({refs}))"));
            let bound_id = self.push(&format!("FACE_OUTER_BOUND('',#{loop_id},.T.)"));
            face_ids.push(self.push(&format!("FACE_SURFACE('',(#{bound_id}),#{pl_id},.T.)")));
        }
        if face_ids.is_empty() {
            return None;
        }
        let faces_str = face_ids.iter().map(|id| format!("#{id}")).collect::<Vec<_>>().join(",");
        let shell_id = self.push(&format!("CLOSED_SHELL('{clean}_SHELL',({faces_str}))"));
        Some(self.push(&format!("FACETED_BREP('{clean}',#{shell_id})")))
    }

    fn finish(mut self, name: &str, brep_ids: &[u32]) -> String {
        let clean = Self::sanitize(name);
        let app_ctx = self.push("APPLICATION_CONTEXT('core data for automotive mechanical design processes')");
        let _app_proto = self.push(&format!(
            "APPLICATION_PROTOCOL_DEFINITION('international standard','automotive_design',2000,#{app_ctx})"
        ));
        let prod_ctx = self.push(&format!("PRODUCT_CONTEXT('',#{app_ctx},'mechanical')"));
        let product = self.push(&format!("PRODUCT('{clean}','{clean}','',(#{prod_ctx}))"));
        let prod_form = self.push(&format!("PRODUCT_DEFINITION_FORMATION('','',#{product})"));
        let pdef_ctx = self.push(&format!("PRODUCT_DEFINITION_CONTEXT('part definition',#{app_ctx},'design')"));
        let pdef = self.push(&format!("PRODUCT_DEFINITION('design','',#{prod_form},#{pdef_ctx})"));
        let pds = self.push(&format!("PRODUCT_DEFINITION_SHAPE('','',#{pdef})"));

        let len_unit = self.push("(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT(.MILLI.,.METRE.))");
        let ang_unit = self.push("(NAMED_UNIT(*)PLANE_ANGLE_UNIT()SI_UNIT($,.RADIAN.))");
        let sol_unit = self.push("(NAMED_UNIT(*)SOLID_ANGLE_UNIT()SI_UNIT($,.STERADIAN.))");
        let uncert = self.push(&format!(
            "UNCERTAINTY_MEASURE_WITH_UNIT(LENGTH_MEASURE(1.E-05),#{len_unit},'distance_accuracy_value','confusion accuracy')"
        ));
        let geo_ctx = self.push(&format!(
            "(GEOMETRIC_REPRESENTATION_CONTEXT(3)GLOBAL_UNCERTAINTY_ASSIGNED_CONTEXT((#{uncert}))GLOBAL_UNIT_ASSIGNED_CONTEXT((#{len_unit},#{ang_unit},#{sol_unit}))REPRESENTATION_CONTEXT('Context #1','3D Context with UNIT and UNCERTAINTY'))"
        ));

        let origin = self.point([0.0, 0.0, 0.0], "origin");
        let z_dir = self.direction([0.0, 0.0, 1.0], "z");
        let x_dir = self.direction([1.0, 0.0, 0.0], "x");
        let placement = self.push(&format!("AXIS2_PLACEMENT_3D('',#{origin},#{z_dir},#{x_dir})"));

        let mut items = vec![format!("#{placement}")];
        for id in brep_ids {
            items.push(format!("#{id}"));
        }
        let shape_rep = self.push(&format!(
            "FACETED_BREP_SHAPE_REPRESENTATION('',({}),#{geo_ctx})",
            items.join(",")
        ));
        let _sdr = self.push(&format!("SHAPE_DEFINITION_REPRESENTATION(#{pds},#{shape_rep})"));

        let mut out = Self::header(&clean);
        out.push_str(&self.data);
        out.push_str("ENDSEC;\nEND-ISO-10303-21;\n");
        out
    }
}

/// Export a parametric `PartMesh` (mm coordinates) as a standards-compliant
/// ISO-10303-21 STEP (`AUTOMOTIVE_DESIGN` / `FACETED_BREP`) text string.
pub fn export_mesh_step(m: &PartMesh, name: &str) -> String {
    let mut w = StepWriter::new();
    let faces: Vec<Vec<[f32; 3]>> = m.polys.iter().filter(|p| p.v.len() >= 3).map(|p| p.v.iter().map(|v| [v.x as f32, v.y as f32, v.z as f32]).collect()).collect();
    let breps: Vec<u32> = w.add_solid(&faces, name).into_iter().collect();
    w.finish(name, &breps)
}

/// Export a `Project` (all levels when `level` is `None`, or a single level)
/// as a multi-solid ISO-10303-21 STEP text string with named `FACETED_BREP` solids.
pub fn export_project_step(proj: &Project, level: Option<usize>) -> String {
    export_project_step_report(proj, level).0
}

/// The same, with the elements left out for want of a solid, counted by kind (a door whose
/// wall is gone, a run of no length). Notes, rooms, grids and dimensions have no solid.
pub fn export_project_step_report(proj: &Project, level: Option<usize>) -> (String, BTreeMap<&'static str, usize>) {
    let mut w = StepWriter::new();
    let mut breps = Vec::new();
    let mut skipped: BTreeMap<&'static str, usize> = BTreeMap::new();
    let joins = crate::model::compute_joins(proj);
    for e in &proj.elements {
        if level.is_some_and(|only| e.level != only) {
            continue;
        }
        let Some(kind) = crate::solids::kind_name(&e.kind) else { continue };
        let label = label(e, kind);
        let mut any = false;
        for s in crate::solids::element_solids(proj, Some(&joins), e) {
            if let Some(id) = w.add_solid(&s.faces(), &label) {
                breps.push(id);
                any = true;
            }
        }
        if !any {
            *skipped.entry(kind).or_default() += 1;
        }
    }
    let name = if proj.name.trim().is_empty() { "PlanBOM_Project" } else { proj.name.as_str() };
    (w.finish(name, &breps), skipped)
}

fn label(e: &crate::model::Element, kind: &str) -> String {
    let id = e.id;
    match &e.kind {
        Kind::Duct { sys, .. } => {
            let s = match sys {
                DuctSys::Supply => "SA",
                DuctSys::Return => "RA",
                DuctSys::Exhaust => "EA",
            };
            format!("DUCT_{s}_{id}")
        }
        Kind::Pipe { sys, .. } => {
            let s = match sys {
                PipeSys::HwSupply => "HWS",
                PipeSys::HwReturn => "HWR",
                PipeSys::ColdWater => "CW",
                PipeSys::HotWater => "HW",
                PipeSys::Sanitary => "SAN",
                PipeSys::Fire => "FIRE",
            };
            format!("PIPE_{s}_{id}")
        }
        Kind::Equip { name, .. } | Kind::Panel { name, .. } if !name.is_empty() => format!("{name}_{id}"),
        Kind::Equip { et, .. } => {
            let s = match et {
                EquipType::Ahu => "AHU",
                EquipType::Fcu => "FCU",
                EquipType::Fan => "FAN",
                EquipType::Pump => "PUMP",
                EquipType::Chiller => "CHILLER",
                EquipType::Custom(_) => "EQUIP",
            };
            format!("{s}_{id}")
        }
        _ => format!("{kind}_{id}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{p2, WallType};
    use std::collections::HashSet;

    fn assert_valid_step_integrity(step: &str) {
        assert!(step.starts_with("ISO-10303-21;\n"));
        assert!(step.contains("HEADER;\n"));
        assert!(step.contains("DATA;\n"));
        assert!(step.contains("SI_UNIT(.MILLI.,.METRE.)"));
        assert!(step.trim_end().ends_with("END-ISO-10303-21;"));

        let data_start = step.find("DATA;\n").unwrap() + "DATA;\n".len();
        let data_end = step.find("ENDSEC;\nEND-ISO-10303-21;").unwrap();
        let data = &step[data_start..data_end];

        let mut defined = HashSet::new();
        for line in data.lines() {
            let line = line.trim();
            if line.is_empty() {
                continue;
            }
            assert!(line.starts_with('#'), "expected entity line starting with #: {line}");
            let eq = line.find('=').expect("missing '=' in entity line");
            let id: u32 = line[1..eq].trim().parse().expect("invalid entity id");
            assert!(defined.insert(id), "duplicate entity id #{id}");
        }
        assert!(!defined.is_empty(), "STEP DATA section must not be empty");

        // Verify every referenced #ID exists in `defined`.
        for line in data.lines() {
            let Some(eq) = line.find('=') else { continue };
            let rhs = &line[eq + 1..];
            let mut chars = rhs.char_indices().peekable();
            while let Some((_, ch)) = chars.next() {
                if ch == '#' {
                    let mut num = String::new();
                    while let Some(&(_, d)) = chars.peek() {
                        if d.is_ascii_digit() {
                            num.push(d);
                            chars.next();
                        } else {
                            break;
                        }
                    }
                    if !num.is_empty() {
                        let ref_id: u32 = num.parse().unwrap();
                        assert!(defined.contains(&ref_id), "dangling reference #{ref_id} in: {line}");
                    }
                }
            }
        }
    }

    #[test]
    fn export_mesh_step_produces_valid_iso10303_21() {
        let mut w = StepWriter::new();
        let cube = crate::solids::Solid3 { id: 1, kind: "EQUIP", shape: crate::solids::Shape3::Prism { ring: vec![[0.0, 0.0, 0.0], [100.0, 0.0, 0.0], [100.0, 100.0, 0.0], [0.0, 100.0, 0.0]], dir: [0.0, 0.0, 100.0] } };
        let brep = w.add_solid(&cube.faces(), "TestBox").unwrap();
        let step = w.finish("TestBox", &[brep]);
        assert_valid_step_integrity(&step);
        assert!(step.contains("FACETED_BREP('TestBox'"));
        assert!(step.contains("CLOSED_SHELL('TestBox_SHELL'"));
        assert!(step.contains("POLY_LOOP"));
    }

    #[test]
    fn export_project_step_exports_multiple_named_solids() {
        let mut proj = Project::blank();
        proj.add(
            0,
            Kind::Wall {
                a: p2(0.0, 0.0),
                b: p2(4000.0, 0.0),
                t: 200.0,
                h: 3000.0,
                wt: WallType::Int200,
            },
        );
        proj.add(
            0,
            Kind::Column { p: p2(1000.0, 1000.0), w: 500.0, d: 500.0, h: 3000.0 },
        );
        proj.add(
            0,
            Kind::Duct {
                a: p2(0.0, 2000.0),
                b: p2(4000.0, 2000.0),
                w: 500.0,
                h: 300.0,
                z: 2700.0,
                sys: DuctSys::Supply,
            },
        );
        proj.add(
            0,
            Kind::Pipe {
                a: p2(0.0, 2500.0),
                b: p2(3000.0, 2500.0),
                dia: 80.0,
                z: 2600.0,
                sys: PipeSys::ColdWater,
            },
        );
        proj.add(
            0,
            Kind::Equip {
                p: p2(3500.0, 3500.0),
                w: 1200.0,
                d: 800.0,
                h: 1600.0,
                rot: 0.0,
                et: EquipType::Ahu,
                name: "AHU-1".into(),
            },
        );
        let step = export_project_step(&proj, Some(0));
        assert_valid_step_integrity(&step);
        assert!(step.contains("FACETED_BREP('WALL_"));
        assert!(step.contains("FACETED_BREP('COLUMN_"));
        assert!(step.contains("FACETED_BREP('DUCT_SA_"));
        assert!(step.contains("FACETED_BREP('PIPE_CW_"));
        assert!(step.contains("FACETED_BREP('AHU-1_"));
    }

    /// Each `FACETED_BREP` by name: the box around the points it reaches, and the volume of its
    /// faces (positive when they face outward).
    fn breps(step: &str) -> Vec<(String, [f64; 3], [f64; 3], f64)> {
        use std::collections::HashMap;
        let mut ent: HashMap<u32, &str> = HashMap::new();
        for l in step.lines().filter(|l| l.starts_with('#')) {
            let (id, rhs) = l.split_once(" = ").unwrap();
            ent.insert(id[1..].parse().unwrap(), rhs);
        }
        let refs = |s: &str| -> Vec<u32> {
            s.split('#').skip(1).filter_map(|t| t.split(|c: char| !c.is_ascii_digit()).next()?.parse().ok()).collect()
        };
        let pt = |id: u32| -> [f64; 3] {
            let s = ent[&id];
            let inner = &s[s.rfind('(').unwrap() + 1..s.find("))").unwrap()];
            let v: Vec<f64> = inner.split(',').map(|x| x.parse().unwrap()).collect();
            [v[0], v[1], v[2]]
        };
        let mut out = vec![];
        for (_, rhs) in ent.iter().filter(|(_, r)| r.starts_with("FACETED_BREP(")) {
            let name = rhs.split('\'').nth(1).unwrap().to_string();
            let shell = ent[&refs(rhs)[0]];
            let (mut lo, mut hi, mut vol) = ([f64::MAX; 3], [f64::MIN; 3], 0.0);
            for f in refs(shell) {
                let bound = ent[&refs(ent[&f])[0]];
                let lp: Vec<[f64; 3]> = refs(ent[&refs(bound)[0]]).into_iter().map(pt).collect();
                for p in &lp {
                    for i in 0..3 {
                        lo[i] = lo[i].min(p[i]);
                        hi[i] = hi[i].max(p[i]);
                    }
                }
                for i in 1..lp.len() - 1 {
                    let (a, b, c) = (lp[0], lp[i], lp[i + 1]);
                    vol += (a[0] * (b[1] * c[2] - b[2] * c[1]) - a[1] * (b[0] * c[2] - b[2] * c[0]) + a[2] * (b[0] * c[1] - b[1] * c[0])) / 6.0;
                }
            }
            out.push((name, lo, hi, vol));
        }
        out.sort_by(|a, b| a.0.cmp(&b.0));
        out
    }

    fn count(step: &str) -> usize {
        step.lines().filter(|l| l.starts_with('#')).count()
    }

    #[test]
    fn v11_step_writes_every_kind_at_its_height() {
        let (p, ids) = crate::solids::tests::every_kind();
        let step = export_project_step(&p, None);
        assert_valid_step_integrity(&step);
        let b = breps(&step);
        let named = |pre: &str| b.iter().filter(|x| x.0.starts_with(pre)).collect::<Vec<_>>();
        for pre in ["WALL_", "DOOR_", "WINDOW_", "COLUMN_", "DUCT_SA_", "PIPE_CW_", "TRAY_", "TERMINAL_", "FCU-1_", "AHU-1_", "SPRINKLER_", "LIGHT_", "P-1_", "X_"] {
            assert!(!named(pre).is_empty(), "{pre} is missing: {:?}", b.iter().map(|x| &x.0).collect::<Vec<_>>());
        }
        let wall_name = format!("WALL_{}", ids[0]);
        let pieces: Vec<_> = b.iter().filter(|x| x.0 == wall_name).collect();
        assert_eq!(pieces.len(), 6, "the wall is cut at its door and window");
        let wall: f64 = pieces.iter().map(|x| x.3).sum();
        assert!((wall - (3.0e9 - 900.0 * 200.0 * 2100.0 - 1000.0 * 200.0 * 1200.0)).abs() < 1e4, "{wall}");
        let z = |pre: &str| {
            let v = named(pre);
            (v.iter().map(|x| x.1[2]).fold(f64::MAX, f64::min), v.iter().map(|x| x.2[2]).fold(f64::MIN, f64::max))
        };
        assert_eq!(z("P-1_"), (200.0, 2000.0), "a panel stands on its 200 base");
        assert_eq!(z("FCU-1_"), (2800.0, 3100.0));
        assert_eq!(z("LIGHT_"), (2630.0, 2700.0));
        assert_eq!(z("TERMINAL_"), (2700.0, 2960.0));
        assert_eq!(z("DUCT_SA_"), (2550.0, 2850.0));
        let (a, c) = z("PIPE_CW_");
        assert!((a - (2600.0 - 57.15)).abs() < 0.01 && (c - (2600.0 + 57.15)).abs() < 0.01, "{a} {c}");
        for x in &b {
            assert!(x.3 > 0.0, "{} faces inward: {}", x.0, x.3);
        }
        let mut named_p = p.clone();
        named_p.name = "시험 건물 'A'".into();
        assert!(export_project_step(&named_p, None).contains(&format!("PRODUCT('{}'", crate::p21::encode("시험 건물 'A'"))), "the project keeps its name");
    }

    #[test]
    fn v11_one_box_is_fifty_two_lines() {
        let mut p = Project::blank();
        let empty = count(&export_project_step(&p, None));
        p.add(0, Kind::Column { p: p2(0.0, 0.0), w: 500.0, d: 500.0, h: 3000.0 });
        assert_eq!(count(&export_project_step(&p, None)) - empty, 52, "8 points, 6 faces of 7 lines, a shell and the solid");
    }

    #[test]
    fn v11_step_says_what_it_left_out() {
        let (p, _) = crate::solids::tests::every_kind();
        let (_, skipped) = export_project_step_report(&p, None);
        assert!(skipped.is_empty(), "{skipped:?}");
        let mut q = Project::blank();
        q.add(0, Kind::Door { host: 42, d: 100.0, w: 900.0, h: 2100.0, flip: false });
        q.add(0, Kind::Text { p: p2(0.0, 0.0), s: "note".into(), size: 250.0 });
        let (_, skipped) = export_project_step_report(&q, None);
        assert_eq!(skipped.get("DOOR"), Some(&1), "{skipped:?}");
        assert_eq!(skipped.len(), 1, "a note has no solid to leave out: {skipped:?}");
    }
}
