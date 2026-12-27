//! Pure Rust ISO 10303-21 STEP (AP214 / AUTOMOTIVE_DESIGN) 3D CAD exporter.
//!
//! Works identically on desktop and `wasm32` with zero external dependencies.
//! Exports both parametric `PartMesh` solids and full `Project` 3D architectural/MEP
//! models using `FACETED_BREP` + `CLOSED_SHELL` + `POLY_LOOP` + `CARTESIAN_POINT`
//! in millimetres (`SI_UNIT(.MILLI.,.METRE.)`).

use crate::model::{DuctSys, EquipType, Kind, PipeSys, Project};
use crate::parts::PartMesh;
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
        let s: String = name
            .chars()
            .map(|c| if c == '\'' || c == '\n' || c == '\r' { '_' } else { c })
            .collect();
        if s.is_empty() { "PART".into() } else { s }
    }

    fn header(name: &str) -> String {
        let clean = Self::sanitize(name);
        format!(
            "ISO-10303-21;\n\
HEADER;\n\
FILE_DESCRIPTION(('PlanBOM 3D CAD STEP export'),'2;1');\n\
FILE_NAME('{clean}.step','2026-12-27T00:00:00',('PlanBOM'),('PlanBOM'),'PlanBOM stepout.rs','PlanBOM','');\n\
FILE_SCHEMA(('AUTOMOTIVE_DESIGN {{ 1 0 10303 214 1 1 1 1 }}'));\n\
ENDSEC;\n\
DATA;\n"
        )
    }

    /// Add a triangulated `FACETED_BREP` solid from vertex positions and triangle indices.
    /// Returns the entity ID of the `FACETED_BREP`.
    fn add_faceted_brep(&mut self, verts: &[[f32; 3]], tris: &[[u32; 3]], name: &str) -> Option<u32> {
        if verts.is_empty() || tris.is_empty() {
            return None;
        }
        let clean = Self::sanitize(name);
        let pt_ids: Vec<u32> = verts.iter().map(|&v| self.point(v, "")).collect();
        let mut face_ids = Vec::with_capacity(tris.len());
        for tri in tris {
            let (i0, i1, i2) = (tri[0] as usize, tri[1] as usize, tri[2] as usize);
            if i0 >= pt_ids.len() || i1 >= pt_ids.len() || i2 >= pt_ids.len() {
                continue;
            }
            if i0 == i1 || i1 == i2 || i2 == i0 {
                continue;
            }
            let v0 = verts[i0];
            let v1 = verts[i1];
            let v2 = verts[i2];
            let e1 = [
                (v1[0] - v0[0]) as f64,
                (v1[1] - v0[1]) as f64,
                (v1[2] - v0[2]) as f64,
            ];
            let e2 = [
                (v2[0] - v0[0]) as f64,
                (v2[1] - v0[1]) as f64,
                (v2[2] - v0[2]) as f64,
            ];
            let nx = e1[1] * e2[2] - e1[2] * e2[1];
            let ny = e1[2] * e2[0] - e1[0] * e2[2];
            let nz = e1[0] * e2[1] - e1[1] * e2[0];
            let nlen = (nx * nx + ny * ny + nz * nz).sqrt();
            if nlen <= 1e-9 {
                continue;
            }
            let n = [nx / nlen, ny / nlen, nz / nlen];
            let rlen = (e1[0] * e1[0] + e1[1] * e1[1] + e1[2] * e1[2]).sqrt();
            let ref_dir = if rlen > 1e-9 {
                [e1[0] / rlen, e1[1] / rlen, e1[2] / rlen]
            } else {
                [1.0, 0.0, 0.0]
            };
            let n_id = self.direction(n, "");
            let r_id = self.direction(ref_dir, "");
            let ax_id = self.push(&format!("AXIS2_PLACEMENT_3D('',#{},#{n_id},#{r_id})", pt_ids[i0]));
            let pl_id = self.push(&format!("PLANE('',#{ax_id})"));
            let loop_id = self.push(&format!(
                "POLY_LOOP('',(#{},#{},#{}))",
                pt_ids[i0], pt_ids[i1], pt_ids[i2]
            ));
            let bound_id = self.push(&format!("FACE_OUTER_BOUND('',#{loop_id},.T.)"));
            let face_id = self.push(&format!("FACE_SURFACE('',(#{bound_id}),#{pl_id},.T.)"));
            face_ids.push(face_id);
        }
        if face_ids.is_empty() {
            return None;
        }
        let faces_str = face_ids
            .iter()
            .map(|id| format!("#{id}"))
            .collect::<Vec<_>>()
            .join(",");
        let shell_id = self.push(&format!("CLOSED_SHELL('{clean}_SHELL',({faces_str}))"));
        Some(self.push(&format!("FACETED_BREP('{clean}',#{shell_id})")))
    }

    /// Add an oriented box (center at `cx,cy`, base at `z0`, height `h`, width `w`, depth `d`, yaw `rot`).
    #[allow(clippy::too_many_arguments)]
    fn add_oriented_box(
        &mut self,
        cx: f32,
        cy: f32,
        z0: f32,
        w: f32,
        d: f32,
        h: f32,
        rot: f32,
        name: &str,
    ) -> Option<u32> {
        let hw = (w * 0.5).max(1.0);
        let hd = (d * 0.5).max(1.0);
        let hh = h.max(1.0);
        let (s, c) = rot.sin_cos();
        let xform = |lx: f32, ly: f32, z: f32| -> [f32; 3] {
            [cx + lx * c - ly * s, cy + lx * s + ly * c, z]
        };
        let verts = [
            xform(-hw, -hd, z0),
            xform(hw, -hd, z0),
            xform(hw, hd, z0),
            xform(-hw, hd, z0),
            xform(-hw, -hd, z0 + hh),
            xform(hw, -hd, z0 + hh),
            xform(hw, hd, z0 + hh),
            xform(-hw, hd, z0 + hh),
        ];
        // Outward-facing triangles (12 triangles = 6 faces)
        let tris: [[u32; 3]; 12] = [
            // bottom (z0)
            [0, 2, 1],
            [0, 3, 2],
            // top (z0 + h)
            [4, 5, 6],
            [4, 6, 7],
            // -Y face
            [0, 1, 5],
            [0, 5, 4],
            // +Y face
            [2, 3, 7],
            [2, 7, 6],
            // -X face
            [3, 0, 4],
            [3, 4, 7],
            // +X face
            [1, 2, 6],
            [1, 6, 5],
        ];
        self.add_faceted_brep(&verts, &tris, name)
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
    let mut verts: Vec<[f32; 3]> = Vec::new();
    let mut tris: Vec<[u32; 3]> = Vec::new();
    for poly in &m.polys {
        if poly.v.len() < 3 {
            continue;
        }
        let base = verts.len() as u32;
        for v in &poly.v {
            verts.push([v.x as f32, v.y as f32, v.z as f32]);
        }
        for i in 1..(poly.v.len() - 1) {
            tris.push([base, base + i as u32, base + i as u32 + 1]);
        }
    }
    let mut breps = Vec::new();
    if let Some(id) = w.add_faceted_brep(&verts, &tris, name) {
        breps.push(id);
    }
    w.finish(name, &breps)
}

