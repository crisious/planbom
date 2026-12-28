//! Pure Rust OpenBIM exchange module: IFC4 export, IFC2x3/IFC4 import,
//! and BCF 2.1 (`.bcfzip`) clash-issue package writer.
//!
//! Designed for both desktop and `wasm32` targets with zero extra crates.
//! All PlanBOM coordinates and dimensions are in millimetres (mm).

use crate::i18n::t;
use crate::model::{
    p2, DuctSys, Element, EquipType, Kind, Level, PipeSys, Project, WallType, P2,
};
use crate::theme;
use eframe::egui;
use std::collections::HashMap;
use std::fmt::Write as _;

// ---------------------------------------------------------------------------
// Deterministic IFC GlobalId (22-char IFC Base64)
// ---------------------------------------------------------------------------

const IFC_B64: &[u8; 64] =
    b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz_$";

/// Generates a deterministic 22-character IFC GlobalId from a seed string.
pub fn ifc_global_id(seed: &str) -> String {
    // FNV-1a 128-bit hash split into two 64-bit lanes.
    let mut h1: u64 = 0x6c62_272e_07bb_0142;
    let mut h2: u64 = 0x62b8_2175_6295_c58d;
    for b in seed.bytes() {
        h1 ^= b as u64;
        h1 = h1.wrapping_mul(0x0000_0100_0000_01b3);
        h2 ^= (b as u64).wrapping_add(0x9e37_79b9_7f4a_7c15);
        h2 = h2.wrapping_mul(0xbf58_476d_1ce4_e5b9);
    }
    let bytes = {
        let mut out = [0u8; 16];
        out[..8].copy_from_slice(&h1.to_be_bytes());
        out[8..].copy_from_slice(&h2.to_be_bytes());
        out
    };
    let mut chars = String::with_capacity(22);
    // Standard IFC 128-bit -> 22 base64 chars (first char carries top 2 bits).
    chars.push(IFC_B64[(bytes[0] >> 2).min(63) as usize] as char);
    let mut acc: u32 = (bytes[0] & 0x03) as u32;
    let mut bits: u32 = 2;
    for &b in &bytes[1..] {
        acc = (acc << 8) | (b as u32);
        bits += 8;
        while bits >= 6 {
            bits -= 6;
            let idx = ((acc >> bits) & 0x3f) as usize;
            chars.push(IFC_B64[idx] as char);
        }
    }
    while chars.len() < 22 {
        chars.push('0');
    }
    chars.truncate(22);
    chars
}

/// Generates a deterministic UUID v4-formatted string (for BCF Topic GUIDs).
pub fn deterministic_uuid(seed: &str) -> String {
    let mut h1: u64 = 0x517c_c1b7_2722_0a95;
    let mut h2: u64 = 0x2545_f491_4f6c_dd1d;
    for b in seed.bytes() {
        h1 ^= b as u64;
        h1 = h1.wrapping_mul(0x0000_0100_0000_01b3);
        h2 ^= b as u64;
        h2 = h2.wrapping_mul(0x9e37_79b9_7f4a_7c15);
    }
    let mut b = [0u8; 16];
    b[..8].copy_from_slice(&h1.to_be_bytes());
    b[8..].copy_from_slice(&h2.to_be_bytes());
    b[6] = (b[6] & 0x0f) | 0x40; // version 4
    b[8] = (b[8] & 0x3f) | 0x80; // variant RFC 4122
    format!(
        "{:02x}{:02x}{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}",
        b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7],
        b[8], b[9], b[10], b[11], b[12], b[13], b[14], b[15]
    )
}

// ---------------------------------------------------------------------------
// IFC4 Writer (ISO 10303-21 Part 21)
// ---------------------------------------------------------------------------

struct IfcWriter {
    next_id: u32,
    data: String,
}

impl IfcWriter {
    fn new() -> Self {
        Self {
            next_id: 1,
            data: String::with_capacity(8192),
        }
    }

    fn push(&mut self, body: &str) -> u32 {
        let id = self.next_id;
        self.next_id += 1;
        let _ = writeln!(self.data, "#{id}={body};");
        id
    }

    fn esc(s: &str) -> String {
        s.chars()
            .map(|c| match c {
                '\'' => '_',
                '\n' | '\r' => ' ',
                other => other,
            })
            .collect()
    }

    fn pt3(&mut self, x: f32, y: f32, z: f32) -> u32 {
        self.push(&format!("IFCCARTESIANPOINT(({x:.3},{y:.3},{z:.3}))"))
    }

    fn pt2(&mut self, x: f32, y: f32) -> u32 {
        self.push(&format!("IFCCARTESIANPOINT(({x:.3},{y:.3}))"))
    }

    fn dir3(&mut self, x: f64, y: f64, z: f64) -> u32 {
        self.push(&format!("IFCDIRECTION(({x:.6},{y:.6},{z:.6}))"))
    }

    fn dir2(&mut self, x: f64, y: f64) -> u32 {
        self.push(&format!("IFCDIRECTION(({x:.6},{y:.6}))"))
    }

    fn axis3(&mut self, origin: [f32; 3], z_dir: [f64; 3], x_dir: [f64; 3]) -> u32 {
        let o = self.pt3(origin[0], origin[1], origin[2]);
        let z = self.dir3(z_dir[0], z_dir[1], z_dir[2]);
        let x = self.dir3(x_dir[0], x_dir[1], x_dir[2]);
        self.push(&format!("IFCAXIS2PLACEMENT3D(#{o},#{z},#{x})"))
    }

    fn axis2_zero(&mut self) -> u32 {
        let o = self.pt2(0.0, 0.0);
        let d = self.dir2(1.0, 0.0);
        self.push(&format!("IFCAXIS2PLACEMENT2D(#{o},#{d})"))
    }

    fn local_placement(
        &mut self,
        parent: Option<u32>,
        origin: [f32; 3],
        z_dir: [f64; 3],
        x_dir: [f64; 3],
    ) -> u32 {
        let ax = self.axis3(origin, z_dir, x_dir);
        match parent {
            Some(p) => self.push(&format!("IFCLOCALPLACEMENT(#{p},#{ax})")),
            None => self.push(&format!("IFCLOCALPLACEMENT($,#{ax})")),
        }
    }