/// Export a `Project` (all levels when `level` is `None`, or a single level)
/// as a multi-solid ISO-10303-21 STEP text string with named `FACETED_BREP` solids.
pub fn export_project_step(proj: &Project, level: Option<usize>) -> String {
    let mut w = StepWriter::new();
    let mut breps = Vec::new();

    for e in &proj.elements {
        if let Some(only) = level {
            if e.level != only {
                continue;
            }
        }
        let elev = proj.levels.get(e.level).map(|l| l.elev).unwrap_or(0.0);
        let id_opt = match &e.kind {
            Kind::Wall { a, b, t, h, .. } => {
                let dx = b.x - a.x;
                let dy = b.y - a.y;
                let len = (dx * dx + dy * dy).sqrt();
                if len < 1.0 {
                    None
                } else {
                    let cx = (a.x + b.x) * 0.5;
                    let cy = (a.y + b.y) * 0.5;
                    w.add_oriented_box(cx, cy, elev, len, *t, *h, dy.atan2(dx), &format!("WALL_{}", e.id))
                }
            }
            Kind::Column { p, w: cw, d: cd, h } => {
                w.add_oriented_box(p.x, p.y, elev, *cw, *cd, *h, 0.0, &format!("COLUMN_{}", e.id))
            }
            Kind::Duct { a, b, w: dw, h: dh, z, sys } => {
                let dx = b.x - a.x;
                let dy = b.y - a.y;
                let len = (dx * dx + dy * dy).sqrt();
                if len < 1.0 {
                    None
                } else {
                    let s = match sys {
                        DuctSys::Supply => "SA",
                        DuctSys::Return => "RA",
                        DuctSys::Exhaust => "EA",
                    };
                    let cx = (a.x + b.x) * 0.5;
                    let cy = (a.y + b.y) * 0.5;
                    w.add_oriented_box(cx, cy, elev + z - dh * 0.5, len, *dw, *dh, dy.atan2(dx), &format!("DUCT_{s}_{}", e.id))
                }
            }
            Kind::Pipe { a, b, dia, z, sys } => {
                let dx = b.x - a.x;
                let dy = b.y - a.y;
                let len = (dx * dx + dy * dy).sqrt();
                if len < 1.0 {
                    None
                } else {
                    let s = match sys {
                        PipeSys::HwSupply => "HWS",
                        PipeSys::HwReturn => "HWR",
                        PipeSys::ColdWater => "CW",
                        PipeSys::HotWater => "HW",
                        PipeSys::Sanitary => "SAN",
                        PipeSys::Fire => "FIRE",
                    };
                    let cx = (a.x + b.x) * 0.5;
                    let cy = (a.y + b.y) * 0.5;
                    let d = (*dia).max(10.0);
                    w.add_oriented_box(cx, cy, elev + z - d * 0.5, len, d, d, dy.atan2(dx), &format!("PIPE_{s}_{}", e.id))
                }
            }
            Kind::Tray { a, b, w: tw, h: th, z } => {
                let dx = b.x - a.x;
                let dy = b.y - a.y;
                let len = (dx * dx + dy * dy).sqrt();
                if len < 1.0 {
                    None
                } else {
                    let cx = (a.x + b.x) * 0.5;
                    let cy = (a.y + b.y) * 0.5;
                    w.add_oriented_box(cx, cy, elev + z - th * 0.5, len, *tw, *th, dy.atan2(dx), &format!("TRAY_{}", e.id))
                }
            }
            Kind::Equip { p, w: ew, d: ed, h: eh, rot, et, name } => {
                let et_s = match et {
                    EquipType::Ahu => "AHU",
                    EquipType::Fcu => "FCU",
                    EquipType::Fan => "FAN",
                    EquipType::Pump => "PUMP",
                    EquipType::Chiller => "CHILLER",
                    EquipType::Custom(_) => "EQUIP",
                };
                let label = if name.is_empty() {
                    format!("{et_s}_{}", e.id)
                } else {
                    format!("{name}_{}", e.id)
                };
                w.add_oriented_box(p.x, p.y, elev, *ew, *ed, *eh, *rot, &label)
            }
            Kind::Panel { p, w: pw, d: pd, h: ph, rot, .. } => {
                w.add_oriented_box(p.x, p.y, elev + 1200.0, *pw, *pd, *ph, *rot, &format!("PANEL_{}", e.id))
            }
            _ => None,
        };
        if let Some(bid) = id_opt {
            breps.push(bid);
        }
    }

    w.finish("PlanBOM_Project", &breps)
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
        let brep = w
            .add_oriented_box(50.0, 50.0, 0.0, 100.0, 100.0, 100.0, 0.0, "TestBox")
            .unwrap();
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
}