    fn rect_solid(&mut self, ctx: u32, len: f32, width: f32, height: f32) -> u32 {
        let prof_pos = self.axis2_zero();
        let prof = self.push(&format!(
            "IFCRECTANGLEPROFILEDEF(.AREA.,$,#{prof_pos},{len:.3},{width:.3})"
        ));
        let solid_pos = self.axis3([0.0, 0.0, 0.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
        let ext_dir = self.dir3(0.0, 0.0, 1.0);
        let solid = self.push(&format!(
            "IFCEXTRUDEDAREASOLID(#{prof},#{solid_pos},#{ext_dir},{height:.3})"
        ));
        let rep = self.push(&format!(
            "IFCSHAPEREPRESENTATION(#{ctx},'Body','SweptSolid',(#{solid}))"
        ));
        self.push(&format!("IFCPRODUCTDEFINITIONSHAPE($,$,(#{rep}))"))
    }

    fn circle_solid(&mut self, ctx: u32, radius: f32, length: f32) -> u32 {
        let prof_pos = self.axis2_zero();
        let prof = self.push(&format!(
            "IFCCIRCLEPROFILEDEF(.AREA.,$,#{prof_pos},{radius:.3})"
        ));
        let solid_pos = self.axis3([0.0, 0.0, 0.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
        let ext_dir = self.dir3(0.0, 0.0, 1.0);
        let solid = self.push(&format!(
            "IFCEXTRUDEDAREASOLID(#{prof},#{solid_pos},#{ext_dir},{length:.3})"
        ));
        let rep = self.push(&format!(
            "IFCSHAPEREPRESENTATION(#{ctx},'Body','SweptSolid',(#{solid}))"
        ));
        self.push(&format!("IFCPRODUCTDEFINITIONSHAPE($,$,(#{rep}))"))
    }

    fn add_qto(&mut self, elem_id: u32, qto_name: &str, quantities: &[(&str, &str, f64)]) {
        let mut q_ids = Vec::with_capacity(quantities.len());
        for &(entity, name, val) in quantities {
            let qid = self.push(&format!("{entity}('{name}',$,{val:.4},$)"));
            q_ids.push(qid);
        }
        let q_list = id_list(&q_ids);
        let gid = ifc_global_id(&format!("qto:{elem_id}:{qto_name}"));
        let qto_id = self.push(&format!(
            "IFCELEMENTQUANTITY('{gid}',$,'{qto_name}',$,$,{q_list})"
        ));
        let rel_gid = ifc_global_id(&format!("relqto:{elem_id}:{qto_name}"));
        self.push(&format!(
            "IFCRELDEFINESBYPROPERTIES('{rel_gid}',$,$,$,(#{elem_id}),#{qto_id})"
        ));
    }

    #[allow(clippy::too_many_arguments)]
    fn add_mep_pset(
        &mut self,
        elem_id: u32,
        pset_name: &str,
        system_code: &str,
        flow_rate: f64,
        velocity_mps: f64,
        pressure_drop_pa_per_m: f64,
        spool_tag: &str,
        seismic_zone: &str,
        level_index: usize,
    ) {
        let sys_clean = Self::esc(system_code);
        let spool_clean = Self::esc(spool_tag);
        let seismic_clean = Self::esc(seismic_zone);
        let p_ids = [
            self.push(&format!(
                "IFCPROPERTYSINGLEVALUE('SystemCode',$,IFCLABEL('{sys_clean}'),$)"
            )),
            self.push(&format!(
                "IFCPROPERTYSINGLEVALUE('FlowRate',$,IFCREAL({flow_rate:.4}),$)"
            )),
            self.push(&format!(
                "IFCPROPERTYSINGLEVALUE('VelocityMps',$,IFCREAL({velocity_mps:.4}),$)"
            )),
            self.push(&format!(
                "IFCPROPERTYSINGLEVALUE('PressureDropPaPerM',$,IFCREAL({pressure_drop_pa_per_m:.4}),$)"
            )),
            self.push(&format!(
                "IFCPROPERTYSINGLEVALUE('SpoolTag',$,IFCLABEL('{spool_clean}'),$)"
            )),
            self.push(&format!(
                "IFCPROPERTYSINGLEVALUE('SeismicZone',$,IFCLABEL('{seismic_clean}'),$)"
            )),
            self.push(&format!(
                "IFCPROPERTYSINGLEVALUE('LevelIndex',$,IFCINTEGER({level_index}),$)"
            )),
        ];
        let p_list = id_list(&p_ids);
        let gid = ifc_global_id(&format!("pset:{elem_id}:{pset_name}"));
        let pset_id = self.push(&format!(
            "IFCPROPERTYSET('{gid}',$,'{pset_name}',$,{p_list})"
        ));
        let rel_gid = ifc_global_id(&format!("relpset:{elem_id}:{pset_name}"));
        self.push(&format!(
            "IFCRELDEFINESBYPROPERTIES('{rel_gid}',$,$,$,(#{elem_id}),#{pset_id})"
        ));
    }

    fn add_port(
        &mut self,
        owner: u32,
        host_elem_id: u32,
        parent_lp: u32,
        local_pos: [f32; 3],
        flow_dir: &str,
        seed: &str,
    ) -> u32 {
        let lp = self.local_placement(
            Some(parent_lp),
            local_pos,
            [0.0, 0.0, 1.0],
            [1.0, 0.0, 0.0],
        );
        let gid = ifc_global_id(&format!("port:{seed}"));
        let port_id = self.push(&format!(
            "IFCDISTRIBUTIONPORT('{gid}',#{owner},'Port',$,$,#{lp},$,$,.{flow_dir}.,$,$)"
        ));
        let rel_gid = ifc_global_id(&format!("relport:{seed}"));
        self.push(&format!(
            "IFCRELCONNECTSPORTTOELEMENT('{rel_gid}',#{owner},$,$,#{port_id},#{host_elem_id})"
        ));
        port_id
    }

    fn finish(self, file_name: &str) -> String {
        let clean = Self::esc(file_name);
        format!(
            "ISO-10303-21;\n\
HEADER;\n\
FILE_DESCRIPTION(('ViewDefinition [CoordinationView_V2.0]'),'2;1');\n\
FILE_NAME('{clean}.ifc','2026-12-27T00:00:00',('PlanBOM'),('PlanBOM'),'PlanBOM openbim.rs','PlanBOM','');\n\
FILE_SCHEMA(('IFC4'));\n\
ENDSEC;\n\
DATA;\n\
{}\
ENDSEC;\n\
END-ISO-10303-21;\n",
            self.data
        )
    }
}

fn id_list(ids: &[u32]) -> String {
    let inner: Vec<String> = ids.iter().map(|i| format!("#{i}")).collect();
    format!("({})", inner.join(","))
}

fn unit_dir_2d(a: P2, b: P2) -> (f64, f64, f64) {
    let dx = (b.x - a.x) as f64;
    let dy = (b.y - a.y) as f64;
    let l = (dx * dx + dy * dy).sqrt();
    if l > 1e-6 {
        (dx / l, dy / l, l)
    } else {
        (1.0, 0.0, 0.0)
    }
}

/// Exports a PlanBOM `Project` to an ISO-10303-21 `IFC4` (`.ifc`) string in millimetres.
pub fn export_ifc4(proj: &Project, project_name: &str) -> String {
    let mut w = IfcWriter::new();
    let proj_clean = IfcWriter::esc(project_name);

    // Owner history (minimal)
    let person = w.push("IFCPERSON($,'PlanBOM',$,$,$,$,$,$)");
    let org = w.push("IFCORGANIZATION($,'PlanBOM',$,$,$)");
    let pao = w.push(&format!("IFCPERSONANDORGANIZATION(#{person},#{org},$)"));
    let app = w.push(&format!(
        "IFCAPPLICATION(#{org},'1.0','PlanBOM OpenBIM','PlanBOM')"
    ));
    let owner = w.push(&format!(
        "IFCOWNERHISTORY(#{pao},#{app},$,.ADDED.,$,$,$,0)"
    ));

    // Units: millimetres, square metres, cubic metres
    let len_unit = w.push("IFCSIUNIT(*,.LENGTHUNIT.,.MILLI.,.METRE.)");
    let area_unit = w.push("IFCSIUNIT(*,.AREAUNIT.,$,.SQUARE_METRE.)");
    let vol_unit = w.push("IFCSIUNIT(*,.VOLUMEUNIT.,$,.CUBIC_METRE.)");
    let units = w.push(&format!(
        "IFCUNITASSIGNMENT((#{len_unit},#{area_unit},#{vol_unit}))"
    ));

    // Representation context
    let world_origin = w.axis3([0.0, 0.0, 0.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
    let ctx = w.push(&format!(
        "IFCGEOMETRICREPRESENTATIONCONTEXT($,'Model',3,1.E-05,#{world_origin},$)"
    ));

    // Spatial hierarchy: Project -> Site -> Building -> Storeys
    let proj_gid = ifc_global_id(&format!("project:{project_name}"));
    let ifc_project = w.push(&format!(
        "IFCPROJECT('{proj_gid}',#{owner},'{proj_clean}',$,$,$,$,(#{ctx}),#{units})"
    ));

    let site_place = w.local_placement(None, [0.0, 0.0, 0.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
    let site_gid = ifc_global_id(&format!("site:{project_name}"));
    let ifc_site = w.push(&format!(
        "IFCSITE('{site_gid}',#{owner},'Default Site',$,$,#{site_place},$,$,.ELEMENT.,$,$,$,$,$)"
    ));

    let bldg_place =
        w.local_placement(Some(site_place), [0.0, 0.0, 0.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
    let bldg_gid = ifc_global_id(&format!("building:{project_name}"));
    let ifc_bldg = w.push(&format!(
        "IFCBUILDING('{bldg_gid}',#{owner},'{proj_clean}',$,$,#{bldg_place},$,$,.ELEMENT.,$,$,$)"
    ));

    w.push(&format!(
        "IFCRELAGGREGATES('{}',#{owner},$,$,#{ifc_project},(#{ifc_site}))",
        ifc_global_id("agg:project:site")
    ));
    w.push(&format!(
        "IFCRELAGGREGATES('{}',#{owner},$,$,#{ifc_site},(#{ifc_bldg}))",
        ifc_global_id("agg:site:building")
    ));

    let levels: Vec<Level> = if proj.levels.is_empty() {
        vec![Level {
            name: "Level 1".into(),
            elev: 0.0,
            height: 4000.0,
        }]
    } else {
        proj.levels.clone()
    };

    let mut storey_ids = Vec::with_capacity(levels.len());
    let mut storey_places = Vec::with_capacity(levels.len());
    let mut storey_elems: Vec<Vec<u32>> = vec![Vec::new(); levels.len()];

    for (i, lvl) in levels.iter().enumerate() {
        let lp = w.local_placement(
            Some(bldg_place),
            [0.0, 0.0, lvl.elev],
            [0.0, 0.0, 1.0],
            [1.0, 0.0, 0.0],
        );
        let name = IfcWriter::esc(&lvl.name);
        let gid = ifc_global_id(&format!("storey:{i}:{}", lvl.name));
        let sid = w.push(&format!(
            "IFCBUILDINGSTOREY('{gid}',#{owner},'{name}',$,$,#{lp},$,$,.ELEMENT.,{:.3})",
            lvl.elev
        ));
        storey_ids.push(sid);
        storey_places.push(lp);
    }

    w.push(&format!(
        "IFCRELAGGREGATES('{}',#{owner},$,$,#{ifc_bldg},{})",
        ifc_global_id("agg:building:storeys"),
        id_list(&storey_ids)
    ));

    // Elements
    let mut exported_ports: Vec<(u32, u64, [f32; 3])> = Vec::new();
    for el in &proj.elements {
        let li = el.level.min(storey_ids.len() - 1);
        let storey_elev = levels[li].elev;
        let parent_lp = storey_places[li];
        let gid = ifc_global_id(&format!("elem:{}", el.id));
        let name = IfcWriter::esc(&el.type_name());

        let created = match &el.kind {
            Kind::Wall { a, b, t, h, .. } => {
                let (ux, uy, len) = unit_dir_2d(*a, *b);
                if len < 1.0 {
                    continue;
                }
                let mid = [(a.x + b.x) * 0.5, (a.y + b.y) * 0.5, 0.0];
                let lp = w.local_placement(Some(parent_lp), mid, [0.0, 0.0, 1.0], [ux, uy, 0.0]);
                let shape = w.rect_solid(ctx, len as f32, *t, *h);
                let id = w.push(&format!(
                    "IFCWALL('{gid}',#{owner},'{name}',$,$,#{lp},#{shape},$,.STANDARD.)"
                ));
                let len_m = len / 1000.0;
                let h_m = *h as f64 / 1000.0;
                let t_m = *t as f64 / 1000.0;
                w.add_qto(
                    id,
                    "Qto_WallBaseQuantities",
                    &[
                        ("IFCQUANTITYLENGTH", "Length", len_m),
                        ("IFCQUANTITYLENGTH", "Height", h_m),
                        ("IFCQUANTITYAREA", "GrossSideArea", len_m * h_m),
                        ("IFCQUANTITYVOLUME", "GrossVolume", len_m * h_m * t_m),
                    ],
                );
                Some(id)
            }
            Kind::Column { p, w: cw, d, h } => {
                let lp =
                    w.local_placement(Some(parent_lp), [p.x, p.y, 0.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
                let shape = w.rect_solid(ctx, *cw, *d, *h);
                Some(w.push(&format!(
                    "IFCCOLUMN('{gid}',#{owner},'{name}',$,$,#{lp},#{shape},$,.COLUMN.)"
                )))
            }
            Kind::Door { d: dist, w: dw, h, .. } => {
                let lp = w.local_placement(
                    Some(parent_lp),
                    [*dist, 0.0, 0.0],
                    [0.0, 0.0, 1.0],
                    [1.0, 0.0, 0.0],
                );
                let shape = w.rect_solid(ctx, *dw, 100.0, *h);
                Some(w.push(&format!(
                    "IFCDOOR('{gid}',#{owner},'{name}',$,$,#{lp},#{shape},$,{:.3},{:.3},.DOOR.,$,$)",
                    *h, *dw
                )))
            }
            Kind::Window {
                d: dist,
                w: ww,
                h,
                sill,
                ..
            } => {
                let lp = w.local_placement(
                    Some(parent_lp),
                    [*dist, 0.0, *sill],
                    [0.0, 0.0, 1.0],
                    [1.0, 0.0, 0.0],
                );
                let shape = w.rect_solid(ctx, *ww, 100.0, *h);
                Some(w.push(&format!(
                    "IFCWINDOW('{gid}',#{owner},'{name}',$,$,#{lp},#{shape},$,{:.3},{:.3},.WINDOW.,$,$)",
                    *h, *ww
                )))
            }
            Kind::Duct { a, b, w: dw, h, z, .. } => {
                let (ux, uy, len) = unit_dir_2d(*a, *b);
                if len < 1.0 {
                    continue;
                }
                let mid = [(a.x + b.x) * 0.5, (a.y + b.y) * 0.5, *z - *h * 0.5];
                let lp = w.local_placement(Some(parent_lp), mid, [0.0, 0.0, 1.0], [ux, uy, 0.0]);
                let shape = w.rect_solid(ctx, len as f32, *dw, *h);
                let id = w.push(&format!(
                    "IFCDUCTSEGMENT('{gid}',#{owner},'{name}',$,$,#{lp},#{shape},$,.RIGIDSEGMENT.)"
                ));
                let len_m = len / 1000.0;
                let w_m = *dw as f64 / 1000.0;
                let h_m = *h as f64 / 1000.0;
                w.add_qto(
                    id,
                    "Qto_DuctSegmentBaseQuantities",
                    &[
                        ("IFCQUANTITYLENGTH", "Length", len_m),
                        ("IFCQUANTITYAREA", "OuterSurfaceArea", 2.0 * (w_m + h_m) * len_m),
                        ("IFCQUANTITYAREA", "CrossSectionArea", w_m * h_m),
                    ],
                );
                Some(id)
            }
            Kind::Pipe { a, b, dia, z, .. } => {
                let (ux, uy, len) = unit_dir_2d(*a, *b);
                if len < 1.0 {
                    continue;
                }
                // Extrude circle along local Z = (ux, uy, 0) starting at point `a`.
                let x_dir = [-uy, ux, 0.0];
                let lp = w.local_placement(Some(parent_lp), [a.x, a.y, *z], [ux, uy, 0.0], x_dir);
                let shape = w.circle_solid(ctx, *dia * 0.5, len as f32);
                let id = w.push(&format!(
                    "IFCPIPESEGMENT('{gid}',#{owner},'{name}',$,$,#{lp},#{shape},$,.RIGIDSEGMENT.)"
                ));
                let len_m = len / 1000.0;
                let d_m = *dia as f64 / 1000.0;
                let pi = std::f64::consts::PI;
                w.add_qto(
                    id,
                    "Qto_PipeSegmentBaseQuantities",
                    &[
                        ("IFCQUANTITYLENGTH", "Length", len_m),
                        ("IFCQUANTITYAREA", "OuterSurfaceArea", pi * d_m * len_m),
                        ("IFCQUANTITYAREA", "CrossSectionArea", pi * (d_m * 0.5) * (d_m * 0.5)),
                    ],
                );
                Some(id)
            }
            Kind::Tray { a, b, w: tw, h, z } => {
                let (ux, uy, len) = unit_dir_2d(*a, *b);
                if len < 1.0 {
                    continue;
                }
                let mid = [(a.x + b.x) * 0.5, (a.y + b.y) * 0.5, *z - *h * 0.5];
                let lp = w.local_placement(Some(parent_lp), mid, [0.0, 0.0, 1.0], [ux, uy, 0.0]);
                let shape = w.rect_solid(ctx, len as f32, *tw, *h);
                let id = w.push(&format!(
                    "IFCCABLECARRIERSEGMENT('{gid}',#{owner},'{name}',$,$,#{lp},#{shape},$,.CABLETRAYSEGMENT.)"
                ));
                let len_m = len / 1000.0;
                let w_m = *tw as f64 / 1000.0;
                let h_m = *h as f64 / 1000.0;
                w.add_qto(
                    id,
                    "Qto_CableCarrierSegmentBaseQuantities",
                    &[
                        ("IFCQUANTITYLENGTH", "Length", len_m),
                        ("IFCQUANTITYAREA", "CrossSectionArea", w_m * h_m),
                    ],
                );
                Some(id)
            }
            Kind::Terminal { p, size, z, .. } => {
                let lp = w.local_placement(
                    Some(parent_lp),
                    [p.x, p.y, *z],
                    [0.0, 0.0, 1.0],
                    [1.0, 0.0, 0.0],
                );
                let shape = w.rect_solid(ctx, *size, *size, 60.0);
                Some(w.push(&format!(
                    "IFCAIRTERMINAL('{gid}',#{owner},'{name}',$,$,#{lp},#{shape},$,.DIFFUSER.)"
                )))
            }
            Kind::Equip {
                p,
                w: ew,
                d,
                h,
                rot,
                et,
                name: ename,
            } => {
                let (s, co) = rot.sin_cos();
                let lp = w.local_placement(
                    Some(parent_lp),
                    [p.x, p.y, et.base()],
                    [0.0, 0.0, 1.0],
                    [co as f64, s as f64, 0.0],
                );
                let shape = w.rect_solid(ctx, *ew, *d, *h);
                let ename_clean = IfcWriter::esc(ename);
                Some(w.push(&format!(
                    "IFCBUILDINGELEMENTPROXY('{gid}',#{owner},'{ename_clean}',$,$,#{lp},#{shape},$,.NOTDEFINED.)"
                )))
            }
            Kind::Light {
                p,
                w: lw,
                d,
                z,
                rot,
            } => {
                let (s, co) = rot.sin_cos();
                let lp = w.local_placement(
                    Some(parent_lp),
                    [p.x, p.y, *z],
                    [0.0, 0.0, 1.0],
                    [co as f64, s as f64, 0.0],
                );
                let shape = w.rect_solid(ctx, *lw, *d, 70.0);
                Some(w.push(&format!(
                    "IFCLIGHTFIXTURE('{gid}',#{owner},'{name}',$,$,#{lp},#{shape},$,.POINTSOURCE.)"
                )))
            }
            Kind::Panel {
                p,
                w: pw,
                d,
                h,
                rot,
                name: pname,
            } => {
                let (s, co) = rot.sin_cos();
                let lp = w.local_placement(
                    Some(parent_lp),
                    [p.x, p.y, 200.0],
                    [0.0, 0.0, 1.0],
                    [co as f64, s as f64, 0.0],
                );
                let shape = w.rect_solid(ctx, *pw, *d, *h);
                let pname_clean = IfcWriter::esc(pname);
                Some(w.push(&format!(
                    "IFCELECTRICDISTRIBUTIONBOARD('{gid}',#{owner},'{pname_clean}',$,$,#{lp},#{shape},$,.DISTRIBUTIONBOARD.)"
                )))
            }
            Kind::Sprinkler { p, z } => {
                let lp = w.local_placement(
                    Some(parent_lp),
                    [p.x, p.y, *z],
                    [0.0, 0.0, 1.0],
                    [1.0, 0.0, 0.0],
                );
                let shape = w.circle_solid(ctx, 45.0, 120.0);
                Some(w.push(&format!(
                    "IFCFIRESUPPRESSIONTERMINAL('{gid}',#{owner},'{name}',$,$,#{lp},#{shape},$,.SPRINKLER.)"
                )))
            }
            // Non-physical annotation / room / grid records omitted from 3D IFC export.
            Kind::Room { .. } | Kind::Grid { .. } | Kind::Dim { .. } | Kind::Text { .. } => None,
        };

        if let Some(eid) = created {
            storey_elems[li].push(eid);

            // Emit Pset_PlanBOM_MEP engineering & construction properties
            let (sys_code, flow_rate, vel_mps, dp_pa_m) = match &el.kind {
                Kind::Duct { sys, .. } => (format!("{sys:?}"), 0.0, 4.5, 0.8),
                Kind::Pipe { sys, .. } => (format!("{sys:?}"), 0.0, 1.5, 180.0),
                Kind::Tray { .. } => ("Tray".to_string(), 0.0, 0.0, 0.0),
                Kind::Terminal { sys, flow, .. } => (format!("{sys:?}"), *flow as f64, 2.5, 0.0),
                Kind::Equip { et, .. } => (format!("{et:?}"), 0.0, 0.0, 0.0),
                Kind::Sprinkler { .. } => ("FireSprinkler".to_string(), 80.0, 0.0, 0.0),
                Kind::Panel { .. } => ("ElecPanel".to_string(), 0.0, 0.0, 0.0),
                _ => (format!("{:?}", el.cat()), 0.0, 0.0, 0.0),
            };
            w.add_mep_pset(
                eid,
                "Pset_PlanBOM_MEP",
                &sys_code,
                flow_rate,
                vel_mps,
                dp_pa_m,
                &el.mark,
                "KDS-Zone-I",
                li,
            );

            // Emit IfcDistributionPort entities for MEP elements
            match &el.kind {
                Kind::Duct { a, b, z, .. }
                | Kind::Pipe { a, b, z, .. }
                | Kind::Tray { a, b, z, .. } => {
                    let pa_local = [a.x, a.y, *z];
                    let pb_local = [b.x, b.y, *z];
                    let port_a =
                        w.add_port(owner, eid, parent_lp, pa_local, "SINK", &format!("{}:A", el.id));
                    let port_b = w.add_port(
                        owner,
                        eid,
                        parent_lp,
                        pb_local,
                        "SOURCE",
                        &format!("{}:B", el.id),
                    );
                    exported_ports.push((port_a, el.id, [a.x, a.y, storey_elev + *z]));
                    exported_ports.push((port_b, el.id, [b.x, b.y, storey_elev + *z]));
                }
                Kind::Terminal { p, z, .. } | Kind::Sprinkler { p, z } => {
                    let pos = [p.x, p.y, *z];
                    let pid = w.add_port(
                        owner,
                        eid,
                        parent_lp,
                        pos,
                        "SINKANDSOURCE",
                        &format!("{}:C", el.id),
                    );
                    exported_ports.push((pid, el.id, [p.x, p.y, storey_elev + *z]));
                }
                Kind::Equip { p, et, .. } => {
                    let z = et.base();
                    let pos = [p.x, p.y, z];
                    let pid = w.add_port(
                        owner,
                        eid,
                        parent_lp,
                        pos,
                        "SINKANDSOURCE",
                        &format!("{}:C", el.id),
                    );
                    exported_ports.push((pid, el.id, [p.x, p.y, storey_elev + z]));
                }
                Kind::Panel { p, .. } => {
                    let pos = [p.x, p.y, 200.0];
                    let pid = w.add_port(
                        owner,
                        eid,
                        parent_lp,
                        pos,
                        "SINKANDSOURCE",
                        &format!("{}:C", el.id),
                    );
                    exported_ports.push((pid, el.id, [p.x, p.y, storey_elev + 200.0]));
                }
                _ => {}
            }
        }
    }

    // Emit IFCRELCONNECTSPORTS for port pairs within 50.0 mm 3D snap tolerance
    const PORT_SNAP_MM: f32 = 50.0;
    let snap_sq = PORT_SNAP_MM * PORT_SNAP_MM;
    for i in 0..exported_ports.len() {
        let (p1_id, host1, c1) = exported_ports[i];
        for j in (i + 1)..exported_ports.len() {
            let (p2_id, host2, c2) = exported_ports[j];
            if host1 == host2 {
                continue;
            }
            let dx = c1[0] - c2[0];
            let dy = c1[1] - c2[1];
            let dz = c1[2] - c2[2];
            if dx * dx + dy * dy + dz * dz <= snap_sq {
                let rel_gid = ifc_global_id(&format!("connport:{p1_id}:{p2_id}"));
                w.push(&format!(
                    "IFCRELCONNECTSPORTS('{rel_gid}',#{owner},$,$,#{p1_id},#{p2_id},$)"
                ));
            }
        }
    }

    for (i, elems) in storey_elems.iter().enumerate() {
        if !elems.is_empty() {
            let sid = storey_ids[i];
            let list = id_list(elems);
            let rel_gid = ifc_global_id(&format!("contain:storey:{i}"));
            w.push(&format!(
                "IFCRELCONTAINEDINSPATIALSTRUCTURE('{rel_gid}',#{owner},$,$,{list},#{sid})"
            ));
        }
    }

    w.finish(project_name)
}

// ---------------------------------------------------------------------------
// IFC2x3 / IFC4 Reader (Pure Rust STEP Part 21 parser)
// ---------------------------------------------------------------------------

#[derive(Clone, Debug)]
struct StepEntity {
    name: String,
    args: String,
}

fn parse_step_entities(ifc_text: &str) -> HashMap<u32, StepEntity> {
    let mut map = HashMap::new();
    let mut buf = String::new();
    let mut in_data = false;

    for raw_line in ifc_text.lines() {
        let line = raw_line.trim();
        if line.is_empty() {
            continue;
        }
        let upper = line.to_ascii_uppercase();
        if upper == "DATA;" {
            in_data = true;
            continue;
        }
        if upper == "ENDSEC;" && in_data {
            break;
        }
        if !in_data {
            continue;
        }
        buf.push_str(line);
        if !line.ends_with(';') {
            continue;
        }
        let stmt = buf.trim_end_matches(';').trim();
        if let Some(rest) = stmt.strip_prefix('#') {
            if let Some((id_str, rhs)) = rest.split_once('=') {
                if let Ok(id) = id_str.trim().parse::<u32>() {
                    let rhs = rhs.trim();
                    if let Some(open) = rhs.find('(') {
                        if let Some(close) = rhs.rfind(')') {
                            if close > open {
                                let name = rhs[..open].trim().to_ascii_uppercase();
                                let args = rhs[open + 1..close].trim().to_string();
                                map.insert(id, StepEntity { name, args });
                            }
                        }
                    }
                }
            }
        }
        buf.clear();
    }
    map
}

/// Splits top-level comma-separated STEP arguments, respecting nested parentheses and quotes.
fn split_step_args(s: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut depth = 0i32;
    let mut in_str = false;
    let mut start = 0usize;
    let bytes = s.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        match bytes[i] {
            b'\'' => in_str = !in_str,
            b'(' if !in_str => depth += 1,
            b')' if !in_str => depth -= 1,
            b',' if !in_str && depth == 0 => {
                out.push(s[start..i].trim());
                start = i + 1;
            }
            _ => {}
        }
        i += 1;
    }
    if start <= s.len() {
        let tail = s[start..].trim();
        if !tail.is_empty() || !out.is_empty() {
            out.push(tail);
        }
    }
    out
}

fn parse_ref(arg: &str) -> Option<u32> {
    arg.trim().strip_prefix('#')?.parse::<u32>().ok()
}

fn parse_ref_list(arg: &str) -> Vec<u32> {
    let inner = arg.trim().trim_start_matches('(').trim_end_matches(')');
    split_step_args(inner)
        .into_iter()
        .filter_map(parse_ref)
        .collect()
}

fn parse_str(arg: &str) -> String {
    let t = arg.trim();
    if t == "$" {
        return String::new();
    }
    t.trim_matches('\'').to_string()
}

fn parse_f64(arg: &str) -> Option<f64> {
    let t = arg.trim();
    if t == "$" {
        return None;
    }
    t.parse::<f64>().ok()
}

fn parse_tuple_f64(arg: &str) -> Vec<f64> {
    let inner = arg.trim().trim_start_matches('(').trim_end_matches(')');
    split_step_args(inner)
        .into_iter()
        .filter_map(parse_f64)
        .collect()
}

fn detect_length_scale_to_mm(entities: &HashMap<u32, StepEntity>) -> f64 {
    for ent in entities.values() {
        if ent.name == "IFCSIUNIT" {
            let args = split_step_args(&ent.args);
            if args.len() >= 4 && args[1].contains("LENGTHUNIT") {
                let prefix = args[2];
                if prefix.contains("MILLI") {
                    return 1.0;
                } else if prefix.contains("CENTI") {
                    return 10.0;
                } else if prefix.contains("DECI") {
                    return 100.0;
                } else {
                    return 1000.0;
                }
            }
        }
    }
    1000.0
}

#[derive(Clone, Copy)]
struct Placement {
    origin: [f64; 3],
    z_dir: [f64; 3],
    x_dir: [f64; 3],
}

fn norm3(v: [f64; 3]) -> [f64; 3] {
    let l = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    if l > 1e-9 {
        [v[0] / l, v[1] / l, v[2] / l]
    } else {
        [0.0, 0.0, 1.0]
    }
}

fn cross3(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn resolve_axis3(entities: &HashMap<u32, StepEntity>, id: u32, scale: f64) -> Placement {
    let default = Placement {
        origin: [0.0, 0.0, 0.0],
        z_dir: [0.0, 0.0, 1.0],
        x_dir: [1.0, 0.0, 0.0],
    };
    let Some(ent) = entities.get(&id) else {
        return default;
    };
    let args = split_step_args(&ent.args);
    let origin = args
        .first()
        .and_then(|a| parse_ref(a))
        .and_then(|pid| entities.get(&pid))
        .map(|pe| {
            let coords = parse_tuple_f64(split_step_args(&pe.args).first().copied().unwrap_or(""));
            [
                coords.first().copied().unwrap_or(0.0) * scale,
                coords.get(1).copied().unwrap_or(0.0) * scale,
                coords.get(2).copied().unwrap_or(0.0) * scale,
            ]
        })
        .unwrap_or([0.0, 0.0, 0.0]);
    let z_dir = args
        .get(1)
        .and_then(|a| parse_ref(a))
        .and_then(|did| entities.get(&did))
        .map(|de| {
            let c = parse_tuple_f64(split_step_args(&de.args).first().copied().unwrap_or(""));
            norm3([
                c.first().copied().unwrap_or(0.0),
                c.get(1).copied().unwrap_or(0.0),
                c.get(2).copied().unwrap_or(1.0),
            ])
        })
        .unwrap_or([0.0, 0.0, 1.0]);
    let x_dir = args
        .get(2)
        .and_then(|a| parse_ref(a))
        .and_then(|did| entities.get(&did))
        .map(|de| {
            let c = parse_tuple_f64(split_step_args(&de.args).first().copied().unwrap_or(""));
            norm3([
                c.first().copied().unwrap_or(1.0),
                c.get(1).copied().unwrap_or(0.0),
                c.get(2).copied().unwrap_or(0.0),
            ])
        })
        .unwrap_or([1.0, 0.0, 0.0]);
    Placement {
        origin,
        z_dir,
        x_dir,
    }
}

fn resolve_local_placement(
    entities: &HashMap<u32, StepEntity>,
    id: u32,
    scale: f64,
    depth: u32,
) -> Placement {
    let default = Placement {
        origin: [0.0, 0.0, 0.0],
        z_dir: [0.0, 0.0, 1.0],
        x_dir: [1.0, 0.0, 0.0],
    };
    if depth > 16 {
        return default;
    }
    let Some(ent) = entities.get(&id) else {
        return default;
    };
    if ent.name != "IFCLOCALPLACEMENT" {
        return default;
    }
    let args = split_step_args(&ent.args);
    let local = args
        .get(1)
        .and_then(|a| parse_ref(a))
        .map(|ax| resolve_axis3(entities, ax, scale))
        .unwrap_or(default);
    let Some(parent_id) = args.first().and_then(|a| parse_ref(a)) else {
        return local;
    };
    let parent = resolve_local_placement(entities, parent_id, scale, depth + 1);
    let py = cross3(parent.z_dir, parent.x_dir);
    let o = local.origin;
    let world_origin = [
        parent.origin[0] + parent.x_dir[0] * o[0] + py[0] * o[1] + parent.z_dir[0] * o[2],
        parent.origin[1] + parent.x_dir[1] * o[0] + py[1] * o[1] + parent.z_dir[1] * o[2],
        parent.origin[2] + parent.x_dir[2] * o[0] + py[2] * o[1] + parent.z_dir[2] * o[2],
    ];
    let xform = |v: [f64; 3]| {
        norm3([
            parent.x_dir[0] * v[0] + py[0] * v[1] + parent.z_dir[0] * v[2],
            parent.x_dir[1] * v[0] + py[1] * v[1] + parent.z_dir[1] * v[2],
            parent.x_dir[2] * v[0] + py[2] * v[1] + parent.z_dir[2] * v[2],
        ])
    };
    Placement {
        origin: world_origin,
        z_dir: xform(local.z_dir),
        x_dir: xform(local.x_dir),
    }
}

enum ExtrudedProfile {
    Rect { x: f32, y: f32, depth: f32 },
    Circle { radius: f32, depth: f32 },
}

fn resolve_extrusion(
    entities: &HashMap<u32, StepEntity>,
    shape_id: u32,
    scale: f64,
) -> Option<ExtrudedProfile> {
    let shape = entities.get(&shape_id)?;
    let s_args = split_step_args(&shape.args);
    let reps = parse_ref_list(s_args.get(2)?);
    for rid in reps {
        let Some(rep) = entities.get(&rid) else {
            continue;
        };
        let r_args = split_step_args(&rep.args);
        let items = parse_ref_list(r_args.get(3).copied().unwrap_or(""));
        for iid in items {
            let Some(item) = entities.get(&iid) else {
                continue;
            };
            if item.name != "IFCEXTRUDEDAREASOLID" {
                continue;
            }
            let e_args = split_step_args(&item.args);
            let prof_id = parse_ref(e_args.first()?)?;
            let depth = (parse_f64(e_args.get(3)?)? * scale) as f32;
            let prof = entities.get(&prof_id)?;
            let p_args = split_step_args(&prof.args);
            match prof.name.as_str() {
                "IFCRECTANGLEPROFILEDEF" => {
                    let x = (parse_f64(p_args.get(3)?)? * scale) as f32;
                    let y = (parse_f64(p_args.get(4)?)? * scale) as f32;
                    return Some(ExtrudedProfile::Rect { x, y, depth });
                }
                "IFCCIRCLEPROFILEDEF" => {
                    let radius = (parse_f64(p_args.get(3)?)? * scale) as f32;
                    return Some(ExtrudedProfile::Circle { radius, depth });
                }
                _ => {}
            }
        }
    }
    None
}

/// Summary of IFC4 MEP distribution port topology and property sets.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct IfcTopologySummary {
    pub port_count: usize,
    pub connected_port_pairs: usize,
    pub pset_count: usize,
    pub storey_count: usize,
}

/// Scans STEP entities in an IFC4 text to count ports, connected port pairs, property sets, and storeys.
pub fn inspect_ifc4_topology(ifc_text: &str) -> IfcTopologySummary {
    let entities = parse_step_entities(ifc_text);
    let mut summary = IfcTopologySummary::default();
    for ent in entities.values() {
        match ent.name.as_str() {
            "IFCDISTRIBUTIONPORT" => summary.port_count += 1,
            "IFCRELCONNECTSPORTS" => summary.connected_port_pairs += 1,
            "IFCPROPERTYSET" => summary.pset_count += 1,
            "IFCBUILDINGSTOREY" => summary.storey_count += 1,
            _ => {}
        }
    }
    summary
}

/// Imports an IFC file along with its topology/property-set summary.
pub fn import_ifc_with_topology(ifc_text: &str) -> Result<(Project, IfcTopologySummary), String> {
    let proj = import_ifc(ifc_text)?;
    let topo = inspect_ifc4_topology(ifc_text);
    Ok((proj, topo))
}

fn extract_mep_psets(entities: &HashMap<u32, StepEntity>) -> HashMap<u32, HashMap<String, String>> {
    let mut result: HashMap<u32, HashMap<String, String>> = HashMap::new();
    for ent in entities.values() {
        if ent.name != "IFCRELDEFINESBYPROPERTIES" {
            continue;
        }
        let args = split_step_args(&ent.args);
        if args.len() < 6 {
            continue;
        }
        let Some(pset_id) = parse_ref(args[5]) else {
            continue;
        };
        let Some(pset) = entities.get(&pset_id) else {
            continue;
        };
        if pset.name != "IFCPROPERTYSET" {
            continue;
        }
        let pset_args = split_step_args(&pset.args);
        let pset_name = pset_args.get(2).map(|a| parse_str(a)).unwrap_or_default();
        if pset_name != "Pset_PlanBOM_MEP" {
            continue;
        }
        let mut props = HashMap::new();
        for prop_id in parse_ref_list(pset_args.get(4).copied().unwrap_or("")) {
            let Some(prop) = entities.get(&prop_id) else {
                continue;
            };
            if prop.name != "IFCPROPERTYSINGLEVALUE" {
                continue;
            }
            let pa = split_step_args(&prop.args);
            let k = pa.first().map(|a| parse_str(a)).unwrap_or_default();
            let raw_v = pa.get(2).copied().unwrap_or("");
            let v = if let Some(start) = raw_v.find('(') {
                if let Some(end) = raw_v.rfind(')') {
                    raw_v[start + 1..end].trim().trim_matches('\'').to_string()
                } else {
                    String::new()
                }
            } else {
                parse_str(raw_v)
            };
            if !k.is_empty() {
                props.insert(k, v);
            }
        }
        for elem_id in parse_ref_list(args[4]) {
            result.insert(elem_id, props.clone());
        }
    }
    result
}

/// Imports an `IFC2x3` or `IFC4` (`.ifc`) file text into a PlanBOM `Project`.
pub fn import_ifc(ifc_text: &str) -> Result<Project, String> {
    let entities = parse_step_entities(ifc_text);
    if entities.is_empty() {
        return Err(t("IFC 데이터 섹션이 비어 있습니다.", "IFC DATA section is empty.").to_string());
    }

    let mep_psets = extract_mep_psets(&entities);
    let scale = detect_length_scale_to_mm(&entities);

    // Project name
    let proj_name = entities
        .values()
        .find(|e| e.name == "IFCPROJECT")
        .and_then(|e| split_step_args(&e.args).get(2).map(|a| parse_str(a)))
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "Imported IFC".to_string());

    // Storeys sorted by elevation
    let mut storey_rows: Vec<(u32, String, f32)> = Vec::new();
    for (&id, ent) in &entities {
        if ent.name == "IFCBUILDINGSTOREY" {
            let args = split_step_args(&ent.args);
            let name = args
                .get(2)
                .map(|a| parse_str(a))
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| format!("Storey {id}"));
            let elev = args
                .get(9)
                .and_then(|a| parse_f64(a))
                .map(|v| (v * scale) as f32)
                .unwrap_or(0.0);
            storey_rows.push((id, name, elev));
        }
    }
    storey_rows.sort_by(|a, b| a.2.partial_cmp(&b.2).unwrap_or(std::cmp::Ordering::Equal));

    let mut storey_to_level: HashMap<u32, usize> = HashMap::new();
    let levels: Vec<Level> = if storey_rows.is_empty() {
        vec![Level {
            name: t("1층", "Level 1").into(),
            elev: 0.0,
            height: 4000.0,
        }]
    } else {
        storey_rows
            .iter()
            .enumerate()
            .map(|(i, (sid, name, elev))| {
                storey_to_level.insert(*sid, i);
                let next_elev = storey_rows.get(i + 1).map(|r| r.2).unwrap_or(*elev + 4000.0);
                Level {
                    name: name.clone(),
                    elev: *elev,
                    height: (next_elev - *elev).max(2400.0),
                }
            })
            .collect()
    };

    // Map elements to storey index via IFCRELCONTAINEDINSPATIALSTRUCTURE
    let mut elem_to_level: HashMap<u32, usize> = HashMap::new();
    for ent in entities.values() {
        if ent.name == "IFCRELCONTAINEDINSPATIALSTRUCTURE" {
            let args = split_step_args(&ent.args);
            if args.len() >= 6 {
                if let Some(sid) = parse_ref(args[5]) {
                    if let Some(&li) = storey_to_level.get(&sid) {
                        for eid in parse_ref_list(args[4]) {
                            elem_to_level.insert(eid, li);
                        }
                    }
                }
            }
        }
    }

    let mut elements = Vec::new();
    let mut next_id = 1u64;

    let mut sorted_ids: Vec<u32> = entities.keys().copied().collect();
    sorted_ids.sort_unstable();

    for eid in sorted_ids {
        let Some(ent) = entities.get(&eid) else {
            continue;
        };
        let is_supported = matches!(
            ent.name.as_str(),
            "IFCWALL"
                | "IFCWALLSTANDARDCASE"
                | "IFCCOLUMN"
                | "IFCDOOR"
                | "IFCWINDOW"
                | "IFCDUCTSEGMENT"
                | "IFCPIPESEGMENT"
                | "IFCCABLECARRIERSEGMENT"
                | "IFCAIRTERMINAL"
                | "IFCBUILDINGELEMENTPROXY"
                | "IFCLIGHTFIXTURE"
                | "IFCELECTRICDISTRIBUTIONBOARD"
                | "IFCFIRESUPPRESSIONTERMINAL"
        );
        if !is_supported {
            continue;
        }
        let args = split_step_args(&ent.args);
        let name = args.get(2).map(|a| parse_str(a)).unwrap_or_default();
        let li = elem_to_level.get(&eid).copied().unwrap_or(0).min(levels.len() - 1);
        let storey_elev = levels[li].elev;

        let place = args
            .get(5)
            .and_then(|a| parse_ref(a))
            .map(|pid| resolve_local_placement(&entities, pid, scale, 0))
            .unwrap_or(Placement {
                origin: [0.0, 0.0, storey_elev as f64],
                z_dir: [0.0, 0.0, 1.0],
                x_dir: [1.0, 0.0, 0.0],
            });
        let prof = args
            .get(6)
            .and_then(|a| parse_ref(a))
            .and_then(|sid| resolve_extrusion(&entities, sid, scale));

        let ox = place.origin[0] as f32;
        let oy = place.origin[1] as f32;
        let oz_rel = place.origin[2] as f32 - storey_elev;
        let ux = place.x_dir[0] as f32;
        let uy = place.x_dir[1] as f32;
        let rot = uy.atan2(ux);

        let kind = match ent.name.as_str() {
            "IFCWALL" | "IFCWALLSTANDARDCASE" => {
                let (len, t_val, h_val) = match prof {
                    Some(ExtrudedProfile::Rect { x, y, depth }) => (x, y, depth),
                    _ => (3000.0, 200.0, 3000.0),
                };
                let half = p2(ux * len * 0.5, uy * len * 0.5);
                let c = p2(ox, oy);
                let wt = if t_val >= 250.0 {
                    WallType::Ext300
                } else if t_val >= 150.0 {
                    WallType::Int200
                } else {
                    WallType::Part100
                };
                Kind::Wall {
                    a: c - half,
                    b: c + half,
                    t: t_val,
                    h: h_val,
                    wt,
                }
            }
            "IFCCOLUMN" => {
                let (w, d, h) = match prof {
                    Some(ExtrudedProfile::Rect { x, y, depth }) => (x, y, depth),
                    _ => (400.0, 400.0, 3500.0),
                };
                Kind::Column {
                    p: p2(ox, oy),
                    w,
                    d,
                    h,
                }
            }
            "IFCDOOR" => {
                let (w, h) = match prof {
                    Some(ExtrudedProfile::Rect { x, depth, .. }) => (x, depth),
                    _ => (900.0, 2100.0),
                };
                Kind::Door {
                    host: 0,
                    d: ox,
                    w,
                    h,
                    flip: false,
                }
            }
            "IFCWINDOW" => {
                let (w, h) = match prof {
                    Some(ExtrudedProfile::Rect { x, depth, .. }) => (x, depth),
                    _ => (1200.0, 1200.0),
                };
                Kind::Window {
                    host: 0,
                    d: ox,
                    w,
                    h,
                    sill: oz_rel.max(0.0),
                }
            }
            "IFCDUCTSEGMENT" => {
                let (len, w, h) = match prof {
                    Some(ExtrudedProfile::Rect { x, y, depth }) => (x, y, depth),
                    _ => (2000.0, 400.0, 300.0),
                };
                let half = p2(ux * len * 0.5, uy * len * 0.5);
                let c = p2(ox, oy);
                Kind::Duct {
                    a: c - half,
                    b: c + half,
                    w,
                    h,
                    z: oz_rel + h * 0.5,
                    sys: DuctSys::Supply,
                }
            }
            "IFCPIPESEGMENT" => {
                let (dia, len) = match prof {
                    Some(ExtrudedProfile::Circle { radius, depth }) => (radius * 2.0, depth),
                    Some(ExtrudedProfile::Rect { x, y, .. }) => (y, x),
                    None => (100.0, 2000.0),
                };
                let zx = place.z_dir[0] as f32;
                let zy = place.z_dir[1] as f32;
                let a = p2(ox, oy);
                let b = p2(ox + zx * len, oy + zy * len);
                Kind::Pipe {
                    a,
                    b,
                    dia,
                    z: oz_rel,
                    sys: PipeSys::ColdWater,
                }
            }
            "IFCCABLECARRIERSEGMENT" => {
                let (len, w, h) = match prof {
                    Some(ExtrudedProfile::Rect { x, y, depth }) => (x, y, depth),
                    _ => (2000.0, 300.0, 100.0),
                };
                let half = p2(ux * len * 0.5, uy * len * 0.5);
                let c = p2(ox, oy);
                Kind::Tray {
                    a: c - half,
                    b: c + half,
                    w,
                    h,
                    z: oz_rel + h * 0.5,
                }
            }
            "IFCAIRTERMINAL" => {
                let size = match prof {
                    Some(ExtrudedProfile::Rect { x, .. }) => x,
                    _ => 600.0,
                };
                Kind::Terminal {
                    p: p2(ox, oy),
                    size,
                    flow: 300.0,
                    z: oz_rel,
                    sys: DuctSys::Supply,
                }
            }
            "IFCBUILDINGELEMENTPROXY" => {
                let (w, d, h) = match prof {
                    Some(ExtrudedProfile::Rect { x, y, depth }) => (x, y, depth),
                    _ => (1000.0, 1000.0, 1000.0),
                };
                Kind::Equip {
                    p: p2(ox, oy),
                    w,
                    d,
                    h,
                    rot,
                    et: EquipType::Ahu,
                    name: if name.is_empty() {
                        "EQ".into()
                    } else {
                        name
                    },
                }
            }
            "IFCLIGHTFIXTURE" => {
                let (w, d) = match prof {
                    Some(ExtrudedProfile::Rect { x, y, .. }) => (x, y),
                    _ => (600.0, 600.0),
                };
                Kind::Light {
                    p: p2(ox, oy),
                    w,
                    d,
                    z: oz_rel,
                    rot,
                }
            }
            "IFCELECTRICDISTRIBUTIONBOARD" => {
                let (w, d, h) = match prof {
                    Some(ExtrudedProfile::Rect { x, y, depth }) => (x, y, depth),
                    _ => (800.0, 300.0, 1800.0),
                };
                Kind::Panel {
                    p: p2(ox, oy),
                    w,
                    d,
                    h,
                    rot,
                    name: if name.is_empty() {
                        "PNL".into()
                    } else {
                        name
                    },
                }
            }
            "IFCFIRESUPPRESSIONTERMINAL" => Kind::Sprinkler {
                p: p2(ox, oy),
                z: oz_rel,
            },
            _ => continue,
        };

        let pset = mep_psets.get(&eid);
        let mark = pset
            .and_then(|m| m.get("SpoolTag"))
            .cloned()
            .unwrap_or_default();
        let kind = match kind {
            Kind::Terminal {
                p,
                size,
                flow,
                z,
                sys,
            } => {
                let restored_flow = pset
                    .and_then(|m| m.get("FlowRate"))
                    .and_then(|s| s.parse::<f32>().ok())
                    .filter(|&v| v > 0.0)
                    .unwrap_or(flow);
                Kind::Terminal {
                    p,
                    size,
                    flow: restored_flow,
                    z,
                    sys,
                }
            }
            other => other,
        };

        elements.push(Element {
            id: next_id,
            level: li,
            kind,
            mark,
            note: "IFC".into(),
        });
        next_id += 1;
    }

    let mut proj = Project {
        name: proj_name,
        levels,
        views: Vec::new(),
        elements,
        next_id,
        underlays: Vec::new(),
        prices: Default::default(),
        parts: Vec::new(),
        bom_draft: None,
        cad_qty: Vec::new(),
        nwlinks: Vec::new(),
    };
    proj.make_default_views();
    Ok(proj)
}

// ---------------------------------------------------------------------------
// BCF 2.1 (.bcfzip) Writer (Pure Rust Stored ZIP + IEEE CRC-32)
// ---------------------------------------------------------------------------

/// A single clash/coordination issue to package into a BCF 2.1 `.bcfzip` archive.
#[derive(Clone, Debug)]
pub struct BcfIssue {
    pub topic_guid: String,
    pub title: String,
    pub priority: String,
    pub status: String,
    pub description: String,
    pub author: String,
    pub level_name: String,
    pub overlap_mm: f32,
    /// Clash focus point in millimetres `[x, y, z]`.
    pub point_mm: [f32; 3],
    /// Optional IFC GlobalIds of the clashing elements.
    pub selection_guids: Vec<String>,
    /// Optional PNG bytes for `snapshot.png`; falls back to a valid 1x1 PNG if empty.
    pub snapshot_png: Vec<u8>,
}

/// Computes IEEE 802.3 CRC-32 (polynomial `0xEDB88320`).
pub fn crc32_ieee(data: &[u8]) -> u32 {
    crate::ziputil::crc32_ieee(data)
}

/// Minimal valid 1x1 RGB PNG fallback (used when no offscreen snapshot is supplied).
const FALLBACK_PNG_1X1: &[u8] = &[
    0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44,
    0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x02, 0x00, 0x00, 0x00, 0x90,
    0x77, 0x53, 0xde, 0x00, 0x00, 0x00, 0x0c, 0x49, 0x44, 0x41, 0x54, 0x08, 0xd7, 0x63, 0xf8,
    0xcf, 0xc0, 0x00, 0x00, 0x03, 0x01, 0x01, 0x00, 0x18, 0xdd, 0x8d, 0xb0, 0x00, 0x00, 0x00,
    0x00, 0x49, 0x45, 0x4e, 0x44, 0xae, 0x42, 0x60, 0x82,
];

fn xml_esc(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

fn build_stored_zip(entries: &[(&str, Vec<u8>)]) -> Vec<u8> {
    let refs: Vec<(&str, &[u8])> = entries.iter().map(|(n, b)| (*n, b.as_slice())).collect();
    crate::ziputil::build_stored_zip(&refs)
}

/// Packages a slice of `BcfIssue` items into a valid BCF 2.1 `.bcfzip` byte archive.
pub fn export_bcf_zip(issues: &[BcfIssue]) -> Vec<u8> {
    let mut entries: Vec<(String, Vec<u8>)> = Vec::new();
    entries.push((
        "bcf.version".to_string(),
        br#"<?xml version="1.0" encoding="UTF-8"?>
<Version VersionId="2.1" xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance"/>
"#
        .to_vec(),
    ));

    for (idx, issue) in issues.iter().enumerate() {
        let guid = if issue.topic_guid.trim().is_empty() {
            deterministic_uuid(&format!("bcf:{idx}:{}", issue.title))
        } else {
            issue.topic_guid.trim().to_string()
        };
        let vp_guid = deterministic_uuid(&format!("vp:{guid}"));
        let [px, py, pz] = issue.point_mm;
        let desc = format!(
            "{} | Level: {} | Overlap: {:.0} mm | Coord: ({:.0}, {:.0}, {:.0}) mm",
            issue.description, issue.level_name, issue.overlap_mm, px, py, pz
        );

        let markup = format!(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<Markup>
  <Topic Guid="{guid}" TopicType="Clash" TopicStatus="{status}">
    <Title>{title}</Title>
    <Priority>{priority}</Priority>
    <Index>{idx}</Index>
    <CreationDate>2026-12-27T00:00:00Z</CreationDate>
    <CreationAuthor>{author}</CreationAuthor>
    <Description>{desc}</Description>
  </Topic>
  <Viewpoints Guid="{vp_guid}">
    <Viewpoint>viewpoint.bcfv</Viewpoint>
    <Snapshot>snapshot.png</Snapshot>
  </Viewpoints>
</Markup>
"#,
            guid = xml_esc(&guid),
            status = xml_esc(&issue.status),
            title = xml_esc(&issue.title),
            priority = xml_esc(&issue.priority),
            author = xml_esc(&issue.author),
            desc = xml_esc(&desc),
        );

        // Camera positioned 3.0 m away from clash point looking toward it (metres).
        let tx = px as f64 / 1000.0;
        let ty = py as f64 / 1000.0;
        let tz = pz as f64 / 1000.0;
        let cx = tx + 2.5;
        let cy = ty - 2.5;
        let cz = tz + 1.8;
        let dlen = ((tx - cx).powi(2) + (ty - cy).powi(2) + (tz - cz).powi(2)).sqrt();
        let dx = (tx - cx) / dlen;
        let dy = (ty - cy) / dlen;
        let dz = (tz - cz) / dlen;

        let mut selection_xml = String::new();
        for g in &issue.selection_guids {
            let _ = writeln!(
                selection_xml,
                "      <Component IfcGuid=\"{}\"/>",
                xml_esc(g)
            );
        }

        let viewpoint = format!(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<VisualizationInfo Guid="{vp_guid}">
  <Components>
    <Selection>
{selection_xml}    </Selection>
  </Components>
  <PerspectiveCamera>
    <CameraViewPoint>
      <X>{cx:.4}</X>
      <Y>{cy:.4}</Y>
      <Z>{cz:.4}</Z>
    </CameraViewPoint>
    <CameraDirection>
      <X>{dx:.6}</X>
      <Y>{dy:.6}</Y>
      <Z>{dz:.6}</Z>
    </CameraDirection>
    <CameraUpVector>
      <X>0</X>
      <Y>0</Y>
      <Z>1</Z>
    </CameraUpVector>
    <FieldOfView>60</FieldOfView>
  </PerspectiveCamera>
</VisualizationInfo>
"#
        );

        let png_bytes = if issue.snapshot_png.is_empty() {
            FALLBACK_PNG_1X1.to_vec()
        } else {
            issue.snapshot_png.clone()
        };

        entries.push((format!("{guid}/markup.bcf"), markup.into_bytes()));
        entries.push((format!("{guid}/viewpoint.bcfv"), viewpoint.into_bytes()));
        entries.push((format!("{guid}/snapshot.png"), png_bytes));
    }

    build_stored_zip(
        &entries
            .iter()
            .map(|(k, v)| (k.as_str(), v.clone()))
            .collect::<Vec<_>>(),
    )
}

// ---------------------------------------------------------------------------
// BCF 2.1 (.bcfzip) Reader (Pure Rust ZIP + lightweight XML tag scanner)
// ---------------------------------------------------------------------------

/// A single comment parsed from a BCF 2.1 `markup.bcf` file.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct ImportedBcfComment {
    pub guid: String,
    pub date: String,
    pub author: String,
    pub comment: String,
}

/// A single issue topic parsed from a BCF 2.1 `.bcfzip` archive.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct ImportedBcfTopic {
    pub guid: String,
    pub topic_type: String,
    pub status: String,
    pub priority: String,
    pub title: String,
    pub author: String,
    pub assigned_to: String,
    pub description: String,
    pub camera_pos_mm: Option<[f32; 3]>,
    pub camera_dir: Option<[f32; 3]>,
    pub camera_up: Option<[f32; 3]>,
    pub selected_guids: Vec<String>,
    pub has_snapshot: bool,
    pub comments: Vec<ImportedBcfComment>,
}

fn xml_unescape(s: &str) -> String {
    s.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&amp;", "&")
}

fn extract_xml_attr(tag_head: &str, attr_name: &str) -> Option<String> {
    let needle_dq = format!("{attr_name}=\"");
    if let Some(pos) = tag_head.find(&needle_dq) {
        let rest = &tag_head[pos + needle_dq.len()..];
        if let Some(end) = rest.find('"') {
            return Some(xml_unescape(&rest[..end]));
        }
    }
    let needle_sq = format!("{attr_name}='");
    if let Some(pos) = tag_head.find(&needle_sq) {
        let rest = &tag_head[pos + needle_sq.len()..];
        if let Some(end) = rest.find('\'') {
            return Some(xml_unescape(&rest[..end]));
        }
    }
    None
}

fn extract_xml_tag_text(xml: &str, tag: &str) -> Option<String> {
    let open = format!("<{tag}");
    let close = format!("</{tag}>");
    let mut search = 0usize;
    while let Some(rel) = xml[search..].find(&open) {
        let start = search + rel;
        let after = start + open.len();
        let next_ch = xml[after..].chars().next();
        if !matches!(next_ch, Some('>') | Some(' ') | Some('\t') | Some('\r') | Some('\n') | Some('/')) {
            search = after;
            continue;
        }
        let gt_rel = xml[after..].find('>')?;
        let gt_pos = after + gt_rel;
        if xml[after..gt_pos].trim_end().ends_with('/') {
            return Some(String::new());
        }
        let content_start = gt_pos + 1;
        let end_rel = xml[content_start..].find(&close)?;
        return Some(xml_unescape(xml[content_start..content_start + end_rel].trim()));
    }
    None
}

fn extract_xml_block<'a>(xml: &'a str, tag: &str) -> Option<(&'a str, &'a str)> {
    let open = format!("<{tag}");
    let close = format!("</{tag}>");
    let mut search = 0usize;
    while let Some(rel) = xml[search..].find(&open) {
        let start = search + rel;
        let after = start + open.len();
        let next_ch = xml[after..].chars().next();
        if !matches!(next_ch, Some('>') | Some(' ') | Some('\t') | Some('\r') | Some('\n')) {
            search = after;
            continue;
        }
        let gt_rel = xml[after..].find('>')?;
        let head = &xml[after..after + gt_rel];
        let body_start = after + gt_rel + 1;
        let end_rel = xml[body_start..].find(&close)?;
        let body = &xml[body_start..body_start + end_rel];
        return Some((head, body));
    }
    None
}

fn parse_xml_vec3(xml: &str, tag: &str, scale: f32) -> Option<[f32; 3]> {
    let (_, body) = extract_xml_block(xml, tag)?;
    let x = extract_xml_tag_text(body, "X")?.parse::<f32>().ok()?;
    let y = extract_xml_tag_text(body, "Y")?.parse::<f32>().ok()?;
    let z = extract_xml_tag_text(body, "Z")?.parse::<f32>().ok()?;
    Some([x * scale, y * scale, z * scale])
}

fn parse_bcf_comments(markup_xml: &str) -> Vec<ImportedBcfComment> {
    let mut comments = Vec::new();
    let mut search = 0usize;
    while let Some(rel) = markup_xml[search..].find("<Comment") {
        let start = search + rel;
        let after = start + "<Comment".len();
        let next_ch = markup_xml[after..].chars().next();
        if !matches!(next_ch, Some('>') | Some(' ') | Some('\t') | Some('\r') | Some('\n')) {
            search = after;
            continue;
        }
        let Some(gt_rel) = markup_xml[after..].find('>') else {
            break;
        };
        let head = &markup_xml[after..after + gt_rel];
        let body_start = after + gt_rel + 1;
        let mut depth = 1usize;
        let mut scan = body_start;
        let mut end_pos = None;
        while depth > 0 {
            let next_open = markup_xml[scan..].find("<Comment").map(|i| scan + i);
            let next_close = markup_xml[scan..].find("</Comment>").map(|i| scan + i);
            match (next_open, next_close) {
                (Some(o), Some(c)) if o < c => {
                    let ch = markup_xml[o + "<Comment".len()..].chars().next();
                    if matches!(ch, Some('>') | Some(' ') | Some('\t') | Some('\r') | Some('\n')) {
                        depth += 1;
                    }
                    scan = o + "<Comment".len();
                }
                (_, Some(c)) => {
                    depth -= 1;
                    if depth == 0 {
                        end_pos = Some(c);
                        break;
                    }
                    scan = c + "</Comment>".len();
                }
                _ => break,
            }
        }
        let Some(end_abs) = end_pos else {
            break;
        };
        let end_rel = end_abs - body_start;
        let body = &markup_xml[body_start..end_abs];
        let guid = extract_xml_attr(head, "Guid").unwrap_or_default();
        let date = extract_xml_tag_text(body, "Date").unwrap_or_default();
        let author = extract_xml_tag_text(body, "Author").unwrap_or_default();
        let comment = extract_xml_tag_text(body, "Comment").unwrap_or_default();
        if !guid.is_empty() || !comment.is_empty() {
            comments.push(ImportedBcfComment {
                guid,
                date,
                author,
                comment,
            });
        }
        search = body_start + end_rel + "</Comment>".len();
    }
    comments
}

fn parse_bcf_selected_guids(vp_xml: &str) -> Vec<String> {
    let mut guids = Vec::new();
    let Some((_, sel_body)) = extract_xml_block(vp_xml, "Selection") else {
        return guids;
    };
    let mut search = 0usize;
    while let Some(rel) = sel_body[search..].find("<Component") {
        let start = search + rel;
        let after = start + "<Component".len();
        let Some(gt_rel) = sel_body[after..].find('>') else {
            break;
        };
        let head = &sel_body[after..after + gt_rel];
        if let Some(g) = extract_xml_attr(head, "IfcGuid") {
            if !g.is_empty() {
                guids.push(g);
            }
        }
        search = after + gt_rel + 1;
    }
    guids
}

/// Imports a BCF 2.1 `.bcfzip` archive from memory bytes into a list of `ImportedBcfTopic`.
/// Supports both Stored and Deflate compressed entries. `CameraViewPoint` coordinates in metres
/// are converted to PlanBOM millimetres (`* 1000.0`).
pub fn import_bcf_zip(bytes: &[u8]) -> Result<Vec<ImportedBcfTopic>, String> {
    let entries = crate::ziputil::extract_zip_entries(bytes)?;
    let mut topic_map: std::collections::BTreeMap<String, ImportedBcfTopic> =
        std::collections::BTreeMap::new();

    for (raw_name, payload) in entries {
        let norm = raw_name.replace('\\', "/");
        let Some((folder, file)) = norm.split_once('/') else {
            continue;
        };
        if folder.is_empty() {
            continue;
        }
        let lower_file = file.to_ascii_lowercase();
        let topic = topic_map
            .entry(folder.to_string())
            .or_insert_with(|| ImportedBcfTopic {
                guid: folder.to_string(),
                topic_type: String::new(),
                status: String::new(),
                priority: String::new(),
                title: String::new(),
                author: String::new(),
                assigned_to: String::new(),
                description: String::new(),
                camera_pos_mm: None,
                camera_dir: None,
                camera_up: None,
                selected_guids: Vec::new(),
                has_snapshot: false,
                comments: Vec::new(),
            });

        if lower_file == "markup.bcf" {
            let xml = String::from_utf8_lossy(&payload);
            if let Some((head, body)) = extract_xml_block(&xml, "Topic") {
                if let Some(g) = extract_xml_attr(head, "Guid") {
                    if !g.is_empty() {
                        topic.guid = g;
                    }
                }
                topic.topic_type = extract_xml_attr(head, "TopicType").unwrap_or_default();
                topic.status = extract_xml_attr(head, "TopicStatus").unwrap_or_default();
                topic.priority = extract_xml_tag_text(body, "Priority").unwrap_or_default();
                topic.title = extract_xml_tag_text(body, "Title").unwrap_or_default();
                topic.author = extract_xml_tag_text(body, "CreationAuthor").unwrap_or_default();
                topic.assigned_to = extract_xml_tag_text(body, "AssignedTo").unwrap_or_default();
                topic.description = extract_xml_tag_text(body, "Description").unwrap_or_default();
            }
            topic.comments = parse_bcf_comments(&xml);
        } else if lower_file.ends_with(".bcfv") {
            let xml = String::from_utf8_lossy(&payload);
            let cam_block = extract_xml_block(&xml, "PerspectiveCamera")
                .or_else(|| extract_xml_block(&xml, "OrthogonalCamera"));
            if let Some((_, cam_body)) = cam_block {
                topic.camera_pos_mm = parse_xml_vec3(cam_body, "CameraViewPoint", 1000.0);
                topic.camera_dir = parse_xml_vec3(cam_body, "CameraDirection", 1.0);
                topic.camera_up = parse_xml_vec3(cam_body, "CameraUpVector", 1.0);
            }
            topic.selected_guids = parse_bcf_selected_guids(&xml);
        } else if lower_file.ends_with(".png") || lower_file.ends_with(".jpg") || lower_file.ends_with(".jpeg") {
            topic.has_snapshot = !payload.is_empty();
        }
    }

    Ok(topic_map.into_values().collect())
}

// ---------------------------------------------------------------------------
// COBie 2.4 Required 8-Sheet Export (CSV / JSON / ZIP)
// ---------------------------------------------------------------------------

/// Summary counts for an exported COBie 2.4 dataset.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct Cobie24Summary {
    pub facility_name: String,
    pub floor_count: usize,
    pub space_count: usize,
    pub type_count: usize,
    pub component_count: usize,
    pub system_count: usize,
    pub connection_count: usize,
    pub attribute_count: usize,
}

fn csv_escape(s: &str) -> String {
    if s.contains(',') || s.contains('"') || s.contains('\n') || s.contains('\r') {
        format!("\"{}\"", s.replace('"', "\"\""))
    } else {
        s.to_string()
    }
}

fn build_csv(headers: &[&str], rows: &[Vec<String>]) -> String {
    let mut out = String::new();
    let _ = writeln!(
        out,
        "{}",
        headers
            .iter()
            .map(|h| csv_escape(h))
            .collect::<Vec<_>>()
            .join(",")
    );
    for row in rows {
        let line = row
            .iter()
            .map(|cell| csv_escape(cell))
            .collect::<Vec<_>>()
            .join(",");
        let _ = writeln!(out, "{line}");
    }
    out
}

fn collect_cobie24_sheets(
    proj: &Project,
    project_name: &str,
) -> (Cobie24Summary, Vec<(&'static str, &'static [&'static str], Vec<Vec<String>>)>) {
    const CREATED_BY: &str = "PlanBOM";
    const CREATED_ON: &str = "2026-12-28T00:00:00";

    let facility_name = if project_name.trim().is_empty() {
        proj.name.clone()
    } else {
        project_name.trim().to_string()
    };

    // 1. Facility
    let facility_rows = vec![vec![
        facility_name.clone(),
        CREATED_BY.to_string(),
        CREATED_ON.to_string(),
        "Building".to_string(),
        facility_name.clone(),
        "Default Site".to_string(),
        "millimeters".to_string(),
        "squaremeters".to_string(),
        "KRW".to_string(),
        "Exported from PlanBOM COBie 2.4".to_string(),
    ]];

    // 2. Floor
    let floor_rows: Vec<Vec<String>> = proj
        .levels
        .iter()
        .enumerate()
        .map(|(i, lvl)| {
            vec![
                lvl.name.clone(),
                CREATED_BY.to_string(),
                CREATED_ON.to_string(),
                "Floor".to_string(),
                format!("{:.0}", lvl.elev),
                format!("{:.0}", lvl.height),
                format!("Level index {i}"),
            ]
        })
        .collect();

    // 3. Space (Room elements)
    let mut space_rows = Vec::new();
    for el in &proj.elements {
        if let Kind::Room { a, b, name, .. } = &el.kind {
            let floor_name = proj
                .levels
                .get(el.level)
                .map(|l| l.name.clone())
                .unwrap_or_else(|| format!("Level {}", el.level + 1));
            let height = proj.levels.get(el.level).map(|l| l.height).unwrap_or(3000.0);
            let area_m2 = ((b.x - a.x).abs() as f64 * (b.y - a.y).abs() as f64) / 1_000_000.0;
            space_rows.push(vec![
                name.clone(),
                CREATED_BY.to_string(),
                CREATED_ON.to_string(),
                "Space".to_string(),
                floor_name,
                el.note.clone(),
                format!("{:.0}", height),
                format!("{area_m2:.2}"),
                format!("{area_m2:.2}"),
            ]);
        }
    }

    // 4. Type, 5. Component, 6. System, 7. Connection, 8. Attribute
    let mut type_set: std::collections::BTreeMap<String, Vec<String>> =
        std::collections::BTreeMap::new();
    let mut component_rows = Vec::new();
    let mut system_members: std::collections::BTreeMap<String, Vec<String>> =
        std::collections::BTreeMap::new();
    let mut attribute_rows = Vec::new();
    let mut mep_endpoints: Vec<(String, usize, [f32; 3])> = Vec::new();

    for el in &proj.elements {
        if matches!(
            el.kind,
            Kind::Room { .. } | Kind::Grid { .. } | Kind::Dim { .. } | Kind::Text { .. }
        ) {
            continue;
        }
        let type_name = el.type_name();
        let cat_name = format!("{:?}", el.cat());
        let comp_name = if el.mark.trim().is_empty() {
            format!("{type_name}-{}", el.id)
        } else {
            format!("{} ({})", el.mark.trim(), el.id)
        };
        let floor_name = proj
            .levels
            .get(el.level)
            .map(|l| l.name.clone())
            .unwrap_or_else(|| format!("Level {}", el.level + 1));

        type_set.entry(type_name.clone()).or_insert_with(|| {
            vec![
                type_name.clone(),
                CREATED_BY.to_string(),
                CREATED_ON.to_string(),
                cat_name.clone(),
                format!("PlanBOM {cat_name} type"),
                "Fixed".to_string(),
                "PlanBOM".to_string(),
                type_name.clone(),
                "20".to_string(),
                "year".to_string(),
            ]
        });

        component_rows.push(vec![
            comp_name.clone(),
            CREATED_BY.to_string(),
            CREATED_ON.to_string(),
            type_name.clone(),
            floor_name,
            el.note.clone(),
            format!("SN-{}", el.id),
            CREATED_ON[..10].to_string(),
            el.mark.clone(),
            ifc_global_id(&format!("elem:{}", el.id)),
        ]);

        let sys_name = match &el.kind {
            Kind::Duct { sys, a, b, z, .. } => {
                mep_endpoints.push((comp_name.clone(), el.level, [a.x, a.y, *z]));
                mep_endpoints.push((comp_name.clone(), el.level, [b.x, b.y, *z]));
                format!("Duct-{sys:?}")
            }
            Kind::Pipe { sys, a, b, z, .. } => {
                mep_endpoints.push((comp_name.clone(), el.level, [a.x, a.y, *z]));
                mep_endpoints.push((comp_name.clone(), el.level, [b.x, b.y, *z]));
                format!("Pipe-{sys:?}")
            }
            Kind::Tray { a, b, z, .. } => {
                mep_endpoints.push((comp_name.clone(), el.level, [a.x, a.y, *z]));
                mep_endpoints.push((comp_name.clone(), el.level, [b.x, b.y, *z]));
                "Elec-Tray".to_string()
            }
            Kind::Terminal { sys, p, z, flow, .. } => {
                mep_endpoints.push((comp_name.clone(), el.level, [p.x, p.y, *z]));
                attribute_rows.push(vec![
                    "DesignFlow".to_string(),
                    CREATED_BY.to_string(),
                    CREATED_ON.to_string(),
                    "MEP".to_string(),
                    "Component".to_string(),
                    comp_name.clone(),
                    format!("{flow:.1}"),
                    "CMH".to_string(),
                    "Air terminal design flow".to_string(),
                ]);
                format!("Duct-{sys:?}")
            }
            Kind::Panel { p, .. } => {
                mep_endpoints.push((comp_name.clone(), el.level, [p.x, p.y, 200.0]));
                "Elec-Distribution".to_string()
            }
            Kind::Sprinkler { p, z } => {
                mep_endpoints.push((comp_name.clone(), el.level, [p.x, p.y, *z]));
                "Fire-Sprinkler".to_string()
            }
            Kind::Equip { et, .. } => format!("Equip-{et:?}"),
            _ => String::new(),
        };

        if !sys_name.is_empty() {
            system_members.entry(sys_name).or_default().push(comp_name.clone());
        }

        if !el.mark.trim().is_empty() {
            attribute_rows.push(vec![
                "SpoolTag".to_string(),
                CREATED_BY.to_string(),
                CREATED_ON.to_string(),
                "Fabrication".to_string(),
                "Component".to_string(),
                comp_name,
                el.mark.trim().to_string(),
                "tag".to_string(),
                "Element mark / spool identifier".to_string(),
            ]);
        }
    }

    let type_rows: Vec<Vec<String>> = type_set.into_values().collect();
    let system_rows: Vec<Vec<String>> = system_members
        .into_iter()
        .map(|(sys, members)| {
            vec![
                sys.clone(),
                CREATED_BY.to_string(),
                CREATED_ON.to_string(),
                "MEP".to_string(),
                members.join(","),
                format!("System {sys}"),
            ]
        })
        .collect();

    // 7. Connection (port endpoints within 50mm on the same level)
    let mut connection_rows = Vec::new();
    let mut conn_idx = 1usize;
    let snap_sq = 50.0f32 * 50.0f32;
    for i in 0..mep_endpoints.len() {
        let (ref n1, l1, c1) = mep_endpoints[i];
        for j in (i + 1)..mep_endpoints.len() {
            let (ref n2, l2, c2) = mep_endpoints[j];
            if l1 != l2 || n1 == n2 {
                continue;
            }
            let dx = c1[0] - c2[0];
            let dy = c1[1] - c2[1];
            let dz = c1[2] - c2[2];
            if dx * dx + dy * dy + dz * dz <= snap_sq {
                connection_rows.push(vec![
                    format!("CONN-{conn_idx:04}"),
                    CREATED_BY.to_string(),
                    CREATED_ON.to_string(),
                    "Physical".to_string(),
                    "Component".to_string(),
                    n1.clone(),
                    n2.clone(),
                    "MEP port snap connection (<=50mm)".to_string(),
                ]);
                conn_idx += 1;
            }
        }
    }

    let summary = Cobie24Summary {
        facility_name,
        floor_count: floor_rows.len(),
        space_count: space_rows.len(),
        type_count: type_rows.len(),
        component_count: component_rows.len(),
        system_count: system_rows.len(),
        connection_count: connection_rows.len(),
        attribute_count: attribute_rows.len(),
    };

    const FACILITY_HDR: &[&str] = &[
        "Name", "CreatedBy", "CreatedOn", "Category", "ProjectName",
        "SiteName", "LinearUnits", "AreaUnits", "CurrencyUnit", "Description",
    ];
    const FLOOR_HDR: &[&str] = &[
        "Name", "CreatedBy", "CreatedOn", "Category", "Elevation", "Height", "Description",
    ];
    const SPACE_HDR: &[&str] = &[
        "Name", "CreatedBy", "CreatedOn", "Category", "FloorName",
        "Description", "UsableHeight", "GrossArea", "NetArea",
    ];
    const TYPE_HDR: &[&str] = &[
        "Name", "CreatedBy", "CreatedOn", "Category", "Description",
        "AssetType", "Manufacturer", "ModelNumber", "ExpectedLife", "WarrantyDurationUnit",
    ];
    const COMPONENT_HDR: &[&str] = &[
        "Name", "CreatedBy", "CreatedOn", "TypeName", "Space",
        "Description", "SerialNumber", "InstallationDate", "TagNumber", "BarCode",
    ];
    const SYSTEM_HDR: &[&str] = &[
        "Name", "CreatedBy", "CreatedOn", "Category", "ComponentNames", "Description",
    ];
    const CONNECTION_HDR: &[&str] = &[
        "Name", "CreatedBy", "CreatedOn", "ConnectionType", "SheetName",
        "RowName1", "RowName2", "Description",
    ];
    const ATTRIBUTE_HDR: &[&str] = &[
        "Name", "CreatedBy", "CreatedOn", "Category", "SheetName",
        "RowName", "Value", "Unit", "Description",
    ];

    let sheets = vec![
        ("Facility", FACILITY_HDR, facility_rows),
        ("Floor", FLOOR_HDR, floor_rows),
        ("Space", SPACE_HDR, space_rows),
        ("Type", TYPE_HDR, type_rows),
        ("Component", COMPONENT_HDR, component_rows),
        ("System", SYSTEM_HDR, system_rows),
        ("Connection", CONNECTION_HDR, connection_rows),
        ("Attribute", ATTRIBUTE_HDR, attribute_rows),
    ];

    (summary, sheets)
}

/// Exports the 8 mandatory COBie 2.4 sheets as UTF-8 No-BOM CSV `(filename, content)` pairs.
pub fn export_cobie24_csvs(proj: &Project) -> Vec<(String, String)> {
    let (_, sheets) = collect_cobie24_sheets(proj, &proj.name);
    sheets
        .into_iter()
        .map(|(name, headers, rows)| (format!("cobie_{name}.csv"), build_csv(headers, &rows)))
        .collect()
}

/// Exports the 8 mandatory COBie 2.4 sheets and summary as a structured JSON string.
pub fn export_cobie24_json(proj: &Project, project_name: &str) -> (Cobie24Summary, String) {
    let (summary, sheets) = collect_cobie24_sheets(proj, project_name);
    let mut sheet_map = serde_json::Map::new();
    for (sheet_name, headers, rows) in sheets {
        let arr: Vec<serde_json::Value> = rows
            .into_iter()
            .map(|row| {
                let mut obj = serde_json::Map::new();
                for (h, val) in headers.iter().zip(row.into_iter()) {
                    obj.insert((*h).to_string(), serde_json::Value::String(val));
                }
                serde_json::Value::Object(obj)
            })
            .collect();
        sheet_map.insert(sheet_name.to_string(), serde_json::Value::Array(arr));
    }
    let root = serde_json::json!({
        "standard": "COBie 2.4",
        "summary": summary,
        "sheets": sheet_map,
    });
    let json_str = serde_json::to_string_pretty(&root).unwrap_or_else(|_| "{}".to_string());
    (summary, json_str)
}

/// Packages all 8 COBie 2.4 CSV sheets and `cobie-2.4.json` into a Stored ZIP archive.
pub fn export_cobie24_zip(proj: &Project, project_name: &str) -> Vec<u8> {
    let csvs = export_cobie24_csvs(proj);
    let (_, json_str) = export_cobie24_json(proj, project_name);
    let mut entries: Vec<(String, Vec<u8>)> = csvs
        .into_iter()
        .map(|(name, content)| (name, content.into_bytes()))
        .collect();
    entries.push(("cobie-2.4.json".to_string(), json_str.into_bytes()));
    let refs: Vec<(&str, &[u8])> = entries.iter().map(|(k, v)| (k.as_str(), v.as_slice())).collect();
    crate::ziputil::build_stored_zip(&refs)
}

// ---------------------------------------------------------------------------
// In-App OpenBIM Dialog Helper
// ---------------------------------------------------------------------------

/// UI state and actions for the in-app OpenBIM (IFC4 / BCF 2.1) dialog.
#[derive(Clone, Debug)]
pub struct OpenBimUi {
    pub open: bool,
    pub include_qto: bool,
    pub bcf_author: String,
    pub last_status: String,
}

impl Default for OpenBimUi {
    fn default() -> Self {
        Self {
            open: false,
            include_qto: true,
            bcf_author: "PlanBOM".to_string(),
            last_status: String::new(),
        }
    }
}

impl OpenBimUi {
    pub fn show(&mut self, ctx: &egui::Context, proj: &Project) {
        if !self.open {
            return;
        }
        let mut open = self.open;
        egui::Window::new(t("OpenBIM 교환 (IFC4 / BCF 2.1)", "OpenBIM Exchange (IFC4 / BCF 2.1)"))
            .open(&mut open)
            .resizable(false)
            .default_width(380.0)
            .show(ctx, |ui| {
                ui.label(
                    egui::RichText::new(format!(
                        "{}: {} / {}: {}",
                        t("층 수", "Levels"),
                        proj.levels.len(),
                        t("요소 수", "Elements"),
                        proj.elements.len()
                    ))
                    .color(theme::TEXT_DIM),
                );
                ui.checkbox(
                    &mut self.include_qto,
                    t("Qto 물량 세트 포함 (IFC4)", "Include Qto base quantities (IFC4)"),
                );
                ui.horizontal(|ui| {
                    ui.label(t("BCF 작성자", "BCF Author"));
                    ui.text_edit_singleline(&mut self.bcf_author);
                });
                if !self.last_status.is_empty() {
                    ui.separator();
                    ui.label(&self.last_status);
                }
            });
        self.open = open;
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Cat;

    fn sample_project() -> Project {
        let mut p = Project::blank();
        p.name = "OpenBIM Test".into();
        let id1 = p.new_id();
        p.elements.push(Element {
            id: id1,
            level: 0,
            kind: Kind::Wall {
                a: p2(0.0, 0.0),
                b: p2(6000.0, 0.0),
                t: 200.0,
                h: 3000.0,
                wt: WallType::Int200,
            },
            mark: "W1".into(),
            note: String::new(),
        });
        let id2 = p.new_id();
        p.elements.push(Element {
            id: id2,
            level: 0,
            kind: Kind::Duct {
                a: p2(1000.0, 1000.0),
                b: p2(5000.0, 1000.0),
                w: 400.0,
                h: 300.0,
                z: 2800.0,
                sys: DuctSys::Supply,
            },
            mark: "D1".into(),
            note: String::new(),
        });
        let id3 = p.new_id();
        p.elements.push(Element {
            id: id3,
            level: 0,
            kind: Kind::Pipe {
                a: p2(1000.0, 2000.0),
                b: p2(4000.0, 2000.0),
                dia: 100.0,
                z: 2600.0,
                sys: PipeSys::ColdWater,
            },
            mark: "P1".into(),
            note: String::new(),
        });
        let id4 = p.new_id();
        p.elements.push(Element {
            id: id4,
            level: 1,
            kind: Kind::Tray {
                a: p2(0.0, 3000.0),
                b: p2(5000.0, 3000.0),
                w: 300.0,
                h: 100.0,
                z: 2900.0,
            },
            mark: "T1".into(),
            note: String::new(),
        });
        let id5 = p.new_id();
        p.elements.push(Element {
            id: id5,
            level: 0,
            kind: Kind::Column {
                p: p2(0.0, 0.0),
                w: 400.0,
                d: 400.0,
                h: 3500.0,
            },
            mark: "C1".into(),
            note: String::new(),
        });
        p
    }

    #[test]
    fn ifc_global_id_is_22_chars_and_deterministic() {
        let g1 = ifc_global_id("elem:42");
        let g2 = ifc_global_id("elem:42");
        let g3 = ifc_global_id("elem:43");
        assert_eq!(g1.len(), 22);
        assert_eq!(g1, g2);
        assert_ne!(g1, g3);
    }

    #[test]
    fn export_ifc4_contains_schema_hierarchy_and_qto() {
        let p = sample_project();
        let ifc = export_ifc4(&p, "TestBldg");
        assert!(ifc.contains("FILE_SCHEMA(('IFC4'));"));
        assert!(ifc.contains("IFCSIUNIT(*,.LENGTHUNIT.,.MILLI.,.METRE.)"));
        assert!(ifc.contains("IFCPROJECT("));
        assert!(ifc.contains("IFCSITE("));
        assert!(ifc.contains("IFCBUILDING("));
        assert!(ifc.contains("IFCBUILDINGSTOREY("));
        assert!(ifc.contains("IFCRELAGGREGATES("));
        assert!(ifc.contains("IFCRELCONTAINEDINSPATIALSTRUCTURE("));
        assert!(ifc.contains("Qto_WallBaseQuantities"));
        assert!(ifc.contains("Qto_DuctSegmentBaseQuantities"));
        assert!(ifc.contains("Qto_PipeSegmentBaseQuantities"));
        assert!(ifc.contains("Qto_CableCarrierSegmentBaseQuantities"));
    }

    #[test]
    fn ifc4_roundtrip_preserves_levels_and_elements() {
        let p = sample_project();
        let ifc = export_ifc4(&p, "RoundTrip");
        let imported = import_ifc(&ifc).expect("import_ifc failed");
        assert_eq!(imported.levels.len(), p.levels.len());
        assert_eq!(imported.elements.len(), p.elements.len());
        assert_eq!(
            imported.elements.iter().filter(|e| e.cat() == Cat::Wall).count(),
            1
        );
        assert_eq!(
            imported.elements.iter().filter(|e| e.cat() == Cat::Duct).count(),
            1
        );
        assert_eq!(
            imported.elements.iter().filter(|e| e.cat() == Cat::Pipe).count(),
            1
        );
        assert_eq!(
            imported.elements.iter().filter(|e| e.cat() == Cat::Tray).count(),
            1
        );
        assert_eq!(
            imported.elements.iter().filter(|e| e.cat() == Cat::Column).count(),
            1
        );
    }

    #[test]
    fn ifc4_topology_ports_and_pset_roundtrip() {
        let mut p = Project::blank();
        p.name = "TopoTest".into();
        let id1 = p.new_id();
        p.elements.push(Element {
            id: id1,
            level: 0,
            kind: Kind::Duct {
                a: p2(0.0, 0.0),
                b: p2(3000.0, 0.0),
                w: 400.0,
                h: 300.0,
                z: 2800.0,
                sys: DuctSys::Supply,
            },
            mark: "SP-D1".into(),
            note: String::new(),
        });
        let id2 = p.new_id();
        p.elements.push(Element {
            id: id2,
            level: 0,
            kind: Kind::Duct {
                a: p2(3000.0, 0.0),
                b: p2(6000.0, 0.0),
                w: 400.0,
                h: 300.0,
                z: 2800.0,
                sys: DuctSys::Supply,
            },
            mark: "SP-D2".into(),
            note: String::new(),
        });
        let ifc = export_ifc4(&p, "TopoBldg");
        let (imported, topo) = import_ifc_with_topology(&ifc).expect("import_ifc_with_topology");
        assert!(topo.port_count > 0);
        assert!(topo.connected_port_pairs > 0);
        assert!(topo.pset_count > 0);
        assert_eq!(imported.elements.len(), p.elements.len());
    }

    #[test]
    fn export_bcf_zip_has_valid_headers_entries_and_crc32() {
        let issue = BcfIssue {
            topic_guid: "11111111-2222-4333-8444-555555555555".into(),
            title: "Duct vs Pipe Clash".into(),
            priority: "Critical".into(),
            status: "Open".into(),
            description: "Supply duct overlaps cold water pipe".into(),
            author: "PlanBOM".into(),
            level_name: "Level 1".into(),
            overlap_mm: 85.0,
            point_mm: [2500.0, 1500.0, 2700.0],
            selection_guids: vec![ifc_global_id("elem:2"), ifc_global_id("elem:3")],
            snapshot_png: Vec::new(),
        };
        let bytes = export_bcf_zip(&[issue]);
        assert!(bytes.len() > 100);
        // Local File Header signature: PK\x03\x04
        assert_eq!(&bytes[0..4], b"PK\x03\x04");
        // End of Central Directory signature: PK\x05\x06 near the end
        let eocd_pos = bytes.windows(4).rposition(|w| w == b"PK\x05\x06").expect("missing EOCD");
        let entry_count = u16::from_le_bytes([bytes[eocd_pos + 10], bytes[eocd_pos + 11]]);
        assert_eq!(entry_count, 4);

        // Verify entry names and CRC-32 of every local file entry.
        let mut cursor = 0usize;
        let mut names = Vec::new();
        while cursor + 30 <= bytes.len() && &bytes[cursor..cursor + 4] == b"PK\x03\x04" {
            let stored_crc = u32::from_le_bytes(bytes[cursor + 14..cursor + 18].try_into().unwrap());
            let size = u32::from_le_bytes(bytes[cursor + 18..cursor + 22].try_into().unwrap()) as usize;
            let name_len = u16::from_le_bytes(bytes[cursor + 26..cursor + 28].try_into().unwrap()) as usize;
            let extra_len = u16::from_le_bytes(bytes[cursor + 28..cursor + 30].try_into().unwrap()) as usize;
            let name_start = cursor + 30;
            let data_start = name_start + name_len + extra_len;
            let name = std::str::from_utf8(&bytes[name_start..name_start + name_len]).unwrap();
            let payload = &bytes[data_start..data_start + size];
            assert_eq!(crc32_ieee(payload), stored_crc, "CRC mismatch for {name}");
            names.push(name.to_string());
            cursor = data_start + size;
        }
        assert!(names.contains(&"bcf.version".to_string()));
        assert!(names.iter().any(|n| n.ends_with("/markup.bcf")));
        assert!(names.iter().any(|n| n.ends_with("/viewpoint.bcfv")));
        assert!(names.iter().any(|n| n.ends_with("/snapshot.png")));
    }

    #[test]
    fn export_cobie24_csvs_and_json_cover_8_sheets() {
        let p = sample_project();
        let csvs = export_cobie24_csvs(&p);
        assert_eq!(csvs.len(), 8);
        let expected_names = [
            "cobie_Facility.csv",
            "cobie_Floor.csv",
            "cobie_Space.csv",
            "cobie_Type.csv",
            "cobie_Component.csv",
            "cobie_System.csv",
            "cobie_Connection.csv",
            "cobie_Attribute.csv",
        ];
        for exp in expected_names {
            let found = csvs.iter().find(|(n, _)| n == exp).expect("missing sheet");
            assert!(found.1.starts_with("Name,CreatedBy,CreatedOn"));
            assert!(!found.1.starts_with('\u{feff}'));
        }
        let (summary, json_str) = export_cobie24_json(&p, "CobieTest");
        assert_eq!(summary.facility_name, "CobieTest");
        assert_eq!(summary.floor_count, p.levels.len());
        assert_eq!(summary.component_count, p.elements.len());
        let parsed: serde_json::Value = serde_json::from_str(&json_str).expect("valid JSON");
        assert_eq!(parsed["standard"], "COBie 2.4");
        assert_eq!(parsed["sheets"]["Facility"].as_array().unwrap().len(), 1);
        assert_eq!(
            parsed["sheets"]["Component"].as_array().unwrap().len(),
            p.elements.len()
        );
        let zip_bytes = export_cobie24_zip(&p, "CobieTest");
        let entries = crate::ziputil::list_zip_entries(&zip_bytes).expect("list cobie zip");
        assert_eq!(entries.len(), 9);
    }

    #[test]
    fn import_bcf_zip_roundtrip_from_export() {
        let g1 = ifc_global_id("elem:2");
        let g2 = ifc_global_id("elem:3");
        let issue = BcfIssue {
            topic_guid: "aaaaaaaa-bbbb-4ccc-8ddd-eeeeeeeeeeee".into(),
            title: "Pipe vs Duct Clash".into(),
            priority: "High".into(),
            status: "Open".into(),
            description: "Cold water pipe hits supply duct".into(),
            author: "Engineer".into(),
            level_name: "1F".into(),
            overlap_mm: 55.0,
            point_mm: [2000.0, 1000.0, 2700.0],
            selection_guids: vec![g1.clone(), g2.clone()],
            snapshot_png: Vec::new(),
        };
        let zip = export_bcf_zip(&[issue]);
        let topics = import_bcf_zip(&zip).expect("import_bcf_zip roundtrip");
        assert_eq!(topics.len(), 1);
        let t = &topics[0];
        assert_eq!(t.guid, "aaaaaaaa-bbbb-4ccc-8ddd-eeeeeeeeeeee");
        assert_eq!(t.topic_type, "Clash");
        assert_eq!(t.status, "Open");
        assert_eq!(t.priority, "High");
        assert_eq!(t.title, "Pipe vs Duct Clash");
        assert_eq!(t.author, "Engineer");
        assert!(t.has_snapshot);
        assert_eq!(t.selected_guids, vec![g1, g2]);
        let cam = t.camera_pos_mm.expect("camera_pos_mm");
        assert!((cam[0] - 4500.0).abs() < 1.0);
        assert!((cam[1] - (-1500.0)).abs() < 1.0);
        assert!((cam[2] - 4500.0).abs() < 1.0);
    }

    #[test]
    fn import_bcf_zip_deflate_external_format() {
        use flate2::write::DeflateEncoder;
        use flate2::Compression;
        use std::io::Write;

        let guid = "12345678-1234-4123-8123-123456789abc";
        let markup = format!(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<Markup>
  <Topic Guid="{guid}" TopicType="Issue" TopicStatus="Active">
    <Title>Beam Clearance</Title>
    <Priority>Critical</Priority>
    <CreationAuthor>Alice</CreationAuthor>
    <AssignedTo>Bob</AssignedTo>
    <Description>Check duct height under beam</Description>
  </Topic>
  <Comment Guid="c1">
    <Date>2026-12-28T01:00:00Z</Date>
    <Author>Bob</Author>
    <Comment>Will lower duct by 150mm</Comment>
  </Comment>
</Markup>"#
        );
        let viewpoint = r#"<?xml version="1.0" encoding="UTF-8"?>
<VisualizationInfo Guid="vp-1">
  <Components>
    <Selection>
      <Component IfcGuid="0123456789ABCDEFGHIJKL"/>
    </Selection>
  </Components>
  <PerspectiveCamera>
    <CameraViewPoint><X>3.5</X><Y>2.0</Y><Z>4.2</Z></CameraViewPoint>
    <CameraDirection><X>1.0</X><Y>0.0</Y><Z>0.0</Z></CameraDirection>
    <CameraUpVector><X>0.0</X><Y>0.0</Y><Z>1.0</Z></CameraUpVector>
  </PerspectiveCamera>
</VisualizationInfo>"#;

        let entries: Vec<(String, &[u8])> = vec![
            ("bcf.version".to_string(), br#"<Version VersionId="2.1"/>"#),
            (format!("{guid}/markup.bcf"), markup.as_bytes()),
            (format!("{guid}/viewpoint.bcfv"), viewpoint.as_bytes()),
        ];

        // Build a minimal Deflate ZIP (method=8)
        let mut out = Vec::new();
        let mut central = Vec::new();
        for (name, data) in &entries {
            let mut enc = DeflateEncoder::new(Vec::new(), Compression::default());
            enc.write_all(data).unwrap();
            let comp = enc.finish().unwrap();
            let nb = name.as_bytes();
            let crc = crc32_ieee(data);
            let offset = out.len() as u32;
            out.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
            out.extend_from_slice(&20u16.to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(&8u16.to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(&crc.to_le_bytes());
            out.extend_from_slice(&(comp.len() as u32).to_le_bytes());
            out.extend_from_slice(&(data.len() as u32).to_le_bytes());
            out.extend_from_slice(&(nb.len() as u16).to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(nb);
            out.extend_from_slice(&comp);

            central.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
            central.extend_from_slice(&20u16.to_le_bytes());
            central.extend_from_slice(&20u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&8u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&crc.to_le_bytes());
            central.extend_from_slice(&(comp.len() as u32).to_le_bytes());
            central.extend_from_slice(&(data.len() as u32).to_le_bytes());
            central.extend_from_slice(&(nb.len() as u16).to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u32.to_le_bytes());
            central.extend_from_slice(&offset.to_le_bytes());
            central.extend_from_slice(nb);
        }
        let cd_offset = out.len() as u32;
        let cd_size = central.len() as u32;
        let count = entries.len() as u16;
        out.extend_from_slice(&central);
        out.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&count.to_le_bytes());
        out.extend_from_slice(&count.to_le_bytes());
        out.extend_from_slice(&cd_size.to_le_bytes());
        out.extend_from_slice(&cd_offset.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());

        let topics = import_bcf_zip(&out).expect("import deflated bcf");
        assert_eq!(topics.len(), 1);
        let t = &topics[0];
        assert_eq!(t.title, "Beam Clearance");
        assert_eq!(t.status, "Active");
        assert_eq!(t.assigned_to, "Bob");
        assert_eq!(t.camera_pos_mm, Some([3500.0, 2000.0, 4200.0]));
        assert_eq!(t.selected_guids, vec!["0123456789ABCDEFGHIJKL".to_string()]);
        assert_eq!(t.comments.len(), 1);
        assert_eq!(t.comments[0].author, "Bob");
        assert_eq!(t.comments[0].comment, "Will lower duct by 150mm");
    }
}
