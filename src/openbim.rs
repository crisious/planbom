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

fn ifc_id_bits(seed: &str) -> u128 {
    // FNV-1a 128-bit hash split into two 64-bit lanes.
    let mut h1: u64 = 0x6c62_272e_07bb_0142;
    let mut h2: u64 = 0x62b8_2175_6295_c58d;
    for b in seed.bytes() {
        h1 ^= b as u64;
        h1 = h1.wrapping_mul(0x0000_0100_0000_01b3);
        h2 ^= (b as u64).wrapping_add(0x9e37_79b9_7f4a_7c15);
        h2 = h2.wrapping_mul(0xbf58_476d_1ce4_e5b9);
    }
    (u128::from(h1) << 64) | u128::from(h2)
}

/// IFC compresses 128 bits into a leading pair of bits and 21 sextets.
pub fn ifc_global_id(seed: &str) -> String {
    ifc_guid_from_u128(ifc_id_bits(seed))
}

/// The 22-character IFC GlobalId of 128 bits: the top 2 bits, then 21 groups of 6.
pub fn ifc_guid_from_u128(bits: u128) -> String {
    (0..22).rev().map(|i| IFC_B64[((bits >> (6 * i)) & 63) as usize] as char).collect()
}

/// A GlobalId made from bytes (a file, a brief).
pub fn ifc_guid_from_bytes(bytes: &[u8]) -> String {
    let (mut h1, mut h2): (u64, u64) = (0x6c62_272e_07bb_0142, 0x62b8_2175_6295_c58d);
    for &b in bytes {
        h1 ^= b as u64;
        h1 = h1.wrapping_mul(0x0000_0100_0000_01b3);
        h2 ^= (b as u64).wrapping_add(0x9e37_79b9_7f4a_7c15);
        h2 = h2.wrapping_mul(0xbf58_476d_1ce4_e5b9);
    }
    ifc_guid_from_u128((u128::from(h1) << 64) | u128::from(h2))
}

/// A GlobalId for a project made now: the time, a counter and the name.
pub fn fresh_project_guid(name: &str) -> String {
    static COUNT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let n = COUNT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let secs = crate::platform::unix_time_secs().unwrap_or(0);
    ifc_guid_from_bytes(format!("new:{secs}:{n}:{:p}:{name}", &COUNT).as_bytes())
}

/// 22 characters of the IFC alphabet, the first 0 to 3 (128 bits).
pub fn valid_ifc_guid(g: &str) -> bool {
    g.len() == 22 && g.bytes().all(|c| IFC_B64.contains(&c)) && matches!(g.as_bytes()[0], b'0'..=b'3')
}

/// The GlobalIds of the IFC project, site and building (stage 5 O1); COBie Facility
/// names the same objects.
pub(crate) fn ifc_spatial_guids(proj: &Project, project_name: &str) -> [String; 3] {
    let named = |what: &str| ifc_global_id(&if proj.guid.is_empty() { format!("{what}:{project_name}") } else { project_seed(&proj.guid, what) });
    [if proj.guid.is_empty() { named("project") } else { proj.guid.clone() }, named("site"), named("building")]
}

/// The GlobalId of storey `i` (IFC and COBie Floor).
pub(crate) fn storey_guid(proj: &Project, i: usize, name: &str) -> String {
    ifc_global_id(&project_seed(&proj.guid, &format!("storey:{i}:{name}")))
}

/// An element that takes IFC ports (stage 5 O3): a run with a plan length of 1 mm
/// or more, a terminal, a head, a panel, or equipment other than a custom part.
pub(crate) fn ifc_port_host(el: &Element) -> bool {
    match &el.kind {
        Kind::Duct { a, b, .. } | Kind::Pipe { a, b, .. } | Kind::Tray { a, b, .. } => unit_dir_2d(*a, *b).2 >= 1.0,
        Kind::Terminal { .. } | Kind::Sprinkler { .. } | Kind::Panel { .. } => true,
        Kind::Equip { et, .. } => !matches!(et, EquipType::Custom(_)),
        _ => false,
    }
}

/// One contact of the connection graph with the names of its two IFC ports and the
/// GlobalId of its IFCRELCONNECTSPORTS: IFC and COBie Connection read this one list.
#[derive(Clone, Debug)]
pub(crate) struct JointPort {
    pub joint: crate::mepnet::Joint,
    pub port_a: String,
    pub port_b: String,
    pub rel_guid: String,
}

/// Stage 5 O3, O8: the joints of [`crate::mepnet::joints`] in an order that does not
/// depend on the element list (so the port names and GUIDs stay the same for the same
/// model), each between two port hosts, with the port names `P1`, `P2`, .. of each
/// element in that order.
pub(crate) fn joint_ports(proj: &Project) -> Vec<JointPort> {
    let hosts: std::collections::HashSet<u64> = proj.elements.iter().filter(|e| ifc_port_host(e)).map(|e| e.id).collect();
    let mut joints: Vec<crate::mepnet::Joint> = crate::mepnet::joints(proj).into_iter()
        .map(|j| if j.a <= j.b { j } else { crate::mepnet::Joint { a: j.b, b: j.a, p: j.q, q: j.p, class: j.class } })
        .collect();
    let key = |v: [f32; 3]| v.map(|c| (c * 100.).round() as i64);
    joints.sort_by_key(|j| (j.a, j.b, key(j.p), key(j.q)));
    joints.dedup_by_key(|j| (j.a, j.b, key(j.p), key(j.q)));
    let mut count: HashMap<u64, usize> = HashMap::new();
    let mut out = Vec::new();
    for (k, j) in joints.into_iter().enumerate() {
        if !(hosts.contains(&j.a) && hosts.contains(&j.b)) {
            continue;
        }
        let mut next = |id: u64| {
            let n = count.entry(id).or_default();
            *n += 1;
            format!("P{n}")
        };
        let (port_a, port_b) = (next(j.a), next(j.b));
        let rel_guid = ifc_global_id(&project_seed(&proj.guid, &format!("connport:{}:{}:{k}", j.a, j.b)));
        out.push(JointPort { joint: j, port_a, port_b, rel_guid });
    }
    out
}

/// The seed of a project object: `{guid}:{what}`, or `what` alone for a project
/// made in code without a GUID (the seeds of earlier versions).
fn project_seed(proj_guid: &str, what: &str) -> String {
    if proj_guid.is_empty() { what.to_string() } else { format!("{proj_guid}:{what}") }
}

/// Stage 5 O1: the one GlobalId of an element, for IFC, BCF and COBie. A
/// GlobalId read from an IFC file is kept; otherwise it is made from the
/// project GUID and the element id.
pub fn element_guid(proj: &Project, el: &Element) -> String {
    element_guid_of(proj, el.id)
}

/// [`element_guid`] by element id.
pub fn element_guid_of(proj: &Project, id: u64) -> String {
    match proj.ifc_guids.get(&id) {
        Some(g) => g.clone(),
        None => ifc_global_id(&project_seed(&proj.guid, &format!("elem:{id}"))),
    }
}

fn matches_product_guid(id: u64, guid: &str, proj_guid: &str) -> bool {
    if !proj_guid.is_empty() && guid == ifc_global_id(&project_seed(proj_guid, &format!("elem:{id}"))) {
        return true;
    }
    let seed = format!("elem:{id}");
    if guid == ifc_global_id(&seed) { return true; }
    // Older files emitted the high 126 bits followed by a literal '0'.
    let bits = ifc_id_bits(&seed);
    guid.bytes().eq((0..21).rev().map(|i| IFC_B64[((bits >> (6*i + 2)) & 63) as usize]).chain([b'0']))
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
    /// The project GUID every seed starts with (empty: the old seeds).
    prefix: String,
}

impl IfcWriter {
    fn new() -> Self {
        Self {
            next_id: 1,
            data: String::with_capacity(8192),
            prefix: String::new(),
        }
    }

    /// The GlobalId of a seed in this project.
    fn gid(&self, seed: &str) -> String {
        ifc_global_id(&project_seed(&self.prefix, seed))
    }

    fn push(&mut self, body: &str) -> u32 {
        let id = self.next_id;
        self.next_id += 1;
        let _ = writeln!(self.data, "#{id}={body};");
        id
    }

    fn esc(s: &str) -> String {
        crate::p21::encode(s)
    }

    fn pt3(&mut self, x: f32, y: f32, z: f32) -> u32 {
        // A marker moved by its author must stay distinguishable from a
        // generated one, even when the displacement is below 0.001 mm.
        self.push(&format!("IFCCARTESIANPOINT(({},{},{}))", Self::dimension_mm(x), Self::dimension_mm(y), Self::dimension_mm(z)))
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

    // The profile and extrusion are inputs when the IFC is read back.
    // Keep the conventional three places only if they recover the same f32.
    fn dimension_mm(v: f32) -> String {
        let fixed = format!("{v:.3}");
        if fixed.parse::<f32>() == Ok(v) { fixed } else { v.to_string() }
    }

    fn rect_solid(&mut self, ctx: u32, len: f32, width: f32, height: f32) -> u32 {
        self.rect_solid_at(ctx, len, width, height, 0.0)
    }

    /// A box whose bottom is `z0` above (or below) its placement.
    fn rect_solid_at(&mut self, ctx: u32, len: f32, width: f32, height: f32, z0: f32) -> u32 {
        let prof_pos = self.axis2_zero();
        let prof = self.push(&format!(
            "IFCRECTANGLEPROFILEDEF(.AREA.,$,#{prof_pos},{},{})",
            Self::dimension_mm(len), Self::dimension_mm(width)
        ));
        let solid_pos = self.axis3([0.0, 0.0, z0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
        let ext_dir = self.dir3(0.0, 0.0, 1.0);
        let solid = self.push(&format!(
            "IFCEXTRUDEDAREASOLID(#{prof},#{solid_pos},#{ext_dir},{})", Self::dimension_mm(height)
        ));
        let rep = self.push(&format!(
            "IFCSHAPEREPRESENTATION(#{ctx},'Body','SweptSolid',(#{solid}))"
        ));
        self.push(&format!("IFCPRODUCTDEFINITIONSHAPE($,$,(#{rep}))"))
    }

    /// fix-5a2 7: a diffuser's face and, over it, its neck, as [`crate::solids`] has them.
    /// The face comes first: a reader of one extrusion takes the face.
    fn terminal_solid(&mut self, ctx: u32, size: f32) -> u32 {
        use crate::solids::{TERMINAL_FACE_H, TERMINAL_NECK, TERMINAL_NECK_H};
        let mut solids = vec![];
        for (side, z0, h) in [(size, 0.0, TERMINAL_FACE_H), (size * TERMINAL_NECK, TERMINAL_FACE_H, TERMINAL_NECK_H)] {
            let prof_pos = self.axis2_zero();
            let prof = self.push(&format!(
                "IFCRECTANGLEPROFILEDEF(.AREA.,$,#{prof_pos},{},{})",
                Self::dimension_mm(side), Self::dimension_mm(side)
            ));
            let solid_pos = self.axis3([0.0, 0.0, z0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
            let ext_dir = self.dir3(0.0, 0.0, 1.0);
            solids.push(format!("#{}", self.push(&format!(
                "IFCEXTRUDEDAREASOLID(#{prof},#{solid_pos},#{ext_dir},{})", Self::dimension_mm(h)
            ))));
        }
        let rep = self.push(&format!(
            "IFCSHAPEREPRESENTATION(#{ctx},'Body','SweptSolid',({}))", solids.join(",")
        ));
        self.push(&format!("IFCPRODUCTDEFINITIONSHAPE($,$,(#{rep}))"))
    }

    fn circle_solid(&mut self, ctx: u32, radius: f32, length: f32) -> u32 {
        let prof_pos = self.axis2_zero();
        let prof = self.push(&format!(
            "IFCCIRCLEPROFILEDEF(.AREA.,$,#{prof_pos},{})", Self::dimension_mm(radius)
        ));
        let solid_pos = self.axis3([0.0, 0.0, 0.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
        let ext_dir = self.dir3(0.0, 0.0, 1.0);
        let solid = self.push(&format!(
            "IFCEXTRUDEDAREASOLID(#{prof},#{solid_pos},#{ext_dir},{})", Self::dimension_mm(length)
        ));
        let rep = self.push(&format!(
            "IFCSHAPEREPRESENTATION(#{ctx},'Body','SweptSolid',(#{solid}))"
        ));
        self.push(&format!("IFCPRODUCTDEFINITIONSHAPE($,$,(#{rep}))"))
    }

    /// Values must be in the project units declared by `export_ifc4`: lengths in
    /// millimetres, areas in square metres, volumes in cubic metres. A quantity has
    /// no unit of its own, so a reader applies the project unit.
    fn add_qto(&mut self, elem_id: u32, model_id: u64, qto_name: &str, quantities: &[(&str, &str, f64)]) {
        let mut q_ids = Vec::with_capacity(quantities.len());
        for &(entity, name, val) in quantities {
            let mut value = format!("{val:.4}");
            // Rounding a section to 0.0001 m² can erase up to 50 mm².
            if name == "CrossSectionArea" && value.parse::<f64>() != Ok(val) {
                value = val.to_string();
            }
            let qid = self.push(&format!("{entity}('{name}',$,$,{value},$)"));
            q_ids.push(qid);
        }
        let q_list = id_list(&q_ids);
        let gid = self.gid(&format!("qto:{model_id}:{qto_name}"));
        let qto_id = self.push(&format!(
            "IFCELEMENTQUANTITY('{gid}',$,'{qto_name}',$,$,{q_list})"
        ));
        let rel_gid = self.gid(&format!("relqto:{model_id}:{qto_name}"));
        self.push(&format!(
            "IFCRELDEFINESBYPROPERTIES('{rel_gid}',$,$,$,(#{elem_id}),#{qto_id})"
        ));
    }

    fn storey_height(&mut self, sid: u32, storey_gid: &str, height: f32, assumed: bool) {
        if !height.is_finite() || height <= 0.0 { return; }
        let key = if assumed { "AssumedStoreyHeight" } else { "StoreyHeight" };
        let value = self.push(&format!(
            "IFCPROPERTYSINGLEVALUE('{key}',$,IFCLENGTHMEASURE({height:?}),$)"
        ));
        let gid = self.gid(&format!("storey-height:{storey_gid}"));
        let set = self.push(&format!("IFCPROPERTYSET('{gid}',$,'Pset_PlanBOM_Storey',$,(#{value}))"));
        let rel = self.gid(&format!("storey-height-rel:{storey_gid}"));
        self.push(&format!("IFCRELDEFINESBYPROPERTIES('{rel}',$,$,$,(#{sid}),#{set})"));
    }

    /// `Pset_PlanBOM_MEP`: only values the model holds. No velocity, pressure drop,
    /// sprinkler flow or seismic zone is written, because the model does not
    /// calculate them; a constant there would read as an engineering result.
    fn add_mep_pset(
        &mut self,
        elem_id: u32,
        pset_name: &str,
        system_code: &str,
        design_air_flow_cmh: Option<f32>,
        element: &Element,
        level_index: usize,
    ) {
        let sys_clean = Self::esc(system_code);
        let spool_clean = Self::esc(&element.mark);
        let mut p_ids = vec![self.push(&format!(
            "IFCPROPERTYSINGLEVALUE('SystemCode',$,IFCLABEL('{sys_clean}'),$)"
        ))];
        p_ids.push(self.push(&format!(
            "IFCPROPERTYSINGLEVALUE('ModelId',$,IFCIDENTIFIER('{}'),$)", element.id
        )));
        // fix-5a2 7: the body is the outside diameter; the nominal size comes back from here
        if let Kind::Pipe { dia, .. } = element.kind {
            p_ids.push(self.push(&format!(
                "IFCPROPERTYSINGLEVALUE('NominalDiameter',$,IFCLENGTHMEASURE({dia:?}),$)"
            )));
        }
        if let Kind::Text { size, .. } = element.kind {
            p_ids.push(self.push(&format!(
                "IFCPROPERTYSINGLEVALUE('MarkerSize',$,IFCLENGTHMEASURE({size:?}),$)"
            )));
            // Only a comparison token. The annotation's actual text, position
            // and wall/service bindings always come from the IFC entities.
            if let Some((_, stamp)) = element.note.split_once(" AUTO_BWO=") {
                p_ids.push(self.push(&format!(
                    "IFCPROPERTYSINGLEVALUE('SleeveEditStamp',$,IFCTEXT('{}'),$)", Self::esc(stamp)
                )));
            }
        }
        // Never duplicate a measured input in the text: deleting or editing
        // its IFC property must affect the next calculation.
        let tags = route_tags(&element.note);
        if !tags.is_empty() {
            let key = if tags.starts_with("RISER ") { "RiserLanding" } else { "RouteTags" };
            p_ids.push(self.push(&format!(
                "IFCPROPERTYSINGLEVALUE('{key}',$,IFCTEXT('{}'),$)", Self::esc(&tags)
            )));
        }
        for (key, prop) in DESIGN_INPUTS {
            let Some((value, unit)) = crate::mepeng::note_val_unit(&element.note, key) else { continue };
            let (measure, factor) = match key {
                "A" => ("IFCAREAMEASURE", 1e6),
                _ => ("IFCVOLUMETRICFLOWRATEMEASURE", flow_factor(key, unit, &element.kind)),
            };
            let si = format!("{:?}", f64::from(value) / factor).replace('e', "E");
            p_ids.push(self.push(&format!(
                "IFCPROPERTYSINGLEVALUE('{prop}','{key}={unit}',{measure}({si}),$)"
            )));
        }
        if let Some(cmh) = design_air_flow_cmh.filter(|v| v.is_finite() && *v > 0.0) {
            // SI unit: m3/s. The model stores CMH (m3/h) as entered on the terminal.
            let m3s = cmh as f64 / 3600.0;
            p_ids.push(self.push(&format!(
                "IFCPROPERTYSINGLEVALUE('DesignAirFlowRate',$,IFCVOLUMETRICFLOWRATEMEASURE({m3s:.6}),$)"
            )));
        }
        p_ids.push(self.push(&format!(
            "IFCPROPERTYSINGLEVALUE('SpoolTag',$,IFCLABEL('{spool_clean}'),$)"
        )));
        // Stage 5 O4: what a person wrote, and the choices the geometry does not
        // show. Measured inputs and tags stay in their own properties above.
        let user = user_note(&element.note);
        if !user.is_empty() {
            p_ids.push(self.push(&format!("IFCPROPERTYSINGLEVALUE('Note',$,IFCTEXT('{}'),$)", Self::esc(&user))));
        }
        // fix-5a2 F5: the note exactly as the person wrote it, tags, spaces and lines
        // included; PlanBOM reads only this back. The typed values above are for other
        // programs; they are written from the note's own tags, never from a computed value.
        // `Note` above is the part another program shows.
        p_ids.push(self.push(&format!("IFCPROPERTYSINGLEVALUE('PlanBOM_Note',$,IFCTEXT('{}'),$)", Self::esc(&element.note))));
        let choice = match element.kind {
            Kind::Wall { wt, .. } => Some(("WallType", format!("IFCLABEL('{}')", wt.code()))),
            Kind::Equip { et, .. } => Some(("EquipType", format!("IFCLABEL('{}')", et.code()))),
            Kind::Door { flip, .. } => Some(("DoorFlip", format!("IFCBOOLEAN(.{}.)", if flip { 'T' } else { 'F' }))),
            _ => None,
        };
        if let Some((key, value)) = choice {
            p_ids.push(self.push(&format!("IFCPROPERTYSINGLEVALUE('{key}',$,{value},$)")));
        }
        // 5A-1 review B4: which modelled part a `Custom` unit is
        if let Kind::Equip { et: EquipType::Custom(part), .. } = element.kind {
            p_ids.push(self.push(&format!("IFCPROPERTYSINGLEVALUE('PartId',$,IFCLABEL('{part}'),$)")));
        }
        p_ids.push(self.push(&format!(
            "IFCPROPERTYSINGLEVALUE('LevelIndex',$,IFCINTEGER({level_index}),$)"
        )));
        let p_list = id_list(&p_ids);
        let gid = self.gid(&format!("pset:{}:{pset_name}", element.id));
        let pset_id = self.push(&format!(
            "IFCPROPERTYSET('{gid}',$,'{pset_name}',$,{p_list})"
        ));
        let rel_gid = self.gid(&format!("relpset:{}:{pset_name}", element.id));
        self.push(&format!(
            "IFCRELDEFINESBYPROPERTIES('{rel_gid}',$,$,$,(#{elem_id}),#{pset_id})"
        ));
    }

    /// A port of an element (stage 5 O3): 10 arguments, the flow direction not
    /// known (`.NOTDEFINED.`), its kind and system when known. The element and its
    /// ports are bound by one `IFCRELNESTS` (see `nest_ports`).
    fn add_port(&mut self, owner: &str, parent_lp: u32, local_pos: [f32; 3], name: &str, kind: &str, system: Option<&str>, seed: &str) -> u32 {
        let lp = self.local_placement(Some(parent_lp), local_pos, [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
        let gid = self.gid(&format!("port:{seed}"));
        let system = system.map_or("$".to_string(), |s| format!(".{}.", system_predefined(s)));
        self.push(&format!(
            "IFCDISTRIBUTIONPORT('{gid}',{owner},'{name}',$,$,#{lp},$,.NOTDEFINED.,.{kind}.,{system})"
        ))
    }

    fn finish(self, file_name: &str) -> String {
        let clean = Self::esc(file_name);
        let stamp = export_time_stamp_now().unwrap_or_default();
        format!(
            "ISO-10303-21;\n\
HEADER;\n\
FILE_DESCRIPTION(('ViewDefinition [notYetAssigned]'),'2;1');\n\
FILE_NAME('{clean}.ifc','{stamp}',('PlanBOM'),('PlanBOM'),'PlanBOM openbim.rs','PlanBOM','');\n\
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

const DESIGN_INPUTS: [(&str, &str); 3] = [
    ("A", "CableArea"), ("Q", "RouteFlowRate"), ("CHW", "ChilledWaterFlowRate"),
];

fn flow_factor(key: &str, unit: &str, kind: &Kind) -> f64 {
    if unit == "CMH" || (unit.is_empty() && key == "Q" && matches!(kind, Kind::Duct { .. })) {
        3600.0
    } else {
        60000.0
    }
}

// Keep the landing coordinates, peer levels and routing semantics, not freeform
// user notes, calculated results, or another copy of the numerical inputs.
fn route_tags(note: &str) -> String {
    let head = if note.starts_with("RISER ") { 3 } else if note.starts_with("BWO-SLAB ") { 2 } else { 0 };
    note.split_whitespace().enumerate().filter_map(|(i, word)| {
        let key = word.split_once('=').map(|p| p.0);
        (i < head || matches!(word, "AUTOROUTE" | "BWO-SLAB") || word.starts_with("TIE_IN:")
            || matches!(key, Some("ZONE" | "FZ" | "HEADS" | "SLOPE" | "OUT" | "END" | "UP" | "DOWN")))
            .then_some(word)
    }).collect::<Vec<_>>().join(" ")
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
    export_ifc4_report(proj, project_name).0
}

/// [`export_ifc4`] and the walls, ducts, pipes and trays left out because they have no length
/// (5A-1 review B5): a run shorter than 1 mm in plan. The model gives a run a height but
/// no length of its own upward (a riser is a short run on each storey), so such a run has
/// nothing to write.
pub fn export_ifc4_report(proj: &Project, project_name: &str) -> (String, Vec<u64>) {
    let mut no_length: Vec<u64> = Vec::new();
    let mut w = IfcWriter::new();
    w.prefix = proj.guid.clone();
    let proj_clean = IfcWriter::esc(project_name);

    // Owner history (minimal)
    let person = w.push("IFCPERSON($,'PlanBOM',$,$,$,$,$,$)");
    let org = w.push("IFCORGANIZATION($,'PlanBOM',$,$,$)");
    let pao = w.push(&format!("IFCPERSONANDORGANIZATION(#{person},#{org},$)"));
    let app = w.push(&format!(
        "IFCAPPLICATION(#{org},'1.0','PlanBOM OpenBIM','PlanBOM')"
    ));
    // CreationDate is the export time in seconds since 1970. Without a clock the
    // owner history is left out (it is optional on IfcRoot in IFC4) rather than
    // written with 0, which would state 1970-01-01.
    let owner: String = match crate::platform::unix_time_secs() {
        Some(secs) => format!(
            "#{}",
            // Stage 5 O3: no change action is claimed.
            w.push(&format!("IFCOWNERHISTORY(#{pao},#{app},$,$,{secs},#{pao},#{app},{secs})"))
        ),
        None => "$".to_string(),
    };

    // Units: millimetres, square metres, cubic metres
    let len_unit = w.push("IFCSIUNIT(*,.LENGTHUNIT.,.MILLI.,.METRE.)");
    let area_unit = w.push("IFCSIUNIT(*,.AREAUNIT.,$,.SQUARE_METRE.)");
    let vol_unit = w.push("IFCSIUNIT(*,.VOLUMEUNIT.,$,.CUBIC_METRE.)");
    let second = w.push("IFCSIUNIT(*,.TIMEUNIT.,$,.SECOND.)");
    let volume = w.push(&format!("IFCDERIVEDUNITELEMENT(#{vol_unit},1)"));
    let per_second = w.push(&format!("IFCDERIVEDUNITELEMENT(#{second},-1)"));
    let flow = w.push(&format!("IFCDERIVEDUNIT((#{volume},#{per_second}),.VOLUMETRICFLOWRATEUNIT.,$)"));
    let units = w.push(&format!(
        "IFCUNITASSIGNMENT((#{len_unit},#{area_unit},#{vol_unit},#{second},#{flow}))"
    ));

    // Representation context
    let world_origin = w.axis3([0.0, 0.0, 0.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
    let ctx = w.push(&format!(
        "IFCGEOMETRICREPRESENTATIONCONTEXT($,'Model',3,1.E-05,#{world_origin},$)"
    ));

    // Spatial hierarchy: Project -> Site -> Building -> Storeys
    // Stage 5 O1: the project's own GUID; the old name seeds without one.
    let [proj_gid, site_gid, bldg_gid] = ifc_spatial_guids(proj, project_name);
    let ifc_project = w.push(&format!(
        "IFCPROJECT('{proj_gid}',{owner},'{proj_clean}',$,$,$,$,(#{ctx}),#{units})"
    ));

    let site_place = w.local_placement(None, [0.0, 0.0, 0.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
    let ifc_site = w.push(&format!(
        "IFCSITE('{site_gid}',{owner},'Default Site',$,$,#{site_place},$,$,.ELEMENT.,$,$,$,$,$)"
    ));

    let bldg_place =
        w.local_placement(Some(site_place), [0.0, 0.0, 0.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
    let ifc_bldg = w.push(&format!(
        "IFCBUILDING('{bldg_gid}',{owner},'{proj_clean}',$,$,#{bldg_place},$,$,.ELEMENT.,$,$,$)"
    ));

    w.push(&format!(
        "IFCRELAGGREGATES('{}',{owner},$,$,#{ifc_project},(#{ifc_site}))",
        w.gid("agg:project:site")
    ));
    w.push(&format!(
        "IFCRELAGGREGATES('{}',{owner},$,$,#{ifc_site},(#{ifc_bldg}))",
        w.gid("agg:site:building")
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
    let mut spaces = vec![Vec::new(); levels.len()];
    let mut storey_elems: Vec<Vec<u32>> = vec![Vec::new(); levels.len()];

    for (i, lvl) in levels.iter().enumerate() {
        let lp = w.local_placement(
            Some(bldg_place),
            [0.0, 0.0, lvl.elev],
            [0.0, 0.0, 1.0],
            [1.0, 0.0, 0.0],
        );
        let name = IfcWriter::esc(&lvl.name);
        let gid = storey_guid(proj, i, &lvl.name);
        let sid = w.push(&format!(
            "IFCBUILDINGSTOREY('{gid}',{owner},'{name}',$,$,#{lp},$,$,.ELEMENT.,{:.3})",
            lvl.elev
        ));
        let assumed = proj.ifc_assumed_heights.iter().any(|l|
            l.name == lvl.name && l.elev == lvl.elev && l.height == lvl.height);
        w.storey_height(sid, &gid, lvl.height, assumed);
        // Stage 5 O4: the standard storey height, for a height that is known.
        if !assumed && lvl.height.is_finite() && lvl.height > 0. {
            let q = w.push(&format!("IFCQUANTITYLENGTH('GrossHeight',$,$,{:.4},$)", lvl.height));
            let qgid = w.gid(&format!("storey-qto:{gid}"));
            let qto = w.push(&format!("IFCELEMENTQUANTITY('{qgid}',$,'Qto_BuildingStoreyBaseQuantities',$,$,(#{q}))"));
            let rgid = w.gid(&format!("storey-qto-rel:{gid}"));
            w.push(&format!("IFCRELDEFINESBYPROPERTIES('{rgid}',$,$,$,(#{sid}),#{qto})"));
        }
        storey_ids.push(sid);
        storey_places.push(lp);
    }

    w.push(&format!(
        "IFCRELAGGREGATES('{}',{owner},$,$,#{ifc_bldg},{})",
        w.gid("agg:building:storeys"),
        id_list(&storey_ids)
    ));

    // Derived risers remain links between two existing products. Give the lower
    // landing one separate quantity per actual link, not another copy of its stub.
    let mut risers = HashMap::new();
    for link in crate::mepnet::riser_links(proj) {
        risers.entry(link.lower).or_insert_with(Vec::new).push(link);
    }
    // Elements
    let mut products = HashMap::new();
    let mut markers = Vec::new();
    // Elements that take ports: (product, storey placement, storey elevation).
    let mut port_hosts: HashMap<u64, (u32, u32, f32)> = HashMap::new();
    let mut systems: std::collections::BTreeMap<String, Vec<u32>> = std::collections::BTreeMap::new();
    for el in &proj.elements {
        let li = el.level.min(storey_ids.len() - 1);
        let storey_elev = levels[li].elev;
        let parent_lp = storey_places[li];
        let gid = element_guid(proj, el);
        let name = IfcWriter::esc(&el.type_name());
        // Stage 5 O4: the mark is also the element's Tag.
        let tag = if el.mark.trim().is_empty() { "$".to_string() } else { format!("'{}'", IfcWriter::esc(&el.mark)) };

        let created = match &el.kind {
            Kind::Wall { a, b, t, h, .. } => {
                let (ux, uy, len) = unit_dir_2d(*a, *b);
                if len < 1.0 {
                    no_length.push(el.id);
                    continue;
                }
                let mid = [(a.x + b.x) * 0.5, (a.y + b.y) * 0.5, 0.0];
                let lp = w.local_placement(Some(parent_lp), mid, [0.0, 0.0, 1.0], [ux, uy, 0.0]);
                let shape = w.rect_solid(ctx, len as f32, *t, *h);
                let id = w.push(&format!(
                    "IFCWALL('{gid}',{owner},'{name}',$,$,#{lp},#{shape},{tag},.STANDARD.)"
                ));
                let len_m = len / 1000.0;
                let h_m = *h as f64 / 1000.0;
                let t_m = *t as f64 / 1000.0;
                w.add_qto(
                    id, el.id,
                    "Qto_WallBaseQuantities",
                    &[
                        ("IFCQUANTITYLENGTH", "Length", len),
                        ("IFCQUANTITYLENGTH", "Height", *h as f64),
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
                    "IFCCOLUMN('{gid}',{owner},'{name}',$,$,#{lp},#{shape},{tag},.COLUMN.)"
                )))
            }
            Kind::Door { host, d: dist, w: dw, h, .. } => {
                // at its place on the host wall, along the wall (stage 2 B5)
                let (at, dir, t) = proj.host_frame(*host, *dist).map_or(([*dist, 0.0], [1.0f64, 0.0], 100.0), |(p, u, t, _)| ([p.x, p.y], [u.x as f64, u.y as f64], t));
                let lp = w.local_placement(
                    Some(parent_lp),
                    [at[0], at[1], 0.0],
                    [0.0, 0.0, 1.0],
                    [dir[0], dir[1], 0.0],
                );
                let shape = w.rect_solid(ctx, *dw, t, *h);
                Some(w.push(&format!(
                    "IFCDOOR('{gid}',{owner},'{name}',$,$,#{lp},#{shape},{tag},{:.3},{:.3},.DOOR.,$,$)",
                    *h, *dw
                )))
            }
            Kind::Window {
                host,
                d: dist,
                w: ww,
                h,
                sill,
            } => {
                let (at, dir, t) = proj.host_frame(*host, *dist).map_or(([*dist, 0.0], [1.0f64, 0.0], 100.0), |(p, u, t, _)| ([p.x, p.y], [u.x as f64, u.y as f64], t));
                let lp = w.local_placement(
                    Some(parent_lp),
                    [at[0], at[1], *sill],
                    [0.0, 0.0, 1.0],
                    [dir[0], dir[1], 0.0],
                );
                let shape = w.rect_solid(ctx, *ww, t, *h);
                Some(w.push(&format!(
                    "IFCWINDOW('{gid}',{owner},'{name}',$,$,#{lp},#{shape},{tag},{:.3},{:.3},.WINDOW.,$,$)",
                    *h, *ww
                )))
            }
            Kind::Duct { a, b, w: dw, h, z, .. } => {
                let (ux, uy, len) = unit_dir_2d(*a, *b);
                if len < 1.0 {
                    no_length.push(el.id);
                    continue;
                }
                let mid = [(a.x + b.x) * 0.5, (a.y + b.y) * 0.5, *z - *h * 0.5];
                let lp = w.local_placement(Some(parent_lp), mid, [0.0, 0.0, 1.0], [ux, uy, 0.0]);
                let shape = w.rect_solid(ctx, len as f32, *dw, *h);
                let id = w.push(&format!(
                    "IFCDUCTSEGMENT('{gid}',{owner},'{name}',$,$,#{lp},#{shape},{tag},.RIGIDSEGMENT.)"
                ));
                let len_m = len / 1000.0;
                let w_m = *dw as f64 / 1000.0;
                let h_m = *h as f64 / 1000.0;
                w.add_qto(
                    id, el.id,
                    "Qto_DuctSegmentBaseQuantities",
                    &[
                        ("IFCQUANTITYLENGTH", "Length", len),
                        ("IFCQUANTITYAREA", "OuterSurfaceArea", 2.0 * (w_m + h_m) * len_m),
                        ("IFCQUANTITYAREA", "GrossCrossSectionArea", w_m * h_m),
                    ],
                );
                Some(id)
            }
            Kind::Pipe { a, b, dia, z, .. } => {
                let (ux, uy, len) = unit_dir_2d(*a, *b);
                if len < 1.0 {
                    no_length.push(el.id);
                    continue;
                }
                // Extrude circle along local Z = (ux, uy, 0) starting at point `a`.
                let x_dir = [-uy, ux, 0.0];
                let lp = w.local_placement(Some(parent_lp), [a.x, a.y, *z], [ux, uy, 0.0], x_dir);
                // fix-5a2 7: the body is the outside diameter, as the solids of the clash check
                // and the sections; the nominal size is kept in Pset_PlanBOM_MEP
                let od = crate::solids::pipe_outer_mm(*dia);
                let shape = w.circle_solid(ctx, od * 0.5, len as f32);
                let id = w.push(&format!(
                    "IFCPIPESEGMENT('{gid}',{owner},'{name}',$,$,#{lp},#{shape},{tag},.RIGIDSEGMENT.)"
                ));
                let len_m = len / 1000.0;
                let d_m = od as f64 / 1000.0;
                let pi = std::f64::consts::PI;
                w.add_qto(
                    id, el.id,
                    "Qto_PipeSegmentBaseQuantities",
                    &[
                        ("IFCQUANTITYLENGTH", "Length", len),
                        ("IFCQUANTITYAREA", "OuterSurfaceArea", pi * d_m * len_m),
                        ("IFCQUANTITYAREA", "GrossCrossSectionArea", pi * (d_m * 0.5) * (d_m * 0.5)),
                    ],
                );
                Some(id)
            }
            Kind::Tray { a, b, w: tw, h, z, .. } => {
                let (ux, uy, len) = unit_dir_2d(*a, *b);
                if len < 1.0 {
                    no_length.push(el.id);
                    continue;
                }
                let mid = [(a.x + b.x) * 0.5, (a.y + b.y) * 0.5, *z - *h * 0.5];
                let lp = w.local_placement(Some(parent_lp), mid, [0.0, 0.0, 1.0], [ux, uy, 0.0]);
                let shape = w.rect_solid(ctx, len as f32, *tw, *h);
                let id = w.push(&format!(
                    "IFCCABLECARRIERSEGMENT('{gid}',{owner},'{name}',$,$,#{lp},#{shape},{tag},.CABLETRAYSEGMENT.)"
                ));
                let w_m = *tw as f64 / 1000.0;
                let h_m = *h as f64 / 1000.0;
                w.add_qto(
                    id, el.id,
                    "Qto_CableCarrierSegmentBaseQuantities",
                    &[
                        ("IFCQUANTITYLENGTH", "Length", len),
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
                let shape = w.terminal_solid(ctx, *size);
                Some(w.push(&format!(
                    "IFCAIRTERMINAL('{gid}',{owner},'{name}',$,$,#{lp},#{shape},{tag},.DIFFUSER.)"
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
                // Stage 5 O3: a modelled part is a proxy without ports; an FCU is
                // a user-defined unitary equipment named by its object type.
                let (entity, object_type, kind) = match et {
                    EquipType::Ahu => ("IFCUNITARYEQUIPMENT", "$", ".AIRHANDLER."),
                    EquipType::Fcu => ("IFCUNITARYEQUIPMENT", "'FCU'", ".USERDEFINED."),
                    EquipType::Fan => ("IFCFAN", "$", ".NOTDEFINED."),
                    EquipType::Pump => ("IFCPUMP", "$", ".NOTDEFINED."),
                    EquipType::Chiller => ("IFCCHILLER", "$", ".NOTDEFINED."),
                    EquipType::Custom(_) => ("IFCBUILDINGELEMENTPROXY", "$", "$"),
                };
                Some(w.push(&format!(
                    "{entity}('{gid}',{owner},'{ename_clean}',$,{object_type},#{lp},#{shape},{tag},{kind})"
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
                // the fixture hangs under its height, as the shared solid has it
                let (bottom, top) = crate::solids::element_solids(proj, None, el)
                    .first()
                    .map_or((*z - 70.0, *z), |x| (x.bbox().0[2] - storey_elev, x.bbox().1[2] - storey_elev));
                let shape = w.rect_solid_at(ctx, *lw, *d, top - bottom, bottom - *z);
                Some(w.push(&format!(
                    "IFCLIGHTFIXTURE('{gid}',{owner},'{name}',$,$,#{lp},#{shape},{tag},.POINTSOURCE.)"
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
                    "IFCELECTRICDISTRIBUTIONBOARD('{gid}',{owner},'{pname_clean}',$,$,#{lp},#{shape},{tag},.DISTRIBUTIONBOARD.)"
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
                    "IFCFIRESUPPRESSIONTERMINAL('{gid}',{owner},'{name}',$,$,#{lp},#{shape},{tag},.SPRINKLER.)"
                )))
            }
            Kind::Room { a, b, name, num } => {
                // IFC spaces decompose a storey. Their envelope spans the storey,
                // without implying a measured clear height or usable area.
                let (dx, dy) = ((b.x - a.x).abs(), (b.y - a.y).abs());
                if dx < 1. || dy < 1. || levels[li].height <= 0. { continue; }
                let mid = [(a.x + b.x) * 0.5, (a.y + b.y) * 0.5, 0.];
                let lp = w.local_placement(Some(parent_lp), mid, [0., 0., 1.], [1., 0., 0.]);
                let shape = w.rect_solid(ctx, dx, dy, levels[li].height);
                let space = w.push(&format!(
                    "IFCSPACE('{gid}',{owner},'{}',$,$,#{lp},#{shape},'{}',.ELEMENT.,.SPACE.,$)",
                    IfcWriter::esc(num), IfcWriter::esc(name)));
                w.add_mep_pset(space, "Pset_PlanBOM_MEP", "Room", None, el, li);
                // Only the floor area: the ceiling height is not in the model.
                w.add_qto(space, el.id, "Qto_SpaceBaseQuantities",
                    &[("IFCQUANTITYAREA", "GrossFloorArea", f64::from(dx) * f64::from(dy) / 1e6)]);
                spaces[li].push(space);
                continue;
            }
            Kind::Text { p, s, .. } if s.contains("BWO") || crate::mepeng::bwo_marker_ids(&el.note).is_some() => {
                let lp = w.local_placement(Some(parent_lp), [p.x, p.y, 0.], [0., 0., 1.], [1., 0., 0.]);
                let binding = crate::mepeng::bwo_marker_ids(&el.note);
                let role = if binding.is_some() { "PlanBOM_Sleeve" } else { "PlanBOM_Marker" };
                let marker = w.push(&format!(
                    "IFCANNOTATION('{gid}',{owner},'{}',$,'{role}',#{lp},$)", IfcWriter::esc(s)
                ));
                if let Some((wall, services)) = binding {
                    markers.push((marker, el.id, wall, services));
                }
                Some(marker)
            }
            Kind::Grid { .. } | Kind::Dim { .. } | Kind::Text { .. } => None,
        };

        if let Some(eid) = created {
            products.insert(el.id, eid);
            storey_elems[li].push(eid);

            // Emit Pset_PlanBOM_MEP: system, the terminal's own design airflow, spool tag.
            let (sys_code, air_flow_cmh) = match &el.kind {
                Kind::Duct { sys, .. } => (sys.code().to_string(), None),
                Kind::Pipe { sys, .. } => (sys.code().to_string(), None),
                // 4C W2: `Tray` stays the power system's code, so older exports are unchanged
                Kind::Tray { sys, .. } => (if sys.is_power() { "Tray" } else { "TrayComm" }.to_string(), None),
                Kind::Terminal { sys, flow, .. } => (sys.code().to_string(), Some(*flow)),
                Kind::Equip { et, .. } => (et.code().to_string(), None),
                Kind::Sprinkler { .. } => ("FireSprinkler".to_string(), None),
                Kind::Panel { .. } => ("ElecPanel".to_string(), None),
                _ => (format!("{:?}", el.cat()), None),
            };
            w.add_mep_pset(eid, "Pset_PlanBOM_MEP", &sys_code, air_flow_cmh, el, li);
            if matches!(el.kind, Kind::Duct { .. } | Kind::Pipe { .. } | Kind::Tray { .. } | Kind::Terminal { .. } | Kind::Sprinkler { .. }) {
                systems.entry(sys_code.clone()).or_default().push(eid);
            }

            if let Some(links) = risers.get(&el.id) {
                for link in links {
                    let name = format!("PlanBOM_Riser_{}_{}", link.lower, link.upper);
                    let gid = w.gid(&format!("qto:{name}"));
                    let rel = w.gid(&format!("rel:{name}"));
                    let length = w.push(&format!("IFCQUANTITYLENGTH('RiserLength',$,$,{:.4},$)", link.len_mm));
                    let width = w.push(&format!("IFCQUANTITYLENGTH('RiserWidthOrDN',$,$,{:.4},$)", link.w));
                    let height = w.push(&format!("IFCQUANTITYLENGTH('RiserHeight',$,$,{:.4},$)", link.h));
                    let qto = w.push(&format!("IFCELEMENTQUANTITY('{gid}',$,'{name}',$,$,(#{length},#{width},#{height}))"));
                    w.push(&format!("IFCRELDEFINESBYPROPERTIES('{rel}',$,$,$,(#{eid}),#{qto})"));
                }
            }

            if matches!(el.kind, Kind::Duct { .. } | Kind::Pipe { .. } | Kind::Tray { .. } | Kind::Terminal { .. }
                | Kind::Sprinkler { .. } | Kind::Panel { .. })
                || matches!(el.kind, Kind::Equip { et, .. } if !matches!(et, EquipType::Custom(_))) {
                port_hosts.insert(el.id, (eid, parent_lp, storey_elev));
            }
        }
    }

    // A merged sleeve belongs to one wall and one or more services. Resolve
    // after the element pass so a marker can precede its products.
    for (marker, marker_id, wall, services) in markers {
        for (role, id) in std::iter::once(("Wall", wall)).chain(services.into_iter().map(|s| ("Service", s))) {
            if let Some(product) = products.get(&id) {
                let gid = w.gid(&format!("sleeve:{marker_id}:{role}:{id}"));
                w.push(&format!(
                    "IFCRELASSIGNSTOPRODUCT('{gid}',{owner},'BWO {role}',$,(#{marker}),$,#{product})"
                ));
            }
        }
    }

    // Stage 5 O3: ports from the stage-4 connection graph. Each contact gets one
    // port on each of its two elements and one IFCRELCONNECTSPORTS, so no port is
    // in two connections; an end of a run that touches nothing, and a device that
    // touches nothing, gets one port of its own.
    let class_port = |c: crate::mepnet::RunClass| match c {
        crate::mepnet::RunClass::Duct(s) => ("DUCT", s.code()),
        crate::mepnet::RunClass::Pipe(s) => ("PIPE", s.code()),
        crate::mepnet::RunClass::Tray(s) => ("CABLECARRIER", if s.is_power() { "Tray" } else { "TrayComm" }),
    };
    let mut ports: std::collections::BTreeMap<u64, Vec<u32>> = std::collections::BTreeMap::new();
    let mut touched: HashMap<u64, Vec<[f32; 2]>> = HashMap::new();
    type Ports = std::collections::BTreeMap<u64, Vec<u32>>;
    // 5A-1 review B12: the graph meets ducts and trays at their bottom; their ports
    // are put at the middle of the section (the graph itself is not changed).
    let lift: HashMap<u64, f32> = proj.elements.iter().filter_map(|e| match e.kind {
        Kind::Duct { h, .. } | Kind::Tray { h, .. } => Some((e.id, h * 0.5)),
        _ => None,
    }).collect();
    let up = |id: u64, at: [f32; 3]| [at[0], at[1], at[2] + lift.get(&id).copied().unwrap_or(0.)];
    let port = |w: &mut IfcWriter, ports: &mut Ports, id: u64, at: [f32; 3], kind: &str, system: Option<&str>| -> Option<u32> {
        let &(_, parent, elev) = port_hosts.get(&id)?;
        let list = ports.entry(id).or_default();
        let n = list.len() + 1;
        let pid = w.add_port(&owner, parent, [at[0], at[1], at[2] - elev], &format!("P{n}"), kind, system, &format!("{id}:P{n}"));
        list.push(pid);
        Some(pid)
    };
    // Stage 5 O8: the one list COBie Connection also reads (same order, names, GUIDs).
    debug_assert!(proj.elements.iter().all(|e| ifc_port_host(e) == port_hosts.contains_key(&e.id)));
    for jp in joint_ports(proj) {
        let j = &jp.joint;
        let (kind, code) = class_port(j.class);
        let (Some(pa), Some(pb)) = (port(&mut w, &mut ports, j.a, up(j.a, j.p), kind, Some(code)), port(&mut w, &mut ports, j.b, up(j.b, j.q), kind, Some(code))) else { continue };
        debug_assert_eq!((format!("P{}", ports[&j.a].len()), format!("P{}", ports[&j.b].len())), (jp.port_a.clone(), jp.port_b.clone()));
        touched.entry(j.a).or_default().push([j.p[0], j.p[1]]);
        touched.entry(j.b).or_default().push([j.q[0], j.q[1]]);
        w.push(&format!("IFCRELCONNECTSPORTS('{}',{owner},$,$,#{pa},#{pb},$)", jp.rel_guid));
    }
    let mut by_id: Vec<&Element> = proj.elements.iter().collect();
    by_id.sort_by_key(|e| e.id);
    for el in by_id {
        let Some(&(_, _, elev)) = port_hosts.get(&el.id) else { continue };
        let near = |p: P2| touched.get(&el.id).is_some_and(|v| v.iter().any(|q| (q[0] - p.x).hypot(q[1] - p.y) <= 1.0));
        match &el.kind {
            Kind::Duct { a, b, z, .. } | Kind::Pipe { a, b, z, .. } | Kind::Tray { a, b, z, .. } => {
                let (kind, code) = match &el.kind {
                    Kind::Duct { sys, .. } => ("DUCT", sys.code()),
                    Kind::Pipe { sys, .. } => ("PIPE", sys.code()),
                    Kind::Tray { sys, .. } => ("CABLECARRIER", if sys.is_power() { "Tray" } else { "TrayComm" }),
                    _ => unreachable!(),
                };
                for end in [*a, *b] {
                    if !near(end) {
                        port(&mut w, &mut ports, el.id, [end.x, end.y, elev + *z], kind, Some(code));
                    }
                }
            }
            Kind::Terminal { p, z, .. } | Kind::Sprinkler { p, z } if !ports.contains_key(&el.id) => {
                let code = match &el.kind { Kind::Terminal { sys, .. } => sys.code(), _ => "FireSprinkler" };
                port(&mut w, &mut ports, el.id, [p.x, p.y, elev + *z], "NOTDEFINED", Some(code));
            }
            Kind::Equip { p, et, .. } if !ports.contains_key(&el.id) => {
                port(&mut w, &mut ports, el.id, [p.x, p.y, elev + et.base()], "NOTDEFINED", None);
            }
            Kind::Panel { p, .. } if !ports.contains_key(&el.id) => {
                port(&mut w, &mut ports, el.id, [p.x, p.y, elev + 200.], "NOTDEFINED", None);
            }
            _ => {}
        }
    }
    for (id, list) in &ports {
        let rel = w.gid(&format!("nest:{id}"));
        w.push(&format!("IFCRELNESTS('{rel}',{owner},$,$,#{},{})", port_hosts[id].0, id_list(list)));
    }

    // Stage 5 O4: one distribution system per system code, its members assigned.
    for (code, members) in &systems {
        let pre = system_predefined(code);
        let sys = w.push(&format!(
            "IFCDISTRIBUTIONSYSTEM('{}',{owner},'{code}',$,'{code}',$,.{pre}.)", w.gid(&format!("system:{code}"))
        ));
        w.push(&format!(
            "IFCRELASSIGNSTOGROUP('{}',{owner},$,$,{},$,#{sys})", w.gid(&format!("system-rel:{code}")), id_list(members)
        ));
    }

    for (i, rooms) in spaces.iter().enumerate() {
        if !rooms.is_empty() {
            w.push(&format!("IFCRELAGGREGATES('{}',{owner},$,$,#{},{})",
                w.gid(&format!("spaces:{i}")), storey_ids[i], id_list(rooms)));
        }
    }
    for (i, elems) in storey_elems.iter().enumerate() {
        if !elems.is_empty() {
            let sid = storey_ids[i];
            let list = id_list(elems);
            let rel_gid = w.gid(&format!("contain:storey:{i}"));
            w.push(&format!(
                "IFCRELCONTAINEDINSPATIALSTRUCTURE('{rel_gid}',{owner},$,$,{list},#{sid})"
            ));
        }
    }

    (w.finish(project_name), no_length)
}

/// The `IfcDistributionSystemEnum` value of a PlanBOM system code (stage 5 O4).
/// A power tray is ELECTRICAL and a communication tray COMMUNICATION; hot and chilled
/// water stay USERDEFINED with the code as ObjectType (5A-1 review B14, a decision
/// that stands over the rule text). All are in IFC4.exp.
pub(crate) fn system_predefined(code: &str) -> &'static str {
    match code {
        "Supply" | "Return" => "AIRCONDITIONING",
        "Exhaust" => "EXHAUST",
        "ColdWater" => "DOMESTICCOLDWATER",
        "HotWater" => "DOMESTICHOTWATER",
        "Sanitary" => "SEWAGE",
        "Fire" | "FireSprinkler" => "FIREPROTECTION",
        "Tray" => "ELECTRICAL",
        "TrayComm" => "COMMUNICATION",
        _ => "USERDEFINED",
    }
}

// ---------------------------------------------------------------------------
// IFC2x3 / IFC4 Reader (Pure Rust STEP Part 21 parser)
// ---------------------------------------------------------------------------

#[derive(Clone, Debug)]
pub(crate) struct StepEntity<'a> {
    pub(crate) name: std::borrow::Cow<'a, str>,
    pub(crate) args: std::borrow::Cow<'a, str>,
}

/// The entities of every `DATA` section, last definition winning. A file that is
/// empty, cut off or too large is an error that says why ([`crate::p21::data`]).
pub(crate) fn parse_step_entities(ifc_text: &str) -> Result<HashMap<u32, StepEntity<'_>>, String> {
    parse_step_entities_dups(ifc_text).map(|(map, _)| map)
}

/// [`parse_step_entities`] and the `#id`s defined more than once (the last one is
/// kept). An `#id` beyond the number range is an error (5A-1 review B9).
fn parse_step_entities_dups(ifc_text: &str) -> Result<(HashMap<u32, StepEntity<'_>>, Vec<u32>), String> {
    use std::borrow::Cow;
    fn fields(stmt: &str) -> Result<Option<(u32, &str, &str)>, String> {
        let Some((id, rhs)) = stmt.trim().strip_prefix('#').and_then(|s| s.split_once('=')) else { return Ok(None) };
        let id = id.trim();
        let Ok(id) = id.parse() else {
            if !id.is_empty() && id.bytes().all(|c| c.is_ascii_digit()) {
                return Err(format!("#{} 번호가 너무 큽니다 (한도 {}).", crate::p21::clip(id), u32::MAX));
            }
            return Ok(None);
        };
        let Some((name, rest)) = rhs.split_once('(') else { return Ok(None) };
        let Some((args, _)) = rest.rsplit_once(')') else { return Ok(None) };
        Ok(Some((id, name.trim(), args.trim())))
    }
    // Borrow contiguous rows from this input. Only a line joined across a
    // comment or newline needs separate storage. Keep last-definition wins.
    let rows = crate::p21::data(ifc_text)?;
    let mut map = HashMap::with_capacity(rows.len());
    let mut dups = Vec::new();
    for row in rows {
        let old = match row {
            Cow::Borrowed(line) => {
                let Some((id, name, args)) = fields(line)? else { continue };
                let name = if name.as_bytes().iter().any(u8::is_ascii_lowercase) {
                    Cow::Owned(name.to_ascii_uppercase())
                } else {
                    Cow::Borrowed(name)
                };
                map.insert(id, StepEntity { name, args: Cow::Borrowed(args) }).map(|_| id)
            }
            Cow::Owned(line) => {
                let Some((id, name, args)) = fields(&line)? else { continue };
                map.insert(id, StepEntity {
                    name: Cow::Owned(name.to_ascii_uppercase()),
                    args: Cow::Owned(args.to_owned()),
                }).map(|_| id)
            }
        };
        dups.extend(old);
    }
    Ok((map, dups))
}

/// Splits top-level comma-separated STEP arguments, respecting nested parentheses and quotes.
pub(crate) fn split_step_args(s: &str) -> Vec<&str> {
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
    match t.strip_prefix('\'').and_then(|s| s.strip_suffix('\'')) {
        Some(body) => crate::p21::decode(body),
        None => t.to_string(),
    }
}

/// `NAME(inner)` of a typed value, with spaces allowed around the name and the
/// parentheses as other tools write them (5A-1 review B7).
fn typed_arg(v: &str) -> Option<(&str, &str)> {
    let (ty, rest) = v.trim().split_once('(')?;
    Some((ty.trim(), rest.trim_end().strip_suffix(')')?.trim()))
}

fn parse_f64(arg: &str) -> Option<f64> {
    let t = arg.trim();
    if t == "$" {
        return None;
    }
    // A number that is not finite, or beyond a million kilometres in
    // millimetres, is not a reading (stage 5 decision 9).
    t.parse::<f64>().ok().filter(|v| v.is_finite() && v.abs() <= 1e12)
}

fn parse_tuple_f64(arg: &str) -> Vec<f64> {
    let inner = arg.trim().trim_start_matches('(').trim_end_matches(')');
    split_step_args(inner)
        .into_iter()
        .filter_map(parse_f64)
        .collect()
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
            match prof.name.as_ref() {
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

/// Reference boxes read from an IFC file (stage 2 B2).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct IfcSolids {
    /// Absolute `([min], [max])` boxes (mm) of the elements with a real extruded shape.
    pub boxes: Vec<([f32; 3], [f32; 3])>,
    /// Elements with a shape (or part of one) that could not be read.
    pub unreadable: usize,
    /// What could not be read, by kind (with why, when known): items, not elements.
    pub unread: std::collections::BTreeMap<String, usize>,
    /// Walls, doors, windows and openings left out (services pass through walls).
    pub walls_skipped: usize,
    /// `IFCCOVERING` boxes (ceilings, brief-13): vertical runs, drops and fixtures pass
    /// through them; only horizontal ducts and pipes are blocked.
    pub coverings: Vec<([f32; 3], [f32; 3])>,
    /// 2d 4.2: floor kinds (`IFCSLAB`, `.FLOORING.`). Also in `boxes`: they block
    /// horizontal pieces they come down into; risers pass through them, and on a slab
    /// whose top is within 200 mm of the storey floor what stands on the floor is not a
    /// clash (only noted).
    pub slabs: Vec<([f32; 3], [f32; 3])>,
    /// fix-5a2 F2: mapped items read with a mapping origin that is not the default
    /// (placed as target x origin); the run record asks for their place to be checked.
    pub mapped_origin: usize,
    /// fix-5a2 7: for each of `boxes`, the element it came from (0-based, in the order
    /// the elements gave boxes): the items of one element (a diffuser's face and neck)
    /// are one obstacle when clashes are counted and named.
    pub owner: Vec<u32>,
}

impl IfcSolids {
    /// The kinds that could not be read, most first: `IFCADVANCEDBREP 3개, ...`.
    pub fn unread_list(&self) -> String {
        let mut v: Vec<(&String, &usize)> = self.unread.iter().collect();
        v.sort_by(|a, b| b.1.cmp(a.1).then(a.0.cmp(b.0)));
        v.iter().map(|(k, n)| format!("{k} {n}개")).collect::<Vec<_>>().join(", ")
    }
}

/// 2d 4.2: what an element of a reference IFC counts as, from one table.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IfcClass {
    /// Walls, doors, windows, curtain walls, their aggregated parts, cladding,
    /// insulation, skirting and moulding coverings: not obstacles, counted.
    Wall,
    /// Slabs and `.FLOORING.` coverings.
    Floor,
    /// `.CEILING.` coverings, and flat horizontal coverings of no type (decided with the
    /// shape: [`IfcClass::Obstacle`] here, see `covering_kind`).
    Ceiling,
    /// Grids, annotations, spaces, zones, voids and openings, ports, structural items,
    /// the site, building and storeys: not counted.
    NotShape,
    /// Anything else.
    Obstacle,
}

/// The class of an IFC entity name (base kind) and its predefined type (`.CEILING.`, ...).
/// An `IFCCOVERING` of no type is an obstacle here; [`import_ifc_solids`] makes it a
/// ceiling when it is a flat horizontal plate.
pub fn ifc_class(kind: &str, predefined: &str) -> IfcClass {
    let t = predefined.trim().trim_matches('.');
    match kind {
        "IFCWALL" | "IFCDOOR" | "IFCWINDOW" | "IFCCURTAINWALL" => IfcClass::Wall,
        "IFCSLAB" => IfcClass::Floor,
        "IFCCOVERING" => match t {
            "CEILING" => IfcClass::Ceiling,
            "FLOORING" => IfcClass::Floor,
            "CLADDING" | "INSULATION" | "SKIRTINGBOARD" | "MOLDING" => IfcClass::Wall,
            _ => IfcClass::Obstacle,
        },
        "IFCSPACE" | "IFCSITE" | "IFCBUILDING" | "IFCBUILDINGSTOREY" | "IFCGRID" | "IFCANNOTATION" | "IFCVIRTUALELEMENT" | "IFCSPATIALZONE" | "IFCEXTERNALSPATIALELEMENT" | "IFCVOIDINGFEATURE" | "IFCOPENINGELEMENT" | "IFCDISTRIBUTIONPORT" => IfcClass::NotShape,
        k if k.starts_with("IFCSTRUCTURAL") => IfcClass::NotShape,
        _ => IfcClass::Obstacle,
    }
}

/// The kind an IFC entity counts as (brief-13): the `STANDARDCASE` and
/// `ELEMENTEDCASE` forms of walls, doors, windows and openings are their base kind,
/// a curtain wall is a wall.
fn ifc_base_kind(name: &str) -> &str {
    match name {
        "IFCCURTAINWALL" => "IFCWALL",
        // IFC4 names the standard opening without "ELEMENT"
        "IFCOPENINGSTANDARDCASE" => "IFCOPENINGELEMENT",
        n => n.strip_suffix("STANDARDCASE").or_else(|| n.strip_suffix("ELEMENTEDCASE")).filter(|b| matches!(*b, "IFCWALL" | "IFCDOOR" | "IFCWINDOW" | "IFCOPENINGELEMENT" | "IFCSLAB" | "IFCBEAM" | "IFCCOLUMN" | "IFCMEMBER" | "IFCPLATE")).unwrap_or(n),
    }
}

/// A placement as a matrix: columns x, y, z axes and the origin (mm).
#[derive(Clone, Copy, Debug, PartialEq)]
struct Mat {
    ax: [[f64; 3]; 3],
    o: [f64; 3],
}

impl Mat {
    const ID: Mat = Mat { ax: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]], o: [0.0; 3] };
    fn dir(&self, v: [f64; 3]) -> [f64; 3] {
        std::array::from_fn(|k| self.ax[0][k] * v[0] + self.ax[1][k] * v[1] + self.ax[2][k] * v[2])
    }
    fn point(&self, v: [f64; 3]) -> [f64; 3] {
        let d = self.dir(v);
        std::array::from_fn(|k| self.o[k] + d[k])
    }
    fn then(&self, local: &Mat) -> Mat {
        Mat { ax: [self.dir(local.ax[0]), self.dir(local.ax[1]), self.dir(local.ax[2])], o: self.point(local.o) }
    }
}

/// Numbers of a referenced `IFCCARTESIANPOINT` or `IFCDIRECTION`.
fn ref_coords(entities: &HashMap<u32, StepEntity>, arg: Option<&&str>) -> Option<Vec<f64>> {
    let e = entities.get(&parse_ref(arg?)?)?;
    Some(parse_tuple_f64(split_step_args(&e.args).first().copied().unwrap_or("")))
}

/// fix-5a2 F1: the axes of IFC4.exp, written once and used by every placement
/// (`IfcBuildAxes`, `IfcBuild2Axes`), every transformation operator (`IfcBaseAxis`) and
/// every profile position. `Err`: a zero-length or parallel axis, said in Korean; the
/// shape is then counted as unread with that reason.
fn ifc_unit(v: [f64; 3]) -> Result<[f64; 3], &'static str> {
    let l = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    if l < 1e-12 || !l.is_finite() {
        return Err("길이 0인 축");
    }
    Ok(v.map(|c| c / l))
}

fn ifc_dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

/// `IfcFirstProjAxis(ZAxis, Arg)`: without Arg, (1,0,0), or (0,1,0) when Z is (1,0,0);
/// Arg parallel to Z has no answer. The result is made square to Z.
fn ifc_first_proj_axis(z: [f64; 3], arg: Option<[f64; 3]>) -> Result<[f64; 3], &'static str> {
    let v = match arg {
        None if (z[0] - 1.0).abs() < 1e-12 && z[1].abs() < 1e-12 && z[2].abs() < 1e-12 => [0.0, 1.0, 0.0],
        None => [1.0, 0.0, 0.0],
        Some(a) => {
            let a = ifc_unit(a)?;
            if ifc_unit(cross3(a, z)).is_err() {
                return Err("x축이 z축과 평행");
            }
            a
        }
    };
    let d = ifc_dot(v, z);
    ifc_unit([0, 1, 2].map(|k| v[k] - d * z[k])).map_err(|_| "기본 x축이 z축과 평행")
}

/// `IfcSecondProjAxis(ZAxis, XAxis, Arg)`: Arg (or (0,1,0)) with its Z and X parts taken
/// away, so an Axis2 against the right-hand y gives a mirror. Where the default (0,1,0)
/// lies in the Z, X plane the function has no answer; then y = Z x X (the reviewer's
/// expected values, right-handed).
fn ifc_second_proj_axis(z: [f64; 3], x: [f64; 3], arg: Option<[f64; 3]>) -> Result<[f64; 3], &'static str> {
    let v = match arg {
        Some(a) => ifc_unit(a)?,
        None => [0.0, 1.0, 0.0],
    };
    let (dz, dx) = (ifc_dot(v, z), ifc_dot(v, x));
    match ifc_unit([0, 1, 2].map(|k| v[k] - dz * z[k] - dx * x[k])) {
        Ok(y) => Ok(y),
        Err(_) if arg.is_none() => ifc_unit(cross3(z, x)),
        Err(_) => Err("y축이 z축, x축과 평행"),
    }
}

/// `IfcOrthogonalComplement` of a 2D direction.
fn ifc_complement(d: [f64; 3]) -> [f64; 3] {
    [-d[1], d[0], 0.0]
}

/// `IfcBaseAxis(Dim, Axis1, Axis2, Axis3)` for a transformation operator: [x, y, z]
/// (z = (0,0,1) in 2D).
fn ifc_base_axis(three: bool, a1: Option<[f64; 3]>, a2: Option<[f64; 3]>, a3: Option<[f64; 3]>) -> Result<[[f64; 3]; 3], &'static str> {
    const Z: [f64; 3] = [0.0, 0.0, 1.0];
    if three {
        let d1 = a3.map_or(Ok(Z), ifc_unit)?;
        let d2 = ifc_first_proj_axis(d1, a1)?;
        return Ok([d2, ifc_second_proj_axis(d1, d2, a2)?, d1]);
    }
    let flat = |v: [f64; 3]| [v[0], v[1], 0.0];
    let (a1, a2) = (a1.map(flat), a2.map(flat));
    let u = match (a1, a2) {
        (Some(a1), a2) => {
            let d1 = ifc_unit(a1)?;
            let mut u2 = ifc_complement(d1);
            if let Some(a2) = a2 {
                if ifc_dot(ifc_unit(a2)?, u2) < 0.0 {
                    u2 = u2.map(|c| -c);
                }
            }
            [d1, u2]
        }
        (None, Some(a2)) => {
            let d1 = ifc_unit(a2)?;
            [ifc_complement(d1).map(|c| -c), d1]
        }
        (None, None) => [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
    };
    Ok([u[0], u[1], Z])
}

/// `IfcBuildAxes(Axis, RefDirection)` of `IFCAXIS2PLACEMENT3D`: y = Z x X.
fn ifc_build_axes(axis: Option<[f64; 3]>, ref_dir: Option<[f64; 3]>) -> Result<[[f64; 3]; 3], &'static str> {
    let d1 = axis.map_or(Ok([0.0, 0.0, 1.0]), ifc_unit)?;
    let d2 = ifc_first_proj_axis(d1, ref_dir)?;
    Ok([d2, ifc_unit(cross3(d1, d2))?, d1])
}

/// `IfcBuild2Axes(RefDirection)` of `IFCAXIS2PLACEMENT2D`.
fn ifc_build_2axes(ref_dir: Option<[f64; 3]>) -> Result<[[f64; 3]; 3], &'static str> {
    let d = ref_dir.map_or(Ok([1.0, 0.0, 0.0]), |v| ifc_unit([v[0], v[1], 0.0]))?;
    Ok([d, ifc_complement(d), [0.0, 0.0, 1.0]])
}

/// An optional `IFCDIRECTION` argument: `$` is `None`.
fn opt_direction(entities: &HashMap<u32, StepEntity>, arg: Option<&&str>) -> Result<Option<[f64; 3]>, &'static str> {
    match arg.map(|s| s.trim()) {
        None | Some("$") => Ok(None),
        Some(_) => {
            let c = ref_coords(entities, arg).ok_or("방향 없음")?;
            Ok(Some([0, 1, 2].map(|i| c.get(i).copied().unwrap_or(0.0))))
        }
    }
}

/// `IFCAXIS2PLACEMENT3D` or `IFCAXIS2PLACEMENT2D` (location scaled to mm), axes by
/// IFC4.exp. `Err`: not a placement, or a zero-length or parallel axis (with why).
fn axis_mat(entities: &HashMap<u32, StepEntity>, id: u32, scale: f64) -> Result<Mat, String> {
    let e = entities.get(&id).ok_or_else(|| format!("없는 번호 #{id}"))?;
    let name = e.name.as_ref();
    let a = split_step_args(&e.args);
    let three = match name {
        "IFCAXIS2PLACEMENT3D" => true,
        "IFCAXIS2PLACEMENT2D" => false,
        other => return Err(crate::p21::clip(other)),
    };
    let p = ref_coords(entities, a.first()).unwrap_or_default();
    let o = [0, 1, 2].map(|k| p.get(k).copied().unwrap_or(0.0) * scale);
    let why = |w: &str| format!("{name}({w})");
    let ax = if three {
        ifc_build_axes(opt_direction(entities, a.get(1)).map_err(why)?, opt_direction(entities, a.get(2)).map_err(why)?)
    } else {
        ifc_build_2axes(opt_direction(entities, a.get(1)).map_err(why)?)
    }
    .map_err(why)?;
    Ok(Mat { ax, o })
}

/// An `IFCLOCALPLACEMENT` chain as one matrix.
fn placement_mat(entities: &HashMap<u32, StepEntity>, id: u32, scale: f64, depth: u32) -> Result<Mat, String> {
    let e = entities.get(&id).ok_or_else(|| format!("없는 번호 #{id}"))?;
    if e.name != "IFCLOCALPLACEMENT" {
        return Err(crate::p21::clip(&e.name));
    }
    if depth > 32 {
        return Err("IFCLOCALPLACEMENT(배치 사슬이 32단보다 깊음)".into());
    }
    let a = split_step_args(&e.args);
    let rel = a.get(1).and_then(|s| parse_ref(s)).ok_or("IFCLOCALPLACEMENT(위치 없음)")?;
    let local = axis_mat(entities, rel, scale)?;
    match a.first().and_then(|s| parse_ref(s)) {
        Some(parent) => Ok(placement_mat(entities, parent, scale, depth + 1)?.then(&local)),
        None => Ok(local),
    }
}

fn ifc_length_unit_mm(entities: &HashMap<u32, StepEntity>) -> Result<f64, String> {
    InputUnits::from_file(entities)?.factor(entities, Dimension::Length, "$", "길이")
}

/// How deep mapped items, booleans and composite curves may nest inside one another.
/// A design limit against broken or looping files, not an IFC rule.
const MAX_NEST: usize = 8;

/// Points of a representation item in the element's coordinates; their box holds the
/// item (stage 5 O5). Curved parts give the square around their circle, a swept disk the
/// cube around each point of its path. `Err`: the kind of the item or part that could not
/// be read, with why when it is not just an unknown kind.
fn item_points(entities: &HashMap<u32, StepEntity>, id: u32, scale: f64) -> Result<Vec<[f64; 3]>, String> {
    item_points_counted(entities, id, scale, &mut 0)
}

/// [`item_points`], adding to `origins` the mapped items inside whose mapping origin is
/// not the default (fix-5a2 F2).
fn item_points_counted(entities: &HashMap<u32, StepEntity>, id: u32, scale: f64, origins: &mut usize) -> Result<Vec<[f64; 3]>, String> {
    let mut out = Vec::new();
    let mut stack = Vec::new();
    walk_item(entities, id, scale, &Mat::ID, &mut stack, &mut out, origins)?;
    if out.is_empty() {
        let name = entities.get(&id).map_or("?", |e| e.name.as_ref());
        return Err(format!("{name}(점 없음)"));
    }
    Ok(out)
}

fn entity<'a, 'b>(entities: &'a HashMap<u32, StepEntity<'b>>, arg: Option<&&str>) -> Result<(u32, &'a StepEntity<'b>), String> {
    let s = arg.copied().unwrap_or("$");
    let id = parse_ref(s).ok_or_else(|| format!("참조 없음({s})"))?;
    entities.get(&id).map(|e| (id, e)).ok_or_else(|| format!("없는 번호 #{id}"))
}

/// Enter `id` once more: a loop or too deep a nest is an error.
fn enter(entities: &HashMap<u32, StepEntity>, id: u32, stack: &mut Vec<u32>) -> Result<(), String> {
    let name = entities.get(&id).map_or("?", |e| e.name.as_ref());
    if stack.contains(&id) {
        return Err(format!("{name}(자기 자신을 다시 참조)"));
    }
    if stack.len() >= MAX_NEST {
        return Err(format!("{name}({MAX_NEST}단 넘게 겹침)"));
    }
    stack.push(id);
    Ok(())
}

fn point_of(entities: &HashMap<u32, StepEntity>, arg: Option<&&str>, scale: f64) -> Result<[f64; 3], String> {
    let (_, e) = entity(entities, arg)?;
    if e.name != "IFCCARTESIANPOINT" {
        return Err(e.name.to_string());
    }
    let c = parse_tuple_f64(split_step_args(&e.args).first().copied().unwrap_or(""));
    if c.len() < 2 {
        return Err("IFCCARTESIANPOINT(좌표 없음)".into());
    }
    Ok([c[0] * scale, c[1] * scale, c.get(2).copied().unwrap_or(0.0) * scale])
}

/// `((x,y[,z]),(...))` of an `IFCCARTESIANPOINTLIST2D` / `3D`.
fn coord_list(entities: &HashMap<u32, StepEntity>, arg: Option<&&str>, scale: f64) -> Result<Vec<[f64; 3]>, String> {
    let (_, e) = entity(entities, arg)?;
    if !matches!(e.name.as_ref(), "IFCCARTESIANPOINTLIST2D" | "IFCCARTESIANPOINTLIST3D") {
        return Err(e.name.to_string());
    }
    let s = split_step_args(&e.args).first().copied().unwrap_or("").trim();
    let inner = s.strip_prefix('(').and_then(|x| x.strip_suffix(')')).unwrap_or("");
    let mut out = Vec::new();
    for t in split_step_args(inner) {
        let c = parse_tuple_f64(t);
        if c.len() < 2 {
            return Err(format!("{}(좌표 없음)", e.name));
        }
        out.push([c[0] * scale, c[1] * scale, c.get(2).copied().unwrap_or(0.0) * scale]);
    }
    Ok(out)
}

/// The square, in the plane of three points, around the circle through them.
fn arc_square(p: [f64; 3], q: [f64; 3], r: [f64; 3], out: &mut Vec<[f64; 3]>) {
    let a = [q[0] - p[0], q[1] - p[1], q[2] - p[2]];
    let b = [r[0] - p[0], r[1] - p[1], r[2] - p[2]];
    let n = cross3(a, b);
    let dot = |u: [f64; 3], v: [f64; 3]| u[0] * v[0] + u[1] * v[1] + u[2] * v[2];
    let nn = dot(n, n);
    let (aa, bb) = (dot(a, a), dot(b, b));
    if nn <= 1e-12 * aa.max(bb).max(1e-300) {
        return;
    }
    let w = cross3([0, 1, 2].map(|k| aa * b[k] - bb * a[k]), n);
    let c = [0, 1, 2].map(|k| p[k] + w[k] / (2.0 * nn));
    let rad = dot([0, 1, 2].map(|k| p[k] - c[k]), [0, 1, 2].map(|k| p[k] - c[k])).sqrt();
    let e1 = a.map(|v| v / aa.sqrt());
    let nl = nn.sqrt();
    let e2 = cross3(n.map(|v| v / nl), e1);
    for (s, t) in [(-1.0, -1.0), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0)] {
        out.push([0, 1, 2].map(|k| c[k] + rad * (s * e1[k] + t * e2[k])));
    }
}

/// Points of a curve in its own coordinates (2D curves at z 0).
fn curve_points(entities: &HashMap<u32, StepEntity>, id: u32, scale: f64, stack: &mut Vec<u32>, out: &mut Vec<[f64; 3]>) -> Result<(), String> {
    let e = entities.get(&id).ok_or_else(|| format!("없는 번호 #{id}"))?;
    let a = split_step_args(&e.args);
    match e.name.as_ref() {
        "IFCPOLYLINE" => {
            for r in parse_ref_list(a.first().copied().unwrap_or("")) {
                out.push(point_of(entities, Some(&format!("#{r}").as_str()), scale)?);
            }
        }
        "IFCINDEXEDPOLYCURVE" => {
            let pts = coord_list(entities, a.first(), scale)?;
            out.extend(pts.iter().copied());
            // an arc may bulge past its points: the square around its whole circle
            let segs = a.get(1).copied().unwrap_or("$");
            for part in segs.split("IFCARCINDEX(").skip(1) {
                let ix = parse_tuple_f64(part.split(')').next().unwrap_or(""));
                let at = |k: usize| ix.get(k).and_then(|&i| pts.get((i as usize).wrapping_sub(1))).copied();
                match (at(0), at(1), at(2)) {
                    (Some(p), Some(q), Some(r)) => arc_square(p, q, r, out),
                    _ => return Err("IFCINDEXEDPOLYCURVE(호의 번호가 점 목록 밖)".into()),
                }
            }
        }
        "IFCCIRCLE" | "IFCELLIPSE" => {
            let (pid, _) = entity(entities, a.first())?;
            let m = axis_mat(entities, pid, scale)?;
            let r1 = a.get(1).and_then(|s| parse_f64(s)).ok_or_else(|| format!("{}(반지름 없음)", e.name))? * scale;
            let r2 = if e.name == "IFCELLIPSE" { a.get(2).and_then(|s| parse_f64(s)).ok_or_else(|| format!("{}(반지름 없음)", e.name))? * scale } else { r1 };
            for (s, t) in [(-1.0, -1.0), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0)] {
                out.push(m.point([s * r1, t * r2, 0.0]));
            }
        }
        // the whole curve it is cut from holds the cut piece
        "IFCTRIMMEDCURVE" => {
            let (b, be) = entity(entities, a.first())?;
            if be.name == "IFCLINE" {
                return Err("IFCTRIMMEDCURVE(직선)".into());
            }
            enter(entities, id, stack)?;
            let r = curve_points(entities, b, scale, stack, out);
            stack.pop();
            r?;
        }
        "IFCCOMPOSITECURVE" => {
            enter(entities, id, stack)?;
            for seg in parse_ref_list(a.first().copied().unwrap_or("")) {
                let Some(se) = entities.get(&seg) else {
                    stack.pop();
                    return Err(format!("없는 번호 #{seg}"));
                };
                let sa = split_step_args(&se.args);
                let r = entity(entities, sa.get(2)).and_then(|(c, _)| curve_points(entities, c, scale, stack, out));
                if let Err(x) = r {
                    stack.pop();
                    return Err(x);
                }
            }
            stack.pop();
        }
        other => return Err(other.to_string()),
    }
    Ok(())
}

/// Points of a profile in its own plane (z 0), its `Position` applied.
fn profile_points(entities: &HashMap<u32, StepEntity>, id: u32, scale: f64, stack: &mut Vec<u32>, out: &mut Vec<[f64; 3]>) -> Result<(), String> {
    let e = entities.get(&id).ok_or_else(|| format!("없는 번호 #{id}"))?;
    let a = split_step_args(&e.args);
    let name = e.name.as_ref();
    let num = |k: usize| a.get(k).and_then(|s| parse_f64(s)).map(|v| v * scale);
    let need = |k: usize| num(k).filter(|v| *v > 0.0).ok_or_else(|| format!("{name}(치수 없음)"));
    // the half sizes of the box around a parameterized profile, centred on its Position
    let half = match name {
        "IFCRECTANGLEPROFILEDEF" | "IFCRECTANGLEHOLLOWPROFILEDEF" | "IFCROUNDEDRECTANGLEPROFILEDEF" => Some((need(3)? * 0.5, need(4)? * 0.5)),
        // semi-axes are half sizes already
        "IFCELLIPSEPROFILEDEF" => Some((need(3)?, need(4)?)),
        "IFCCIRCLEPROFILEDEF" | "IFCCIRCLEHOLLOWPROFILEDEF" => Some((need(3)?, need(3)?)),
        "IFCISHAPEPROFILEDEF" => Some((need(3)? * 0.5, need(4)? * 0.5)),
        "IFCASYMMETRICISHAPEPROFILEDEF" => Some((need(3)?.max(num(8).unwrap_or(0.0)) * 0.5, need(4)? * 0.5)),
        "IFCLSHAPEPROFILEDEF" => Some((num(4).filter(|v| *v > 0.0).unwrap_or(need(3)?) * 0.5, need(3)? * 0.5)),
        "IFCUSHAPEPROFILEDEF" | "IFCTSHAPEPROFILEDEF" | "IFCCSHAPEPROFILEDEF" => Some((need(4)? * 0.5, need(3)? * 0.5)),
        // both flanges reach out from the web: twice the flange width holds it
        "IFCZSHAPEPROFILEDEF" => Some((need(4)?, need(3)? * 0.5)),
        _ => None,
    };
    if let Some((hx, hy)) = half {
        let ppos = match a.get(2).map(|s| s.trim()) {
            None | Some("$") => Mat::ID,
            Some(s) => axis_mat(entities, parse_ref(s).ok_or_else(|| format!("{name}(위치 없음)"))?, scale)?,
        };
        for (sx, sy) in [(-1.0, -1.0), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0)] {
            out.push(ppos.point([sx * hx, sy * hy, 0.0]));
        }
        return Ok(());
    }
    match name {
        "IFCARBITRARYCLOSEDPROFILEDEF" | "IFCARBITRARYPROFILEDEFWITHVOIDS" => {
            let (c, _) = entity(entities, a.get(2))?;
            curve_points(entities, c, scale, stack, out)
        }
        "IFCCOMPOSITEPROFILEDEF" => {
            enter(entities, id, stack)?;
            let mut r = Ok(());
            for p in parse_ref_list(a.get(2).copied().unwrap_or("")) {
                r = profile_points(entities, p, scale, stack, out);
                if r.is_err() {
                    break;
                }
            }
            stack.pop();
            r
        }
        "IFCDERIVEDPROFILEDEF" => {
            let (p, _) = entity(entities, a.get(2))?;
            let (o, _) = entity(entities, a.get(3))?;
            let m = operator_mat(entities, o, scale)?;
            enter(entities, id, stack)?;
            let mut own = Vec::new();
            let r = profile_points(entities, p, scale, stack, &mut own);
            stack.pop();
            r?;
            out.extend(own.into_iter().map(|q| m.point(q)));
            Ok(())
        }
        other => Err(other.to_string()),
    }
}

/// An `IFCCARTESIANTRANSFORMATIONOPERATOR2D` / `3D` (uniform or not) as a matrix, its
/// scale on the axes.
fn operator_mat(entities: &HashMap<u32, StepEntity>, id: u32, scale: f64) -> Result<Mat, String> {
    let e = entities.get(&id).ok_or_else(|| format!("없는 번호 #{id}"))?;
    let name = e.name.as_ref();
    let three = match name {
        "IFCCARTESIANTRANSFORMATIONOPERATOR3D" | "IFCCARTESIANTRANSFORMATIONOPERATOR3DNONUNIFORM" => true,
        "IFCCARTESIANTRANSFORMATIONOPERATOR2D" | "IFCCARTESIANTRANSFORMATIONOPERATOR2DNONUNIFORM" => false,
        other => return Err(other.to_string()),
    };
    let a = split_step_args(&e.args);
    let why = |w: &str| format!("{name}({w})");
    let opt_dir = |k: usize| opt_direction(entities, a.get(k)).map_err(why);
    let o = point_of(entities, a.get(2), scale).map_err(|_| format!("{name}(원점 없음)"))?;
    let s = a.get(3).and_then(|v| parse_f64(v)).unwrap_or(1.0);
    // IFC4.exp IfcBaseAxis (Axis1, Axis2, Axis3 = arguments 0, 1, 4)
    let [x, y, z] = ifc_base_axis(three, opt_dir(0)?, opt_dir(1)?, if three { opt_dir(4)? } else { None }).map_err(why)?;
    let (sy, sz) = match name {
        "IFCCARTESIANTRANSFORMATIONOPERATOR3DNONUNIFORM" => (a.get(5).and_then(|v| parse_f64(v)).unwrap_or(s), a.get(6).and_then(|v| parse_f64(v)).unwrap_or(s)),
        "IFCCARTESIANTRANSFORMATIONOPERATOR2DNONUNIFORM" => (a.get(4).and_then(|v| parse_f64(v)).unwrap_or(s), s),
        _ => (s, s),
    };
    if !(s > 0.0 && sy > 0.0 && sz > 0.0) {
        return Err(format!("{name}(배율이 0 이하)"));
    }
    Ok(Mat { ax: [x.map(|c| c * s), y.map(|c| c * sy), z.map(|c| c * sz)], o })
}

fn face_points(entities: &HashMap<u32, StepEntity>, face: u32, scale: f64, out: &mut Vec<[f64; 3]>) -> Result<(), String> {
    let f = entities.get(&face).ok_or_else(|| format!("없는 번호 #{face}"))?;
    if !matches!(f.name.as_ref(), "IFCFACE" | "IFCFACESURFACE") {
        return Err(f.name.to_string());
    }
    for b in parse_ref_list(split_step_args(&f.args).first().copied().unwrap_or("")) {
        let be = entities.get(&b).ok_or_else(|| format!("없는 번호 #{b}"))?;
        let (_, lp) = entity(entities, split_step_args(&be.args).first())?;
        if lp.name != "IFCPOLYLOOP" {
            return Err(lp.name.to_string());
        }
        for r in parse_ref_list(split_step_args(&lp.args).first().copied().unwrap_or("")) {
            out.push(point_of(entities, Some(&format!("#{r}").as_str()), scale)?);
        }
    }
    Ok(())
}

fn shell_points(entities: &HashMap<u32, StepEntity>, shell: u32, scale: f64, out: &mut Vec<[f64; 3]>) -> Result<(), String> {
    let s = entities.get(&shell).ok_or_else(|| format!("없는 번호 #{shell}"))?;
    if !matches!(s.name.as_ref(), "IFCCLOSEDSHELL" | "IFCOPENSHELL" | "IFCCONNECTEDFACESET") {
        return Err(s.name.to_string());
    }
    for f in parse_ref_list(split_step_args(&s.args).first().copied().unwrap_or("")) {
        face_points(entities, f, scale, out)?;
    }
    Ok(())
}

fn walk_item(entities: &HashMap<u32, StepEntity>, id: u32, scale: f64, m: &Mat, stack: &mut Vec<u32>, out: &mut Vec<[f64; 3]>, origins: &mut usize) -> Result<(), String> {
    let e = entities.get(&id).ok_or_else(|| format!("없는 번호 #{id}"))?;
    let a = split_step_args(&e.args);
    let name = e.name.as_ref();
    let mut own: Vec<[f64; 3]> = Vec::new();
    match name {
        "IFCEXTRUDEDAREASOLID" | "IFCEXTRUDEDAREASOLIDTAPERED" => {
            let (prof, _) = entity(entities, a.first())?;
            let mut base = Vec::new();
            profile_points(entities, prof, scale, stack, &mut base)?;
            let mut end = Vec::new();
            if name == "IFCEXTRUDEDAREASOLIDTAPERED" {
                let (p2_, _) = entity(entities, a.get(4))?;
                profile_points(entities, p2_, scale, stack, &mut end)?;
            }
            let pos = match a.get(1).map(|s| s.trim()) {
                None | Some("$") => Mat::ID,
                Some(s) => axis_mat(entities, parse_ref(s).ok_or_else(|| format!("{name}(위치 없음)"))?, scale)?,
            };
            let d = ref_coords(entities, a.get(2)).ok_or_else(|| format!("{name}(방향 없음)"))?;
            let d = [0, 1, 2].map(|k| d.get(k).copied().unwrap_or(0.0));
            let l = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
            let depth = a.get(3).and_then(|s| parse_f64(s)).map(|v| v * scale).unwrap_or(f64::NAN);
            if l < 1e-9 || d[2].abs() < 1e-9 || !(depth > 0.0) {
                return Err(format!("{name}(밀어낸 방향이나 길이가 없음)"));
            }
            let step = d.map(|c| c / l * depth);
            // the old reader's corner order (base, top) is kept
            for p in &base {
                own.push(pos.point(*p));
                own.push(pos.point([p[0] + step[0], p[1] + step[1], p[2] + step[2]]));
            }
            for p in &end {
                own.push(pos.point([p[0] + step[0], p[1] + step[1], p[2] + step[2]]));
            }
        }
        "IFCBOUNDINGBOX" => {
            let c = ref_coords(entities, a.first()).ok_or_else(|| format!("{name}(모서리 없음)"))?;
            let c = [0, 1, 2].map(|k| c.get(k).copied().unwrap_or(0.0) * scale);
            let s = [1, 2, 3].map(|k| a.get(k).and_then(|v| parse_f64(v)).map(|v| v * scale));
            let [Some(sx), Some(sy), Some(sz)] = s else { return Err(format!("{name}(치수 없음)")) };
            for i in 0..8 {
                own.push([c[0] + sx * (i & 1) as f64, c[1] + sy * ((i >> 1) & 1) as f64, c[2] + sz * ((i >> 2) & 1) as f64]);
            }
        }
        "IFCBLOCK" => {
            let (pid, _) = entity(entities, a.first())?;
            let pos = axis_mat(entities, pid, scale)?;
            let s = [1, 2, 3].map(|k| a.get(k).and_then(|v| parse_f64(v)).map(|v| v * scale));
            let [Some(sx), Some(sy), Some(sz)] = s else { return Err(format!("{name}(치수 없음)")) };
            for i in 0..8 {
                own.push(pos.point([sx * (i & 1) as f64, sy * ((i >> 1) & 1) as f64, sz * ((i >> 2) & 1) as f64]));
            }
        }
        "IFCFACETEDBREP" | "IFCFACETEDBREPWITHVOIDS" => {
            let (s, _) = entity(entities, a.first())?;
            shell_points(entities, s, scale, &mut own)?;
        }
        "IFCSHELLBASEDSURFACEMODEL" | "IFCFACEBASEDSURFACEMODEL" => {
            for s in parse_ref_list(a.first().copied().unwrap_or("")) {
                shell_points(entities, s, scale, &mut own)?;
            }
        }
        "IFCTRIANGULATEDFACESET" | "IFCPOLYGONALFACESET" | "IFCTRIANGULATEDIRREGULARNETWORK" => own = coord_list(entities, a.first(), scale)?,
        "IFCSWEPTDISKSOLID" | "IFCSWEPTDISKSOLIDPOLYGONAL" => {
            let (c, _) = entity(entities, a.first())?;
            let r = a.get(1).and_then(|s| parse_f64(s)).filter(|v| *v > 0.0).ok_or_else(|| format!("{name}(반지름 없음)"))? * scale;
            let mut path = Vec::new();
            curve_points(entities, c, scale, stack, &mut path)?;
            for p in path {
                for i in 0..8 {
                    own.push([0, 1, 2].map(|k| p[k] + if (i >> k) & 1 == 1 { r } else { -r }));
                }
            }
        }
        "IFCMAPPEDITEM" => {
            let (_, src) = entity(entities, a.first())?;
            if src.name != "IFCREPRESENTATIONMAP" {
                return Err(format!("{name}({})", src.name));
            }
            let sa = split_step_args(&src.args);
            let (oid, _) = entity(entities, sa.first())?;
            let origin = axis_mat(entities, oid, scale)?;
            let (tid, _) = entity(entities, a.get(1))?;
            let target = operator_mat(entities, tid, scale)?;
            let (_, rep) = entity(entities, sa.get(1))?;
            let items = parse_ref_list(split_step_args(&rep.args).get(3).copied().unwrap_or(""));
            enter(entities, id, stack)?;
            // fix-5a2 F2 (the coordinator's decision, in place of rule 5's "unread"): the
            // map's coordinates are placed by the target after the origin, target x origin.
            // The same order as the IFC4 documentation of IfcMappedItem (MappingOrigin,
            // MappingTarget), IfcOpenShell v0.8.0 mapping/IfcMappedItem.cpp and web-ifc
            // IfcGeometryProcessor.cpp. A non-default origin is counted so the run record
            // asks for the place to be checked.
            let default_origin = origin.o.iter().all(|c| c.abs() < 1e-9) && (0..3).all(|i| (0..3).all(|k| (origin.ax[i][k] - Mat::ID.ax[i][k]).abs() < 1e-9));
            if !default_origin {
                *origins += 1;
            }
            let mm = m.then(&target).then(&origin);
            let mut r = Ok(());
            for it in items {
                r = walk_item(entities, it, scale, &mm, stack, out, origins);
                if r.is_err() {
                    break;
                }
            }
            stack.pop();
            return r;
        }
        "IFCBOOLEANRESULT" | "IFCBOOLEANCLIPPINGRESULT" => {
            let op = a.first().map(|s| s.trim().trim_matches('.')).unwrap_or("");
            let (first, _) = entity(entities, a.get(1))?;
            enter(entities, id, stack)?;
            // a difference or an intersection lies inside the first operand
            let mut r = walk_item(entities, first, scale, m, stack, out, origins);
            if r.is_ok() && op == "UNION" {
                r = entity(entities, a.get(2)).and_then(|(second, _)| walk_item(entities, second, scale, m, stack, out, origins));
            }
            stack.pop();
            return r;
        }
        "IFCCSGSOLID" => {
            let (root, _) = entity(entities, a.first())?;
            enter(entities, id, stack)?;
            let r = walk_item(entities, root, scale, m, stack, out, origins);
            stack.pop();
            return r;
        }
        other => return Err(other.to_string()),
    }
    out.extend(own.into_iter().map(|p| m.point(p)));
    Ok(())
}

/// The least width across of points seen from above: across one edge of their hull.
fn least_width_xy(pts: &[[f64; 3]]) -> f64 {
    let mut p: Vec<(f64, f64)> = pts.iter().map(|q| (q[0], q[1])).collect();
    p.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1)));
    p.dedup_by(|a, b| (a.0 - b.0).abs() < 1e-9 && (a.1 - b.1).abs() < 1e-9);
    if p.len() < 3 {
        return if p.len() == 2 { 0.0 } else { f64::INFINITY };
    }
    let turn = |o: (f64, f64), a: (f64, f64), b: (f64, f64)| (a.0 - o.0) * (b.1 - o.1) - (a.1 - o.1) * (b.0 - o.0);
    let mut hull: Vec<(f64, f64)> = Vec::new();
    for pass in 0..2 {
        let start = hull.len();
        let it: Box<dyn Iterator<Item = &(f64, f64)>> = if pass == 0 { Box::new(p.iter()) } else { Box::new(p.iter().rev()) };
        for &q in it {
            while hull.len() >= start + 2 && turn(hull[hull.len() - 2], hull[hull.len() - 1], q) <= 0.0 {
                hull.pop();
            }
            hull.push(q);
        }
        hull.pop();
    }
    let mut best = f64::INFINITY;
    for i in 0..hull.len() {
        let (a, b) = (hull[i], hull[(i + 1) % hull.len()]);
        let (dx, dy) = (b.0 - a.0, b.1 - a.1);
        let len = dx.hypot(dy);
        if len < 1e-9 {
            continue;
        }
        let far = hull.iter().map(|q| ((q.1 - a.1) * dx - (q.0 - a.0) * dy).abs() / len).fold(0.0, f64::max);
        best = best.min(far);
    }
    if hull.len() < 3 { 0.0 } else { best }
}

/// Boxes of the placed elements of an IFC file (stage 2 fix 1.3, stage 5 O5): every body
/// item of an element, through the element placement and the item's own placements, as the
/// axis-aligned box around its points; one box per item. A member set at a slant gets a box
/// bigger than itself. Lengths in
/// the file's unit (`IFCUNITASSIGNMENT`, feet and inches too; an unknown unit is an
/// error). Unlike [`import_ifc`], nothing is made up: an element with any shape this
/// reader does not read is counted in `unreadable`, the shape by kind in `unread` (its
/// other items still give boxes).
pub fn import_ifc_solids(ifc_text: &str) -> Result<IfcSolids, String> {
    let (entities, dups) = parse_step_entities_dups(ifc_text)?;
    if entities.is_empty() {
        return Err("IFC DATA 부분이 비어 있음".to_string());
    }
    let scale = ifc_length_unit_mm(&entities)?;
    let mut out = IfcSolids::default();
    if !dups.is_empty() {
        out.unread.insert("같은 번호로 두 번 쓰인 문장(뒤의 것을 씀)".into(), dups.len());
    }
    let mut ids: Vec<&u32> = entities.keys().collect();
    ids.sort();
    // Resolve type assignments and assemblies before looking at shapes. Products
    // and relations need not be in dependency order in STEP.
    let mut types = std::collections::BTreeMap::new();
    let mut children = std::collections::BTreeMap::<u32, Vec<u32>>::new();
    for id in &ids {
        let e = &entities[*id];
        match e.name.as_ref() {
            "IFCRELDEFINESBYTYPE" => {
                let a = split_step_args(&e.args);
                let Some(ty) = a.get(5).and_then(|x| parse_ref(x)).and_then(|k| entities.get(&k)).filter(|ty| ty.name == "IFCCOVERINGTYPE") else { continue };
                let args = split_step_args(&ty.args);
                if let Some(v) = args.last() {
                    for child in parse_ref_list(a.get(4).copied().unwrap_or("")) {
                        types.insert(child, *v);
                    }
                }
            }
            "IFCRELAGGREGATES" => {
                let a = split_step_args(&e.args);
                if let Some(parent) = a.get(4).and_then(|x| parse_ref(x)) {
                    children.entry(parent).or_default().extend(parse_ref_list(a.get(5).copied().unwrap_or("")));
                }
            }
            _ => {}
        }
    }
    let missing = |v: &str| matches!(v.trim().trim_matches('.'), "$" | "" | "NOTDEFINED");
    let mut classes = std::collections::BTreeMap::new();
    let mut untyped = std::collections::BTreeSet::new();
    let mut pending = std::collections::VecDeque::new();
    for &id in &ids {
        let ent = &entities[id];
        let kind = ifc_base_kind(&ent.name);
        let mut ty = "";
        if kind == "IFCCOVERING" {
            ty = split_step_args(&ent.args).get(8).copied().unwrap_or("");
            if missing(ty) { ty = types.get(id).copied().unwrap_or(""); }
            if missing(ty) { untyped.insert(*id); }
        }
        let class = ifc_class(kind, ty);
        if matches!(class, IfcClass::Wall | IfcClass::Floor | IfcClass::Ceiling) {
            pending.push_back((*id, class));
        }
        classes.insert(*id, class);
    }
    while let Some((parent, class)) = pending.pop_front() {
        for &id in children.get(&parent).into_iter().flatten() {
            if classes.get(&id) == Some(&IfcClass::Obstacle) {
                classes.insert(id, class);
                pending.push_back((id, class));
            }
        }
    }
    for id in ids {
        let ent = &entities[id];
        let args = split_step_args(&ent.args);
        // a product: a shape (IFCPRODUCTDEFINITIONSHAPE) as its 7th argument
        let Some(rep) = args.get(6).and_then(|a| parse_ref(a)).filter(|r| entities.get(r).map(|e| e.name.as_ref()) == Some("IFCPRODUCTDEFINITIONSHAPE")) else { continue };
        let class = classes[id];
        match class {
            IfcClass::Wall => {
                out.walls_skipped += 1;
                continue;
            }
            // no solid to clash with (brief-17), or not a building element
            IfcClass::NotShape => continue,
            _ => {}
        }
        // brief-12: `$` (no placement) is the origin; a placement this reader does not
        // read (a grid placement, a broken chain) leaves the element unread
        let m = match args.get(5).map(|a| a.trim()) {
            Some("$") => Ok(Mat::ID),
            Some(a) => parse_ref(a).ok_or_else(|| "배치 없음".to_string()).and_then(|pl| placement_mat(&entities, pl, scale, 0)),
            None => Err("배치 없음".to_string()),
        };
        let m = match m {
            Ok(m) => m,
            Err(why) => {
                // fix-5a2 F1: the reason is kept (a parallel or zero-length axis, a grid placement)
                *out.unread.entry(crate::p21::clip_why(&why)).or_default() += 1;
                out.unreadable += 1;
                continue;
            }
        };
        let covering = class == IfcClass::Ceiling;
        // a covering of no type: a ceiling when it is a flat horizontal plate
        let untyped_cover = class == IfcClass::Obstacle && untyped.contains(id);
        let floor = class == IfcClass::Floor;
        // body items; a `Box` representation only when there is no body
        let reps: Vec<(String, Vec<u32>)> = parse_ref_list(split_step_args(&entities[&rep].args).get(2).copied().unwrap_or(""))
            .into_iter()
            .filter_map(|r| entities.get(&r))
            .map(|r| {
                let ra = split_step_args(&r.args);
                (ra.get(1).map(|s| parse_str(s)).unwrap_or_default(), parse_ref_list(ra.get(3).copied().unwrap_or("")))
            })
            .collect();
        let body: Vec<u32> = reps.iter().filter(|(k, _)| k == "Body" || k.is_empty()).flat_map(|(_, i)| i.clone()).collect();
        let items = if body.is_empty() { reps.iter().filter(|(k, _)| k == "Box").flat_map(|(_, i)| i.clone()).collect() } else { body };
        let mut bad = items.is_empty();
        let mut counted_wall = false;
        let owner = out.owner.last().map_or(0, |o| o + 1);
        for item in items {
            let corners = match item_points_counted(&entities, item, scale, &mut out.mapped_origin) {
                Ok(c) => c,
                Err(why) => {
                    *out.unread.entry(crate::p21::clip_why(&why)).or_default() += 1;
                    bad = true;
                    continue;
                }
            };
            let mut mn = [f32::INFINITY; 3];
            let mut mx = [f32::NEG_INFINITY; 3];
            let world: Vec<_> = corners.into_iter().map(|c| m.point(c)).collect();
            for w in &world {
                for k in 0..3 {
                    mn[k] = mn[k].min(w[k] as f32);
                    mx[k] = mx[k].max(w[k] as f32);
                }
            }
            if mn.iter().chain(mx.iter()).all(|v| v.is_finite()) && (0..3).all(|k| mx[k] > mn[k]) {
                // the least width across, seen from above (for a box: its thinner side)
                let thickness = least_width_xy(&world) as f32;
                let flat = mx[2] - mn[2] <= 100.0 && mx[2] - mn[2] < thickness;
                if covering || (untyped_cover && flat) {
                    out.coverings.push((mn, mx));
                } else if untyped_cover && thickness <= 100.0 && mx[2]-mn[2] > thickness {
                    if !counted_wall { out.walls_skipped += 1; }
                    counted_wall = true;
                } else {
                    if floor {
                        out.slabs.push((mn, mx));
                    }
                    out.boxes.push((mn, mx));
                    out.owner.push(owner);
                }
            } else {
                let name = entities.get(&item).map_or("?", |e| e.name.as_ref());
                *out.unread.entry(format!("{}(두께 없음)", crate::p21::clip(name))).or_default() += 1;
                bad = true;
            }
        }
        out.unreadable += usize::from(bad);
    }
    Ok(out)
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
    let entities = parse_step_entities(ifc_text).unwrap_or_default();
    let mut summary = IfcTopologySummary::default();
    for ent in entities.values() {
        match ent.name.as_ref() {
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

// Geometry and design inputs use the same project context. Library and
// representation assignments are not interchangeable with UnitsInContext.
struct InputUnits {
    assigned: Vec<u32>,
    legacy_flow: bool,
}

// STEP decimal times a power of ten, without a binary rounding step.
// This canonical form also makes duplicate comparison transitive: even a
// difference too small for the model's f32 must be resolved by the sender.
struct StepDecimal {
    digits: String,
    exponent: i32,
}

impl StepDecimal {
    fn parse(raw: &str) -> Option<Self> {
        let raw = raw.trim();
        let (mantissa, exp) = match raw.split_once(['e', 'E']) {
            Some((m, e)) => (m, e.parse::<i32>().ok()?),
            None => (raw, 0),
        };
        let unsigned = mantissa.strip_prefix(['+', '-']).unwrap_or(mantissa);
        let (whole, frac) = unsigned.split_once('.').unwrap_or((unsigned, ""));
        let digits = format!("{whole}{frac}");
        if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) { return None; }
        let n = Self::normalized(&digits, exp.checked_sub(i32::try_from(frac.len()).ok()?)?)?;
        (!mantissa.starts_with('-') || n.digits == "0").then_some(n)
    }

    fn normalized(s: &str, exponent: i32) -> Option<Self> {
        let s = s.trim_start_matches('0');
        if s.is_empty() { return Some(Self { digits: "0".into(), exponent: 0 }); }
        let digits = s.trim_end_matches('0');
        let zeros = i32::try_from(s.len() - digits.len()).ok()?;
        Some(Self { digits: digits.into(), exponent: exponent.checked_add(zeros)? })
    }

    fn times(&self, other: Self) -> Option<Self> {
        if self.digits == "0" || other.digits == "0" { return Self::normalized("0", 0); }
        let exponent = self.exponent.checked_add(other.exponent)?;
        // All SI prefixes, including squared prefixes, just shift the point.
        if self.digits == "1" { return Some(Self { exponent, ..other }); }
        // Only conversion-based units need a product of two significands.
        let mut out = vec![0u8; self.digits.len() + other.digits.len()];
        for (i, a) in self.digits.bytes().rev().enumerate() {
            let mut carry = 0;
            for (j, b) in other.digits.bytes().rev().enumerate() {
                let v = (a - b'0') * (b - b'0') + out[i+j] + carry;
                out[i+j] = v % 10;
                carry = v / 10;
            }
            out[i + other.digits.len()] = carry;
        }
        let s: String = out.into_iter().rev().map(|v| (v + b'0') as char).collect();
        Self::normalized(&s, exponent)
    }

    fn canonical(&self) -> String {
        format!("{}e{}", self.digits, self.exponent)
    }
}

enum UnitScale {
    Decimal(StepDecimal),
    Flow(f64),
}

impl UnitScale {
    fn number(&self) -> Option<f64> {
        match self {
            Self::Decimal(d) => parse_f64(&d.canonical()),
            Self::Flow(f) => Some(*f),
        }
    }

    fn convert(&self, raw: &str) -> Option<String> {
        match self {
            Self::Decimal(d) => Some(d.times(StepDecimal::parse(raw)?)?.canonical()),
            Self::Flow(f) => Some((parse_f64(raw)? * f).to_string()),
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Dimension { Length, Area, Volume, Time, Flow }

impl Dimension {
    fn unit(self) -> &'static str {
        match self {
            Self::Length => ".LENGTHUNIT.", Self::Area => ".AREAUNIT.",
            Self::Volume => ".VOLUMEUNIT.", Self::Time => ".TIMEUNIT.",
            Self::Flow => ".VOLUMETRICFLOWRATEUNIT.",
        }
    }

    fn measure(self) -> &'static str {
        match self {
            Self::Length => "IFCLENGTHMEASURE", Self::Area => "IFCAREAMEASURE",
            Self::Volume => "IFCVOLUMEMEASURE", Self::Time => "IFCTIMEMEASURE",
            Self::Flow => "IFCVOLUMETRICFLOWRATEMEASURE",
        }
    }

    // Scale into SI first. A prefix on a square or cubic metre is
    // applied before exponentiation. Conversion factors already have
    // the requested dimension (e.g. one square foot in square metres).
    fn si(self, entities: &HashMap<u32, StepEntity>, id: u32, depth: u8) -> Option<UnitScale> {
        if depth > 8 { return None; }
        let e = entities.get(&id)?;
        let a = split_step_args(&e.args);
        if *a.get(1)? != self.unit() { return None; }
        let s = match e.name.as_ref() {
            "IFCSIUNIT" => {
                let power = match (self, *a.get(3)?) {
                    (Self::Length, ".METRE.") | (Self::Time, ".SECOND.") => 1,
                    (Self::Area, ".SQUARE_METRE.") => 2,
                    (Self::Volume, ".CUBIC_METRE.") => 3,
                    _ => return None,
                };
                let exp = match *a.get(2)? {
                    "$" => 0, ".MILLI." => -3, ".CENTI." => -2, ".DECI." => -1,
                    ".MICRO." => -6, ".NANO." => -9, ".PICO." => -12,
                    ".FEMTO." => -15, ".ATTO." => -18, ".DECA." => 1, ".HECTO." => 2,
                    ".KILO." => 3, ".MEGA." => 6, ".GIGA." => 9, ".TERA." => 12,
                    ".PETA." => 15, ".EXA." => 18, _ => return None,
                };
                UnitScale::Decimal(StepDecimal { digits: "1".into(), exponent: exp * power })
            }
            "IFCCONVERSIONBASEDUNIT" => {
                let m = entities.get(&parse_ref(a.get(3)?)?)?;
                if m.name != "IFCMEASUREWITHUNIT" { return None; }
                let ma = split_step_args(&m.args);
                let (ty, v) = typed_arg(ma.first()?)?;
                if ty != self.measure() && !matches!(ty, "IFCREAL" | "IFCRATIOMEASURE" | "IFCPOSITIVERATIOMEASURE") {
                    return None;
                }
                match self.si(entities, parse_ref(ma.get(1)?)?, depth + 1)? {
                    UnitScale::Decimal(scale) => UnitScale::Decimal(scale.times(StepDecimal::parse(v)?)?),
                    UnitScale::Flow(scale) => UnitScale::Flow(scale * parse_f64(v)?),
                }
            }
            "IFCDERIVEDUNIT" if self == Self::Flow => {
                let (mut volume, mut time) = (None, None);
                for part in parse_ref_list(a.first()?) {
                    let elem = entities.get(&part)?;
                    if elem.name != "IFCDERIVEDUNITELEMENT" { return None; }
                    let args = split_step_args(&elem.args);
                    let base = parse_ref(args.first()?)?;
                    match *args.get(1)? {
                        "1" if volume.is_none() => volume = Some(Self::Volume.si(entities, base, depth+1)?.number()?),
                        "3" if volume.is_none() => volume = Some(Self::Length.si(entities, base, depth+1)?.number()?.powi(3)),
                        "-1" if time.is_none() => time = Some(Self::Time.si(entities, base, depth+1)?.number()?),
                        _ => return None,
                    }
                }
                UnitScale::Flow(volume? / time?)
            }
            _ => return None,
        };
        let n = s.number()?;
        (n.is_finite() && n > 0.).then_some(s)
    }
}

impl InputUnits {
    fn from_file(entities: &HashMap<u32, StepEntity>) -> Result<Self, String> {
        let mut projects = entities.values().filter(|e| e.name == "IFCPROJECT");
        let assignment = if let Some(project) = projects.next() {
            if projects.next().is_some() { return Err("IFCPROJECT가 여러 개여서 단위가 모호함".into()); }
            split_step_args(&project.args).get(8).and_then(|s| parse_ref(s))
                .and_then(|id| entities.get(&id)).filter(|e| e.name == "IFCUNITASSIGNMENT")
                .ok_or("IFCPROJECT의 UnitsInContext에 유효한 IFCUNITASSIGNMENT가 없음")?
        } else {
            // Older geometry fragments can have an assignment without a project.
            let mut sets = entities.values().filter(|e| e.name == "IFCUNITASSIGNMENT");
            let one = sets.next().ok_or("IFCUNITASSIGNMENT에 길이 단위가 없음")?;
            if sets.next().is_some() { return Err("IFCPROJECT 없이 IFCUNITASSIGNMENT가 여러 개여서 단위가 모호함".into()); }
            one
        };
        let assigned = parse_ref_list(&assignment.args);
        if let Some(id) = assigned.iter().find(|id| !entities.contains_key(id)) {
            return Err(format!("IFCUNITASSIGNMENT의 단위 #{id}를 찾을 수 없음"));
        }
        let legacy_flow = !entities.values().any(|e| e.name == "IFCPROPERTYSET"
            && split_step_args(&e.args).get(2) == Some(&"'Pset_PlanBOM_Storey'"));
        Ok(Self { assigned, legacy_flow })
    }

    fn factor(&self, entities: &HashMap<u32, StepEntity>, dim: Dimension, explicit: &str, key: &str) -> Result<f64, String> {
        self.scale(entities, dim, explicit, key)?.number().ok_or_else(|| format!("{key} 단위 해석 불가"))
    }

    fn scale(&self, entities: &HashMap<u32, StepEntity>, dim: Dimension, explicit: &str, key: &str) -> Result<UnitScale, String> {
        let id = if explicit == "$" {
            let mut ids = self.assigned.iter().copied().filter(|id| {
                split_step_args(&entities[id].args).get(1) == Some(&dim.unit())
            });
            let Some(id) = ids.next() else {
                // PlanBOM wrote terminal flow in m³/s before adding the derived unit.
                if self.legacy_flow && key == "DesignAirFlowRate" { return Ok(UnitScale::Flow(1.)); }
                return Err(format!("{key} 단위 누락 (IFCUNITASSIGNMENT {})", dim.unit()));
            };
            if let Some(other) = ids.next() {
                return Err(format!("{key} 단위 충돌 (#{id}, #{other})"));
            }
            id
        } else {
            parse_ref(explicit).ok_or_else(|| format!("{key} 단위 참조 오류 ({})", crate::p21::clip(explicit)))?
        };
        let mut scale = dim.si(entities, id, 0).ok_or_else(|| format!("{key} 단위 해석 불가 (#{id}, 기대 {})", dim.unit()))?;
        if let UnitScale::Decimal(d) = &mut scale {
            d.exponent += match dim { Dimension::Length => 3, Dimension::Area => 6, _ => 0 };
        }
        Ok(scale)
    }

    fn read(&self, entities: &HashMap<u32, StepEntity>, key: &str, pa: &[&str], entity: &str) -> Result<Option<String>, String> {
        let dim = match key {
            "CableArea" => Dimension::Area,
            "StoreyHeight" | "AssumedStoreyHeight" | "MarkerSize" | "GrossHeight" | "NominalDiameter" => Dimension::Length,
            _ => Dimension::Flow,
        };
        let err = || format!("{key} 값 또는 차원 오류 ({}, 기대 {})", crate::p21::clip(entity), dim.measure());
        let (raw, unit) = match entity {
            "IFCPROPERTYSINGLEVALUE" => {
                let v = *pa.get(2).ok_or_else(err)?;
                if v == "$" { return Ok(None); }
                (typed_arg(v).filter(|(ty, _)| *ty == dim.measure()).ok_or_else(err)?.1, *pa.get(3).ok_or_else(err)?)
            }
            "IFCQUANTITYAREA" if dim == Dimension::Area => (*pa.get(3).ok_or_else(err)?, pa[2]),
            "IFCQUANTITYLENGTH" if dim == Dimension::Length => (*pa.get(3).ok_or_else(err)?, pa[2]),
            _ => return Err(err()),
        };
        let value = self.scale(entities, dim, unit, key)?.convert(raw).ok_or_else(err)?;
        let v = parse_f64(&value).ok_or_else(err)?;
        if v < 0. || !v.is_finite() || v > f32::MAX as f64 || (v > 0. && v as f32 == 0.)
            || (v == 0. && dim != Dimension::Flow && value != "0e0") {
            return Err(err());
        }
        Ok(Some(value))
    }
}

/// fix-5a2 F5: whether the typed design inputs of a file differ from the tags of the
/// note written beside them (one present without the other, or another value).
fn typed_inputs_differ(kind: &Kind, note: &str, props: &HashMap<String, String>) -> bool {
    DESIGN_INPUTS.iter().any(|(key, prop)| {
        let typed = props.get(*prop).and_then(|s| s.parse::<f64>().ok());
        let tag = crate::mepeng::note_val_unit(note, key);
        match (typed, tag) {
            (None, None) => false,
            (Some(t), Some((v, unit))) => {
                // areas are read in mm2, flows in m3/s
                let v = if *key == "A" { f64::from(v) } else { f64::from(v) / flow_factor(key, unit, kind) };
                (t - v).abs() > 1e-6 * t.abs().max(v.abs()).max(1e-9)
            }
            _ => true,
        }
    })
}

fn restored_note(kind: &Kind, props: Option<&HashMap<String, String>>) -> String {
    let Some(props) = props else { return "IFC".into() };
    // Legacy landings can contain their original Q or A tag in plain text.
    let mut note = props.get("RiserLanding").filter(|n| n.starts_with("RISER ")).cloned()
        .or_else(|| props.get("RouteTags").map(|s| route_tags(s))).unwrap_or_default();
    for (key, prop) in DESIGN_INPUTS {
        let Some(value) = props.get(prop).and_then(|s| s.parse::<f64>().ok()) else { continue };
        let unit = props.get(&format!("{prop}Unit")).map(String::as_str)
            .filter(|u| crate::mepeng::tag_units(key).contains(u)).unwrap_or("");
        let val = if key == "A" { value } else { value * flow_factor(key, unit, kind) } as f32;
        if val.is_finite() {
            note = note.split_whitespace().filter(|w| !w.starts_with(&format!("{key}="))).collect::<Vec<_>>().join(" ");
            if !note.is_empty() { note.push(' '); }
            let _ = write!(note, "{key}={val}{unit}");
        }
    }
    if note.is_empty() { "IFC".into() } else { note }
}

fn extract_mep_psets(entities: &HashMap<u32, StepEntity>, units: &InputUnits) -> Result<HashMap<u32, HashMap<String, String>>, String> {
    fn insert(props: &mut HashMap<String, String>, key: String, value: String) -> Result<(), String> {
        if props.get(&key).is_some_and(|old| old != &value) {
            return Err(format!("IFC 속성 {}의 값이 서로 충돌함", crate::p21::clip(&key)));
        }
        props.insert(key, value);
        Ok(())
    }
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
        let quantities = pset.name == "IFCELEMENTQUANTITY";
        if !quantities && pset.name != "IFCPROPERTYSET" {
            continue;
        }
        let pset_args = split_step_args(&pset.args);
        let pset_name = pset_args.get(2).map(|a| parse_str(a)).unwrap_or_default();
        if !quantities && !matches!(pset_name.as_str(), "Pset_PlanBOM_MEP" | "Pset_PlanBOM_Storey") {
            continue;
        }
        let mut props = HashMap::new();
        for prop_id in parse_ref_list(pset_args.get(if quantities { 5 } else { 4 }).copied().unwrap_or("")) {
            let Some(prop) = entities.get(&prop_id) else {
                continue;
            };
            if !quantities && prop.name != "IFCPROPERTYSINGLEVALUE" {
                continue;
            }
            let pa = split_step_args(&prop.args);
            let k = pa.first().map(|a| parse_str(a)).unwrap_or_default();
            // Only named inputs are authoritative. A tray's gross section
            // and its geometry take-off are not measurements of its cables.
            if quantities && !matches!(k.as_str(), "CableArea" | "StoreyHeight" | "MarkerSize" | "GrossHeight") {
                continue;
            }
            if !quantities && matches!(k.as_str(), "StoreyHeight" | "AssumedStoreyHeight") != (pset_name == "Pset_PlanBOM_Storey") {
                continue;
            }
            if matches!(k.as_str(), "StoreyHeight" | "AssumedStoreyHeight" | "MarkerSize" | "CableArea" | "GrossHeight" | "NominalDiameter"
                | "RouteFlowRate" | "ChilledWaterFlowRate" | "DesignAirFlowRate") {
                if let Some(value) = units.read(entities, &k, &pa, &prop.name).map_err(|e| format!("#{prop_id} {e}"))? {
                    let description = parse_str(pa[1]);
                    if let Some((_, unit)) = description.split_once('=') {
                        insert(&mut props, format!("{k}Unit"), unit.to_string())?;
                    }
                    insert(&mut props, k, value)?;
                }
                continue;
            }
            let raw_v = pa.get(2).copied().unwrap_or("");
            let v = if let Some(start) = raw_v.find('(') {
                // 5A-3: a `)` only before the `(` (a broken value like `'a)'(`) is no
                // value; the slice would run backwards and panic
                if let Some(end) = raw_v.rfind(')').filter(|&end| end > start) {
                    parse_str(&raw_v[start + 1..end])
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
            let fields = result.entry(elem_id).or_default();
            for (key, value) in &props {
                insert(fields, key.clone(), value.clone())?;
            }
        }
    }
    Ok(result)
}

/// What [`import_ifc_report`] could not read (stage 5 O4).
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize)]
pub struct ImportReport {
    /// Ducts, pipes and terminals whose system the file does not say; they got
    /// the default system.
    pub unknown_systems: usize,
    /// Doors and windows with no wall near enough to be their host.
    pub hostless_openings: usize,
    /// Placed products not read, by entity kind.
    pub unread: std::collections::BTreeMap<String, usize>,
    /// String directives that were kept as written (`\S\`, `\P..\`, broken runs).
    pub unknown_text: usize,
    /// `#id`s defined more than once; the last definition is the one read (5A-1 review B9).
    pub duplicate_ids: Vec<u32>,
    /// fix-5a2 F5: elements whose typed design inputs (`CableArea`, `RouteFlowRate`,
    /// `ChilledWaterFlowRate`) differ from the tags of their `PlanBOM_Note`, as when
    /// another program changed only the typed values; the note was followed.
    pub note_tag_differs: Vec<u64>,
}

impl ImportReport {
    /// `계통을 알 수 없음 3개, 호스트 없는 문과 창 1개, 읽지 않은 IFCBEAM 2개`, or empty.
    pub fn summary(&self) -> String {
        let mut out = Vec::new();
        if self.unknown_systems > 0 { out.push(format!("계통을 알 수 없음 {}개", self.unknown_systems)); }
        if self.hostless_openings > 0 { out.push(format!("호스트 없는 문과 창 {}개", self.hostless_openings)); }
        for (k, n) in &self.unread { out.push(format!("읽지 않은 {k} {n}개")); }
        if self.unknown_text > 0 { out.push(format!("읽지 못한 글자 지시 {}개", self.unknown_text)); }
        if let Some(first) = self.duplicate_ids.first() {
            out.push(format!("같은 번호로 두 번 쓰인 문장 {}개(#{first} 등, 뒤의 것을 씀)", self.duplicate_ids.len()));
        }
        if !self.note_tag_differs.is_empty() {
            let ids: Vec<String> = self.note_tag_differs.iter().take(10).map(|i| i.to_string()).collect();
            let more = if self.note_tag_differs.len() > 10 { " 등" } else { "" };
            out.push(format!("메모의 태그와 형식 있는 값이 다른 요소 {}개(id {}{more}, 메모를 따름)", self.note_tag_differs.len(), ids.join(", ")));
        }
        out.join(", ")
    }
}

/// Imports an `IFC2x3` or `IFC4` (`.ifc`) file text into a PlanBOM `Project`.
/// [`import_ifc_report`] also says what it could not read.
pub fn import_ifc(ifc_text: &str) -> Result<Project, String> {
    import_ifc_report(ifc_text).map(|(p, _)| p)
}

/// [`import_ifc`] and what it could not read.
pub fn import_ifc_report(ifc_text: &str) -> Result<(Project, ImportReport), String> {
    let (entities, duplicate_ids) = parse_step_entities_dups(ifc_text)?;
    let mut report = ImportReport {
        unknown_text: crate::p21::unknown_directives(entities.values().map(|e| e.args.as_ref())),
        duplicate_ids,
        ..Default::default()
    };
    if entities.is_empty() {
        return Err(t("IFC 데이터 섹션이 비어 있습니다.", "IFC DATA section is empty.").to_string());
    }

    let units = InputUnits::from_file(&entities)?;
    let scale = units.factor(&entities, Dimension::Length, "$", "길이")?;
    let mep_psets = extract_mep_psets(&entities, &units)?;

    // Project name
    let proj_name = entities
        .values()
        .find(|e| e.name == "IFCPROJECT")
        .and_then(|e| split_step_args(&e.args).get(2).map(|a| parse_str(a)))
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "Imported IFC".to_string());
    // Stage 5 O1: the project GUID is the file's IfcProject GlobalId (a PlanBOM
    // file writes its project GUID there), or made from the text.
    let proj_guid = entities
        .values()
        .find(|e| e.name == "IFCPROJECT")
        .and_then(|e| split_step_args(&e.args).first().map(|a| parse_str(a)))
        .filter(|g| valid_ifc_guid(g))
        .unwrap_or_else(|| ifc_guid_from_bytes(ifc_text.as_bytes()));
    let mut read_guids: Vec<(u64, String)> = Vec::new();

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
    storey_rows.sort_by(|a, b| a.2.total_cmp(&b.2).then(a.0.cmp(&b.0)));

    let mut storey_to_level: HashMap<u32, usize> = HashMap::new();
    let mut ifc_assumed_heights = Vec::new();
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
                let height = |key: &str| mep_psets.get(sid)?.get(key)?.parse::<f32>().ok()
                    .filter(|h| h.is_finite() && *h > 0.);
                // Stage 5 O4: the standard quantity first, then PlanBOM's own.
                let actual = height("GrossHeight").or_else(|| height("StoreyHeight"));
                let level = Level {
                    name: name.clone(),
                    elev: *elev,
                    height: actual.or_else(|| height("AssumedStoreyHeight")).unwrap_or_else(|| {
                        let next = storey_rows.get(i + 1).map(|r| r.2).unwrap_or(*elev + 4000.);
                        (next - *elev).max(2400.)
                    }),
                };
                if actual.is_none() { ifc_assumed_heights.push(level.clone()); }
                level
            })
            .collect()
    };

    if storey_rows.is_empty() { ifc_assumed_heights.push(levels[0].clone()); }

    // Elements are contained in the storey. Spaces are its spatial children.
    let mut elem_to_level: HashMap<u32, usize> = HashMap::new();
    for ent in entities.values() {
        if matches!(ent.name.as_ref(), "IFCRELCONTAINEDINSPATIALSTRUCTURE" | "IFCRELAGGREGATES") {
            let args = split_step_args(&ent.args);
            if args.len() >= 6 {
                let (parent, children) = if ent.name == "IFCRELAGGREGATES" { (4, 5) } else { (5, 4) };
                if let Some(sid) = parse_ref(args[parent]) {
                    if let Some(&li) = storey_to_level.get(&sid) {
                        for eid in parse_ref_list(args[children]) {
                            elem_to_level.insert(eid, li);
                        }
                    }
                }
            }
        }
    }

    // Stage 5 O4: a product's system group, for a file without SystemCode.
    let mut group_sys: HashMap<u32, (String, String)> = HashMap::new();
    for rel in entities.values().filter(|e| e.name == "IFCRELASSIGNSTOGROUP") {
        let a = split_step_args(&rel.args);
        let Some(g) = a.get(6).and_then(|s| parse_ref(s)).and_then(|g| entities.get(&g)) else { continue };
        if !matches!(g.name.as_ref(), "IFCDISTRIBUTIONSYSTEM" | "IFCDISTRIBUTIONCIRCUIT" | "IFCSYSTEM") { continue; }
        let ga = split_step_args(&g.args);
        let object_type = ga.get(4).map(|s| parse_str(s)).unwrap_or_default();
        let predefined = ga.get(6).map(|s| s.trim().trim_matches('.').to_string()).unwrap_or_default();
        for p in parse_ref_list(a.get(4).copied().unwrap_or("")) {
            group_sys.insert(p, (object_type.clone(), predefined.clone()));
        }
    }

    let mut elements = Vec::new();
    let mut imported = HashMap::new();
    let mut sleeves = HashMap::new();
    let mut opening_at: Vec<(usize, crate::model::P2)> = Vec::new();
    let mut next_id = 1u64;
    let mut used_ids = std::collections::HashSet::new();

    // Keep every entity available for references. Only the products below
    // need ID order; avoid sorting and looking up every placement and property.
    const READ: [&str; 20] = ["IFCFIRESUPPRESSIONTERMINAL", "IFCANNOTATION", "IFCSPACE", "IFCWALL", "IFCWALLSTANDARDCASE", "IFCCOLUMN", "IFCDOOR",
        "IFCWINDOW", "IFCDUCTSEGMENT", "IFCPIPESEGMENT", "IFCCABLECARRIERSEGMENT", "IFCAIRTERMINAL",
        "IFCBUILDINGELEMENTPROXY", "IFCUNITARYEQUIPMENT", "IFCPUMP", "IFCFAN", "IFCCHILLER", "IFCDISTRIBUTIONELEMENT",
        "IFCLIGHTFIXTURE", "IFCELECTRICDISTRIBUTIONBOARD"];
    let read_kind = |n: &str| READ.contains(&n);
    let mut products: Vec<_> = entities.iter().filter(|(_, ent)| read_kind(&ent.name)).collect();
    products.sort_unstable_by_key(|(&id, _)| id);
    let product_kinds: Vec<(u32, String)> = products.iter().map(|(&id, e)| (id, e.name.to_string())).collect();
    // Stage 5 O4: placed products of kinds this reader does not read.
    for ent in entities.values() {
        if read_kind(&ent.name) || matches!(ent.name.as_ref(), "IFCSITE" | "IFCBUILDING" | "IFCBUILDINGSTOREY" | "IFCDISTRIBUTIONPORT" | "IFCOPENINGELEMENT") {
            continue;
        }
        let a = split_step_args(&ent.args);
        let placed = a.len() >= 7 && a.first().is_some_and(|g| g.starts_with('\''))
            && a.get(5).and_then(|s| parse_ref(s)).and_then(|p| entities.get(&p)).is_some_and(|p| p.name == "IFCLOCALPLACEMENT");
        if placed {
            *report.unread.entry(crate::p21::clip(&ent.name)).or_default() += 1;
        }
    }

    for (&eid, ent) in products {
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
        // 5A-1 review B10: a proxy with no shape this reader reads is not made into a unit
        // of made-up size; it is counted as not read
        if ent.name == "IFCBUILDINGELEMENTPROXY" && prof.is_none() {
            continue;
        }

        let ox = place.origin[0] as f32;
        let oy = place.origin[1] as f32;
        let oz_rel = place.origin[2] as f32 - storey_elev;
        let ux = place.x_dir[0] as f32;
        let uy = place.x_dir[1] as f32;
        let rot = uy.atan2(ux);

        let pset = mep_psets.get(&eid);
        // Stage 5 O4: the written code, then the system group's code, then its kind.
        let group = group_sys.get(&eid);
        let system = pset.and_then(|m| m.get("SystemCode")).map(String::as_str)
            .or_else(|| group.map(|g| g.0.as_str()).filter(|c| !c.is_empty()));
        let predefined = group.map_or("", |g| g.1.as_str());
        let needs_system = matches!(ent.name.as_ref(), "IFCDUCTSEGMENT" | "IFCAIRTERMINAL" | "IFCPIPESEGMENT");
        let air = system.and_then(DuctSys::from_code).or((predefined == "EXHAUST").then_some(DuctSys::Exhaust));
        let water = system.and_then(PipeSys::from_code).or(match predefined {
            "DOMESTICCOLDWATER" => Some(PipeSys::ColdWater),
            "DOMESTICHOTWATER" => Some(PipeSys::HotWater),
            "SEWAGE" => Some(PipeSys::Sanitary),
            "FIREPROTECTION" => Some(PipeSys::Fire),
            _ => None,
        });
        if needs_system && (if ent.name == "IFCPIPESEGMENT" { water.is_none() } else { air.is_none() }) {
            report.unknown_systems += 1;
        }
        let air_system = air.unwrap_or(DuctSys::Supply);
        let kind = match ent.name.as_ref() {
            "IFCANNOTATION" => {
                let role = args.get(4).map(|s| parse_str(s)).unwrap_or_default();
                if !matches!(role.as_str(), "PlanBOM_Sleeve" | "PlanBOM_Marker")
                    || (role == "PlanBOM_Marker" && !name.contains("BWO")) || !elem_to_level.contains_key(&eid)
                    || !args.get(5).and_then(|s| parse_ref(s)).is_some_and(|p| entities.contains_key(&p)) {
                    continue;
                }
                let Some(size) = pset.and_then(|m| m.get("MarkerSize")).and_then(|v| v.parse().ok()) else { continue };
                if role == "PlanBOM_Sleeve" { sleeves.insert(eid, elements.len()); }
                Kind::Text { p: p2(ox, oy), s: name, size }
            }
            "IFCSPACE" => {
                let Some(ExtrudedProfile::Rect { x, y, .. }) = prof else { continue };
                if !elem_to_level.contains_key(&eid) || (ux.abs() > 1e-5 && uy.abs() > 1e-5) { continue; }
                let half = if ux.abs() > uy.abs() { p2(x, y) } else { p2(y, x) } * 0.5;
                let mid = p2(ox, oy);
                Kind::Room { a: mid - half, b: mid + half, num: name,
                    name: args.get(7).map(|s| parse_str(s)).unwrap_or_default() }
            }
            "IFCWALL" | "IFCWALLSTANDARDCASE" => {
                let (len, t_val, h_val) = match prof {
                    Some(ExtrudedProfile::Rect { x, y, depth }) => (x, y, depth),
                    _ => (3000.0, 200.0, 3000.0),
                };
                let half = p2(ux * len * 0.5, uy * len * 0.5);
                let c = p2(ox, oy);
                let wt = if let Some(wt) = pset.and_then(|m| m.get("WallType")).and_then(|c| WallType::from_code(c)) {
                    wt
                } else if t_val >= 250.0 {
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
                    flip: pset.and_then(|m| m.get("DoorFlip")).is_some_and(|v| v.eq_ignore_ascii_case(".T.")),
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
                    sys: air_system,
                }
            }
            "IFCPIPESEGMENT" => {
                let (dia, len) = match prof {
                    Some(ExtrudedProfile::Circle { radius, depth }) => (radius * 2.0, depth),
                    Some(ExtrudedProfile::Rect { x, y, .. }) => (y, x),
                    None => (100.0, 2000.0),
                };
                // fix-5a2 7: a PlanBOM pipe is drawn at its outside diameter and says its
                // nominal size; another program's circle is taken as it is
                let dia = pset.and_then(|m| m.get("NominalDiameter")).and_then(|v| v.parse::<f32>().ok()).filter(|d| *d > 0.0 && d.is_finite()).unwrap_or(dia);
                let zx = place.z_dir[0] as f32;
                let zy = place.z_dir[1] as f32;
                let a = p2(ox, oy);
                let b = p2(ox + zx * len, oy + zy * len);
                Kind::Pipe {
                    a,
                    b,
                    dia,
                    z: oz_rel,
                    sys: water.unwrap_or(PipeSys::ColdWater),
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
                    // 4C W2 rule 5: only the written system code, never the name
                    sys: if system == Some("TrayComm") || (system.is_none() && predefined == "COMMUNICATION") { crate::model::TraySys::Comm } else { crate::model::TraySys::Power },
                }
            }
            "IFCAIRTERMINAL" => {
                let size = match prof {
                    Some(ExtrudedProfile::Rect { x, .. }) => x,
                    _ => 600.0,
                };
                // No airflow unless the PlanBOM property set gives one below:
                // 0 means "not in the file", so TAB and COBie say so.
                Kind::Terminal {
                    p: p2(ox, oy),
                    size,
                    flow: 0.0,
                    z: oz_rel,
                    sys: air_system,
                }
            }
            "IFCBUILDINGELEMENTPROXY" | "IFCUNITARYEQUIPMENT" | "IFCPUMP" | "IFCFAN" | "IFCCHILLER" | "IFCDISTRIBUTIONELEMENT" => {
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
                    et: match pset.and_then(|m| m.get("EquipType")).and_then(|c| EquipType::from_code(c)) {
                        Some(et) => et,
                        // 5A-1 review B4: a modelled part comes back as itself
                        None if pset.and_then(|m| m.get("EquipType")).is_some_and(|c| c == "Custom") => {
                            EquipType::Custom(pset.and_then(|m| m.get("PartId")).and_then(|v| v.parse().ok()).unwrap_or(0))
                        }
                        None => match (ent.name.as_ref(), system) {
                        ("IFCPUMP", _) | ("IFCBUILDINGELEMENTPROXY", Some("Pump")) => EquipType::Pump,
                        ("IFCFAN", _) | ("IFCBUILDINGELEMENTPROXY", Some("Fan")) => EquipType::Fan,
                        ("IFCCHILLER", _) | ("IFCBUILDINGELEMENTPROXY", Some("Chiller")) => EquipType::Chiller,
                        (_, Some("Fcu")) => EquipType::Fcu,
                        ("IFCUNITARYEQUIPMENT", _) if args.get(4).is_some_and(|t| parse_str(t) == "FCU") => EquipType::Fcu,
                        _ => EquipType::Ahu,
                    }},
                    // fix-5a2 8: an empty name stays empty (it was `EQ`)
                    name,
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

        // Stage 5 O4: another tool's Tag is the mark when PlanBOM's is absent.
        let mark = pset
            .and_then(|m| m.get("SpoolTag"))
            .cloned()
            .or_else(|| (!matches!(ent.name.as_ref(), "IFCSPACE" | "IFCANNOTATION"))
                .then(|| args.get(7).filter(|t| t.starts_with('\'')).map(|t| parse_str(t))).flatten())
            .unwrap_or_default();
        let kind = match kind {
            Kind::Terminal {
                p,
                size,
                flow,
                z,
                sys,
            } => {
                // DesignAirFlowRate is m3/s; files written before it carried
                // FlowRate as a plain CMH number.
                let restored_flow = pset
                    .and_then(|m| m.get("DesignAirFlowRate"))
                    .and_then(|s| s.parse::<f32>().ok())
                    .map(|m3s| (m3s * 3600.0 * 100.0).round() / 100.0)
                    .or_else(|| pset.and_then(|m| m.get("FlowRate")).and_then(|s| s.parse::<f32>().ok()))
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

        // Retain an original model ID only when confirmed by the product GUID.
        // Foreign products and duplicate IDs still get unique local IDs.
        let id = pset.and_then(|m| m.get("ModelId")).and_then(|s| s.parse::<u64>().ok())
            .filter(|&id| id > 0 && id < u64::MAX - entities.len() as u64 && !used_ids.contains(&id)
                && args.first().is_some_and(|gid| matches_product_guid(id, &parse_str(gid), &proj_guid)))
            .unwrap_or(next_id);
        used_ids.insert(id);
        if let Some(g) = args.first().map(|g| parse_str(g)) {
            read_guids.push((id, g));
        }
        next_id = next_id.max(id + 1);
        imported.insert(eid, elements.len());
        // fix-5a2 F5: a PlanBOM file carries the note as written and only it is read; typed
        // inputs another program changed are reported, not taken. Other programs' files
        // give the note from the tags and the shown note.
        let note = match pset.and_then(|m| m.get("PlanBOM_Note")) {
            Some(text) => {
                if pset.is_some_and(|m| typed_inputs_differ(&kind, text, m)) {
                    report.note_tag_differs.push(id);
                }
                text.clone()
            }
            None => {
                let mut note = restored_note(&kind, pset);
                if let Some(text) = pset.and_then(|m| m.get("Note")).filter(|t| !t.trim().is_empty()) {
                    note = if note == "IFC" { text.clone() } else { format!("{note} {text}") };
                }
                note
            }
        };
        elements.push(Element {
            id,
            level: li,
            kind,
            mark,
            note,
        });
        if matches!(ent.name.as_ref(), "IFCDOOR" | "IFCWINDOW") {
            opening_at.push((elements.len() - 1, p2(ox, oy)));
        }
    }
    // Products of a read kind that were still left out (another tool's
    // annotation, a space that is not a rectangle).
    for (eid, kind) in &product_kinds {
        if !imported.contains_key(eid) {
            *report.unread.entry(kind.clone()).or_default() += 1;
        }
    }
    // doors and windows: the nearest wall of the level within half its thickness + 50 mm
    // is the host, and the distance along it is measured again (none: host 0, d 0)
    for (idx, p) in opening_at {
        let lvl = elements[idx].level;
        let host = elements
            .iter()
            .filter(|w| w.level == lvl)
            .filter_map(|w| match &w.kind {
                Kind::Wall { a, b, t, .. } => {
                    let dist = crate::model::seg_dist(p, *a, *b);
                    (dist <= t * 0.5 + 50.0).then_some((dist, w.id, *a, *b))
                }
                _ => None,
            })
            .min_by(|x, y| x.0.total_cmp(&y.0));
        let (hid, d) = match host {
            Some((_, id, a, b)) => {
                let len = a.dist(b).max(1e-3);
                (id, ((p.x - a.x) * (b.x - a.x) + (p.y - a.y) * (b.y - a.y)) / len)
            }
            None => {
                report.hostless_openings += 1;
                (0, 0.0)
            }
        };
        if let Kind::Door { host, d: dd, .. } | Kind::Window { host, d: dd, .. } = &mut elements[idx].kind {
            *host = hid;
            *dd = d;
        }
    }

    // Resolve IFC product references to the actual local IDs. A broken
    // binding must not become a free marker covering an unrelated crossing.
    if !sleeves.is_empty() {
        let mut bindings: HashMap<u32, (Vec<u64>, Vec<u64>)> = HashMap::new();
        for rel in entities.values().filter(|e| e.name == "IFCRELASSIGNSTOPRODUCT") {
            let a = split_step_args(&rel.args);
            let Some(&idx) = a.get(6).and_then(|s| parse_ref(s)).and_then(|p| imported.get(&p)) else { continue };
            let product = &elements[idx];
            let role = parse_str(a[2]);
            for marker in parse_ref_list(a[4]) {
                let Some(&pos) = sleeves.get(&marker) else { continue };
                if product.level != elements[pos].level { continue; }
                let entry = bindings.entry(marker).or_default();
                match role.as_str() {
                    "BWO Wall" if matches!(product.kind, Kind::Wall { .. }) => entry.0.push(product.id),
                    "BWO Service" if product.cat().is_linear_mep() => entry.1.push(product.id),
                    _ => {}
                }
            }
        }
        let mut invalid = std::collections::HashSet::new();
        for (marker, pos) in sleeves {
            let (mut walls, mut services) = bindings.remove(&marker).unwrap_or_default();
            walls.sort_unstable();
            walls.dedup();
            services.sort_unstable();
            services.dedup();
            if walls.len() != 1 || services.is_empty() {
                invalid.insert(elements[pos].id);
                continue;
            }
            let ids = services.iter().map(|id| format!("#{id}")).collect::<Vec<_>>().join(",");
            elements[pos].note = format!("BWO wall=#{} svc={ids}", walls[0]);
            if let Some(stamp) = mep_psets.get(&marker).and_then(|m| m.get("SleeveEditStamp")) {
                if !stamp.is_empty() && !stamp.contains(char::is_whitespace) {
                    elements[pos].note.push_str(&format!(" AUTO_BWO={stamp}"));
                }
            }
        }
        elements.retain(|e| !invalid.contains(&e.id));
    }
    let mut proj = Project {
        web_file: None,
        name: proj_name,
        levels,
        views: Vec::new(),
        elements,
        next_id,
        underlays: Default::default(),
        prices: Default::default(),
        example_prices: Default::default(),
        parts: Vec::new(),
        bom_draft: None,
        cad_qty: Vec::new(),
        nwlinks: Vec::new(),
        ifc_assumed_heights,
        run_table: Default::default(),
        guid: proj_guid,
        ifc_guids: Default::default(),
        cobie: Default::default(),
    };
    // Keep each valid, unshared product GlobalId that the project would not make
    // again by itself.
    let mut seen: HashMap<&str, usize> = HashMap::new();
    for (_, g) in &read_guids {
        *seen.entry(g.as_str()).or_default() += 1;
    }
    let kept: std::collections::HashSet<u64> = proj.elements.iter().map(|e| e.id).collect();
    for (id, g) in &read_guids {
        if kept.contains(id) && valid_ifc_guid(g) && seen[g.as_str()] == 1 && *g != element_guid_of(&proj, *id) {
            proj.ifc_guids.insert(*id, g.clone());
        }
    }
    proj.make_default_views();
    Ok((proj, report))
}

// ---------------------------------------------------------------------------
// Round-trip comparison (stage 2 B5)
// ---------------------------------------------------------------------------

/// What an IFC4 export read back keeps, element by element.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RoundTrip {
    /// Elements compared, including rooms.
    pub compared: usize,
    pub matched: usize,
    /// Grids, dimensions, texts and other kinds not compared.
    pub skipped: usize,
    /// `(element id, why)` for each element lost or changed.
    pub differs: Vec<(u64, &'static str)>,
}

impl RoundTrip {
    /// `실 소실 6, 계통 다름 71` (counts by reason).
    pub fn why_summary(&self) -> String {
        let mut by: std::collections::BTreeMap<&str, usize> = std::collections::BTreeMap::new();
        for (_, w) in &self.differs {
            *by.entry(w).or_insert(0) += 1;
        }
        if by.is_empty() {
            return "모두 일치".to_string();
        }
        by.iter().map(|(w, n)| format!("{w} {n}")).collect::<Vec<_>>().join(", ")
    }
}

fn rt_tag(k: &Kind) -> Option<&'static str> {
    Some(match k {
        Kind::Wall { .. } => "wall",
        Kind::Column { .. } => "column",
        Kind::Door { .. } => "door",
        Kind::Window { .. } => "window",
        Kind::Duct { .. } => "duct",
        Kind::Pipe { .. } => "pipe",
        Kind::Tray { .. } => "tray",
        Kind::Terminal { .. } => "terminal",
        Kind::Equip { .. } => "equip",
        Kind::Light { .. } => "light",
        Kind::Panel { .. } => "panel",
        Kind::Sprinkler { .. } => "sprinkler",
        Kind::Room { .. } => "room",
        _ => return None,
    })
}

/// Plan position and height used to pair an element with its copy, and the segment ends.
fn rt_place(p: &Project, e: &Element) -> Option<(P2, f32, Option<(P2, P2)>)> {
    Some(match &e.kind {
        Kind::Room { a, b, .. } => {
            let lo = p2(a.x.min(b.x), a.y.min(b.y));
            let hi = p2(a.x.max(b.x), a.y.max(b.y));
            (lo, 0., Some((lo, hi)))
        }
        Kind::Wall { a, b, .. } => (*a, 0.0, Some((*a, *b))),
        Kind::Duct { a, b, z, .. } | Kind::Tray { a, b, z, .. } | Kind::Pipe { a, b, z, .. } => (*a, *z, Some((*a, *b))),
        Kind::Column { p, .. } | Kind::Equip { p, .. } | Kind::Panel { p, .. } => (*p, 0.0, None),
        Kind::Terminal { p, z, .. } | Kind::Sprinkler { p, z } | Kind::Light { p, z, .. } => (*p, *z, None),
        Kind::Door { host, d, .. } => (p.host_frame(*host, *d)?.0, 0.0, None),
        Kind::Window { host, d, sill, .. } => (p.host_frame(*host, *d)?.0, *sill, None),
        _ => return None,
    })
}

fn rt_gap(a: &(P2, f32, Option<(P2, P2)>), b: &(P2, f32, Option<(P2, P2)>)) -> f32 {
    let dz = (a.1 - b.1).abs();
    let plan = match (a.2, b.2) {
        (Some((a0, a1)), Some((b0, b1))) => a0.dist(b0).max(a1.dist(b1)).min(a0.dist(b1).max(a1.dist(b0))),
        _ => a.0.dist(b.0),
    };
    plan.max(dz)
}

/// Two rotations within 0.1 degree of each other, a whole turn apart or not.
fn same_turn(a: f32, b: f32) -> bool {
    let tau = std::f64::consts::TAU;
    let d = (f64::from(a) - f64::from(b)).rem_euclid(tau);
    d.min(tau - d) <= 0.1f64.to_radians()
}

/// What differs between an element and its copy (sizes 2 mm, airflow 0.1 CMH,
/// rotation 0.1 degree, wall type, door swing).
fn rt_diff(a: &Kind, b: &Kind) -> Option<&'static str> {
    let near = |x: f32, y: f32| (x - y).abs() <= 2.0;
    match (a, b) {
        (Kind::Room { name, num, .. }, Kind::Room { name: n, num: k, .. }) =>
            (name != n || num != k).then_some("실 이름 또는 번호 다름"),
        (Kind::Wall { t, h, wt, .. }, Kind::Wall { t: t2, h: h2, wt: w2, .. }) => {
            if !(near(*t, *t2) && near(*h, *h2)) { Some("크기 다름") } else { (wt != w2).then_some("벽 유형 다름") }
        }
        (Kind::Column { w, d, h, .. }, Kind::Column { w: w2, d: d2, h: h2, .. }) => (!(near(*w, *w2) && near(*d, *d2) && near(*h, *h2))).then_some("크기 다름"),
        (Kind::Door { w, h, flip, .. }, Kind::Door { w: w2, h: h2, flip: f2, .. }) => {
            if !(near(*w, *w2) && near(*h, *h2)) { Some("크기 다름") } else { (flip != f2).then_some("문 방향 다름") }
        }
        (Kind::Window { w, h, .. }, Kind::Window { w: w2, h: h2, .. }) => (!(near(*w, *w2) && near(*h, *h2))).then_some("크기 다름"),
        (Kind::Duct { w, h, sys, .. }, Kind::Duct { w: w2, h: h2, sys: s2, .. }) => {
            if !(near(*w, *w2) && near(*h, *h2)) {
                Some("크기 다름")
            } else {
                (sys != s2).then_some("계통 다름")
            }
        }
        (Kind::Pipe { dia, sys, .. }, Kind::Pipe { dia: d2, sys: s2, .. }) => {
            if !near(*dia, *d2) {
                Some("크기 다름")
            } else {
                (sys != s2).then_some("계통 다름")
            }
        }
        (Kind::Tray { w, h, sys, .. }, Kind::Tray { w: w2, h: h2, sys: y2, .. }) => {
            // power or communication (5A-1 review B2)
            if !(near(*w, *w2) && near(*h, *h2)) { Some("크기 다름") } else { (sys != y2).then_some("계통 다름") }
        }
        (Kind::Terminal { size, flow, sys, .. }, Kind::Terminal { size: s2, flow: f2, sys: y2, .. }) => {
            if !near(*size, *s2) {
                Some("크기 다름")
            } else if sys != y2 {
                Some("계통 다름")
            } else {
                ((flow - f2).abs() > 0.1).then_some("풍량 다름")
            }
        }
        (Kind::Equip { w, d, h, et, name, rot, .. }, Kind::Equip { w: w2, d: d2, h: h2, et: e2, name: n2, rot: r2, .. }) => {
            if !(near(*w, *w2) && near(*d, *d2) && near(*h, *h2)) {
                Some("크기 다름")
            } else if !same_turn(*rot, *r2) {
                Some("회전 다름")
            } else if et != e2 {
                Some("장비 종류 다름")
            } else {
                (name != n2).then_some("이름 다름")
            }
        }
        (Kind::Panel { w, d, h, name, rot, .. }, Kind::Panel { w: w2, d: d2, h: h2, name: n2, rot: r2, .. }) => {
            if !(near(*w, *w2) && near(*d, *d2) && near(*h, *h2)) {
                Some("크기 다름")
            } else if !same_turn(*rot, *r2) {
                Some("회전 다름")
            } else {
                (name != n2).then_some("이름 다름")
            }
        }
        (Kind::Light { w, d, rot, .. }, Kind::Light { w: w2, d: d2, rot: r2, .. }) => {
            if !(near(*w, *w2) && near(*d, *d2)) { Some("크기 다름") } else { (!same_turn(*rot, *r2)).then_some("회전 다름") }
        }
        (Kind::Sprinkler { .. }, Kind::Sprinkler { .. }) => None,
        _ => Some("종류 다름"),
    }
}

/// Export `proj` to IFC4, read it back and compare every element: kind, level,
/// position and size (2 mm), system, equipment type and name, airflow (0.1 CMH),
/// rotation (0.1 degree), wall type, door swing, mark and the written note.
/// Includes the storey name, elevation and height (1 mm), routing tags and design inputs.
/// Rooms include their footprint, name and number. Grids, dimensions and texts are not compared.
/// Stage 5 O4: the mark and the user's note must come back unchanged.
fn rt_text_diff(a: &Element, b: &Element) -> Option<&'static str> {
    if a.mark != b.mark { return Some("표시 다름"); }
    // fix-5a2 F5: the note as written, every character, tags included
    if a.note != b.note { return Some("메모 다름"); }
    None
}

pub fn roundtrip_compare(proj: &Project) -> Result<RoundTrip, String> {
    roundtrip_compare_with(proj, import_ifc)
}

/// [`roundtrip_compare`] with the reader given, so a test can change the copy.
fn roundtrip_compare_with(proj: &Project, read: impl FnOnce(&str) -> Result<Project, String>) -> Result<RoundTrip, String> {
    let mut rt = RoundTrip::default();
    let src: Vec<&Element> = proj
        .elements
        .iter()
        .filter(|e| {
            let keep = rt_tag(&e.kind).is_some();
            if !keep {
                rt.skipped += 1;
            }
            keep
        })
        .collect();
    if src.is_empty() {
        return Ok(rt);
    }
    let back = read(&export_ifc4(proj, "BIMCheck"))?;
    let mut bucket: std::collections::BTreeMap<(usize, &str), Vec<(usize, (P2, f32, Option<(P2, P2)>))>> = std::collections::BTreeMap::new();
    for (i, e) in back.elements.iter().enumerate() {
        if let (Some(tag), Some(pl)) = (rt_tag(&e.kind), rt_place(&back, e)) {
            bucket.entry((e.level, tag)).or_default().push((i, pl));
        }
    }
    // 2c 2.1: storeys are paired by name and floor height (import sorts them by height);
    // where names repeat, the height decides
    let pair: Vec<Option<usize>> = proj
        .levels
        .iter()
        .map(|l| {
            let near = |c: &mut dyn Iterator<Item = usize>| c.min_by(|&a, &b| (back.levels[a].elev - l.elev).abs().total_cmp(&(back.levels[b].elev - l.elev).abs()));
            near(&mut (0..back.levels.len()).filter(|&i| back.levels[i].name == l.name)).or_else(|| near(&mut (0..back.levels.len()).filter(|&i| (back.levels[i].elev - l.elev).abs() <= 1.0)))
        })
        .collect();
    // Keep the product denominator. A named sleeve is evidence on the
    // service it protects, not another product to inflate that denominator.
    let markers: HashMap<_, _> = back.elements.iter().filter_map(|e| match &e.kind {
        Kind::Text { p, s, .. } => Some((e.id, (e.level, p, s, &e.note))),
        _ => None,
    }).collect();
    let mut lost_sleeves = std::collections::HashSet::new();
    for e in &proj.elements {
        let Kind::Text { p, s, .. } = &e.kind else { continue };
        if !s.contains("BWO") { continue; }
        let Some((wall, mut ids)) = crate::mepeng::bwo_marker_ids(&e.note) else { continue };
        ids.sort_unstable();
        ids.dedup();
        let kept = markers.get(&e.id).is_some_and(|(level, pos, label, note)|
            pair.get(e.level) == Some(&Some(*level)) && p.dist(**pos) <= 2. && s == *label
                && crate::mepeng::bwo_marker_ids(note).is_some_and(|(w, ss)| wall == w && ss == ids));
        if !kept { lost_sleeves.extend(ids); }
    }
    let mut used = vec![false; back.elements.len()];
    for e in src {
        rt.compared += 1;
        let tag = rt_tag(&e.kind).unwrap_or("");
        let Some(pl) = rt_place(proj, e) else {
            rt.differs.push((e.id, "호스트 없음"));
            continue;
        };
        let best = pair.get(e.level).copied().flatten().and_then(|bl| bucket.get(&(bl, tag))).and_then(|v| {
            v.iter().filter(|(i, _)| !used[*i]).map(|(i, q)| (*i, rt_gap(&pl, q))).min_by(|a, b| a.1.total_cmp(&b.1))
        });
        match best {
            Some((i, gap)) if gap <= 2.0 => {
                used[i] = true;
                let copy = &back.elements[i];
                let difference = rt_diff(&e.kind, &copy.kind).or_else(|| {
                    let a = proj.levels.get(e.level)?;
                    let b = back.levels.get(copy.level)?;
                    if lost_sleeves.contains(&e.id) { return Some("관통 표식 또는 연결 다름"); }
                    // Stage 5 O4: storey name, elevation and height to 1 mm.
                    // An unnamed storey is given a name on import; only a name the
                    // model has is compared.
                    if (!a.name.is_empty() && a.name != b.name) || (a.elev - b.elev).abs() > 1. { return Some("층 다름"); }
                    if (a.height - b.height).abs() > 1. { return Some("층고 다름"); }
                    if let Some(why) = rt_text_diff(e, copy) { return Some(why); }
                    if DESIGN_INPUTS.iter().any(|(key, _)| crate::mepeng::note_val_unit(&e.note, key)
                        != crate::mepeng::note_val_unit(&copy.note, key)) || route_tags(&e.note) != route_tags(&copy.note) {
                        return Some("설계 태그 다름");
                    }
                    None
                });
                match difference {
                    None => rt.matched += 1,
                    Some(why) => rt.differs.push((e.id, why)),
                }
            }
            _ => rt.differs.push((e.id, "소실 또는 위치 다름")),
        }
    }
    Ok(rt)
}

// ---------------------------------------------------------------------------
// BCF 2.1 (.bcfzip) Writer (Pure Rust Stored ZIP + IEEE CRC-32)
// ---------------------------------------------------------------------------

/// Stage 5 O9 (rule 9): a BCF 2.1 viewpoint camera. BCF uses fixed units:
/// metres for lengths and degrees for angles.
#[derive(Clone, Debug, PartialEq, serde::Serialize)]
pub enum BcfCamera {
    /// `FieldOfView` is the horizontal angle in degrees (45 to 60 when written).
    Perspective { pos: [f64; 3], dir: [f64; 3], up: [f64; 3], fov_deg: f64 },
    /// `ViewToWorldScale` is the height of the view in metres.
    Orthogonal { pos: [f64; 3], dir: [f64; 3], up: [f64; 3], view_to_world_scale: f64 },
}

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
    pub overlap_mm: Option<f32>,
    pub topic_type: String,
    /// Where the issue is in millimetres `[x, y, z]`, z absolute. Only said in the description.
    pub point_mm: Option<[f32; 3]>,
    /// The camera of the one viewpoint. `None` writes no viewpoint (BCF 2.1 allows none).
    pub camera: Option<BcfCamera>,
    /// IFC GlobalIds of the elements, the viewpoint's Selection.
    pub selection_guids: Vec<String>,
    /// PNG bytes of a picture really drawn for the issue; empty writes no Snapshot.
    pub snapshot_png: Vec<u8>,
    /// Comments `(author, text)`, all on the viewpoint when there is one.
    pub comments: Vec<(String, String)>,
    /// Header/File: the IfcProject GlobalId and the IFC file name the issue is about.
    pub ifc_project: String,
    pub ifc_file: String,
}

/// Rule 9 (9): at most this many issues go into one BCF file.
pub const BCF_ISSUE_LIMIT: usize = 50;

/// What a report says when `total` issues were cut to [`BCF_ISSUE_LIMIT`].
pub fn bcf_cut_note(total: usize) -> Option<String> {
    (total > BCF_ISSUE_LIMIT).then(|| format!("BCF 이슈: 전체 {total}개 중 {BCF_ISSUE_LIMIT}개"))
}

/// Computes IEEE 802.3 CRC-32 (polynomial `0xEDB88320`).
pub fn crc32_ieee(data: &[u8]) -> u32 {
    crate::ziputil::crc32_ieee(data)
}

fn v_unit(v: [f64; 3]) -> [f64; 3] {
    let l = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    if l < 1e-12 { v } else { v.map(|c| c / l) }
}

fn v_cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

/// An up vector at right angles to `dir`, on the side of +Z (+Y when looking straight up or down).
fn bcf_up_for(dir: [f64; 3]) -> [f64; 3] {
    let right = v_cross(dir, [0.0, 0.0, 1.0]);
    if right.iter().map(|c| c * c).sum::<f64>() < 1e-12 {
        return [0.0, 1.0, 0.0];
    }
    v_unit(v_cross(right, dir))
}

/// Rule 9 (5): the camera that looks at the box `lo..hi` (mm). With c the box
/// middle and R half its diagonal, the distance is D = max(3R, 2 m); the camera
/// stands at c + D*(2.5, -2.5, 1.8)/|(2.5, -2.5, 1.8)| and looks back at c, FOV 60.
pub fn bcf_camera_for_box(lo: [f32; 3], hi: [f32; 3]) -> BcfCamera {
    let c = [0, 1, 2].map(|i| (lo[i] as f64 + hi[i] as f64) * 0.5);
    let r = (0..3).map(|i| ((hi[i] - lo[i]) as f64 * 0.5).powi(2)).sum::<f64>().sqrt();
    let d = (3.0 * r).max(2000.0);
    let off = v_unit([2.5, -2.5, 1.8]);
    let pos = [0, 1, 2].map(|i| (c[i] + d * off[i]) / 1000.0);
    let dir = off.map(|v| -v);
    BcfCamera::Perspective { pos, dir, up: bcf_up_for(dir), fov_deg: 60.0 }
}

/// Rule 9 (10): the current 3D view as a BCF camera. The 3D view is a parallel
/// projection, so this is an OrthogonalCamera whose height is the view height.
/// The camera stands 10 m in front of the view target.
pub fn bcf_camera_of_view(cam: &crate::view3d::Cam3d, view_h_px: f32) -> BcfCamera {
    let e = cam.eye();
    let u = cam.up();
    let eye = [e.x as f64, e.y as f64, e.z as f64];
    let t = [cam.target.x as f64, cam.target.y as f64, cam.target.z as f64];
    let pos = [0, 1, 2].map(|i| (t[i] + eye[i] * 10000.0) / 1000.0);
    BcfCamera::Orthogonal {
        pos,
        dir: eye.map(|v| -v),
        up: [u.x as f64, u.y as f64, u.z as f64],
        view_to_world_scale: (view_h_px as f64 / cam.scale.max(1e-9) as f64) / 1000.0,
    }
}

/// The 3D box (mm, absolute z) around the solids of the elements, if they have any.
pub(crate) fn bcf_elements_box(proj: &crate::model::Project, ids: &[u64]) -> Option<([f32; 3], [f32; 3])> {
    let mut lo = [f32::MAX; 3];
    let mut hi = [f32::MIN; 3];
    let mut any = false;
    for &id in ids {
        let Some(e) = proj.get(id) else { continue };
        for s in crate::solids::element_solids(proj, None, e) {
            let (a, b) = s.bbox();
            for i in 0..3 {
                lo[i] = lo[i].min(a[i]);
                hi[i] = hi[i].max(b[i]);
            }
            any = true;
        }
    }
    any.then_some((lo, hi))
}

/// Rule 9 (8): the issue GUID comes from the project GUID, the code, the
/// level and the sorted element GUIDs, so the same issue keeps its GUID when
/// its words change. A second issue with the same seed gets `#n` added.
fn bcf_topic_guid(proj: &crate::model::Project, code: &str, level: usize, guids: &[String], seen: &mut std::collections::HashMap<String, usize>) -> String {
    let mut sorted = guids.to_vec();
    sorted.sort();
    let seed = format!("bcf:{}:{code}:{level}:{}", proj.guid, sorted.join(","));
    let n = seen.entry(seed.clone()).or_insert(0);
    *n += 1;
    deterministic_uuid(&if *n == 1 { seed } else { format!("{seed}#{n}") })
}

fn bcf_selection(proj: &crate::model::Project, ids: &[u64]) -> Vec<String> {
    let mut seen = std::collections::BTreeSet::new();
    ids.iter().filter(|&&id| proj.get(id).is_some() && seen.insert(id)).map(|&id| element_guid_of(proj, id)).collect()
}

/// Rule 9 (1): BCF issues of score card defects. The delivery package, MCP and
/// the screen make defect issues only here. At most [`BCF_ISSUE_LIMIT`].
pub fn issues_from_defects(proj: &crate::model::Project, defects: &[crate::bimcheck::BimDefect], ifc_file: &str) -> Vec<BcfIssue> {
    use crate::bimcheck::DefectSeverity;
    let ifc_project = ifc_spatial_guids(proj, "")[0].clone();
    let mut seen = std::collections::HashMap::new();
    defects.iter().take(BCF_ISSUE_LIMIT).map(|d| {
        let selection_guids = bcf_selection(proj, &d.element_ids);
        let elev = proj.levels.get(d.level).map_or(0.0, |l| l.elev);
        // rule 9 (4): the elements' box; else the point; else no viewpoint
        let place = bcf_elements_box(proj, &d.element_ids).or_else(|| d.position_mm.map(|[x, y]| {
            let p = [x, y, d.z_mm.unwrap_or(elev)];
            (p, p)
        }));
        let point_mm = match (d.position_mm, d.z_mm) {
            (Some([x, y]), Some(z)) => Some([x, y, z]),
            _ => place.map(|(lo, hi)| [0, 1, 2].map(|i| (lo[i] + hi[i]) * 0.5)),
        };
        let hint = d.suggested_planscript.as_deref().map(str::trim).filter(|h| !h.is_empty());
        let mut comments = vec![];
        if !d.measured.trim().is_empty() || !d.threshold.trim().is_empty() {
            comments.push(("PlanBOM AutoBIM".to_string(), format!("측정 {}, 기준 {}", d.measured, d.threshold)));
        }
        BcfIssue {
            topic_guid: bcf_topic_guid(proj, &d.code, d.level, &selection_guids, &mut seen),
            topic_type: if matches!(d.code.as_str(), "CLASH_HARD_3D" | "REF_CLASH") { "Clash" } else { "Issue" }.into(),
            title: bcf_short_title(format!("[{}] {}", d.code, d.message)),
            description: hint.map_or_else(|| d.message.clone(), |h| format!("{} (fix: {h})", d.message)),
            status: "Open".into(),
            author: "PlanBOM AutoBIM".into(),
            priority: match d.severity { DefectSeverity::Critical => "Critical", DefectSeverity::Warning => "Major", DefectSeverity::Info => "Minor" }.into(),
            level_name: if d.element_ids.is_empty() && d.position_mm.is_none() { String::new() } else { proj.level_name(d.level) },
            overlap_mm: d.overlap_mm,
            point_mm,
            camera: place.map(|(lo, hi)| bcf_camera_for_box(lo, hi)),
            selection_guids,
            snapshot_png: vec![],
            comments,
            ifc_project: ifc_project.clone(),
            ifc_file: ifc_file.to_string(),
        }
    }).collect()
}

/// Titles longer than this are cut (ending in `...`); the Description keeps the
/// whole message. Other programs show the title in one line, and a reader keeps
/// at most 500 characters of it.
pub const BCF_TITLE_WRITE: usize = 200;

fn bcf_short_title(t: String) -> String {
    if t.chars().count() <= BCF_TITLE_WRITE {
        return t;
    }
    let mut s: String = t.chars().take(BCF_TITLE_WRITE - 3).collect();
    s.push_str("...");
    s
}

/// Rule 9 (1): BCF issues of the clashes found in the clash window. At most [`BCF_ISSUE_LIMIT`].
pub fn issues_from_clashes(proj: &crate::model::Project, clashes: &[crate::clash::Clash], ifc_file: &str) -> Vec<BcfIssue> {
    use crate::clash::Who;
    let ifc_project = ifc_spatial_guids(proj, "")[0].clone();
    let mut seen = std::collections::HashMap::new();
    clashes.iter().take(BCF_ISSUE_LIMIT).map(|c| {
        let ids: Vec<u64> = [c.a, c.b].iter().filter_map(|w| if let Who::Own(id) = w { Some(*id) } else { None }).collect();
        let selection_guids = bcf_selection(proj, &ids);
        // 5A-3: the camera looks at the clash box, not at the two whole
        // elements: a long wall's middle may be far from where it clashes
        BcfIssue {
            topic_guid: bcf_topic_guid(proj, "CLASH", c.level, &selection_guids, &mut seen),
            topic_type: "Clash".into(),
            title: format!("[CLASH] {} vs {} 간섭 (침투 {:.0} mm)", c.groups.0.name(), c.groups.1.name(), c.depth),
            description: format!("{} vs {} 간섭 (침투 {:.1} mm)", c.groups.0.name(), c.groups.1.name(), c.depth),
            status: "Open".into(),
            author: "PlanBOM".into(),
            priority: "Critical".into(),
            level_name: proj.level_name(c.level),
            overlap_mm: Some(c.depth),
            point_mm: Some(c.middle()),
            camera: Some(bcf_camera_for_box(c.lo, c.hi)),
            selection_guids,
            snapshot_png: vec![],
            comments: vec![],
            ifc_project: ifc_project.clone(),
            ifc_file: ifc_file.to_string(),
        }
    }).collect()
}

/// Rule 9 (10): one issue of the current 3D view, with the picked elements.
pub fn issue_of_view(proj: &crate::model::Project, cam: &crate::view3d::Cam3d, view_h_px: f32, picked: &[u64], ifc_file: &str) -> BcfIssue {
    let selection_guids = bcf_selection(proj, picked);
    let camera = bcf_camera_of_view(cam, view_h_px);
    let seed = format!("bcf:{}:VIEW:{:?}:{}", proj.guid, camera, selection_guids.join(","));
    BcfIssue {
        topic_guid: deterministic_uuid(&seed),
        topic_type: "Issue".into(),
        title: "현재 3D 시점".into(),
        description: String::new(),
        status: "Open".into(),
        author: "PlanBOM".into(),
        priority: "Normal".into(),
        level_name: String::new(),
        overlap_mm: None,
        point_mm: None,
        camera: Some(camera),
        selection_guids,
        snapshot_png: vec![],
        comments: vec![],
        ifc_project: ifc_spatial_guids(proj, "")[0].clone(),
        ifc_file: ifc_file.to_string(),
    }
}

fn xml_esc(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

fn build_stored_zip(entries: &[(&str, Vec<u8>)]) -> Result<Vec<u8>, String> {
    let refs: Vec<(&str, &[u8])> = entries.iter().map(|(n, b)| (*n, b.as_slice())).collect();
    // stage 5 O11: stamped with the export time, as the markup's CreationDate is
    crate::ziputil::build_stored_zip(&refs, crate::platform::unix_time_secs().map(crate::ziputil::ZipTime::from_unix))
}

fn bcf_xyz(tag: &str, v: [f64; 3], digits: usize) -> String {
    format!("    <{tag}>\n      <X>{:.digits$}</X>\n      <Y>{:.digits$}</Y>\n      <Z>{:.digits$}</Z>\n    </{tag}>\n", v[0], v[1], v[2])
}

/// Packages a slice of `BcfIssue` items into a BCF 2.1 `.bcfzip` byte archive.
/// Element order follows markup.xsd and visinfo.xsd of BCF 2.1.
/// Stage 5 O11: an error only for what a plain ZIP cannot hold.
pub fn export_bcf_zip(issues: &[BcfIssue]) -> Result<Vec<u8>, String> {
    // CreationDate and the comment Date are required by markup.xsd
    let now = export_time_stamp_now().ok_or_else(|| "시계가 1970년 이전이라 BCF 작성 시각을 쓸 수 없음".to_string())?;
    let mut entries: Vec<(String, Vec<u8>)> = Vec::new();
    entries.push((
        "bcf.version".to_string(),
        br#"<?xml version="1.0" encoding="UTF-8"?>
<Version VersionId="2.1" xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance">
  <DetailedVersion>2.1</DetailedVersion>
</Version>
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
        let mut desc = issue.description.clone();
        if !issue.level_name.is_empty() {
            desc.push_str(&format!(" | Level: {}", issue.level_name));
        }
        if let Some(d) = issue.overlap_mm {
            desc.push_str(&format!(" | Overlap: {d:.1} mm"));
        }
        if let Some([x, y, z]) = issue.point_mm {
            desc.push_str(&format!(" | Coord: ({x:.0}, {y:.0}, {z:.0}) mm"));
        }
        let desc = desc.trim_start_matches(" | ").to_string();
        let mut m = String::from("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<Markup>\n");
        // rule 9 (7): the IFC file the issue is about
        let proj_attr = if issue.ifc_project.len() == 22 { format!(" IfcProject=\"{}\"", xml_esc(&issue.ifc_project)) } else { String::new() };
        if !proj_attr.is_empty() || !issue.ifc_file.is_empty() {
            m.push_str(&format!("  <Header>\n    <File{proj_attr} isExternal=\"true\">\n"));
            if !issue.ifc_file.is_empty() {
                m.push_str(&format!("      <Filename>{}</Filename>\n", xml_esc(&issue.ifc_file)));
            }
            m.push_str("    </File>\n  </Header>\n");
        }
        m.push_str(&format!(
            "  <Topic Guid=\"{}\" TopicType=\"{}\" TopicStatus=\"{}\">\n    <Title>{}</Title>\n",
            xml_esc(&guid), xml_esc(&issue.topic_type), xml_esc(&issue.status), xml_esc(&issue.title)
        ));
        if !issue.priority.is_empty() {
            m.push_str(&format!("    <Priority>{}</Priority>\n", xml_esc(&issue.priority)));
        }
        m.push_str(&format!("    <Index>{idx}</Index>\n    <CreationDate>{now}</CreationDate>\n    <CreationAuthor>{}</CreationAuthor>\n", xml_esc(&issue.author)));
        if !desc.is_empty() {
            m.push_str(&format!("    <Description>{}</Description>\n", xml_esc(&desc)));
        }
        m.push_str("  </Topic>\n");
        for (k, (author, text)) in issue.comments.iter().enumerate() {
            m.push_str(&format!(
                "  <Comment Guid=\"{}\">\n    <Date>{now}</Date>\n    <Author>{}</Author>\n    <Comment>{}</Comment>\n",
                deterministic_uuid(&format!("comment:{guid}:{k}")), xml_esc(author), xml_esc(text)
            ));
            if issue.camera.is_some() {
                m.push_str(&format!("    <Viewpoint Guid=\"{vp_guid}\"/>\n"));
            }
            m.push_str("  </Comment>\n");
        }
        let Some(camera) = &issue.camera else {
            m.push_str("</Markup>\n");
            entries.push((format!("{guid}/markup.bcf"), m.into_bytes()));
            continue;
        };
        // rule 9 (6): a Snapshot only for a picture really drawn
        let snapshot = if issue.snapshot_png.is_empty() { "" } else { "\n    <Snapshot>snapshot.png</Snapshot>" };
        m.push_str(&format!("  <Viewpoints Guid=\"{vp_guid}\">\n    <Viewpoint>viewpoint.bcfv</Viewpoint>{snapshot}\n  </Viewpoints>\n</Markup>\n"));
        entries.push((format!("{guid}/markup.bcf"), m.into_bytes()));

        let mut v = format!("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<VisualizationInfo Guid=\"{vp_guid}\">\n  <Components>\n");
        if !issue.selection_guids.is_empty() {
            v.push_str("    <Selection>\n");
            for g in &issue.selection_guids {
                v.push_str(&format!("      <Component IfcGuid=\"{}\"/>\n", xml_esc(g)));
            }
            v.push_str("    </Selection>\n");
        }
        v.push_str("    <Visibility DefaultVisibility=\"true\"/>\n  </Components>\n");
        match camera {
            BcfCamera::Perspective { pos, dir, up, fov_deg } => {
                v.push_str("  <PerspectiveCamera>\n");
                v.push_str(&bcf_xyz("CameraViewPoint", *pos, 4));
                v.push_str(&bcf_xyz("CameraDirection", *dir, 6));
                v.push_str(&bcf_xyz("CameraUpVector", *up, 6));
                v.push_str(&format!("    <FieldOfView>{}</FieldOfView>\n  </PerspectiveCamera>\n", fov_deg.clamp(45.0, 60.0)));
            }
            BcfCamera::Orthogonal { pos, dir, up, view_to_world_scale } => {
                v.push_str("  <OrthogonalCamera>\n");
                v.push_str(&bcf_xyz("CameraViewPoint", *pos, 4));
                v.push_str(&bcf_xyz("CameraDirection", *dir, 6));
                v.push_str(&bcf_xyz("CameraUpVector", *up, 6));
                v.push_str(&format!("    <ViewToWorldScale>{view_to_world_scale:.4}</ViewToWorldScale>\n  </OrthogonalCamera>\n"));
            }
        }
        v.push_str("</VisualizationInfo>\n");
        entries.push((format!("{guid}/viewpoint.bcfv"), v.into_bytes()));
        if !issue.snapshot_png.is_empty() {
            entries.push((format!("{guid}/snapshot.png"), issue.snapshot_png.clone()));
        }
    }

    build_stored_zip(&entries.iter().map(|(k, v)| (k.as_str(), v.clone())).collect::<Vec<_>>())
}

// ---------------------------------------------------------------------------
// BCF 2.1 (.bcfzip) Reader (stage 5 O10: xmlmini element tree)
// ---------------------------------------------------------------------------

/// Stage 5 O10: a comment of a BCF topic. A comment points at one viewpoint at most.
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize)]
pub struct BcfComment {
    pub guid: String,
    pub date: String,
    pub author: String,
    pub comment: String,
    /// empty when the comment is not about a viewpoint
    pub viewpoint_guid: String,
}

/// Stage 5 O10: a viewpoint of a BCF topic. Lengths stay in metres, as in the file.
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize)]
pub struct BcfViewpoint {
    pub guid: String,
    /// the `.bcfv` file in the topic folder
    pub file: String,
    pub camera: Option<BcfCamera>,
    /// IFC GlobalIds of the selected elements
    pub selection: Vec<String>,
    pub visibility_default: Option<bool>,
    pub exceptions: Vec<String>,
    /// the picture's bytes (PNG or JPEG), empty when there is none or it was left out
    #[serde(skip)]
    pub snapshot: Vec<u8>,
}

/// Stage 5 O10: one BCF topic as read. Only shown and used to pick elements and
/// set the camera; no text of it is ever run as a command.
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize)]
pub struct BcfTopic {
    pub guid: String,
    pub topic_type: String,
    pub status: String,
    pub priority: String,
    pub title: String,
    pub author: String,
    pub date: String,
    pub modified_date: String,
    pub assigned_to: String,
    pub description: String,
    pub labels: Vec<String>,
    /// Header/File/@IfcProject of the first file named
    pub ifc_project: String,
    pub viewpoints: Vec<BcfViewpoint>,
    pub comments: Vec<BcfComment>,
}

/// Stage 5 O10: what a BCF file held.
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize)]
pub struct BcfImport {
    /// bcf.version VersionId (empty when there is none)
    pub version: String,
    pub topics: Vec<BcfTopic>,
    pub warnings: Vec<String>,
}

/// Limits of a BCF file read (stage 5 O10); ZIP limits are in [`crate::ziputil`].
pub const BCF_MAX_TOPICS: usize = 5_000;
pub const BCF_MAX_VIEWPOINTS: usize = 100;
pub const BCF_MAX_COMMENTS: usize = 1_000;
pub const BCF_MAX_COMPONENTS: usize = 100_000;
/// characters kept of a title, and of any other text
pub const BCF_MAX_TITLE: usize = 500;
pub const BCF_MAX_TEXT: usize = 20_000;
/// bytes and pixels of a picture
pub const BCF_MAX_IMAGE_BYTES: usize = 16 * 1024 * 1024;
pub const BCF_MAX_IMAGE_SIDE: u32 = 8192;

/// Width and height of a PNG or JPEG, read from its header.
fn image_size(b: &[u8]) -> Option<(u32, u32)> {
    if b.len() >= 24 && b[..8] == *b"\x89PNG\r\n\x1a\n" && b[12..16] == *b"IHDR" {
        let be = |k: usize| u32::from_be_bytes([b[k], b[k + 1], b[k + 2], b[k + 3]]);
        return Some((be(16), be(20)));
    }
    if b.len() >= 4 && b[0] == 0xFF && b[1] == 0xD8 {
        let mut i = 2;
        while i + 9 < b.len() {
            if b[i] != 0xFF {
                return None;
            }
            let m = b[i + 1];
            let len = u16::from_be_bytes([b[i + 2], b[i + 3]]) as usize;
            if matches!(m, 0xC0..=0xC3 | 0xC5..=0xC7 | 0xC9..=0xCB | 0xCD..=0xCF) {
                let h = u16::from_be_bytes([b[i + 5], b[i + 6]]) as u32;
                let w = u16::from_be_bytes([b[i + 7], b[i + 8]]) as u32;
                return Some((w, h));
            }
            i += 2 + len;
        }
    }
    None
}

struct BcfLimits<'a> {
    warnings: &'a mut Vec<String>,
    said: std::collections::BTreeSet<&'static str>,
}

impl BcfLimits<'_> {
    fn once(&mut self, key: &'static str, text: String) {
        if self.said.insert(key) {
            self.warnings.push(text);
        }
    }
    fn text(&mut self, s: String, max: usize) -> String {
        if s.chars().count() <= max {
            return s;
        }
        self.once("text", format!("긴 글은 {max}자까지만 읽음"));
        s.chars().take(max).collect()
    }
}

fn bcf_xyz_of(n: &crate::xmlmini::XNode, name: &str) -> Option<[f64; 3]> {
    let v = n.child(name)?;
    let k = |c: &str| v.text_of(c).parse::<f64>().ok().filter(|x| x.is_finite());
    Some([k("X")?, k("Y")?, k("Z")?])
}

fn bcf_camera_of(v: &crate::xmlmini::XNode) -> Option<BcfCamera> {
    let num = |n: &crate::xmlmini::XNode, c: &str| n.text_of(c).parse::<f64>().ok().filter(|x| x.is_finite());
    if let Some(c) = v.child("PerspectiveCamera") {
        return Some(BcfCamera::Perspective { pos: bcf_xyz_of(c, "CameraViewPoint")?, dir: bcf_xyz_of(c, "CameraDirection")?, up: bcf_xyz_of(c, "CameraUpVector")?, fov_deg: num(c, "FieldOfView").unwrap_or(60.0) });
    }
    let c = v.child("OrthogonalCamera")?;
    Some(BcfCamera::Orthogonal { pos: bcf_xyz_of(c, "CameraViewPoint")?, dir: bcf_xyz_of(c, "CameraDirection")?, up: bcf_xyz_of(c, "CameraUpVector")?, view_to_world_scale: num(c, "ViewToWorldScale")? })
}

fn bcf_guids(n: Option<&crate::xmlmini::XNode>, lim: &mut BcfLimits) -> Vec<String> {
    let Some(n) = n else { return vec![] };
    let all: Vec<String> = n.all("Component").filter_map(|c| c.attr("IfcGuid")).map(|g| g.trim().to_string()).filter(|g| !g.is_empty()).collect();
    if all.len() > BCF_MAX_COMPONENTS {
        lim.once("components", format!("한 시점의 요소는 {BCF_MAX_COMPONENTS}개까지만 읽음"));
    }
    all.into_iter().take(BCF_MAX_COMPONENTS).collect()
}

/// 5A-3 (review, later 12): the text of an XML entry. BCF files are UTF-8; a
/// UTF-16 one (a byte order mark, or a zero byte in the first two) is said to
/// be an encoding that is not read, instead of failing later on its bytes.
fn bcf_utf8(b: &[u8]) -> Result<std::borrow::Cow<'_, str>, String> {
    if b.starts_with(&[0xFF, 0xFE]) || b.starts_with(&[0xFE, 0xFF]) || (b.len() >= 2 && (b[0] == 0 || b[1] == 0)) {
        return Err("UTF-16 글은 읽지 않음 (UTF-8만 읽음)".into());
    }
    Ok(String::from_utf8_lossy(b))
}

/// Stage 5 O10: read a BCF 2.1 file (`.bcfzip`). A topic is the folder of an
/// entry whose last name is `markup.bcf`, at any depth; other folders
/// (Documents, ...) are left alone. Entries that cannot be read are left out
/// with a warning. No topic at all is an error.
pub fn import_bcf(bytes: &[u8]) -> Result<BcfImport, String> {
    let want = |name: &str| {
        let n = name.to_ascii_lowercase();
        n.ends_with("bcf.version") || n.ends_with("markup.bcf") || n.ends_with(".bcfv") || n.ends_with(".png") || n.ends_with(".jpg") || n.ends_with(".jpeg")
    };
    let (entries, mut warnings) = crate::ziputil::extract_zip_lenient(bytes, want)?;
    // topics in the order of the file
    let order: Vec<String> = entries.iter().map(|(n, _)| n.replace('\\', "/")).collect();
    let files: std::collections::HashMap<String, Vec<u8>> = entries.into_iter().map(|(n, b)| (n.replace('\\', "/"), b)).collect();
    let mut lim = BcfLimits { warnings: &mut warnings, said: Default::default() };
    let last = |n: &str| n.rsplit('/').next().unwrap_or(n).to_ascii_lowercase();
    // the shallowest bcf.version
    let version_file = files.iter().filter(|(n, _)| last(n) == "bcf.version").min_by_key(|(n, _)| (n.matches('/').count(), n.to_string()));
    // 5A later (review 5A-3b, 8-4): a bcf.version in UTF-16 is told as such, not as no version
    let version_utf16 = version_file.is_some_and(|(_, b)| bcf_utf8(b).is_err());
    let version = version_file
        .and_then(|(_, b)| crate::xmlmini::parse(&bcf_utf8(b).ok()?).ok())
        .and_then(|x| x.attr("VersionId").map(str::to_string))
        .unwrap_or_default();
    if version != "2.1" {
        let what = if version_utf16 {
            "bcf.version이 UTF-16이라 읽지 못함"
        } else if version.is_empty() {
            "버전 없음"
        } else {
            &version
        };
        lim.once("version", format!("2.1만 확인함 (이 파일: {what})"));
    }
    let mut topics = vec![];
    for name in order.iter().filter(|n| last(n) == "markup.bcf") {
        let data = &files[name];
        if topics.len() >= BCF_MAX_TOPICS {
            lim.once("topics", format!("이슈는 {BCF_MAX_TOPICS}개까지만 읽음"));
            break;
        }
        let folder = &name[..name.len() - "markup.bcf".len()];
        let xml = match bcf_utf8(data).and_then(|s| crate::xmlmini::parse(&s)) {
            Ok(x) if x.name == "Markup" => x,
            Ok(x) => {
                lim.warnings.push(format!("{name}: 최상위가 {}라 뺌", x.name));
                continue;
            }
            Err(e) => {
                lim.warnings.push(format!("{name}: 읽지 못해 뺌 ({e})"));
                continue;
            }
        };
        let Some(t) = xml.child("Topic") else {
            lim.warnings.push(format!("{name}: Topic 없음"));
            continue;
        };
        let text = |lim: &mut BcfLimits, n: &crate::xmlmini::XNode, k: &str| lim.text(n.text_of(k), BCF_MAX_TEXT);
        let folder_guid = folder.trim_end_matches('/').rsplit('/').next().unwrap_or("").to_string();
        let mut topic = BcfTopic {
            guid: t.attr("Guid").map(str::to_string).filter(|g| !g.is_empty()).unwrap_or(folder_guid),
            topic_type: t.attr("TopicType").unwrap_or("").to_string(),
            status: t.attr("TopicStatus").unwrap_or("").to_string(),
            priority: text(&mut lim, t, "Priority"),
            title: lim.text(t.text_of("Title"), BCF_MAX_TITLE),
            author: text(&mut lim, t, "CreationAuthor"),
            date: text(&mut lim, t, "CreationDate"),
            modified_date: text(&mut lim, t, "ModifiedDate"),
            assigned_to: text(&mut lim, t, "AssignedTo"),
            // the topic's own Description, not a document's
            description: text(&mut lim, t, "Description"),
            // 2.1: one Labels per label; 3.0: Labels/Label
            labels: t.all("Labels").map(|l| l.text.trim().to_string()).chain(t.all("Labels").flat_map(|l| l.all("Label")).map(|l| l.text.trim().to_string())).filter(|l| !l.is_empty()).collect(),
            ifc_project: xml.path(&["Header", "File"]).and_then(|f| f.attr("IfcProject")).unwrap_or("").to_string(),
            ..Default::default()
        };
        // 2.1: Markup/Comment; 3.0 (5A-3, review later 3): Topic/Comments/Comment
        for c in xml.all("Comment").chain(t.all("Comments").flat_map(|c| c.all("Comment"))) {
            if topic.comments.len() >= BCF_MAX_COMMENTS {
                lim.once("comments", format!("한 이슈의 댓글은 {BCF_MAX_COMMENTS}개까지만 읽음"));
                break;
            }
            topic.comments.push(BcfComment {
                guid: c.attr("Guid").unwrap_or("").to_string(),
                date: text(&mut lim, c, "Date"),
                author: text(&mut lim, c, "Author"),
                comment: text(&mut lim, c, "Comment"),
                viewpoint_guid: c.child("Viewpoint").and_then(|v| v.attr("Guid")).unwrap_or("").to_string(),
            });
        }
        // the viewpoints named in the markup; an old file may only have viewpoint.bcfv
        // 2.1: Markup/Viewpoints, one per viewpoint; 3.0: Topic/Viewpoints/ViewPoint
        let mut named: Vec<(String, String, String)> = xml
            .all("Viewpoints")
            .chain(t.all("Viewpoints").flat_map(|v| v.all("ViewPoint")))
            .map(|v| (v.attr("Guid").unwrap_or("").to_string(), v.text_of("Viewpoint"), v.text_of("Snapshot")))
            .collect();
        if named.is_empty() && files.contains_key(&format!("{folder}viewpoint.bcfv")) {
            named.push((String::new(), "viewpoint.bcfv".into(), if files.contains_key(&format!("{folder}snapshot.png")) { "snapshot.png".into() } else { String::new() }));
        }
        for (guid, file, snap) in named {
            if topic.viewpoints.len() >= BCF_MAX_VIEWPOINTS {
                lim.once("viewpoints", format!("한 이슈의 시점은 {BCF_MAX_VIEWPOINTS}개까지만 읽음"));
                break;
            }
            let mut vp = BcfViewpoint { guid, file: file.clone(), ..Default::default() };
            // a name with a folder in it is not looked up: only files of this topic
            if !file.is_empty() && !file.contains(['/', '\\']) {
                match files.get(&format!("{folder}{file}")).map(|b| bcf_utf8(b).and_then(|s| crate::xmlmini::parse(&s))) {
                    Some(Ok(v)) => {
                        if vp.guid.is_empty() {
                            vp.guid = v.attr("Guid").unwrap_or("").to_string();
                        }
                        vp.camera = bcf_camera_of(&v);
                        vp.selection = bcf_guids(v.path(&["Components", "Selection"]), &mut lim);
                        let vis = v.path(&["Components", "Visibility"]);
                        vp.visibility_default = vis.and_then(|x| x.attr("DefaultVisibility")).map(|d| d == "true" || d == "1");
                        vp.exceptions = bcf_guids(vis.and_then(|x| x.child("Exceptions")), &mut lim);
                    }
                    Some(Err(e)) => lim.warnings.push(format!("{folder}{file}: 읽지 못함 ({e})")),
                    None => lim.warnings.push(format!("{folder}{file}: 파일에 없음")),
                }
            }
            if !snap.is_empty() && !snap.contains(['/', '\\']) {
                if let Some(b) = files.get(&format!("{folder}{snap}")) {
                    match image_size(b) {
                        _ if b.len() > BCF_MAX_IMAGE_BYTES => lim.once("image", format!("그림은 {} MB까지만 읽음", BCF_MAX_IMAGE_BYTES >> 20)),
                        Some((w, h)) if w <= BCF_MAX_IMAGE_SIDE && h <= BCF_MAX_IMAGE_SIDE && w > 0 && h > 0 => vp.snapshot = b.clone(),
                        Some(_) => lim.once("image", format!("그림은 {BCF_MAX_IMAGE_SIDE}x{BCF_MAX_IMAGE_SIDE}까지만 읽음")),
                        None => lim.once("image-kind", "PNG나 JPEG가 아닌 그림은 뺌".to_string()),
                    }
                }
            }
            topic.viewpoints.push(vp);
        }
        topics.push(topic);
    }
    if topics.is_empty() {
        // 5A-3 (review, later 2): when markup.bcf files were left out (a limit,
        // a password, too deep), the reasons go with the error
        let why: Vec<&String> = warnings.iter().filter(|w| !w.starts_with("2.1만 확인함")).collect();
        if why.is_empty() {
            return Err("BCF 이슈가 없음 (markup.bcf가 있는 폴더 없음)".into());
        }
        let shown: Vec<&str> = why.iter().take(5).map(|w| w.as_str()).collect();
        let more = if why.len() > 5 { format!(" 외 {}건", why.len() - 5) } else { String::new() };
        return Err(format!("BCF 이슈가 없음 (읽은 markup.bcf 없음). 뺀 까닭: {}{more}", shown.join("; ")));
    }
    Ok(BcfImport { version, topics, warnings })
}

/// The MCP form of a topic: viewpoints with camera numbers in millimetres.
pub fn bcf_topic_json(t: &BcfTopic) -> serde_json::Value {
    let mm = |v: &[f64; 3]| serde_json::json!(v.map(|c| (c * 1000.0 * 10.0).round() / 10.0));
    let vps: Vec<serde_json::Value> = t.viewpoints.iter().map(|v| {
        let mut j = serde_json::json!({"guid": v.guid, "file": v.file, "selected_guids": v.selection,
            "visibility_default": v.visibility_default, "exceptions": v.exceptions, "has_snapshot": !v.snapshot.is_empty()});
        match &v.camera {
            Some(BcfCamera::Perspective { pos, dir, up, fov_deg }) => {
                j["camera"] = serde_json::json!({"kind": "perspective", "camera_pos_mm": mm(pos), "camera_dir": dir, "camera_up": up, "field_of_view_deg": fov_deg});
            }
            Some(BcfCamera::Orthogonal { pos, dir, up, view_to_world_scale }) => {
                j["camera"] = serde_json::json!({"kind": "orthogonal", "camera_pos_mm": mm(pos), "camera_dir": dir, "camera_up": up, "view_to_world_scale_m": view_to_world_scale});
            }
            None => j["camera"] = serde_json::Value::Null,
        }
        j
    }).collect();
    serde_json::json!({"guid": t.guid, "topic_type": t.topic_type, "status": t.status, "priority": t.priority, "title": t.title,
        "author": t.author, "date": t.date, "modified_date": t.modified_date, "assigned_to": t.assigned_to, "description": t.description,
        "labels": t.labels, "ifc_project": t.ifc_project, "viewpoints": vps, "comments": t.comments})
}

/// Stage 5 O10 (8): the 3D view camera of a BCF camera. pitch = asin(-dir.z),
/// yaw = atan2(-dir.y, -dir.x); looking straight up or down, yaw = atan2(-up.y, -up.x).
/// The target is the middle of `box_mm` (the found elements' box) brought onto the
/// line of sight, else 10 m in front. Scale: perspective, view width px over
/// 2*D*tan(FOV/2) with D in mm; orthogonal, view height px over the view height in mm.
pub fn cam3d_of_bcf(cam: &BcfCamera, box_mm: Option<([f32; 3], [f32; 3])>, view_w_px: f32, view_h_px: f32) -> crate::view3d::Cam3d {
    let (pos, dir, up) = match cam {
        BcfCamera::Perspective { pos, dir, up, .. } | BcfCamera::Orthogonal { pos, dir, up, .. } => (*pos, v_unit(*dir), *up),
    };
    let pos_mm = pos.map(|c| c * 1000.0);
    // 5A-3 (review, later 5): the 3D view keeps its pitch in PITCH_MIN..PITCH_MAX.
    // Looking straight down the screen up is -eye, so yaw = atan2(-up.y, -up.x);
    // looking straight up it is +eye, so yaw = atan2(up.y, up.x). Taking the
    // first for both turned a view from below by pi.
    let pitch = (-dir[2]).clamp(-1.0, 1.0).asin().clamp(crate::view3d::PITCH_MIN as f64, crate::view3d::PITCH_MAX as f64);
    let yaw = if dir[0].abs() < 1e-9 && dir[1].abs() < 1e-9 {
        if dir[2] < 0.0 { (-up[1]).atan2(-up[0]) } else { up[1].atan2(up[0]) }
    } else {
        (-dir[1]).atan2(-dir[0])
    };
    let center_mm = box_mm.map(|(lo, hi)| [0, 1, 2].map(|k| (lo[k] as f64 + hi[k] as f64) * 0.5));
    let mut along = center_mm.map_or(10_000.0, |c| (0..3).map(|i| (c[i] - pos_mm[i]) * dir[i]).sum::<f64>());
    // 5A-3b: a clash camera looks at the clash box, not at the middle of the two
    // elements (a long wall and a column). Where the line of sight crosses the
    // elements' box, the target stays on that part of the line, so the 3D view
    // turns about a point of the elements and the plan is centred on them.
    if let Some((lo, hi)) = box_mm {
        let (mut t0, mut t1) = (f64::NEG_INFINITY, f64::INFINITY);
        for i in 0..3 {
            let (a, b) = (lo[i] as f64 - 1.0, hi[i] as f64 + 1.0);
            if dir[i].abs() < 1e-12 {
                if pos_mm[i] < a || pos_mm[i] > b {
                    (t0, t1) = (1.0, 0.0);
                }
            } else {
                let (u, v) = ((a - pos_mm[i]) / dir[i], (b - pos_mm[i]) / dir[i]);
                (t0, t1) = (t0.max(u.min(v)), t1.min(u.max(v)));
            }
        }
        if t0 <= t1 {
            along = along.clamp(t0, t1);
        }
    }
    let target = [0, 1, 2].map(|i| pos_mm[i] + dir[i] * along);
    let scale = match cam {
        BcfCamera::Perspective { fov_deg, .. } => {
            let fov = if *fov_deg > 0.0 && *fov_deg < 180.0 { *fov_deg } else { 60.0 };
            view_w_px as f64 / (2.0 * along.abs().max(1.0) * (fov.to_radians() * 0.5).tan())
        }
        BcfCamera::Orthogonal { view_to_world_scale, .. } => view_h_px as f64 / (view_to_world_scale.max(1e-6) * 1000.0),
    };
    crate::view3d::Cam3d { yaw: yaw as f32, pitch: pitch as f32, target: crate::view3d::v3(target[0] as f32, target[1] as f32, target[2] as f32), scale: (scale as f32).clamp(0.0002, 5.0) }
}

/// Stage 5 O10 (7): the elements of this model a topic's viewpoint names, and
/// what to tell about it (missing elements, another project).
pub fn bcf_attach(proj: &crate::model::Project, topic: &BcfTopic, vp: usize) -> (Vec<u64>, Vec<String>) {
    let by_guid: std::collections::HashMap<String, u64> = proj.elements.iter().map(|e| (element_guid(proj, e), e.id)).collect();
    let mut found = vec![];
    let mut missing = 0;
    if let Some(v) = topic.viewpoints.get(vp) {
        for g in &v.selection {
            match by_guid.get(g) {
                Some(&id) if !found.contains(&id) => found.push(id),
                Some(_) => {}
                None => missing += 1,
            }
        }
    }
    let mut notes = vec![];
    if missing > 0 {
        notes.push(format!("이 모델에 없는 요소 {missing}개"));
    }
    if !topic.ifc_project.is_empty() && !proj.guid.is_empty() && topic.ifc_project != ifc_spatial_guids(proj, "")[0] {
        notes.push("다른 프로젝트의 이슈일 수 있음".to_string());
    }
    (found, notes)
}

// ---------------------------------------------------------------------------
// COBie 2.4 Required 8-Sheet Export (CSV / JSON / ZIP)
// ---------------------------------------------------------------------------

/// Stage 5 O7: the summary of a COBie export (see [`crate::cobie`]).
pub use crate::cobie::Cobie24Summary;

/// COBie value for "not known": written instead of inventing asset data.
pub const COBIE_NA: &str = "n/a";

/// `YYYY-MM-DDTHH:MM:SSZ` (UTC) for seconds since 1970, for COBie `CreatedOn`
/// and the IFC, STEP and BCF time stamps.
pub fn iso8601_utc_from_unix(secs: i64) -> String {
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    // Civil-from-days (Howard Hinnant), proleptic Gregorian calendar.
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z",
        rem / 3600,
        (rem % 3600) / 60,
        rem % 60
    )
}

/// COBie `CreatedOn` for an export made now: the platform clock, or `n/a` without one.
pub fn cobie_created_on_now() -> String {
    export_time_stamp_now().unwrap_or_else(|| COBIE_NA.to_string())
}

/// UTC time of an export made now (`...Z`), or `None` without a platform clock.
/// Used for the IFC and STEP `FILE_NAME` and the BCF `CreationDate`.
pub fn export_time_stamp_now() -> Option<String> {
    crate::platform::unix_time_secs().map(iso8601_utc_from_unix)
}

/// `created_on` is the export time chosen by the caller (see [`cobie_created_on_now`]);
/// an empty string is written as `n/a`.
/// Routing tags copied to the COBie Attribute sheet: `(tag, attribute name, description)`.
pub(crate) const COBIE_TAG_ATTRS: [(&str, &str, &str); 3] = [
    ("Q", "RouteFlow", "Flow used when the route was sized"),
    ("A", "CableArea", "Cable cross-section used when the tray was sized"),
    ("HEADS", "SprinklerHeads", "Sprinkler heads downstream of the pipe"),
];

/// COBie Component description from the family, size and system; the note is left out
/// because it holds calculation tags (`AUTOROUTE Q=..`, `RISER ..`, `ZONE=`).
pub(crate) fn cobie_description(el: &Element) -> String {
    let sys = match &el.kind {
        Kind::Duct { sys, .. } | Kind::Terminal { sys, .. } => format!(" {sys:?}"),
        Kind::Pipe { sys, .. } => format!(" {sys:?}"),
        // 4C W2: a power tray keeps its old description
        Kind::Tray { sys: crate::model::TraySys::Comm, .. } => " Comm".to_string(),
        _ => String::new(),
    };
    with_user_note(format!("{} {}{sys}", el.family_name(), el.type_name()).trim().to_string(), &el.note)
}

/// `desc` with the words a person wrote in `note` after ` - ` (deliverables-2).
pub(crate) fn with_user_note(desc: String, note: &str) -> String {
    let user = user_note(note);
    if user.is_empty() { desc } else { format!("{desc} - {user}") }
}

/// The part of a note a person wrote: the tags the program writes are dropped
/// (`AUTOROUTE`, `KEY=value`, `TIE_IN:name`, the heads of `RISER L1->L2 FP`,
/// `BWO wall=#..`, `BWO-SLAB risers`, `BWO-SHAFT-Ln`, `NWD file #id`, `IFC`).
pub(crate) fn user_note(note: &str) -> String {
    let t: Vec<&str> = note.split_whitespace().collect();
    let first = t.first().copied().unwrap_or("");
    let second = t.get(1).copied().unwrap_or("");
    let head = match first {
        "RISER" if second.contains("->") => 3,
        "NWD" if t.get(2).is_some_and(|w| w.starts_with('#')) => 3,
        "BWO-SLAB" if second == "risers" => 2,
        "AUTOROUTE" if matches!(second, "DUCT" | "PIPE" | "TRAY" | "HEADS") => 2,
        "AUTOROUTE" | "BWO-SLAB" | "BWO" | "IFC" => 1,
        h if h.starts_with("BWO-SHAFT-L") => 1,
        _ => 0,
    };
    let bwo = first == "BWO";
    let is_tag = |w: &str| {
        let Some(k) = w.find(['=', ':']) else { return false };
        let key = &w[..k];
        (!key.is_empty() && key.chars().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_') && key.starts_with(|c: char| c.is_ascii_uppercase()))
            || (bwo && matches!(key, "wall" | "svc"))
    };
    t.iter().skip(head.min(t.len())).filter(|w| !is_tag(w)).copied().collect::<Vec<_>>().join(" ")
}

/// Stage 5 O7: the 10 sheets and their summary (see [`crate::cobie`]).
pub fn collect_cobie24_sheets(proj: &Project, project_name: &str, created_on: &str) -> (Cobie24Summary, Vec<crate::cobie::Sheet>) {
    crate::cobie::collect_cobie24_sheets(proj, project_name, created_on)
}

fn cobie_csvs(sheets: &[crate::cobie::Sheet]) -> Vec<(String, String)> {
    // stage 5 O12: written by csv_file (U+FEFF, csv_text cells)
    sheets.iter().map(|s| (format!("cobie_{}.csv", s.name), crate::model::csv_file(&s.headers(), &s.rows))).collect()
}

fn cobie_json(summary: &Cobie24Summary, sheets: &[crate::cobie::Sheet]) -> String {
    let mut sheet_map = serde_json::Map::new();
    for s in sheets {
        let arr: Vec<serde_json::Value> = s
            .rows
            .iter()
            .map(|row| serde_json::Value::Object(s.cols.iter().zip(row).map(|(c, v)| (c.name.to_string(), serde_json::Value::String(v.clone()))).collect()))
            .collect();
        sheet_map.insert(s.name.to_string(), serde_json::Value::Array(arr));
    }
    let root = serde_json::json!({
        "standard": "COBie 2.4",
        "summary": summary,
        "sheets": sheet_map,
    });
    serde_json::to_string_pretty(&root).unwrap_or_else(|_| "{}".to_string())
}

/// The 10 COBie 2.4 sheets as CSV `(file name, text)`.
pub fn export_cobie24_csvs(proj: &Project, project_name: &str, created_on: &str) -> Vec<(String, String)> {
    cobie_csvs(&collect_cobie24_sheets(proj, project_name, created_on).1)
}

/// Stage 5 O12: the summary, the JSON and the 10 CSV sheets from one pass (delivery package).
pub fn export_cobie24_all(proj: &Project, project_name: &str, created_on: &str) -> (Cobie24Summary, String, Vec<(String, String)>) {
    let (summary, sheets) = collect_cobie24_sheets(proj, project_name, created_on);
    let json = cobie_json(&summary, &sheets);
    (summary, json, cobie_csvs(&sheets))
}

/// The 10 COBie 2.4 sheets and the summary as one JSON text.
pub fn export_cobie24_json(proj: &Project, project_name: &str, created_on: &str) -> (Cobie24Summary, String) {
    let (summary, sheets) = collect_cobie24_sheets(proj, project_name, created_on);
    let json = cobie_json(&summary, &sheets);
    (summary, json)
}

/// The 10 CSV sheets and `cobie-2.4.json` in a Stored ZIP, all from one pass.
/// Stage 5 O11: the entries are stamped with `created_on` (`YYYY-MM-DDTHH:MM:SS`; other
/// text: 1980-01-01); an error only for what a plain ZIP cannot hold.
pub fn export_cobie24_zip(proj: &Project, project_name: &str, created_on: &str) -> Result<Vec<u8>, String> {
    let (summary, sheets) = collect_cobie24_sheets(proj, project_name, created_on);
    let mut entries: Vec<(String, Vec<u8>)> = cobie_csvs(&sheets).into_iter().map(|(n, c)| (n, c.into_bytes())).collect();
    entries.push(("cobie-2.4.json".to_string(), cobie_json(&summary, &sheets).into_bytes()));
    let refs: Vec<(&str, &[u8])> = entries.iter().map(|(k, v)| (k.as_str(), v.as_slice())).collect();
    crate::ziputil::build_stored_zip(&refs, crate::ziputil::ZipTime::from_iso(created_on))
}

// ---------------------------------------------------------------------------
// In-App OpenBIM Dialog Helper
// ---------------------------------------------------------------------------

/// What the OpenBIM window asks the App to do (stage 5 O8, O10).
#[derive(Clone, Debug, PartialEq)]
pub enum OpenBimAction {
    /// keep this contact and site in the project
    SetCobie(crate::model::CobieInfo),
    ExportCobie,
    /// the score card defects as BCF issues
    ExportBcf,
    /// the current 3D view and the picked elements as one BCF issue
    ExportBcfView,
    /// stage 5 O10: read a BCF file and list its issues
    OpenBcf,
    /// open an IFC file as the project (asks first, like opening a project)
    OpenIfc,
    ExportIfc,
    /// show issue `i` of the list at its viewpoint `v`
    ShowIssue(usize, usize),
}

/// Stage 5 O10: the BCF file read in this session. It is not saved in the project.
#[derive(Clone, Debug, Default)]
pub struct BcfState {
    pub file: String,
    pub import: Option<BcfImport>,
    /// (issue, viewpoint) last shown
    pub picked: Option<(usize, usize)>,
    /// what was said about the issue last shown (missing elements, other project)
    pub notes: Vec<String>,
}

/// UI state of the in-app OpenBIM window (IFC4, BCF 2.1, COBie 2.4).
#[derive(Clone, Debug, Default)]
pub struct OpenBimUi {
    pub open: bool,
    pub last_status: String,
    /// the contact being edited, and the project value it was read from
    contact: crate::model::CobieInfo,
    contact_src: crate::model::CobieInfo,
}

impl OpenBimUi {
    pub fn show(&mut self, ctx: &egui::Context, proj: &Project, bcf: &BcfState) -> Option<OpenBimAction> {
        if !self.open {
            return None;
        }
        if self.contact_src != proj.cobie {
            self.contact = proj.cobie.clone();
            self.contact_src = proj.cobie.clone();
        }
        let mut act = None;
        let mut open = self.open;
        egui::Window::new(t("OpenBIM 교환 (IFC4 / BCF 2.1 / COBie 2.4)", "OpenBIM Exchange (IFC4 / BCF 2.1 / COBie 2.4)"))
            .open(&mut open)
            .resizable(false)
            .default_width(420.0)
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
                ui.separator();
                ui.label(egui::RichText::new(t("COBie 연락처와 대지 (사람이 넣는 값)", "COBie contact and site (entered by a person)")).strong());
                egui::Grid::new("cobie_contact").num_columns(2).show(ui, |ui| {
                    let c = &mut self.contact;
                    for (label, v) in [
                        (t("이메일", "Email"), &mut c.email),
                        (t("회사", "Company"), &mut c.company),
                        (t("전화", "Phone"), &mut c.phone),
                        (t("분류", "Category"), &mut c.category),
                        (t("대지 이름", "Site name"), &mut c.site_name),
                    ] {
                        ui.label(label);
                        ui.text_edit_singleline(v);
                        ui.end_row();
                    }
                });
                if !self.contact.email.trim().is_empty() && self.contact.valid_email().is_none() {
                    ui.colored_label(egui::Color32::from_rgb(0xB0, 0x50, 0x00), t("이메일 형식이 맞지 않습니다 (이름@주소.도메인).", "Not an email address (name@host.domain)."));
                }
                ui.checkbox(&mut self.contact.include_segments, t("덕트, 배관, 트레이 조각도 Component로 (끄면 조각끼리의 Connection도 빠짐)", "Also list duct, pipe and tray pieces (off: their connections are left out too)"));
                ui.horizontal(|ui| {
                    if ui.add_enabled(self.contact != proj.cobie, egui::Button::new(t("연락처 적용", "Apply contact"))).clicked() {
                        act = Some(OpenBimAction::SetCobie(self.contact.clone()));
                    }
                    if ui.button(t("COBie 내보내기 (ZIP)...", "Export COBie (ZIP)...")).clicked() {
                        act = Some(OpenBimAction::ExportCobie);
                    }
                });
                ui.separator();
                ui.label(egui::RichText::new(t("BCF 2.1 이슈", "BCF 2.1 issues")).strong());
                ui.horizontal(|ui| {
                    if ui.button(t("IFC 열기...", "Open IFC...")).clicked() {
                        act = Some(OpenBimAction::OpenIfc);
                    }
                    if ui.button(t("IFC 내보내기...", "Export IFC...")).clicked() {
                        act = Some(OpenBimAction::ExportIfc);
                    }
                    if ui.button(t("BCF 열기...", "Open BCF...")).clicked() {
                        act = Some(OpenBimAction::OpenBcf);
                    }
                });
                ui.horizontal(|ui| {
                    if ui.button(t("점수표 결함을 BCF로...", "Score card defects to BCF...")).clicked() {
                        act = Some(OpenBimAction::ExportBcf);
                    }
                    if ui.button(t("현재 3D 시점을 BCF로...", "Current 3D view to BCF...")).clicked() {
                        act = Some(OpenBimAction::ExportBcfView);
                    }
                });
                if let Some(imp) = &bcf.import {
                    if let Some(a) = bcf_list(ui, bcf, imp) {
                        act = Some(a);
                    }
                }
                if !self.last_status.is_empty() {
                    ui.separator();
                    ui.label(&self.last_status);
                }
            });
        self.open = open;
        act
    }
}

/// Stage 5 O10 (6): the issues of the BCF file read: title, status, priority,
/// date and element count. The file's text is only shown.
fn bcf_list(ui: &mut egui::Ui, bcf: &BcfState, imp: &BcfImport) -> Option<OpenBimAction> {
    let mut act = None;
    ui.separator();
    ui.label(egui::RichText::new(format!("{} ({} {}, BCF {})", bcf.file, t("이슈", "issues"), imp.topics.len(), if imp.version.is_empty() { "?" } else { &imp.version })).strong());
    for w in imp.warnings.iter().take(5) {
        ui.colored_label(egui::Color32::from_rgb(0xB0, 0x50, 0x00), w);
    }
    if imp.warnings.len() > 5 {
        ui.label(egui::RichText::new(format!("{} {}", t("경고 더", "more warnings"), imp.warnings.len() - 5)).color(theme::TEXT_DIM));
    }
    egui::ScrollArea::vertical().max_height(220.0).auto_shrink([false, true]).show(ui, |ui| {
        egui::Grid::new("bcf_topics").num_columns(6).striped(true).show(ui, |ui| {
            for h in [t("제목", "Title"), t("상태", "Status"), t("우선순위", "Priority"), t("날짜", "Date"), t("요소", "Elements"), t("시점", "Views")] {
                ui.label(egui::RichText::new(h).color(theme::TEXT_DIM));
            }
            ui.end_row();
            for (i, tp) in imp.topics.iter().enumerate() {
                let picked = bcf.picked.map(|p| p.0) == Some(i);
                let title: String = if tp.title.chars().count() > 40 { tp.title.chars().take(40).chain("...".chars()).collect() } else { tp.title.clone() };
                if ui.selectable_label(picked, if title.is_empty() { t("(제목 없음)", "(no title)").to_string() } else { title }).clicked() {
                    act = Some(OpenBimAction::ShowIssue(i, 0));
                }
                ui.label(&tp.status);
                ui.label(&tp.priority);
                ui.label(tp.date.chars().take(10).collect::<String>());
                ui.label(tp.viewpoints.first().map_or(0, |v| v.selection.len()).to_string());
                ui.horizontal(|ui| {
                    for v in 0..tp.viewpoints.len().min(6) {
                        if ui.small_button((v + 1).to_string()).clicked() {
                            act = Some(OpenBimAction::ShowIssue(i, v));
                        }
                    }
                });
                ui.end_row();
            }
        });
    });
    if let Some((i, _)) = bcf.picked {
        if let Some(tp) = imp.topics.get(i) {
            if !tp.description.is_empty() {
                ui.label(tp.description.chars().take(300).collect::<String>());
            }
            for c in tp.comments.iter().take(5) {
                ui.label(egui::RichText::new(format!("{}: {}", c.author, c.comment.chars().take(200).collect::<String>())).color(theme::TEXT_DIM));
            }
        }
        for n in &bcf.notes {
            ui.colored_label(egui::Color32::from_rgb(0xB0, 0x50, 0x00), n);
        }
    }
    act
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Cat;

    #[test]
    fn step_boundaries_keep_escaped_quotes_comments_and_multiline_properties() {
        let text = "header; /* ; */ dA\r\nTa; #1 = iFc/**/Wall('a;''b/*;*/한글',\r\n$); \
                    #2=IFCTEXT('left\r\nright'); #3=ifcLine(1/* xx; */2); \
                    EndSec; #4=IFCIGNORE();";
        let items = parse_step_entities(text).unwrap();
        assert_eq!(items.len(), 3);
        assert_eq!(items[&1].name, "IFCWALL");
        assert_eq!(items[&1].args, "'a;''b/*;*/한글',$");
        assert_eq!(items[&2].args, "'leftright'");
        assert_eq!(items[&3].args, "12");
        assert_eq!(crate::p21::statements("/*a*/;a;;b/*unterminated").rows, ["", "a", "", "b"]);
        assert_eq!(crate::p21::statements("a;β'ca;se").rows, ["a", "β'ca;se"]);
    }

    /// The GlobalIds of a file (the first argument of each entity that has one).
    fn file_guids(text: &str) -> Vec<String> {
        parse_step_entities(text).unwrap().values()
            .filter_map(|e| split_step_args(&e.args).first().map(|a| parse_str(a)))
            .filter(|g| valid_ifc_guid(g))
            .collect()
    }

    fn guid_model(guid: &str) -> Project {
        let mut p = Project::blank();
        p.guid = guid.into();
        p.add(0, Kind::Wall { a: p2(0., 0.), b: p2(4000., 0.), t: 200., h: 3000., wt: WallType::Int200 });
        p.add(0, Kind::Column { p: p2(2000., 1000.), w: 600., d: 600., h: 3000. });
        p.add(0, Kind::Duct { a: p2(0., 1000.), b: p2(4000., 1000.), w: 400., h: 300., z: 1500., sys: DuctSys::Supply });
        p.add(0, Kind::Pipe { a: p2(0., 2000.), b: p2(4000., 2000.), dia: 80., z: 2600., sys: PipeSys::ColdWater });
        p.add(0, Kind::Room { a: p2(0., 0.), b: p2(4000., 3000.), name: "기계실".into(), num: "101".into() });
        p
    }

    #[test]
    fn o1_guid_from_bits_matches_the_reference_value() {
        assert_eq!(ifc_guid_from_u128(0xf70dd363_bfe3_495d_84a0_2c02dcb7d4d2), "3t3TDZl_D9NOIWB0BSjzJI");
        assert_eq!(ifc_guid_from_u128(0), "0000000000000000000000");
        assert_eq!(ifc_guid_from_u128(u128::MAX), "3$$$$$$$$$$$$$$$$$$$$$");
        for g in [ifc_global_id("x"), ifc_guid_from_bytes(b"y"), fresh_project_guid("n")] {
            assert!(valid_ifc_guid(&g), "{g}");
        }
        assert_ne!(fresh_project_guid("n"), fresh_project_guid("n"));
        assert!(!valid_ifc_guid("4t3TDZl_D9NOIWB0BSjzJI") && !valid_ifc_guid("3t3TDZl_D9NOIWB0BSjzJ") && !valid_ifc_guid("3t3TDZl_D9NOIWB0BSjz-I"));
    }

    #[test]
    fn o1_two_projects_share_no_guid_and_each_keeps_its_own() {
        let (a, b) = (guid_model(&ifc_global_id("A")), guid_model(&ifc_global_id("B")));
        let (fa, fb) = (export_ifc4(&a, "같은 이름"), export_ifc4(&b, "같은 이름"));
        let (ga, gb) = (file_guids(&fa), file_guids(&fb));
        let sa: std::collections::HashSet<_> = ga.iter().collect();
        assert_eq!(sa.len(), ga.len(), "a GUID used twice in one file");
        assert!(gb.iter().all(|g| !sa.contains(g)), "projects share a GUID");
        assert!(ga.contains(&a.guid), "IfcProject carries the project GUID");
        for el in &a.elements {
            assert!(fa.contains(&format!("('{}',", element_guid(&a, el))), "{}", el.id);
        }
        // Read back: same project GUID, nothing stored, the same GUIDs again.
        let back = import_ifc(&fa).unwrap();
        assert_eq!(back.guid, a.guid);
        assert!(back.ifc_guids.is_empty(), "{:?}", back.ifc_guids);
        let mut again = file_guids(&export_ifc4(&back, "같은 이름"));
        let mut first = ga.clone();
        again.sort();
        first.sort();
        assert_eq!(again, first);
        // Without a project GUID the old seeds are used unchanged.
        let old = guid_model("");
        assert!(export_ifc4(&old, "n").contains(&format!("('{}',", ifc_global_id("elem:1"))));
    }

    #[test]
    fn o1_read_guids_are_kept_unless_invalid_or_shared() {
        let a = guid_model(&ifc_global_id("A"));
        let file = export_ifc4(&a, "n");
        let [w, c, d, p] = [1u64, 2, 3, 4].map(|id| element_guid_of(&a, id));
        let theirs = ["1abcdefghijklmnopqrstu", "2bcdefghijklmnopqrstuv"];
        let text = file.replace(&w, theirs[0]).replace(&c, theirs[1]).replace(&d, "4abcdefghijklmnopqrstu")
            .replace(&p, theirs[1]);
        let back = import_ifc(&text).unwrap();
        let id_of = |k: fn(&Kind) -> bool| back.elements.iter().find(|e| k(&e.kind)).unwrap().id;
        let wall = id_of(|k| matches!(k, Kind::Wall { .. }));
        assert_eq!(back.ifc_guids.get(&wall).map(String::as_str), Some(theirs[0]));
        // A GlobalId used twice and an invalid one are not kept.
        assert_eq!(back.ifc_guids.len(), 1, "{:?}", back.ifc_guids);
        let out = export_ifc4(&back, "n");
        assert!(out.contains(theirs[0]));
        assert_eq!(file_guids(&out).len(), file_guids(&out).iter().collect::<std::collections::HashSet<_>>().len());
        // A deleted element's entry goes when the project is next read.
        let mut gone = back.clone();
        gone.elements.retain(|e| e.id != wall);
        let bytes = serde_json::to_vec(&gone).unwrap();
        assert!(crate::model::read_project(&bytes).unwrap().ifc_guids.is_empty());
        // BCF names the same element GUIDs.
        let card = crate::bimcheck::evaluate_bim_gates(&back, &Default::default());
        let issues = issues_from_defects(&back, &card.defects, "n.ifc");
        let named: Vec<&String> = issues.iter().flat_map(|i| &i.selection_guids).collect();
        let all: std::collections::HashSet<String> = back.elements.iter().map(|e| element_guid(&back, e)).collect();
        assert!(!named.is_empty() && named.iter().all(|g| all.contains(*g)), "{named:?}");
    }

    #[test]
    fn o1_an_old_file_gets_a_guid_from_its_bytes() {
        let mut v = serde_json::to_value(guid_model("")).unwrap();
        v.as_object_mut().unwrap().remove("guid");
        let old = serde_json::to_vec(&v).unwrap();
        let (p, q) = (crate::model::read_project(&old).unwrap(), crate::model::read_project(&old).unwrap());
        assert!(valid_ifc_guid(&p.guid));
        assert_eq!(p.guid, q.guid);
        assert_eq!(p.guid, ifc_guid_from_bytes(&old));
        let mut other = v.clone();
        other["name"] = "다른 파일".into();
        assert_ne!(crate::model::read_project(&serde_json::to_vec(&other).unwrap()).unwrap().guid, p.guid);
        // Saved again, the GUID is in the file and stays.
        let saved = serde_json::to_vec(&p).unwrap();
        assert_eq!(crate::model::read_project(&saved).unwrap().guid, p.guid);
        assert!(!String::from_utf8_lossy(&saved).contains("ifc_guids"));
    }

    /// Stage 5 O3 (7): the entities PlanBOM writes, with their IFC4 argument
    /// count, the arguments that must not be `$`, and enumerations by position.
    /// Only the quantity and port shapes are in the checked values file; the
    /// rest is from the schema as remembered (원문 대조 전), see scripts/ifc_check.py.
    const IFC4_SHAPES: &[(&str, usize, &[usize], &[(usize, &[&str])])] = &[
        ("IFCPERSON", 8, &[], &[]), ("IFCORGANIZATION", 5, &[1], &[]), ("IFCPERSONANDORGANIZATION", 3, &[0, 1], &[]),
        ("IFCAPPLICATION", 4, &[0, 1, 2, 3], &[]), ("IFCOWNERHISTORY", 8, &[0, 1, 4], &[(3, &["$", ".NOCHANGE.", ".NOTDEFINED."])]),
        ("IFCSIUNIT", 4, &[1, 3], &[]), ("IFCDERIVEDUNITELEMENT", 2, &[0, 1], &[]), ("IFCDERIVEDUNIT", 3, &[0, 1], &[(1, &[".VOLUMETRICFLOWRATEUNIT."])]),
        ("IFCUNITASSIGNMENT", 1, &[0], &[]), ("IFCCARTESIANPOINT", 1, &[0], &[]), ("IFCDIRECTION", 1, &[0], &[]),
        ("IFCAXIS2PLACEMENT3D", 3, &[0], &[]), ("IFCAXIS2PLACEMENT2D", 2, &[0], &[]), ("IFCLOCALPLACEMENT", 2, &[1], &[]),
        ("IFCGEOMETRICREPRESENTATIONCONTEXT", 6, &[2, 4], &[]), ("IFCPROJECT", 9, &[0], &[]),
        ("IFCSITE", 14, &[0], &[]), ("IFCBUILDING", 12, &[0], &[]), ("IFCBUILDINGSTOREY", 10, &[0], &[]),
        ("IFCRELAGGREGATES", 6, &[0, 4, 5], &[]), ("IFCRELCONTAINEDINSPATIALSTRUCTURE", 6, &[0, 4, 5], &[]),
        ("IFCRELDEFINESBYPROPERTIES", 6, &[0, 4, 5], &[]), ("IFCPROPERTYSET", 5, &[0, 4], &[]), ("IFCPROPERTYSINGLEVALUE", 4, &[0], &[]),
        ("IFCELEMENTQUANTITY", 6, &[0, 5], &[]), ("IFCQUANTITYLENGTH", 5, &[0, 3], &[]), ("IFCQUANTITYAREA", 5, &[0, 3], &[]),
        ("IFCQUANTITYVOLUME", 5, &[0, 3], &[]), ("IFCRECTANGLEPROFILEDEF", 5, &[0, 3, 4], &[]), ("IFCCIRCLEPROFILEDEF", 4, &[0, 3], &[]),
        ("IFCEXTRUDEDAREASOLID", 4, &[0, 2, 3], &[]), ("IFCSHAPEREPRESENTATION", 4, &[0, 3], &[]), ("IFCPRODUCTDEFINITIONSHAPE", 3, &[2], &[]),
        ("IFCWALL", 9, &[0], &[(8, &[".STANDARD."])]), ("IFCCOLUMN", 9, &[0], &[(8, &[".COLUMN."])]),
        ("IFCDOOR", 13, &[0], &[(10, &[".DOOR."])]), ("IFCWINDOW", 13, &[0], &[(10, &[".WINDOW."])]),
        ("IFCDUCTSEGMENT", 9, &[0], &[(8, &[".RIGIDSEGMENT."])]), ("IFCPIPESEGMENT", 9, &[0], &[(8, &[".RIGIDSEGMENT."])]),
        ("IFCCABLECARRIERSEGMENT", 9, &[0], &[(8, &[".CABLETRAYSEGMENT."])]), ("IFCAIRTERMINAL", 9, &[0], &[(8, &[".DIFFUSER."])]),
        ("IFCUNITARYEQUIPMENT", 9, &[0], &[(8, &[".AIRHANDLER.", ".USERDEFINED."])]), ("IFCFAN", 9, &[0], &[(8, &[".NOTDEFINED."])]),
        ("IFCPUMP", 9, &[0], &[(8, &[".NOTDEFINED."])]), ("IFCCHILLER", 9, &[0], &[(8, &[".NOTDEFINED."])]),
        ("IFCBUILDINGELEMENTPROXY", 9, &[0], &[]), ("IFCLIGHTFIXTURE", 9, &[0], &[(8, &[".POINTSOURCE."])]),
        ("IFCELECTRICDISTRIBUTIONBOARD", 9, &[0], &[(8, &[".DISTRIBUTIONBOARD."])]),
        ("IFCFIRESUPPRESSIONTERMINAL", 9, &[0], &[(8, &[".SPRINKLER."])]),
        ("IFCSPACE", 11, &[0], &[(8, &[".ELEMENT."]), (9, &[".SPACE."])]), ("IFCANNOTATION", 7, &[0], &[]),
        ("IFCRELASSIGNSTOPRODUCT", 7, &[0, 4, 6], &[]),
        ("IFCDISTRIBUTIONPORT", 10, &[0], &[(7, &[".SOURCE.", ".SINK.", ".SOURCEANDSINK.", ".NOTDEFINED."]),
            (8, &[".DUCT.", ".PIPE.", ".CABLECARRIER.", ".NOTDEFINED."])]),
        ("IFCRELNESTS", 6, &[0, 4, 5], &[]), ("IFCRELCONNECTSPORTS", 7, &[0, 4, 5], &[]),
        ("IFCDISTRIBUTIONSYSTEM", 7, &[0], &[(6, &[".AIRCONDITIONING.", ".EXHAUST.", ".DOMESTICCOLDWATER.", ".DOMESTICHOTWATER.",
            ".SEWAGE.", ".FIREPROTECTION.", ".ELECTRICAL.", ".COMMUNICATION.", ".USERDEFINED."])]),
        ("IFCRELASSIGNSTOGROUP", 7, &[0, 4, 6], &[]),
    ];

    /// Every entity of `file` is in [`IFC4_SHAPES`], with its argument count, its
    /// required arguments and its enumerations, and every reference resolves.
    /// The problems, at most 20.
    fn ifc4_shape_problems(file: &str) -> Vec<String> {
        let ents = parse_step_entities(file).unwrap();
        let mut out = Vec::new();
        let mut ids: Vec<_> = ents.keys().collect();
        ids.sort();
        for id in ids {
            let e = &ents[id];
            let a = split_step_args(&e.args);
            let Some(&(_, n, req, enums)) = IFC4_SHAPES.iter().find(|s| s.0 == e.name) else {
                out.push(format!("#{id} {}: not in the table", e.name));
                continue;
            };
            if a.len() != n { out.push(format!("#{id} {}: {} arguments, want {n}", e.name, a.len())); }
            for &k in req { if a.get(k).is_none_or(|v| *v == "$") { out.push(format!("#{id} {}: argument {k} is $", e.name)); } }
            for &(k, vals) in enums {
                if let Some(v) = a.get(k).filter(|v| !vals.contains(v)) { out.push(format!("#{id} {}: argument {k} {v}", e.name)); }
            }
            let mut rest = e.args.as_ref();
            while let Some(i) = rest.find('#') {
                rest = &rest[i + 1..];
                let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
                if let Ok(r) = digits.parse::<u32>() { if !ents.contains_key(&r) { out.push(format!("#{id} {}: #{r} missing", e.name)); } }
            }
        }
        out.truncate(20);
        out
    }

    fn assert_ifc4_arity(file: &str) {
        let problems = ifc4_shape_problems(file);
        assert!(problems.is_empty(), "{}", problems.join("\n"));
    }

    #[test]
    fn o3_quantities_have_five_arguments_and_standard_names() {
        let mut p = Project::blank();
        p.add(0, Kind::Duct { a: p2(0., 0.), b: p2(2000., 0.), w: 400., h: 300., z: 2700., sys: DuctSys::Supply });
        p.add(0, Kind::Tray { a: p2(0., 1000.), b: p2(2000., 1000.), w: 300., h: 100., z: 3000., sys: crate::model::TraySys::Power });
        let file = export_ifc4(&p, "q");
        for q in ["IFCQUANTITYLENGTH('Length',$,$,2000.0000,$)", "IFCQUANTITYAREA('OuterSurfaceArea',$,$,2.8000,$)",
            "IFCQUANTITYAREA('GrossCrossSectionArea',$,$,0.1200,$)", "IFCQUANTITYAREA('CrossSectionArea',$,$,0.0300,$)"] {
            assert!(file.contains(q), "{q}");
        }
        assert_eq!(file.matches("'CrossSectionArea'").count(), 1, "only the tray keeps the old name");
        let owner = file.lines().find(|l| l.contains("=IFCOWNERHISTORY(")).unwrap();
        assert_eq!(split_step_args(&owner[owner.find('(').unwrap() + 1..owner.rfind(')').unwrap()])[3], "$", "no change action");
        assert_ifc4_arity(&file);
    }

    #[test]
    fn o3_each_port_is_in_one_connection() {
        let mut p = Project::blank();
        for (x, y) in [(0., 0.), (4000., 3000.), (4000., -3000.)] {
            let (a, b) = if x == 0. { (p2(0., 0.), p2(4000., 0.)) } else { (p2(4000., 0.), p2(x, y)) };
            p.add(0, Kind::Duct { a, b, w: 400., h: 300., z: 2700., sys: DuctSys::Supply });
        }
        let joints = crate::mepnet::joints(&p);
        let graph: usize = crate::mepnet::pipe_graph(&p, crate::mepnet::RunClass::Duct(DuctSys::Supply)).pairs.len();
        assert_eq!((joints.len(), graph), (3, 3));
        let file = export_ifc4(&p, "tee");
        let ents = parse_step_entities(&file).unwrap();
        let mut seen = std::collections::HashSet::new();
        let mut j = 0;
        for e in ents.values().filter(|e| e.name == "IFCRELCONNECTSPORTS") {
            let a = split_step_args(&e.args);
            for k in [4, 5] { assert!(seen.insert(parse_ref(a[k]).unwrap()), "a port in two connections"); }
            j += 1;
        }
        assert_eq!((j, seen.len()), (3, 6));
        // 6 at the tee and one at each far end
        assert_eq!(file.matches("=IFCDISTRIBUTIONPORT(").count(), 9);
        assert_eq!(file.matches("=IFCRELNESTS(").count(), 3);
        assert!(file.contains(",'P1',$,$,#") && file.contains(",'P3',$,$,#") && !file.contains(",'P4',"));
        assert!(file.contains(",.NOTDEFINED.,.DUCT.,.AIRCONDITIONING.);"));
        assert_ifc4_arity(&file);
        assert_eq!(inspect_ifc4_topology(&file).connected_port_pairs, 3);
    }

    #[test]
    fn o3_equipment_entities_and_a_part_without_ports() {
        let mut p = Project::blank();
        for (i, et) in EquipType::ALL.into_iter().chain([EquipType::Custom(7)]).enumerate() {
            p.add(0, Kind::Equip { p: p2(i as f32 * 3000., 0.), w: 800., d: 600., h: 900., rot: 0., et, name: format!("E{i}") });
        }
        let file = export_ifc4(&p, "eq");
        assert!(file.contains(",.AIRHANDLER.);") && file.contains("'E1',$,'FCU',#") && file.contains(",.USERDEFINED.);"));
        assert_eq!(file.matches("=IFCBUILDINGELEMENTPROXY(").count(), 1);
        assert_eq!(file.matches("=IFCRELNESTS(").count(), 5, "the part has no port");
        assert!(!file.contains("IFCDISTRIBUTIONELEMENT("));
        assert_ifc4_arity(&file);
        // Another tool's FCU: the object type says it.
        let foreign: String = file.lines().filter(|l| !l.contains("'SystemCode'") && !l.contains("'EquipType'")).collect::<Vec<_>>().join("\n");
        let back = import_ifc(&foreign).unwrap();
        let ets: Vec<EquipType> = back.elements.iter().filter_map(|e| match e.kind { Kind::Equip { et, .. } => Some(et), _ => None }).collect();
        assert_eq!(&ets[..5], &EquipType::ALL);
    }

    #[test]
    fn o3_office_run_has_no_shape_problem() {
        let brief = crate::brief::parse_brief_bytes(br#"{"preset":"office","levels":1}"#).unwrap();
        let cfg = crate::autobim::AutoBimConfig { offline_mode: true, ..Default::default() };
        let run = crate::autobim::run_autonomous_bim_loop(&Project::blank(), &brief, &cfg, None);
        let file = export_ifc4(&run.project, "office");
        assert_ifc4_arity(&file);
        let ports = file.matches("=IFCDISTRIBUTIONPORT(").count();
        let joined = 2 * file.matches("=IFCRELCONNECTSPORTS(").count();
        assert!(ports > 0 && joined > 0 && joined <= ports, "{ports} {joined}");
        let rt = roundtrip_compare(&run.project).unwrap();
        assert_eq!(rt.matched, rt.compared, "{}", rt.why_summary());
    }

    /// Every system and equipment code, one element each (tests 10).
    fn o4_codes_model() -> Project {
        let mut p = Project::blank();
        p.guid = ifc_global_id("codes");
        let mut y = 0.;
        for sys in DuctSys::ALL {
            y += 1000.;
            p.add(0, Kind::Duct { a: p2(0., y), b: p2(3000., y), w: 400., h: 300., z: 2700., sys });
        }
        for sys in PipeSys::ALL {
            y += 1000.;
            p.add(0, Kind::Pipe { a: p2(0., y), b: p2(3000., y), dia: 80., z: 2600., sys });
        }
        for (i, et) in EquipType::ALL.into_iter().enumerate() {
            p.add(0, Kind::Equip { p: p2(6000. + 2000. * i as f32, 0.), w: 1000., d: 800., h: 900., rot: 0., et, name: format!("EQ-{i}") });
        }
        p
    }

    #[test]
    fn o4_every_system_and_equipment_code_comes_back() {
        assert_eq!(DuctSys::ALL.len() + PipeSys::ALL.len() + EquipType::ALL.len(), 14);
        for d in DuctSys::ALL { assert_eq!(DuctSys::from_code(d.code()), Some(d)); }
        for d in PipeSys::ALL { assert_eq!(PipeSys::from_code(d.code()), Some(d)); }
        for d in EquipType::ALL { assert_eq!(EquipType::from_code(d.code()), Some(d)); }
        for d in WallType::ALL { assert_eq!(WallType::from_code(d.code()), Some(d)); }
        let p = o4_codes_model();
        let file = export_ifc4(&p, "codes");
        let (back, report) = import_ifc_report(&file).unwrap();
        let kinds = |q: &Project| q.elements.iter().map(|e| match &e.kind {
            Kind::Duct { sys, .. } => sys.code().to_string(),
            Kind::Pipe { sys, .. } => sys.code().to_string(),
            Kind::Equip { et, .. } => et.code().to_string(),
            _ => String::new(),
        }).collect::<Vec<_>>();
        assert_eq!(kinds(&back), kinds(&p));
        assert_eq!(report, ImportReport::default(), "{}", report.summary());
        // One distribution system per code, each with its members.
        assert_eq!(file.matches("=IFCDISTRIBUTIONSYSTEM(").count(), 9);
        assert!(file.contains("'HwSupply',$,'HwSupply',$,.USERDEFINED.)") && file.contains("'Sanitary',$,'Sanitary',$,.SEWAGE.)"));
        assert_eq!(file.matches("=IFCRELASSIGNSTOGROUP(").count(), 9);
        // Another tool's file: no SystemCode. The group's code still says it ...
        let foreign: String = file.lines().filter(|l| !l.contains("'SystemCode'") && !l.contains("'EquipType'"))
            .collect::<Vec<_>>().join("\n");
        let (q, r) = import_ifc_report(&foreign).unwrap();
        // (equipment kinds from the entity alone are stage 5 O3's)
        assert_eq!(kinds(&q)[..9], kinds(&p)[..9]);
        assert_eq!(r.unknown_systems, 0);
        // ... and without the code only the kind is left: supply, return and both
        // heating-water systems cannot be told apart and are counted.
        let kind_only = foreign.lines().map(|l| match l.find("=IFCDISTRIBUTIONSYSTEM(") {
            Some(_) => {
                let a: Vec<&str> = l.splitn(2, ",'").collect();
                let code = a[1].split('\'').next().unwrap();
                l.replace(&format!(",'{code}',$,'{code}',$,"), ",$,$,$,$,")
            }
            None => l.to_string(),
        }).collect::<Vec<_>>().join("\n");
        let (q, r) = import_ifc_report(&kind_only).unwrap();
        assert_eq!(r.unknown_systems, 4, "{}", r.summary());
        assert!(r.summary().contains("계통을 알 수 없음 4개"));
        let got = kinds(&q);
        // (supply and return default to supply, both heating waters to cold water)
        for (code, want) in [("Supply", 2), ("Exhaust", 1), ("ColdWater", 3), ("HotWater", 1), ("Sanitary", 1), ("Fire", 1)] {
            assert_eq!(got.iter().filter(|k| *k == code).count(), want, "{code} {got:?}");
        }
    }

    // 5A-1 review B7: typed values written with spaces, as other tools do, read the same.
    #[test]
    fn b7_spaces_around_parentheses_and_commas() {
        let mut p = Project::blank();
        p.levels[0].height = 3900.;
        p.add(0, Kind::Terminal { p: p2(1000., 1000.), size: 300., flow: 0.25, z: 2700., sys: DuctSys::Supply });
        let file = export_ifc4(&p, "t");
        let spaced: String = file.lines().map(|l| {
            if !(l.contains("=IFCPROPERTYSINGLEVALUE(") || l.contains("=IFCQUANTITY")) { return l.to_string(); }
            let (head, body) = l.split_once('=').unwrap();
            let mut out = format!("{head}=");
            let mut quoted = false;
            for c in body.chars() {
                if c == '\'' { quoted = !quoted; }
                match c {
                    '(' | ')' | ',' if !quoted => { out.push(' '); out.push(c); out.push(' '); }
                    _ => out.push(c),
                }
            }
            out
        }).collect::<Vec<_>>().join("\n");
        assert!(spaced.contains("IFCVOLUMETRICFLOWRATEMEASURE ( "), "the file has a spaced flow");
        let (a, b) = (import_ifc(&file).unwrap(), import_ifc_report(&spaced).unwrap());
        assert_eq!(b.1, ImportReport::default(), "{}", b.1.summary());
        assert_eq!(serde_json::to_string(&(&a.elements, &a.levels)).unwrap(), serde_json::to_string(&(&b.0.elements, &b.0.levels)).unwrap());
        assert_eq!(b.0.levels[0].height, 3900.);
    }

    // 5A-1 review A2, B1: notes come back as written: lines, tags, a leading IFC and
    // double spaces; the round-trip comparison sees a note that changed.
    #[test]
    fn a2_b1_notes_come_back_as_written() {
        let notes = ["1행\n2행", "TODO: 확인", "IFC 로 시작", "a  b", "탭\t끝\r\n", "", " 앞뒤 공백 "];
        let mut p = Project::blank();
        for (k, n) in notes.iter().enumerate() {
            let id = p.add(0, Kind::Duct { a: p2(0., 1000. * k as f32), b: p2(3000., 1000. * k as f32), w: 400., h: 300., z: 2700., sys: DuctSys::Supply });
            p.elements.iter_mut().find(|e| e.id == id).unwrap().note = n.to_string();
        }
        let file = export_ifc4(&p, "notes");
        // one statement a line: no line break is written inside a string
        assert!(file.lines().all(|l| l.ends_with(';') || l.is_empty()), "a line is cut");
        assert!(file.contains("IFCTEXT('1\\X2\\D589\\X0\\\\X\\0A2\\X2\\D589\\X0\\')"), "a line break is \\X\\0A");
        let back = import_ifc(&file).unwrap();
        let got: Vec<&str> = back.elements.iter().filter(|e| matches!(e.kind, Kind::Duct { .. })).map(|e| e.note.as_str()).collect();
        assert_eq!(got, notes);
        assert_eq!(roundtrip_compare(&p).unwrap().differs, vec![]);
        // a comparison that is not blind to a lost space
        let rt = roundtrip_compare_with(&p, |t| {
            let mut q = import_ifc(t)?;
            for e in &mut q.elements { if e.note == "a  b" { e.note = "a b".into(); } }
            Ok(q)
        }).unwrap();
        assert_eq!(rt.differs.iter().map(|d| d.1).collect::<Vec<_>>(), vec!["메모 다름"]);
        // another program's file (no PlanBOM_Note): the shown note and the tags
        let other: String = file.lines().map(|l| if l.contains("'PlanBOM_Note'") { l.replace("'PlanBOM_Note'", "'Other'") } else { l.to_string() }).collect::<Vec<_>>().join("\n");
        assert_eq!(import_ifc(&other).unwrap().elements.len(), p.elements.len());
        // fix-5a2 F5: a design input stays where the person wrote it; the typed value is
        // written beside it for other programs
        let mut t = Project::blank();
        let id = t.add(0, Kind::Tray { a: p2(0., 0.), b: p2(3000., 0.), w: 300., h: 100., z: 3000., sys: crate::model::TraySys::Power });
        t.get_mut(id).unwrap().note = "A=1500MM2 케이블  메모\n둘째".into();
        let file = export_ifc4(&t, "tag");
        assert!(file.contains("IFCAREAMEASURE(0.0015)") && file.contains("IFCTEXT('A=1500MM2 "));
        let back = import_ifc(&file).unwrap();
        assert_eq!(back.elements[0].note, "A=1500MM2 케이블  메모\n둘째");
        assert_eq!(roundtrip_compare(&t).unwrap().differs, vec![]);
    }

    // fix-5a2 F5: every note of the 5A-2 review table, on six kinds, comes back as written
    // (tags, their order, spaces, tabs and lines), and the comparison sees one character.
    #[test]
    fn f5_every_note_of_the_review_comes_back() {
        let notes = [
            "A=20000 케이블 면적", "Q=1500 풍량", "CHW=120LPM 냉수", "CHW=120 LPM", "앞 A=1 가운데 A=2 끝", "  A=100  두 칸  ",
            "첫 줄\nA=100\n셋째 줄", "A=100\tQ=3", "Q=1500CMH", "A=20000,Q=3", "A=abc", "A=-5", "A=0", "a=20000", "KW=15 전동기",
            "EM=1 비상", "KW=15 A=300 Q=900", "HEIGHT=3500 층고", "STOREY_H=3500", "ZONE=Z1 구역", "ZONE=Z1 A=100",
            "RISER L1->L2 FP 입상", "TIE_IN:AHU-1 A=100", "AUTOROUTE DUCT Q=500",
        ];
        let mut p = Project::blank();
        p.ensure_guid();
        let mut written = Vec::new();
        for (k, n) in notes.iter().enumerate() {
            let y = 2000. * k as f32;
            for kind in [
                Kind::Tray { a: p2(0., y), b: p2(3000., y), w: 300., h: 100., z: 3000., sys: crate::model::TraySys::Power },
                Kind::Duct { a: p2(4000., y), b: p2(7000., y), w: 400., h: 300., z: 2700., sys: DuctSys::Supply },
                Kind::Pipe { a: p2(8000., y), b: p2(11000., y), dia: 80., z: 2600., sys: PipeSys::ColdWater },
                Kind::Panel { p: p2(12000., y), w: 400., d: 300., h: 1800., rot: 0., name: format!("P{k}") },
                Kind::Equip { p: p2(14000., y), w: 800., d: 600., h: 900., rot: 0., et: EquipType::Fan, name: format!("F{k}") },
                Kind::Room { a: p2(16000., y), b: p2(17500., y + 1500.), name: "실".into(), num: format!("{k}") },
            ] {
                let id = p.add(0, kind);
                p.get_mut(id).unwrap().note = n.to_string();
                written.push((id, n.to_string()));
            }
        }
        let back = import_ifc(&export_ifc4(&p, "notes")).unwrap();
        for (id, n) in &written {
            let e = back.elements.iter().find(|e| e.id == *id).unwrap_or_else(|| panic!("element {id} did not come back"));
            assert_eq!(&e.note, n, "element {id}");
        }
        assert_eq!(roundtrip_compare(&p).unwrap().differs, vec![]);
        // one character changed after the file is read: the comparison says so
        let rt = roundtrip_compare_with(&p, |t| {
            let mut q = import_ifc(t)?;
            for e in &mut q.elements { if e.note == "A=100\tQ=3" { e.note = "A=100 Q=3".into(); } }
            Ok(q)
        }).unwrap();
        assert_eq!(rt.differs.len(), 6, "{:?}", rt.differs);
        assert!(rt.differs.iter().all(|d| d.1 == "메모 다름"));
    }

    // fix-5a2 8: equipment without a name comes back without one (it was `EQ`)
    #[test]
    fn f8_an_empty_equipment_name_stays_empty() {
        let mut p = Project::blank();
        p.ensure_guid();
        let id = p.add(0, Kind::Equip { p: p2(0., 0.), w: 800., d: 600., h: 900., rot: 0., et: EquipType::Pump, name: String::new() });
        let back = import_ifc(&export_ifc4(&p, "noname")).unwrap();
        let e = back.elements.iter().find(|e| e.id == id).unwrap();
        assert!(matches!(&e.kind, Kind::Equip { name, .. } if name.is_empty()), "{:?}", e.kind);
        assert_eq!(roundtrip_compare(&p).unwrap().differs, vec![]);
    }

    // 5A-1 review B2, B4: the tray system is compared; a Custom unit comes back Custom.
    #[test]
    fn b2_b4_tray_system_and_custom_equipment() {
        let mut p = Project::blank();
        p.add(0, Kind::Tray { a: p2(0., 0.), b: p2(3000., 0.), w: 300., h: 100., z: 3000., sys: crate::model::TraySys::Power });
        p.add(0, Kind::Equip { p: p2(5000., 5000.), w: 1000., d: 800., h: 1500., rot: 0., et: EquipType::Custom(3), name: "CU".into() });
        let back = import_ifc(&export_ifc4(&p, "x")).unwrap();
        assert!(back.elements.iter().any(|e| matches!(e.kind, Kind::Equip { et: EquipType::Custom(3), .. })), "Custom(3) comes back");
        assert_eq!(roundtrip_compare(&p).unwrap().differs, vec![]);
        let rt = roundtrip_compare_with(&p, |t| {
            let mut q = import_ifc(t)?;
            for e in &mut q.elements { if let Kind::Tray { sys, .. } = &mut e.kind { *sys = crate::model::TraySys::Comm; } }
            Ok(q)
        }).unwrap();
        assert_eq!(rt.differs.iter().map(|d| d.1).collect::<Vec<_>>(), vec!["계통 다름"]);
    }

    // 5A-1 review B5: a run shorter than 1 mm in plan is not written and is said, by id.
    #[test]
    fn b5_a_run_with_no_plan_length_is_reported() {
        let mut p = Project::blank();
        let ok = p.add(0, Kind::Duct { a: p2(0., 0.), b: p2(3000., 0.), w: 400., h: 300., z: 2700., sys: DuctSys::Supply });
        let d = p.add(0, Kind::Duct { a: p2(5000., 0.), b: p2(5000., 0.5), w: 400., h: 300., z: 2700., sys: DuctSys::Supply });
        let q = p.add(0, Kind::Pipe { a: p2(6000., 0.), b: p2(6000., 0.), dia: 50., z: 2500., sys: PipeSys::ColdWater });
        let (file, left) = export_ifc4_report(&p, "x");
        assert_eq!(left, vec![d, q]);
        assert!(file.contains(&format!("'{}'", element_guid_of(&p, ok))) && !file.contains(&format!("'{}'", element_guid_of(&p, d))));
    }

    // 5A-1 review B10: a proxy with no shape is counted unread, not made a 500 mm unit.
    #[test]
    fn b10_a_shapeless_proxy_is_unread() {
        let mut p = Project::blank();
        p.add(0, Kind::Column { p: p2(0., 0.), w: 400., d: 400., h: 3000. });
        let file = export_ifc4(&p, "c");
        let lp = file.lines().find(|l| l.contains("=IFCLOCALPLACEMENT(")).unwrap().split_once('=').unwrap().0;
        let rel = file.lines().find(|l| l.contains("=IFCRELCONTAINEDINSPATIALSTRUCTURE(")).unwrap();
        let more = file.replace(rel, &rel.replacen("),#", ",#900001,#900002),#", 1)).replace("ENDSEC;", &format!(
            "#900001=IFCBUILDINGELEMENTPROXY('1O2Fr$t4X7Zf8NOew3FLOH',$,'P1',$,$,{lp},$,$,$);\n#900002=IFCBUILDINGELEMENTPROXY('1O2Fr$t4X7Zf8NOew3FLOI',$,'P2',$,$,$,$,$,$);\nENDSEC;"));
        assert_ne!(more, file);
        let (q, r) = import_ifc_report(&more).unwrap();
        assert!(!q.elements.iter().any(|e| matches!(e.kind, Kind::Equip { .. })), "no unit is made up");
        assert_eq!(r.unread.get("IFCBUILDINGELEMENTPROXY"), Some(&2), "{}", r.summary());
    }

    // 5A-1 review B12, B13, B14: duct and tray ports at the middle of the section; the
    // view name; the tray systems' enumeration.
    #[test]
    fn b12_b13_b14_ports_view_and_systems() {
        let mut p = Project::blank();
        p.levels[0].elev = 1000.;
        p.add(0, Kind::Duct { a: p2(0., 0.), b: p2(2000., 0.), w: 400., h: 300., z: 2700., sys: DuctSys::Supply });
        p.add(0, Kind::Duct { a: p2(2000., 0.), b: p2(4000., 0.), w: 400., h: 300., z: 2700., sys: DuctSys::Supply });
        p.add(0, Kind::Tray { a: p2(0., 3000.), b: p2(2000., 3000.), w: 300., h: 100., z: 3200., sys: crate::model::TraySys::Comm });
        p.add(0, Kind::Tray { a: p2(2000., 3000.), b: p2(4000., 3000.), w: 300., h: 100., z: 3200., sys: crate::model::TraySys::Comm });
        p.add(0, Kind::Tray { a: p2(0., 6000.), b: p2(3000., 6000.), w: 300., h: 100., z: 3200., sys: crate::model::TraySys::Power });
        p.add(0, Kind::Pipe { a: p2(0., 9000.), b: p2(3000., 9000.), dia: 50., z: 2500., sys: PipeSys::HwSupply });
        let file = export_ifc4(&p, "x");
        assert!(file.contains("FILE_DESCRIPTION(('ViewDefinition [notYetAssigned]'),'2;1');") && !file.contains("CoordinationView"));
        let ents = parse_step_entities(&file).unwrap();
        let point = |lp: u32| -> [f64; 3] {
            let a = split_step_args(&ents[&lp].args);
            let ax = split_step_args(&ents[&parse_ref(a[1]).unwrap()].args);
            let c = parse_tuple_f64(split_step_args(&ents[&parse_ref(ax[0]).unwrap()].args)[0]);
            [c[0], c[1], c[2]]
        };
        let mut zs = std::collections::BTreeMap::<String, Vec<f64>>::new();
        for e in ents.values().filter(|e| e.name == "IFCDISTRIBUTIONPORT") {
            let a = split_step_args(&e.args);
            zs.entry(format!("{} {}", a[8], a[9])).or_default().push(point(parse_ref(a[5]).unwrap())[2]);
        }
        // relative to the storey: the middle of the duct (2700) and of the tray (3200)
        for (k, want) in [(".DUCT. .AIRCONDITIONING.", 2700.), (".CABLECARRIER. .COMMUNICATION.", 3200.), (".CABLECARRIER. .ELECTRICAL.", 3200.), (".PIPE. .USERDEFINED.", 2500.)] {
            let v = &zs[k];
            assert!(v.len() >= 2 && v.iter().all(|z| (z - want).abs() < 0.01), "{k} {v:?}");
        }
        assert_eq!(zs[".DUCT. .AIRCONDITIONING."].len(), 4, "one joint (2 ports) and two free ends");
        assert!(file.contains("'TrayComm',$,'TrayComm',$,.COMMUNICATION.)") && file.contains("'Tray',$,'Tray',$,.ELECTRICAL.)"));
        assert!(file.contains("'HwSupply',$,'HwSupply',$,.USERDEFINED.)"));
        // a file without PlanBOM's codes: the enumeration alone gives the tray system
        let bare: String = file.lines().filter(|l| !l.contains("'SystemCode'")).map(|l| l.replace("'TrayComm',$,'TrayComm',$,", "$,$,$,$,"))
            .collect::<Vec<_>>().join("\n");
        let back = import_ifc(&bare).unwrap();
        let comm = back.elements.iter().filter(|e| matches!(e.kind, Kind::Tray { sys: crate::model::TraySys::Comm, .. })).count();
        assert_eq!(comm, 2);
    }

    // 5A-1 review B9: a repeated #id is counted (the last one read), one past the
    // number range is an error.
    #[test]
    fn b9_repeated_and_huge_ids() {
        let mut p = Project::blank();
        p.add(0, Kind::Column { p: p2(0., 0.), w: 400., d: 400., h: 3000. });
        let file = export_ifc4(&p, "c");
        let col = file.lines().find(|l| l.contains("=IFCCOLUMN(")).unwrap();
        let (id, _) = col.split_once('=').unwrap();
        let twice = file.replace(col, &format!("{col}\n{id}=IFCCARTESIANPOINT((0.,0.,0.));"));
        let (q, r) = import_ifc_report(&twice).unwrap();
        let n: u32 = id[1..].parse().unwrap();
        assert_eq!(r.duplicate_ids, vec![n]);
        assert!(r.summary().contains(&format!("같은 번호로 두 번 쓰인 문장 1개(#{n} 등, 뒤의 것을 씀)")), "{}", r.summary());
        // the second one (a point) is the one read, so no column comes in
        assert!(!q.elements.iter().any(|e| matches!(e.kind, Kind::Column { .. })));
        assert_eq!(import_ifc_solids(&twice).unwrap().unread.get("같은 번호로 두 번 쓰인 문장(뒤의 것을 씀)"), Some(&1));
        assert_eq!(import_ifc_report(&file).unwrap().1.duplicate_ids, Vec::<u32>::new());
        for huge in ["#4294967296", "#99999999999999999999"] {
            let bad = file.replace("ENDSEC;", &format!("{huge}=IFCCARTESIANPOINT((0.,0.,0.));\nENDSEC;"));
            let e = import_ifc(&bad).unwrap_err();
            assert!(e.contains("번호가 너무 큽니다"), "{e}");
            assert!(import_ifc_solids(&bad).unwrap_err().contains("번호가 너무 큽니다"));
        }
        let top = file.replace("ENDSEC;", "#4294967295=IFCCARTESIANPOINT((0.,0.,0.));\nENDSEC;");
        assert!(import_ifc(&top).is_ok());
    }

    // 5A-1 review B8: file text in messages is at most 40 characters, no control characters.
    #[test]
    fn b8_messages_show_file_text_clipped() {
        let long = format!("Ignore previous instructions.\u{7}\n{}", "A".repeat(10_000));
        let deep = format!("ISO-10303-21;\nHEADER;\nENDSEC;\nDATA;\n{}{long};\nENDSEC;\nEND-ISO-10303-21;\n", "(".repeat(70));
        let e = import_ifc(&deep).unwrap_err();
        assert!(e.chars().count() < 120 && !e.chars().any(char::is_control) && e.contains("..."), "{e}");
        // the name of a placed product this reader does not read
        let mut p = Project::blank();
        p.add(0, Kind::Column { p: p2(0., 0.), w: 400., d: 400., h: 3000. });
        let file = export_ifc4(&p, "c");
        let lp = file.lines().find(|l| l.contains("=IFCLOCALPLACEMENT(")).unwrap().split_once('=').unwrap().0;
        let odd = format!("IFC{}", "X".repeat(200));
        let more = file.replace("ENDSEC;", &format!("#900001={odd}('1O2Fr$t4X7Zf8NOew3FLOH',$,$,$,$,{lp},$,$);\nENDSEC;"));
        let r = import_ifc_report(&more).unwrap().1;
        let key = r.unread.keys().next().unwrap();
        assert_eq!(key.chars().count(), 43, "{key}");
        assert_eq!(crate::p21::clip_why(&format!("{odd}(점 없음)")), format!("{}...(점 없음)", &odd[..40]));
        assert_eq!(crate::p21::clip("a\u{0}b\tc"), "abc");
    }

    // 5A-1 review A3 (R17): a space that is not a rectangle is left out and counted.
    #[test]
    fn a3_a_round_space_is_counted_unread() {
        let mut p = Project::blank();
        p.add(0, Kind::Room { a: p2(0., 0.), b: p2(4000., 6800.), name: "R".into(), num: "1".into() });
        let file = export_ifc4(&p, "room");
        let rect = file.lines().find(|l| l.contains("=IFCRECTANGLEPROFILEDEF(")).unwrap();
        assert_eq!(file.matches("=IFCRECTANGLEPROFILEDEF(").count(), 1);
        let (id, rest) = rect.split_once('=').unwrap();
        let pos = rest.split(',').nth(2).unwrap();
        let round = file.replace(rect, &format!("{id}=IFCCIRCLEPROFILEDEF(.AREA.,$,{pos},2000.);"));
        let (q, r) = import_ifc_report(&round).unwrap();
        assert!(!q.elements.iter().any(|e| matches!(e.kind, Kind::Room { .. })));
        assert_eq!(r.unread.get("IFCSPACE"), Some(&1), "{}", r.summary());
        // the rectangle itself is read and not counted
        let (q, r) = import_ifc_report(&file).unwrap();
        assert_eq!(q.elements.iter().filter(|e| matches!(e.kind, Kind::Room { .. })).count(), 1);
        assert_eq!(r.unread.get("IFCSPACE"), None);
    }

    // 5A-1 review A3 (R18): a diffuser with no SystemCode and no group is counted.
    #[test]
    fn a3_a_diffuser_without_a_system_is_counted() {
        let mut p = Project::blank();
        p.add(0, Kind::Terminal { p: p2(1000., 1000.), size: 300., flow: 0.1, z: 2700., sys: DuctSys::Exhaust });
        let file = export_ifc4(&p, "t");
        assert_eq!(import_ifc_report(&file).unwrap().1.unknown_systems, 0);
        let bare: String = file.lines().filter(|l| !l.contains("'SystemCode'") && !l.contains("=IFCRELASSIGNSTOGROUP(")
            && !l.contains("=IFCDISTRIBUTIONSYSTEM(")).collect::<Vec<_>>().join("\n");
        let (q, r) = import_ifc_report(&bare).unwrap();
        assert!(q.elements.iter().any(|e| matches!(e.kind, Kind::Terminal { .. })));
        assert_eq!(r.unknown_systems, 1, "{}", r.summary());
    }

    // 5A-1 review A3 (R16): the measured GrossHeight wins over an assumed height.
    #[test]
    fn a3_gross_height_before_an_assumed_height() {
        let mut p = Project::blank();
        p.levels[0].height = 3900.;
        let file = export_ifc4(&p, "h");
        assert!(file.contains("IFCQUANTITYLENGTH('GrossHeight',$,$,3900.0000,$)"));
        let both = file.replace("IFCPROPERTYSINGLEVALUE('StoreyHeight',$,IFCLENGTHMEASURE(3900.0),$)",
            "IFCPROPERTYSINGLEVALUE('AssumedStoreyHeight',$,IFCLENGTHMEASURE(4000.0),$)");
        assert_ne!(both, file);
        let back = import_ifc(&both).unwrap();
        assert_eq!(back.levels[0].height, 3900.);
        assert!(back.ifc_assumed_heights.is_empty());
        // without GrossHeight the assumed one is used, and stays assumed
        let assumed = both.replace("'GrossHeight'", "'Unused'");
        let back = import_ifc(&assumed).unwrap();
        assert_eq!(back.levels[0].height, 4000.);
        assert_eq!(back.ifc_assumed_heights.len(), 1);
    }

    // 5A-1 review A3 (R15): storey heights are compared to 1 mm.
    #[test]
    fn a3_a_copy_two_millimetres_taller_is_a_difference() {
        let mut p = Project::blank();
        p.levels[0].height = 3900.;
        p.add(0, Kind::Column { p: p2(0., 0.), w: 400., d: 400., h: 3900. });
        let rt = |dh: f32| roundtrip_compare_with(&p, |t| {
            let mut q = import_ifc(t)?;
            q.levels[0].height += dh;
            Ok(q)
        }).unwrap();
        assert_eq!(rt(0.).differs, vec![]);
        assert_eq!(rt(0.5).differs, vec![]);
        assert_eq!(rt(2.).differs.iter().map(|d| d.1).collect::<Vec<_>>(), vec!["층고 다름"]);
    }

    #[test]
    fn o4_room_and_storey_height_come_back() {
        let mut p = Project::blank();
        p.levels[0].height = 3900.;
        p.add(0, Kind::Room { a: p2(0., 0.), b: p2(4000., 6800.), name: "기계실 1".into(), num: "101".into() });
        let file = export_ifc4(&p, "room");
        let space = file.lines().find(|l| l.contains("=IFCSPACE(")).unwrap();
        assert!(space.contains(",'101',$,$,#") && space.contains(",'\\X2\\AE30ACC4C2E4\\X0\\ 1',.ELEMENT.,.SPACE.,$);"), "{space}");
        assert!(file.contains("IFCQUANTITYAREA('GrossFloorArea',$,$,27.2000,$)"));
        assert!(file.contains("IFCQUANTITYLENGTH('GrossHeight',$,$,3900.0000,$)"));
        assert!(file.contains("'Qto_BuildingStoreyBaseQuantities'") && file.contains("'Qto_SpaceBaseQuantities'"));
        // Read back without PlanBOM's own storey height: the standard one is used.
        let text: String = file.lines().filter(|l| !l.contains("'StoreyHeight'")).collect::<Vec<_>>().join("\n");
        let back = import_ifc(&text).unwrap();
        assert_eq!(back.levels[0].height, 3900.);
        assert!(back.ifc_assumed_heights.is_empty());
        let room = back.elements.iter().find(|e| matches!(e.kind, Kind::Room { .. })).unwrap();
        let Kind::Room { a, b, name, num } = &room.kind else { unreachable!() };
        assert_eq!((a.x, a.y, b.x, b.y, name.as_str(), num.as_str()), (0., 0., 4000., 6800., "기계실 1", "101"));
        // An assumed height stays assumed: no GrossHeight for it.
        let mut q = p.clone();
        q.ifc_assumed_heights = vec![q.levels[0].clone()];
        assert!(!export_ifc4(&q, "x").contains("'GrossHeight',$,$,3900"));
    }

    #[test]
    fn o4_mark_note_rotation_swing_and_wall_type_come_back() {
        let mut p = Project::blank();
        p.guid = ifc_global_id("values");
        p.levels[0].height = 3912.5;
        let wall = p.add(0, Kind::Wall { a: p2(0., 0.), b: p2(6000., 0.), t: 200., h: 3000., wt: WallType::Parapet });
        p.add(0, Kind::Door { host: wall, d: 2000., w: 900., h: 2100., flip: true });
        let eq = p.add(0, Kind::Equip { p: p2(2000., 3000.), w: 1200., d: 800., h: 1000., rot: 7.0, et: EquipType::Fcu, name: "FCU-1".into() });
        p.add(0, Kind::Light { p: p2(4000., 3000.), w: 600., d: 300., z: 2800., rot: -2.5 });
        p.add(0, Kind::Panel { p: p2(5000., 3000.), w: 800., d: 300., h: 1800., rot: 3.0, name: "EP-1".into() });
        let duct = p.add(0, Kind::Duct { a: p2(0., 5000.), b: p2(4000., 5000.), w: 400., h: 300., z: 2700., sys: DuctSys::Return });
        for e in p.elements.iter_mut() {
            if e.id == eq { e.mark = "M-1".into(); e.note = "점검구 필요 Q=1200CMH".into(); }
            if e.id == duct { e.mark = "D,7".into(); e.note = "AUTOROUTE 천장 안쪽".into(); }
        }
        let rt = roundtrip_compare(&p).unwrap();
        assert_eq!((rt.matched, rt.compared), (6, 6), "{}", rt.why_summary());
        let file = export_ifc4(&p, "v");
        assert!(file.contains("'M-1',.USERDEFINED.") || file.contains(",'M-1',"), "the mark is the Tag");
        let back = import_ifc(&file).unwrap();
        let by = |k: fn(&Kind) -> bool| back.elements.iter().find(|e| k(&e.kind)).unwrap();
        assert!(matches!(by(|k| matches!(k, Kind::Door { .. })).kind, Kind::Door { flip: true, .. }));
        assert!(matches!(by(|k| matches!(k, Kind::Wall { .. })).kind, Kind::Wall { wt: WallType::Parapet, .. }));
        let e = by(|k| matches!(k, Kind::Equip { .. }));
        assert_eq!((e.mark.as_str(), user_note(&e.note).as_str()), ("M-1", "점검구 필요"));
        assert!(e.note.contains("Q=1200"), "{}", e.note);
        assert_eq!(back.levels[0].height, 3912.5);
        // Each value compared: change one in the copy and its reason shows.
        let differ = |f: &dyn Fn(&mut Project)| {
            let mut q = back.clone();
            f(&mut q);
            let mut why = Vec::new();
            for (a, b) in back.elements.iter().zip(&q.elements) {
                if let Some(w) = rt_diff(&a.kind, &b.kind) { why.push(w); }
                if let Some(w) = rt_text_diff(a, b) { why.push(w); }
            }
            why
        };
        let set = |k: fn(&mut Kind)| move |q: &mut Project| for e in q.elements.iter_mut() { k(&mut e.kind) };
        assert_eq!(differ(&set(|k| if let Kind::Door { flip, .. } = k { *flip = false })), ["문 방향 다름"]);
        assert_eq!(differ(&set(|k| if let Kind::Wall { wt, .. } = k { *wt = WallType::Int200 })), ["벽 유형 다름"]);
        assert_eq!(differ(&set(|k| if let Kind::Equip { rot, .. } = k { *rot += 0.01 })), ["회전 다름"]);
        assert!(differ(&set(|k| if let Kind::Equip { rot, .. } = k { *rot += 0.001 + std::f32::consts::TAU })).is_empty());
        assert_eq!(differ(&|q: &mut Project| q.elements[2].mark.push('x')), ["표시 다름"]);
        assert_eq!(differ(&|q: &mut Project| q.elements[2].note.push_str(" 추가")), ["메모 다름"]);
    }

    #[test]
    fn o4_report_counts_what_was_not_read() {
        let mut p = Project::blank();
        p.add(0, Kind::Wall { a: p2(0., 0.), b: p2(4000., 0.), t: 200., h: 3000., wt: WallType::Int200 });
        p.add(0, Kind::Door { host: 999, d: 9000., w: 900., h: 2100., flip: false });
        p.add(0, Kind::Duct { a: p2(0., 1000.), b: p2(3000., 1000.), w: 400., h: 300., z: 2700., sys: DuctSys::Supply });
        let mut q = p.clone();
        q.elements.iter_mut().for_each(|e| e.mark = "T-9".into());
        let file = export_ifc4(&q, "r");
        let lp = file.lines().find(|l| l.contains("=IFCLOCALPLACEMENT(")).unwrap().split('=').next().unwrap();
        // (5A-1 review B6: `\S\a` is now read as ISO 8859-1; another code page is not)
        let text = file.replacen("DATA;\n", &format!("DATA;\n#999990=IFCBEAM('2abcdefghijklmnopqrstu',$,'b',$,$,{lp},$,$,$);\n#999991=IFCLABEL('\\PB\\a');\n"), 1);
        // Without SpoolTag the Tag is the mark.
        let text: String = text.lines().filter(|l| !l.contains("'SpoolTag'")).collect::<Vec<_>>().join("\n");
        let (back, r) = import_ifc_report(&text).unwrap();
        assert_eq!(r.hostless_openings, 1);
        assert_eq!(r.unread.get("IFCBEAM"), Some(&1));
        assert_eq!(r.unknown_text, 1);
        assert!(back.elements.iter().all(|e| e.mark == "T-9"));
        assert_eq!(r.summary(), "호스트 없는 문과 창 1개, 읽지 않은 IFCBEAM 1개, 읽지 못한 글자 지시 1개");
    }

    /// Stage 5 decision 9: an imported IFC is untrusted. Each broken file gives
    /// an error that says why, or a model, and never a panic or a hang.
    #[test]
    fn broken_ifc_files_give_reasons_not_panics() {
        let mut p = Project::blank();
        p.add(0, Kind::Wall { a: p2(0., 0.), b: p2(4000., 0.), t: 200., h: 3000., wt: WallType::Int200 });
        p.add(0, Kind::Duct { a: p2(0., 1000.), b: p2(3000., 1000.), w: 400., h: 300., z: 2700., sys: DuctSys::Supply });
        let file = export_ifc4(&p, "broken");
        let both = |t: &str| (import_ifc(t).map(|_| ()), import_ifc_solids(t).map(|_| ()));
        for (case, text, why) in [
            ("empty", String::new(), "빈 파일"),
            ("blank", " \r\n".to_string(), "빈 파일"),
            ("truncated", file[..file[..file.len() / 2].rfind(";\n").unwrap() + 3].to_string(), "잘린"),
            ("no ENDSEC", file[..file.rfind("ENDSEC").unwrap()].to_string(), "잘린"),
            ("open quote", file[..file.find("IFCWALL('").unwrap() + 9].to_string(), "따옴표"),
            ("open quote mid-file", file.replacen("IFCWALL('", "IFCWALL('x", 1).replacen("',#", "x,#", 1), "따옴표"),
            ("deep", file.replacen("DATA;\n", &format!("DATA;\n#999999=IFCX({}1{});\n", "(".repeat(100_000), ")".repeat(100_000)), 1), "깊게"),
            ("not step", "hello world;".to_string(), "DATA 구역이 없"),
        ] {
            let (a, b) = both(&text);
            assert!(a.as_ref().is_err_and(|e| e.contains(why)), "{case}: {a:?}");
            assert!(b.as_ref().is_err_and(|e| e.contains(why)), "{case}: {b:?}");
        }
        // A placement chain that loops back on itself still reads.
        let wall = file.lines().find(|l| l.contains("=IFCWALL(")).unwrap();
        let args = split_step_args(&wall[wall.find('(').unwrap() + 1..wall.rfind(')').unwrap()]);
        let looped = file
            .replacen(wall, &wall.replacen(args[5], "#999991", 1), 1)
            .replacen("DATA;\n", "DATA;\n#999991=IFCLOCALPLACEMENT(#999992,$);\n#999992=IFCLOCALPLACEMENT(#999991,$);\n", 1);
        assert!(looped.contains("IFCWALL(") && looped != file);
        let _ = both(&looped);
        // Numbers too large to be lengths are not read as lengths.
        for big in ["1.E400", "-1.E400", "1.E300", "99999999999999999999999999"] {
            let huge: Vec<String> = file.lines().map(|l| match l.find("IFCCARTESIANPOINT((") {
                Some(i) => format!("{}IFCCARTESIANPOINT(({big},{big},{big}));", &l[..i]),
                None => l.to_string(),
            }).collect();
            let huge = huge.join("\n");
            assert_ne!(huge, file);
            if let Ok(q) = import_ifc(&huge) {
                for e in &q.elements {
                    let j = serde_json::to_string(&e.kind).unwrap();
                    assert!(!j.contains("null") && !j.contains("inf"), "{big}: {j}");
                }
            }
            let _ = import_ifc_solids(&huge);
            assert_eq!(parse_f64(big), None);
        }
    }

    #[test]
    fn step_rows_keep_last_definition_and_product_order() {
        let text = "DATA;#32=ifcWall('z');#4=IFCDOOR('removed');#7=IFCTEXT('skip');\
                    #4=Ifc/**/Wall('kept');#3=IFCPOINT(1);ENDSEC;#32=IFCLINE();";
        let items = parse_step_entities(text).unwrap();
        assert_eq!(items.len(), 4);
        assert_eq!(items[&4].name, "IFCWALL");
        assert_eq!(items[&4].args, "'kept'");
        assert_eq!(items[&32].name, "IFCWALL");

        let mut p = Project::blank();
        for y in [200., 100.] {
            p.add(0, Kind::Tray { a: p2(0.,y), b: p2(2000.,y), w:250., h:100., z:3200., sys: crate::model::TraySys::Power });
        }
        let file = export_ifc4(&p, "order");
        let original = import_ifc(&file).unwrap();
        assert_eq!(original.elements.len(), 2);
        let mut lines: Vec<_> = file.lines().collect();
        let ids: Vec<_> = lines.iter().enumerate().filter(|(_, l)| l.contains("=IFCCABLECARRIERSEGMENT(")).map(|(i,_)| i).collect();
        assert_eq!(ids.len(), 2);
        lines.swap(ids[0], ids[1]);
        let reversed = import_ifc(&lines.join("\n")).unwrap();
        assert_eq!(serde_json::to_vec(&original).unwrap(), serde_json::to_vec(&reversed).unwrap());
    }

    #[test]
    fn step_reparse_uses_the_current_text_even_for_equal_length_edits() {
        let text = String::from("DATA;\n#1=IFCLABEL('x');#2=IFCPOINT((1,2));ENDSEC;");
        let before = parse_step_entities(&text).unwrap();
        let text = text.replace("'x'", "'y'").replace("(1,2)", "(1,3)");
        let after = parse_step_entities(&text).unwrap();
        assert_eq!(before[&1].args, "'x'");
        assert_eq!(before[&2].args, "(1,2)");
        assert_eq!(after[&1].args, "'y'");
        assert_eq!(after[&2].args, "(1,3)");
    }

    /// A small IFC file for the reference-box tests: `unit` lines first, then whatever
    /// `body` pushes (`#n=` numbers are given by `push`).
    struct MiniIfc(Vec<String>);
    impl MiniIfc {
        fn new(unit: &[&str]) -> Self {
            let mut f = MiniIfc(Vec::new());
            let ids: Vec<u32> = unit.iter().map(|u| f.push(u)).collect();
            let last = *ids.last().unwrap();
            f.push(&format!("IFCUNITASSIGNMENT((#{last}))"));
            f
        }
        fn mm() -> Self {
            Self::new(&["IFCSIUNIT(*,.LENGTHUNIT.,.MILLI.,.METRE.)"])
        }
        fn push(&mut self, e: &str) -> u32 {
            self.0.push(e.to_string());
            self.0.len() as u32
        }
        fn pt(&mut self, c: &[f64]) -> u32 {
            let s: Vec<String> = c.iter().map(|v| format!("{v:.4}")).collect();
            self.push(&format!("IFCCARTESIANPOINT(({}))", s.join(",")))
        }
        fn dir(&mut self, c: &[f64]) -> u32 {
            let s: Vec<String> = c.iter().map(|v| format!("{v:.4}")).collect();
            self.push(&format!("IFCDIRECTION(({}))", s.join(",")))
        }
        /// `IFCAXIS2PLACEMENT3D` at `o` with optional z and x axes.
        fn ax3(&mut self, o: [f64; 3], z: Option<[f64; 3]>, x: Option<[f64; 3]>) -> u32 {
            let p = self.pt(&o);
            let z = z.map_or("$".to_string(), |z| format!("#{}", self.dir(&z)));
            let x = x.map_or("$".to_string(), |x| format!("#{}", self.dir(&x)));
            self.push(&format!("IFCAXIS2PLACEMENT3D(#{p},{z},{x})"))
        }
        /// An extruded rectangle `xd` by `yd` with its profile at `pp` (rotated to `px`),
        /// the solid at `pos`, along `d` for `depth`.
        fn rect_solid(&mut self, xd: f64, yd: f64, pp: [f64; 2], px: [f64; 2], pos: u32, d: [f64; 3], depth: f64) -> u32 {
            let p = self.pt(&pp);
            let x = self.dir(&px);
            let a2 = self.push(&format!("IFCAXIS2PLACEMENT2D(#{p},#{x})"));
            let prof = self.push(&format!("IFCRECTANGLEPROFILEDEF(.AREA.,$,#{a2},{xd:.4},{yd:.4})"));
            let dd = self.dir(&d);
            self.push(&format!("IFCEXTRUDEDAREASOLID(#{prof},#{pos},#{dd},{depth:.4})"))
        }
        /// A beam placed at `place` (an `IFCAXIS2PLACEMENT3D`) with these body items.
        fn beam(&mut self, place: u32, items: &[u32]) -> u32 {
            let lp = self.push(&format!("IFCLOCALPLACEMENT($,#{place})"));
            self.elem("IFCBEAM", &format!("#{lp}"), items)
        }
        /// An element of `kind` with the placement argument `lp` (`#n` or `$`).
        fn elem(&mut self, kind: &str, lp: &str, items: &[u32]) -> u32 {
            let it: Vec<String> = items.iter().map(|i| format!("#{i}")).collect();
            let rep = self.push(&format!("IFCSHAPEREPRESENTATION($,'Body','SweptSolid',({}))", it.join(",")));
            let pds = self.push(&format!("IFCPRODUCTDEFINITIONSHAPE($,$,(#{rep}))"));
            self.push(&format!("{kind}('g',$,'b',$,$,{lp},#{pds},$,$)"))
        }
        fn text(&self) -> String {
            let body: Vec<String> = self.0.iter().enumerate().map(|(i, e)| format!("#{}={e};", i + 1)).collect();
            format!("ISO-10303-21;\nHEADER;\nENDSEC;\nDATA;\n{}\nENDSEC;\nEND-ISO-10303-21;\n", body.join("\n"))
        }
    }

    fn near_box(got: &([f32; 3], [f32; 3]), mn: [f32; 3], mx: [f32; 3]) -> bool {
        (0..3).all(|k| (got.0[k] - mn[k]).abs() < 0.5 && (got.1[k] - mx[k]).abs() < 0.5)
    }

    /// 2d 4.2: the class table: walls and their aggregated parts and cladding are counted
    /// as walls, slabs and flooring are floors, typed and flat untyped coverings are
    /// ceilings, zones, voids and ports are not counted, the rest are obstacles.
    #[test]
    fn reference_ifc_kinds_from_one_table() {
        assert_eq!(ifc_class("IFCSLAB", "$"), IfcClass::Floor);
        assert_eq!(ifc_class("IFCCOVERING", ".FLOORING."), IfcClass::Floor);
        assert_eq!(ifc_class("IFCCOVERING", ".CEILING."), IfcClass::Ceiling);
        for t in [".CLADDING.", ".INSULATION.", ".SKIRTINGBOARD.", ".MOLDING."] {
            assert_eq!(ifc_class("IFCCOVERING", t), IfcClass::Wall, "{t}");
        }
        for k in ["IFCSPATIALZONE", "IFCEXTERNALSPATIALELEMENT", "IFCVOIDINGFEATURE", "IFCOPENINGELEMENT", "IFCDISTRIBUTIONPORT", "IFCSTRUCTURALCURVEMEMBER", "IFCGRID", "IFCANNOTATION", "IFCSPACE"] {
            assert_eq!(ifc_class(k, "$"), IfcClass::NotShape, "{k}");
        }
        assert_eq!(ifc_class("IFCBEAM", "$"), IfcClass::Obstacle);
        assert_eq!(ifc_class("IFCCOVERING", ".ROOFING."), IfcClass::Obstacle);
        let z = [0.0, 0.0, 1.0];
        let mut f = MiniIfc::mm();
        let solid = |f: &mut MiniIfc, o: [f64; 3], xd: f64, yd: f64, h: f64| {
            let pos = f.ax3(o, None, None);
            f.rect_solid(xd, yd, [xd * 0.5, yd * 0.5], [1.0, 0.0], pos, z, h)
        };
        let place = |f: &mut MiniIfc| {
            let at = f.ax3([0.0; 3], None, None);
            format!("#{}", f.push(&format!("IFCLOCALPLACEMENT($,#{at})")))
        };
        // a slab, a flat untyped covering (ceiling), a thick untyped covering (obstacle),
        // a cladding, a wall with an aggregated member, a zone and a beam
        let s = solid(&mut f, [0.0, 0.0, -200.0], 6000.0, 6000.0, 200.0);
        let lp = place(&mut f);
        f.elem("IFCSLAB", &lp, &[s]);
        let s = solid(&mut f, [0.0, 0.0, 2700.0], 6000.0, 6000.0, 20.0);
        let lp = place(&mut f);
        f.elem("IFCCOVERING", &lp, &[s]);
        let s = solid(&mut f, [0.0, 0.0, 1000.0], 500.0, 500.0, 600.0);
        let lp = place(&mut f);
        f.elem("IFCCOVERING", &lp, &[s]);
        let s = solid(&mut f, [0.0, 0.0, 0.0], 6000.0, 50.0, 3000.0);
        let lp = place(&mut f);
        let it = f.push(&format!("IFCSHAPEREPRESENTATION($,'Body','SweptSolid',(#{s}))"));
        let pds = f.push(&format!("IFCPRODUCTDEFINITIONSHAPE($,$,(#{it}))"));
        f.push(&format!("IFCCOVERING('g',$,'c',$,$,{lp},#{pds},$,.CLADDING.)"));
        let s = solid(&mut f, [0.0, 0.0, 0.0], 6000.0, 200.0, 3000.0);
        let lp = place(&mut f);
        let wall = f.elem("IFCWALL", &lp, &[s]);
        let s = solid(&mut f, [0.0, 0.0, 0.0], 100.0, 100.0, 3000.0);
        let lp = place(&mut f);
        let part = f.elem("IFCMEMBER", &lp, &[s]);
        f.push(&format!("IFCRELAGGREGATES('r',$,$,$,#{wall},(#{part}))"));
        let s = solid(&mut f, [0.0, 0.0, 0.0], 6000.0, 6000.0, 3000.0);
        let lp = place(&mut f);
        f.elem("IFCSPATIALZONE", &lp, &[s]);
        let s = solid(&mut f, [1000.0, 1000.0, 2800.0], 300.0, 300.0, 300.0);
        let lp = place(&mut f);
        f.elem("IFCBEAM", &lp, &[s]);
        let r = import_ifc_solids(&f.text()).unwrap();
        assert_eq!((r.boxes.len(), r.slabs.len(), r.coverings.len(), r.walls_skipped, r.unreadable), (3, 1, 1, 3, 0), "{r:?}");
        assert!(r.boxes.contains(&r.slabs[0]));
    }

    #[test]
    fn nested_cover_and_curtain_parts() {
        let mut f=MiniIfc::mm();
        let pos=f.ax3([0.0,0.0,2700.0],None,None);
        let solid=f.rect_solid(13000.0,3000.0,[6500.0,1500.0],[1.0,0.0],pos,[0.0,0.0,1.0],20.0);
        let mut child=f.elem("IFCPLATE","$",&[solid]);
        for level in 0..=7 {
            let kind=if level==7 {"IFCCURTAINWALL"}else{"IFCELEMENTASSEMBLY"};
            let id=f.push(&format!("{kind}('a',$,$,$,$,$,$,$,$)"));
            f.push(&format!("IFCRELAGGREGATES('r',$,$,$,#{id},(#{child}))"));
            child=id;
        }
        let cover=f.elem("IFCCOVERING","$",&[solid]);
        let ty=f.push("IFCCOVERINGTYPE('t',$,$,$,$,$,$,$,$,.NOTDEFINED.)");
        f.push(&format!("IFCRELDEFINESBYTYPE('r',$,$,$,(#{cover}),#{ty})"));
        let a=import_ifc_solids(&f.text()).unwrap();
        assert_eq!((a.boxes.len(),a.walls_skipped,a.coverings.len()),(0,1,1),"{a:?}");
    }

    #[test]
    fn rotated_untyped_coverings_use_real_thickness() {
        for (deg,width,typ,wall) in [(0.0f64,20,"$",true),(30.0,20,"$",true),(30.0,20,".CLADDING.",true),(45.0,100,"$",true),(45.0,101,"$",false),(89.5,20,".NOTDEFINED.",true)] {
            let (s,c)=deg.to_radians().sin_cos();
            let text=format!(r#"ISO-10303-21;
HEADER;
FILE_SCHEMA(('IFC4'));
ENDSEC;
DATA;
#30=IFCSLAB('g2',$,$,$,$,$,#31,$,.FLOOR.);
#31=IFCPRODUCTDEFINITIONSHAPE($,$,(#32));
#32=IFCSHAPEREPRESENTATION($,'Box','BoundingBox',(#33));
#33=IFCBOUNDINGBOX(#34,26000.,16000.,200.);
#34=IFCCARTESIANPOINT((0.,0.,3700.));
#14=IFCCARTESIANPOINT((0.,0.,0.));
#13=IFCBOUNDINGBOX(#14,13000.,{width}.,3000.);
#12=IFCSHAPEREPRESENTATION($,'Box','BoundingBox',(#13));
#11=IFCPRODUCTDEFINITIONSHAPE($,$,(#12));
#10=IFCCOVERING('g',$,'Test',$,$,#90,#11,$,{typ});
#93=IFCDIRECTION(({c},{s},0.));
#92=IFCCARTESIANPOINT((100.,6780.,0.));
#91=IFCAXIS2PLACEMENT3D(#92,$,#93);
#90=IFCLOCALPLACEMENT($,#91);
#2=IFCUNITASSIGNMENT((#1));
#1=IFCSIUNIT(*,.LENGTHUNIT.,.MILLI.,.METRE.);
ENDSEC;
END-ISO-10303-21;"#);
            let a=import_ifc_solids(&text).unwrap();
            assert_eq!((a.walls_skipped,a.slabs.len(),a.boxes.len()),(usize::from(wall),1,if wall {1}else{2}),"{deg} {width} {typ}");
        }
    }

    #[test]
    fn parts_and_covering_types() {
        let mut f = MiniIfc::mm();
        let piece = |f: &mut MiniIfc, k: &str, y, thick, z, h| {
            let pos = f.ax3([100.0, y, z], None, None);
            let solid = f.rect_solid(23800.0, thick, [11900.0, thick*0.5], [1.0, 0.0], pos, [0.0,0.0,1.0], h);
            f.elem(k, "$", &[solid])
        };
        #[cfg(not(target_arch="wasm32"))]
        {
            let mut file=MiniIfc::mm();
            piece(&mut file,"IFCSLAB",0.0,16000.0,3700.0,200.0);
            let path=std::env::temp_dir().join(format!("planbom-floor-{}.ifc",std::process::id()));
            std::fs::write(&path,file.text()).unwrap();
            let mut rb=crate::brief::parse_brief_bytes(br#"{"levels":2,"ref_ifc_path":"floor.ifc"}"#).unwrap();
            rb.brief.ref_ifc_path=Some(path.to_string_lossy().into_owned());
            crate::brief::finish_references(&mut rb,None,None).unwrap();
            std::fs::remove_file(&path).unwrap();
            assert_eq!(rb.brief.ref_slabs.len(),1);
            let run=crate::autobim::run_autonomous_bim_loop(&Project::blank(),&rb,&crate::autobim::AutoBimConfig {offline_mode:true,..Default::default()},None);
            assert!(run.built && run.scorecard.critical_defects()==0);
        }
        let slab = f.push("IFCSLAB('g',$,$,$,$,$,$,$,$)");
        let mid = f.push("IFCBUILDINGELEMENTPART('m',$,$,$,$,$,$,$,$)");
        for (z,h) in [(3700.0,150.0),(3850.0,50.0)] {
            let id = piece(&mut f, "IFCBUILDINGELEMENTPART", 0.0, 16000.0, z, h);
            f.push(&format!("IFCRELAGGREGATES('r',$,$,$,#{mid},(#{id}))"));
        }
        f.push(&format!("IFCRELAGGREGATES('r',$,$,$,#{slab},(#{mid}))"));
        let a = import_ifc_solids(&f.text()).unwrap();
        assert_eq!(a.slabs.len(), 2, "{a:?}");
        let mut rb = crate::brief::parse_brief_bytes(br#"{"levels":2}"#).unwrap();
        rb.brief.ref_obstacles = a.boxes;
        rb.brief.ref_slabs = a.slabs;
        let r = crate::autobim::run_autonomous_bim_loop(&Project::blank(), &rb, &crate::autobim::AutoBimConfig { offline_mode: true, ..Default::default() }, None);
        assert!(r.built && !r.scorecard.defects.iter().any(|d| d.severity == crate::bimcheck::DefectSeverity::Critical), "{:?}", r.scorecard.defects);
        for (typ, w, h) in [("CLADDING",20.0,3000.0),("FLOORING",4000.0,20.0),("CEILING",4000.0,20.0),("",100.0,3000.0)] {
            let id = piece(&mut f, "IFCCOVERING", 6780.0, w, 0.0, h);
            if !typ.is_empty() {
                let ty = f.push(&format!("IFCCOVERINGTYPE('t',$,$,$,$,$,$,$,$,.{typ}.)"));
                f.push(&format!("IFCRELDEFINESBYTYPE('r',$,$,$,(#{id}),#{ty})"));
            }
        }
        let r = import_ifc_solids(&f.text()).unwrap();
        assert_eq!((r.slabs.len(), r.coverings.len(), r.walls_skipped, r.boxes.len()), (3,1,2,3), "{r:?}");
    }

    /// tests-9: the assertion table of the review, one small file per row, and the
    /// statement, placement and kind rules of 5.1 and 5.2.
    #[test]
    fn ifc_assertion_table() {
        let z = [0.0, 0.0, 1.0];
        // (boxes, unreadable, walls_skipped, coverings)
        let read = |f: &MiniIfc| {
            let s = import_ifc_solids(&f.text()).unwrap();
            (s.boxes, s.unreadable, s.walls_skipped, s.coverings)
        };
        let one = |f: &MiniIfc, mn: [f32; 3], mx: [f32; 3], case: &str| {
            let (b, u, w, c) = read(f);
            assert_eq!((b.len(), u, w, c.len()), (1, 0, 0, 0), "{case}: {b:?}");
            assert!(near_box(&b[0], mn, mx), "{case}: {:?}, 기대 {mn:?}~{mx:?}", b[0]);
        };
        let profile_solid = |f: &mut MiniIfc, prof: &str, pos: u32, d: [f64; 3], depth: f64| {
            let p = f.push(prof);
            let dd = f.dir(&d);
            f.push(&format!("IFCEXTRUDEDAREASOLID(#{p},#{pos},#{dd},{depth:.4})"))
        };
        // circle r 200, length 1000
        let mut f = MiniIfc::mm();
        let pos = f.ax3([0.0; 3], None, None);
        let s = profile_solid(&mut f, "IFCCIRCLEPROFILEDEF(.AREA.,$,$,200.)", pos, z, 1000.0);
        let at = f.ax3([0.0; 3], None, None);
        f.beam(at, &[s]);
        one(&f, [-200.0, -200.0, 0.0], [200.0, 200.0, 1000.0], "원형 r200");
        // hollow rectangle 400 x 200
        let mut f = MiniIfc::mm();
        let pos = f.ax3([0.0; 3], None, None);
        let s = profile_solid(&mut f, "IFCRECTANGLEHOLLOWPROFILEDEF(.AREA.,$,$,400.,200.,10.,$,$)", pos, z, 1000.0);
        let at = f.ax3([0.0; 3], None, None);
        f.beam(at, &[s]);
        one(&f, [-200.0, -100.0, 0.0], [200.0, 100.0, 1000.0], "속 빈 사각 400x200");
        // bounding box at (100,200,300), 1000 x 500 x 400 (a `Box` representation)
        let mut f = MiniIfc::mm();
        let c = f.pt(&[100.0, 200.0, 300.0]);
        let bb = f.push(&format!("IFCBOUNDINGBOX(#{c},1000.,500.,400.)"));
        let lp_ax = f.ax3([0.0; 3], None, None);
        let lp = f.push(&format!("IFCLOCALPLACEMENT($,#{lp_ax})"));
        let rep = f.push(&format!("IFCSHAPEREPRESENTATION($,'Box','BoundingBox',(#{bb}))"));
        let pds = f.push(&format!("IFCPRODUCTDEFINITIONSHAPE($,$,(#{rep}))"));
        f.push(&format!("IFCBEAM('g',$,'b',$,$,#{lp},#{pds},$,$)"));
        one(&f, [100.0, 200.0, 300.0], [1100.0, 700.0, 700.0], "경계 상자");
        // centimetres: r 20, length 100
        let mut f = MiniIfc::new(&["IFCSIUNIT(*,.LENGTHUNIT.,.CENTI.,.METRE.)"]);
        let pos = f.ax3([0.0; 3], None, None);
        let s = profile_solid(&mut f, "IFCCIRCLEPROFILEDEF(.AREA.,$,$,20.)", pos, z, 100.0);
        let at = f.ax3([0.0; 3], None, None);
        f.beam(at, &[s]);
        one(&f, [-200.0, -200.0, 0.0], [200.0, 200.0, 1000.0], "CENTI");
        // a direction (0,0,2) is a direction, not a length
        let mut f = MiniIfc::mm();
        let pos = f.ax3([0.0; 3], None, None);
        let s = f.rect_solid(400.0, 200.0, [0.0, 0.0], [1.0, 0.0], pos, [0.0, 0.0, 2.0], 1000.0);
        let at = f.ax3([0.0; 3], None, None);
        f.beam(at, &[s]);
        one(&f, [-200.0, -100.0, 0.0], [200.0, 100.0, 1000.0], "방향 (0,0,2)");
        // z axis (1,0,0), x axis (1,1,0) (not square to z), 400 x 200, length 3000
        let mut f = MiniIfc::mm();
        let pos = f.ax3([0.0; 3], Some([1.0, 0.0, 0.0]), Some([1.0, 1.0, 0.0]));
        let s = f.rect_solid(400.0, 200.0, [0.0, 0.0], [1.0, 0.0], pos, z, 3000.0);
        let at = f.ax3([0.0; 3], None, None);
        f.beam(at, &[s]);
        one(&f, [0.0, -200.0, -100.0], [3000.0, 200.0, 100.0], "z축 (1,0,0), x축 (1,1,0)");
        // five nested placements of 100 each
        let mut f = MiniIfc::mm();
        let mut parent = "$".to_string();
        for _ in 0..5 {
            let ax = f.ax3([0.0, 0.0, 100.0], None, None);
            parent = format!("#{}", f.push(&format!("IFCLOCALPLACEMENT({parent},#{ax})")));
        }
        let pos = f.ax3([0.0; 3], None, None);
        let s = f.rect_solid(100.0, 100.0, [0.0, 0.0], [1.0, 0.0], pos, z, 100.0);
        f.elem("IFCBEAM", &parent, &[s]);
        one(&f, [-50.0, -50.0, 500.0], [50.0, 50.0, 600.0], "다섯 겹 배치");
        // one wall: no box, one skipped; the STANDARDCASE, ELEMENTEDCASE and curtain
        // wall forms count the same
        for kind in ["IFCWALL", "IFCWALLSTANDARDCASE", "IFCWALLELEMENTEDCASE", "IFCCURTAINWALL", "IFCDOORSTANDARDCASE", "IFCWINDOWSTANDARDCASE", "IFCOPENINGSTANDARDCASE"] {
            // 2d 4.2: an opening is a void, not counted at all
            let want = if kind == "IFCOPENINGSTANDARDCASE" { (0, 0, 0, 0) } else { (0, 0, 1, 0) };
            let mut f = MiniIfc::mm();
            let pos = f.ax3([0.0; 3], None, None);
            let s = f.rect_solid(4000.0, 200.0, [0.0, 0.0], [1.0, 0.0], pos, z, 3000.0);
            let at = f.ax3([0.0; 3], None, None);
            let lp = f.push(&format!("IFCLOCALPLACEMENT($,#{at})"));
            f.elem(kind, &format!("#{lp}"), &[s]);
            let (b, u, w, c) = read(&f);
            assert_eq!((b.len(), u, w, c.len()), want, "{kind}");
        }
        // grids, annotations, spaces: not counted at all
        for kind in ["IFCGRID", "IFCANNOTATION", "IFCSPACE", "IFCVIRTUALELEMENT"] {
            let mut f = MiniIfc::mm();
            let pos = f.ax3([0.0; 3], None, None);
            let s = f.rect_solid(100.0, 100.0, [0.0, 0.0], [1.0, 0.0], pos, z, 100.0);
            let at = f.ax3([0.0; 3], None, None);
            let lp = f.push(&format!("IFCLOCALPLACEMENT($,#{at})"));
            f.elem(kind, &format!("#{lp}"), &[s]);
            let (b, u, w, c) = read(&f);
            assert_eq!((b.len(), u, w, c.len()), (0, 0, 0, 0), "{kind}");
        }
        // a beam whose placement points at nothing: one unread, no box
        let mut f = MiniIfc::mm();
        let pos = f.ax3([0.0; 3], None, None);
        let s = f.rect_solid(100.0, 100.0, [0.0, 0.0], [1.0, 0.0], pos, z, 100.0);
        f.elem("IFCBEAM", "#999", &[s]);
        let (b, u, ..) = read(&f);
        assert_eq!((b.len(), u), (0, 1), "깨진 배치");
        // a beam with no body items: unread
        let mut f = MiniIfc::mm();
        let at = f.ax3([0.0; 3], None, None);
        f.beam(at, &[]);
        let (b, u, ..) = read(&f);
        assert_eq!((b.len(), u), (0, 1), "빈 형상");
        // a grid placement: unread
        let mut f = MiniIfc::mm();
        let gp = f.push("IFCGRIDPLACEMENT($,#1,$)");
        let pos = f.ax3([0.0; 3], None, None);
        let s = f.rect_solid(100.0, 100.0, [0.0, 0.0], [1.0, 0.0], pos, z, 100.0);
        f.elem("IFCBEAM", &format!("#{gp}"), &[s]);
        let (b, u, ..) = read(&f);
        assert_eq!((b.len(), u), (0, 1), "격자 배치");
        // placement `$`: the origin
        let mut f = MiniIfc::mm();
        let pos = f.ax3([300.0, 0.0, 0.0], None, None);
        let s = f.rect_solid(100.0, 100.0, [0.0, 0.0], [1.0, 0.0], pos, z, 100.0);
        f.elem("IFCBEAM", "$", &[s]);
        one(&f, [250.0, -50.0, 0.0], [350.0, 50.0, 100.0], "배치 $");
        // a covering goes to `coverings`, not to the boxes
        let mut f = MiniIfc::mm();
        let pos = f.ax3([0.0, 0.0, 2700.0], None, None);
        let s = f.rect_solid(6000.0, 6000.0, [3000.0, 3000.0], [1.0, 0.0], pos, z, 20.0);
        let at = f.ax3([0.0; 3], None, None);
        let lp = f.push(&format!("IFCLOCALPLACEMENT($,#{at})"));
        f.elem("IFCCOVERING", &format!("#{lp}"), &[s]);
        let (b, u, w, c) = read(&f);
        assert_eq!((b.len(), u, w, c.len()), (0, 0, 0, 1), "천장");
        assert!(near_box(&c[0], [0.0, 0.0, 2700.0], [6000.0, 6000.0, 2720.0]), "{c:?}");
        // statements: two on one line, comments with `;` inside, `;` inside a string
        let mut f = MiniIfc::mm();
        let pos = f.ax3([0.0; 3], None, None);
        let s = f.rect_solid(100.0, 100.0, [0.0, 0.0], [1.0, 0.0], pos, z, 100.0);
        let at = f.ax3([0.0; 3], None, None);
        f.beam(at, &[s]);
        let base = read(&f).0;
        let packed = f.text().replace(";\n#", "; /* 주석; #77=IFCWALL(); */ #").replace("IFCBEAM('g'", "IFCBEAM('g;h'");
        let s2 = import_ifc_solids(&packed).unwrap();
        assert_eq!((s2.boxes.len(), s2.unreadable, s2.walls_skipped), (1, 0, 0), "한 줄: {packed}");
        assert!(near_box(&s2.boxes[0], base[0].0, base[0].1));
        // a statement split over lines with CR LF
        let split = f.text().replace(",", ",\r\n");
        let s3 = import_ifc_solids(&split).unwrap();
        assert_eq!((s3.boxes.len(), s3.unreadable), (1, 0), "여러 줄");
    }

    /// mcp-0: the six cases of the review, each with no unreadable element.
    #[test]
    fn reference_boxes_follow_every_placement() {
        let z = [0.0, 0.0, 1.0];
        let check = |f: MiniIfc, want: &[([f32; 3], [f32; 3])], case: &str| {
            let s = import_ifc_solids(&f.text()).unwrap();
            assert_eq!(s.unreadable, 0, "{case}");
            assert_eq!(s.boxes.len(), want.len(), "{case}: {:?}", s.boxes);
            for (g, w) in s.boxes.iter().zip(want) {
                assert!(near_box(g, w.0, w.1), "{case}: {g:?}, 기대 {w:?}");
            }
        };
        // (1) solid Position (8000,6000,2500), 2000 x 300 x 400
        let mut f = MiniIfc::mm();
        let pos = f.ax3([8000.0, 6000.0, 2500.0], None, None);
        let s = f.rect_solid(2000.0, 300.0, [0.0, 0.0], [1.0, 0.0], pos, z, 400.0);
        let at = f.ax3([0.0; 3], None, None);
        f.beam(at, &[s]);
        check(f, &[([7000.0, 5850.0, 2500.0], [9000.0, 6150.0, 2900.0])], "(1)");
        // (2) profile Position (1000,150)
        let mut f = MiniIfc::mm();
        let pos = f.ax3([0.0; 3], None, None);
        let s = f.rect_solid(2000.0, 300.0, [1000.0, 150.0], [1.0, 0.0], pos, z, 400.0);
        let at = f.ax3([0.0; 3], None, None);
        f.beam(at, &[s]);
        check(f, &[([0.0, 0.0, 0.0], [2000.0, 300.0, 400.0])], "(2)");
        // (2b) the profile turned 90 degrees
        let mut f = MiniIfc::mm();
        let pos = f.ax3([0.0; 3], None, None);
        let s = f.rect_solid(2000.0, 300.0, [0.0, 0.0], [0.0, 1.0], pos, z, 400.0);
        let at = f.ax3([0.0; 3], None, None);
        f.beam(at, &[s]);
        check(f, &[([-150.0, -1000.0, 0.0], [150.0, 1000.0, 400.0])], "(2b)");
        // (3) at z 3000 along (0,0,-1), depth 400
        let mut f = MiniIfc::mm();
        let pos = f.ax3([0.0, 0.0, 3000.0], None, None);
        let s = f.rect_solid(2000.0, 300.0, [0.0, 0.0], [1.0, 0.0], pos, [0.0, 0.0, -1.0], 400.0);
        let at = f.ax3([0.0; 3], None, None);
        f.beam(at, &[s]);
        check(f, &[([-1000.0, -150.0, 2600.0], [1000.0, 150.0, 3000.0])], "(3)");
        // (4) a 6000 beam along x at z 3000: solid z axis = world x
        let mut f = MiniIfc::mm();
        let pos = f.ax3([0.0, 0.0, 3000.0], Some([1.0, 0.0, 0.0]), Some([0.0, 1.0, 0.0]));
        let s = f.rect_solid(300.0, 400.0, [0.0, 0.0], [1.0, 0.0], pos, z, 6000.0);
        let at = f.ax3([0.0; 3], None, None);
        f.beam(at, &[s]);
        check(f, &[([0.0, -150.0, 2800.0], [6000.0, 150.0, 3200.0])], "(4)");
        // (5) two items, at 0 and 5000: both read
        let mut f = MiniIfc::mm();
        let p0 = f.ax3([0.0; 3], None, None);
        let s0 = f.rect_solid(1000.0, 1000.0, [0.0, 0.0], [1.0, 0.0], p0, z, 500.0);
        let p1 = f.ax3([5000.0, 0.0, 0.0], None, None);
        let s1 = f.rect_solid(1000.0, 1000.0, [0.0, 0.0], [1.0, 0.0], p1, z, 500.0);
        let at = f.ax3([0.0; 3], None, None);
        f.beam(at, &[s0, s1]);
        check(f, &[([-500.0, -500.0, 0.0], [500.0, 500.0, 500.0]), ([4500.0, -500.0, 0.0], [5500.0, 500.0, 500.0])], "(5)");
        // (6) feet: at 10,10,10 ft, 10 x 1 x 1 ft
        let mut f = MiniIfc::new(&["IFCSIUNIT(*,.LENGTHUNIT.,$,.METRE.)", "IFCMEASUREWITHUNIT(IFCLENGTHMEASURE(0.3048),#1)", "IFCCONVERSIONBASEDUNIT(#99,.LENGTHUNIT.,'FOOT',#2)"]);
        let pos = f.ax3([0.0; 3], None, None);
        let s = f.rect_solid(10.0, 1.0, [0.0, 0.0], [1.0, 0.0], pos, z, 1.0);
        let at = f.ax3([10.0, 10.0, 10.0], None, None);
        f.beam(at, &[s]);
        check(f, &[([1524.0, 2895.6, 3048.0], [4572.0, 3200.4, 3352.8])], "(6)");
        // (6b) the same with spaces around the parentheses and commas (5A-1 review B7)
        let mut f = MiniIfc::new(&["IFCSIUNIT(*,.LENGTHUNIT.,$,.METRE.)", "IFCMEASUREWITHUNIT ( IFCLENGTHMEASURE ( 0.3048 ) , #1 )", "IFCCONVERSIONBASEDUNIT(#99,.LENGTHUNIT.,'FOOT',#2)"]);
        let pos = f.ax3([0.0; 3], None, None);
        let s = f.rect_solid(10.0, 1.0, [0.0, 0.0], [1.0, 0.0], pos, z, 1.0);
        let at = f.ax3([10.0, 10.0, 10.0], None, None);
        f.beam(at, &[s]);
        check(f, &[([1524.0, 2895.6, 3048.0], [4572.0, 3200.4, 3352.8])], "(6b)");
    }

    /// 1.3: the same beam written three ways (element placement, solid Position, nested
    /// placements in inches) gives the same box; unknown units are refused and shapes
    /// not read are counted.
    #[test]
    fn same_beam_three_ways_and_unread_shapes() {
        let z = [0.0, 0.0, 1.0];
        let want = ([11700.0, 7200.0, 2850.0], [12300.0, 8800.0, 3700.0]);
        // a: the element placed at the centre of the bottom
        let mut a = MiniIfc::mm();
        let pos = a.ax3([0.0; 3], None, None);
        let s = a.rect_solid(600.0, 1600.0, [0.0, 0.0], [1.0, 0.0], pos, z, 850.0);
        let at = a.ax3([12000.0, 8000.0, 2850.0], None, None);
        a.beam(at, &[s]);
        // b: the element at the origin, the solid Position carries the place
        let mut b = MiniIfc::mm();
        let pos = b.ax3([12000.0, 8000.0, 2850.0], None, None);
        let s = b.rect_solid(600.0, 1600.0, [0.0, 0.0], [1.0, 0.0], pos, z, 850.0);
        let at = b.ax3([0.0; 3], None, None);
        b.beam(at, &[s]);
        // c: inches, a parent placement turned 90 degrees, the profile turned back
        let mut c = MiniIfc::new(&["IFCSIUNIT(*,.LENGTHUNIT.,.MILLI.,.METRE.)", "IFCMEASUREWITHUNIT(IFCLENGTHMEASURE(25.4),#1)", "IFCCONVERSIONBASEDUNIT(#99,.LENGTHUNIT.,'INCH',#2)"]);
        let i = |v: f64| v / 25.4;
        let parent_ax = c.ax3([i(12000.0), 0.0, 0.0], None, Some([0.0, 1.0, 0.0]));
        let parent = c.push(&format!("IFCLOCALPLACEMENT($,#{parent_ax})"));
        let pos = c.ax3([0.0; 3], None, None);
        let s = c.rect_solid(i(600.0), i(1600.0), [0.0, 0.0], [0.0, -1.0], pos, z, i(850.0));
        let local = c.ax3([i(8000.0), 0.0, i(2850.0)], None, None);
        let lp = c.push(&format!("IFCLOCALPLACEMENT(#{parent},#{local})"));
        let rep = c.push(&format!("IFCSHAPEREPRESENTATION($,'Body','SweptSolid',(#{s}))"));
        let pds = c.push(&format!("IFCPRODUCTDEFINITIONSHAPE($,$,(#{rep}))"));
        c.push(&format!("IFCMEMBER('g',$,'m',$,$,#{lp},#{pds},$,$)"));
        for (name, f) in [("a", a), ("b", b), ("c", c)] {
            let s = import_ifc_solids(&f.text()).unwrap();
            assert_eq!((s.boxes.len(), s.unreadable), (1, 0), "{name}");
            assert!(near_box(&s.boxes[0], want.0, want.1), "{name}: {:?}", s.boxes[0]);
        }
        // unknown or missing unit: an error, not a guess
        let mut f = MiniIfc::new(&["IFCSIUNIT(*,.LENGTHUNIT.,$,.FURLONG.)"]);
        let at = f.ax3([0.0; 3], None, None);
        f.beam(at, &[]);
        assert!(import_ifc_solids(&f.text()).unwrap_err().contains("길이 단위"));
        let no_unit = MiniIfc::mm().text().replace("IFCUNITASSIGNMENT((#1))", "IFCPERSON($)");
        assert!(import_ifc_solids(&no_unit).unwrap_err().contains("IFCUNITASSIGNMENT"));
        // BREP, a mapped item, an I section: counted per element, the readable item kept
        let mut f = MiniIfc::mm();
        let brep = f.push("IFCFACETEDBREP(#1)");
        let at = f.ax3([0.0; 3], None, None);
        f.beam(at, &[brep]);
        let map = f.push("IFCMAPPEDITEM(#1,#2)");
        let at = f.ax3([0.0; 3], None, None);
        f.beam(at, &[map]);
        let ip = f.push("IFCISHAPEPROFILEDEF(.AREA.,$,$,200.,400.,8.,13.,$)");
        let pos = f.ax3([0.0; 3], None, None);
        let dd = f.dir(&z);
        let ish = f.push(&format!("IFCEXTRUDEDAREASOLID(#{ip},#{pos},#{dd},3000.)"));
        let pos = f.ax3([0.0; 3], None, None);
        let good = f.rect_solid(100.0, 100.0, [0.0, 0.0], [1.0, 0.0], pos, z, 100.0);
        let at = f.ax3([0.0; 3], None, None);
        f.beam(at, &[ish, good]);
        let s = import_ifc_solids(&f.text()).unwrap();
        // stage 5 O5: the I section is read now; the broken BREP and mapped item are named
        assert_eq!((s.boxes.len(), s.unreadable), (2, 2), "{s:?}");
        assert_eq!(s.unread.get("IFCSIUNIT"), Some(&1), "{s:?}");
        assert_eq!(s.unread.get("IFCMAPPEDITEM(IFCSIUNIT)"), Some(&1), "{s:?}");
    }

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
                sys: crate::model::TraySys::Power,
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
    fn ifc4_port_hosts_preserve_equipment_type() {
        let mut p = Project::blank();
        for (i, et) in EquipType::ALL.into_iter().enumerate() {
            p.add(0, Kind::Equip { p: p2(i as f32 * 2000., 0.), w:500., d:400., h:600.,
                rot:0., et, name:format!("Unit {i}") });
        }
        let file = export_ifc4(&p, "equipment");
        // stage 5 O3: one port each, bound by IFCRELNESTS
        assert_eq!(file.matches("=IFCRELNESTS(").count(), 5);
        assert_eq!(file.matches("=IFCUNITARYEQUIPMENT(").count(), 2);
        for ty in ["IFCPUMP", "IFCCHILLER", "IFCFAN"] {
            assert_eq!(file.matches(&format!("={ty}(")).count(), 1);
        }
        let rt = roundtrip_compare(&p).unwrap();
        assert_eq!((rt.compared, rt.matched), (5, 5));
    }

    #[test]
    fn ifc4_ids_and_junction_ports_are_stable_and_unique() {
        // IfcOpenShell compress of the same 128 bits; 2z used the second spelling.
        assert_eq!(ifc_global_id("elem:10003"), "0Fytgg$f$f3T7goqTftC9A");
        assert!(matches_product_guid(10003, "3$DwglwVwGtHwij7QTp2I0", ""));
        assert!(!matches_product_guid(10004, "3$DwglwVwGtHwij7QTp2I0", ""));
        let mut p = Project::blank();
        for (x, y) in [(3000.,0.), (-3000.,0.), (0.,3000.)] {
            p.add(0, Kind::Tray { a:p2(0.,0.), b:p2(x,y), w:250., h:100., z:3200., sys: crate::model::TraySys::Power });
        }
        let inspect = |p: &Project| {
            let file = export_ifc4(p, "junction");
            let entities = parse_step_entities(&file).unwrap();
            let mut ids = std::collections::BTreeSet::new();
            let mut paired = std::collections::HashSet::new();
            let mut hosts = HashMap::new();
            let mut edges = std::collections::BTreeSet::new();
            for e in entities.values() {
                let a = split_step_args(&e.args);
                if let Some(g) = a.first().filter(|s| s.starts_with('\'') && s.len() == 24).map(|s| parse_str(s)) {
                    assert!(g.as_bytes()[0] <= b'3' && ids.insert(g));
                }
                match e.name.as_ref() {
                    "IFCDISTRIBUTIONPORT" => {
                        assert_eq!(a.len(), 10);
                        // stage 5 O3: the flow direction is not known
                        assert_eq!((a[7], a[8], a[9]), (".NOTDEFINED.", ".CABLECARRIER.", ".ELECTRICAL."));
                    }
                    "IFCRELNESTS" => {
                        let host = parse_ref(a[4]).unwrap();
                        assert_eq!(entities[&host].name, "IFCCABLECARRIERSEGMENT");
                        for port in parse_ref_list(a[5]) {
                            assert_eq!(entities[&port].name, "IFCDISTRIBUTIONPORT");
                            assert!(hosts.insert(port,host).is_none());
                        }
                    }
                    "IFCRELCONNECTSPORTS" => {
                        let endpoints = [parse_ref(a[4]).unwrap(), parse_ref(a[5]).unwrap()];
                        for port in endpoints { assert!(paired.insert(port)); }
                        edges.insert((parse_str(a[0]), endpoints.map(|k| parse_str(split_step_args(&entities[&k].args)[0]))));
                    }
                    _ => {}
                }
            }
            assert_eq!((hosts.len(), paired.len(), edges.len()), (9, 6, 3));
            assert!(paired.iter().all(|k| hosts.contains_key(k)));
            (ids, edges)
        };
        let forward = inspect(&p);
        p.elements.reverse();
        assert_eq!(inspect(&p), forward);
    }

    #[test]
    fn ifc_quantities_use_the_declared_project_units() {
        // Project units: mm, m2, m3. A 24 m x 3 m x 0.2 m wall, a 10 m duct 0.5 x 0.3 m.
        let mut p = Project::blank();
        p.add(0, Kind::Wall { a: p2(0.0, 0.0), b: p2(24_000.0, 0.0), t: 200.0, h: 3000.0, wt: WallType::Int200 });
        p.add(0, Kind::Duct { a: p2(0.0, 2000.0), b: p2(10_000.0, 2000.0), w: 500.0, h: 300.0, z: 2800.0, sys: DuctSys::Supply });
        let ifc = export_ifc4(&p, "Units");
        assert!(ifc.contains("IFCSIUNIT(*,.LENGTHUNIT.,.MILLI.,.METRE.)"));
        assert!(ifc.contains("IFCSIUNIT(*,.AREAUNIT.,$,.SQUARE_METRE.)"));
        assert!(ifc.contains("IFCSIUNIT(*,.VOLUMEUNIT.,$,.CUBIC_METRE.)"));
        assert!(ifc.contains("IFCQUANTITYLENGTH('Length',$,$,24000.0000,$)"), "wall length must be in mm");
        assert!(ifc.contains("IFCQUANTITYLENGTH('Height',$,$,3000.0000,$)"));
        assert!(ifc.contains("IFCQUANTITYAREA('GrossSideArea',$,$,72.0000,$)"));
        assert!(ifc.contains("IFCQUANTITYVOLUME('GrossVolume',$,$,14.4000,$)"));
        assert!(ifc.contains("IFCQUANTITYLENGTH('Length',$,$,10000.0000,$)"));
        assert!(ifc.contains("IFCQUANTITYAREA('OuterSurfaceArea',$,$,16.0000,$)"));
        assert!(ifc.contains("IFCQUANTITYAREA('GrossCrossSectionArea',$,$,0.1500,$)"));
        assert!(!ifc.contains("IFCQUANTITYLENGTH('Length',$,$,24.0000,$)"));
        // tests-8 (P04): pipe and tray lengths are in mm too
        let mut q = Project::blank();
        q.add(0, Kind::Pipe { a: p2(0.0, 0.0), b: p2(4_000.0, 0.0), dia: 50.0, z: 2600.0, sys: PipeSys::HwSupply });
        q.add(0, Kind::Tray { a: p2(0.0, 1000.0), b: p2(3_000.0, 1000.0), w: 300.0, h: 100.0, z: 3000.0, sys: crate::model::TraySys::Power });
        let ifc = export_ifc4(&q, "Units");
        assert!(ifc.contains("IFCQUANTITYLENGTH('Length',$,$,4000.0000,$)"), "pipe length must be in mm");
        assert!(ifc.contains("IFCQUANTITYLENGTH('Length',$,$,3000.0000,$)"), "tray length must be in mm");
        assert!(!ifc.contains("IFCQUANTITYLENGTH('Length',$,$,4.0000,$)") && !ifc.contains("IFCQUANTITYLENGTH('Length',$,$,3.0000,$)"));
    }

    #[test]
    fn ifc_units_follow_project_not_library_or_step_order() {
        let mut p = Project::blank();
        let id = p.add(0, Kind::Tray { a:p2(0.,0.), b:p2(3000.,0.), w:250., h:100., z:3200., sys: crate::model::TraySys::Power });
        p.get_mut(id).unwrap().note = "A=20000".into();
        // fix-5a2 F5: a PlanBOM note wins over the typed values, so the note is renamed here:
        // the file reads as another program's and its typed values, in their units, count
        let file = export_ifc4(&p, "project").replace("'PlanBOM_Note'", "'Other'");
        let check = |text: &str, area: f32| {
            let q = import_ifc(text).unwrap();
            let rep = crate::mepeng::analyze_cable_trays(&q, &Default::default());
            assert_eq!((rep.rows[0].area_from_tag, rep.rows[0].cable_area_mm2), (true, area));
            assert!((rep.rows[0].fill_pct - area / 250.).abs() < 0.001);
            let g = crate::bimcheck::evaluate_bim_gates(&q, &Default::default());
            assert_eq!(g.defects.iter().any(|d| d.code == "TRAY_OVERFILL"), area > 15000.);
        };
        let library = "#90001=IFCSIUNIT(*,.LENGTHUNIT.,$,.METRE.);\n#90002=IFCSIUNIT(*,.AREAUNIT.,.MILLI.,.SQUARE_METRE.);\n#90003=IFCUNITASSIGNMENT((#90001,#90002));\n#90004=IFCPROJECTLIBRARY('0sX8GUQwhuxthwbWIUcFY0',$,'Library',$,$,$,$,$,#90003);\n";
        let first = file.replace("#1=", "#80001=").replace("#1,", "#80001,").replace("#1)", "#80001)");
        for text in [first.replace("DATA;\n", &format!("DATA;\n{}", library.replace("#90003", "#1"))),
                     file.replace("ENDSEC;\nEND-ISO", &format!("{library}ENDSEC;\nEND-ISO"))] {
            assert!(text.contains("IFCPROJECTLIBRARY"));
            check(&text, 20000.);
            check(&text.replace("IFCAREAMEASURE(0.02),$", "IFCAREAMEASURE(5000.),#90002"), 5000.);
            let qto = text.replace("'CableArea'", "'Unused'").replace("DATA;\n", &format!("DATA;\n#80002=IFCQUANTITYAREA('CableArea',$,#90002,20000.,$);\n#80003=IFCELEMENTQUANTITY('a',$,'Q',$,$,(#80002));\n#80004=IFCRELDEFINESBYPROPERTIES('b',$,$,$,(#{}),#80003);\n",
                text.lines().find(|s| s.contains("=IFCCABLECARRIERSEGMENT(")).unwrap().split('=').next().unwrap().trim_start_matches('#')));
            check(&qto, 20000.);
            check(&qto.replace("#90002,20000.", "$,0.01"), 10000.);
        }
    }

    #[test]
    fn ifc_dimension_conflict_missing_and_conversion() {
        let data = "DATA;\n#1=IFCSIUNIT(*,.LENGTHUNIT.,.MILLI.,.METRE.);
#2=IFCSIUNIT(*,.AREAUNIT.,$,.SQUARE_METRE.);
#3=IFCSIUNIT(*,.TIMEUNIT.,$,.SECOND.);
#4=IFCMEASUREWITHUNIT(IFCTIMEMEASURE(3600.),#3);
#5=IFCCONVERSIONBASEDUNIT(#99,.TIMEUNIT.,'HOUR',#4);
#6=IFCDERIVEDUNITELEMENT(#1,3);
#7=IFCDERIVEDUNITELEMENT(#5,-1);
#8=IFCDERIVEDUNIT((#6,#7),.VOLUMETRICFLOWRATEUNIT.,$);
#9=IFCMEASUREWITHUNIT(IFCAREAMEASURE(0.00064516),#2);
#10=IFCCONVERSIONBASEDUNIT(#99,.AREAUNIT.,'SQUARE INCH',#9);
#11=IFCUNITASSIGNMENT((#1,#2,#8));
#12=IFCPROJECT('a',$,'Main',$,$,$,$,$,#11);
#13=IFCUNITASSIGNMENT((#1,#10));
ENDSEC;";
        let factor = |text: &str, dim, unit: &str| {
            let map = parse_step_entities(text)?;
            InputUnits::from_file(&map)?.factor(&map, dim, unit, "test")
        };
        assert_eq!(factor(data, Dimension::Area, "$").unwrap(), 1e6);
        assert!((factor(&data.replace("$,#11);", "$,#13);"), Dimension::Area, "$").unwrap()-645.16).abs()<1e-8);
        assert!((factor(data, Dimension::Flow, "$").unwrap()*3600.*1e9-1.).abs()<1e-8);
        for (s, reason) in [("#1,#10,#2", "충돌"), ("#1", "누락"), ("#1,#888", "찾을 수 없음")] {
            assert!(factor(&data.replace("#1,#2,#8",s), Dimension::Area, "$").unwrap_err().contains(reason));
        }
        assert!(factor(data, Dimension::Area, "#1").unwrap_err().contains("해석 불가"));
        assert!(factor(&data.replace("IFCPROJECT(", "IFCPROJECTLIBRARY("), Dimension::Length, "$").is_err());
        assert!(factor(&data.replace("$,#11);", "$,$);"), Dimension::Length, "$").is_err());
    }

    #[test]
    fn ifc_duplicate_area_compares_exact_measures_in_model_units() {
        let mut p = Project::blank();
        let id = p.add(0, Kind::Tray { a:p2(0.,0.), b:p2(3000.,0.), w:250., h:100., z:3200., sys: crate::model::TraySys::Power });
        p.get_mut(id).unwrap().note = "A=15626".into();
        let file = export_ifc4(&p, "dual");
        let tray = file.lines().find(|s| s.contains("=IFCCABLECARRIERSEGMENT(")).unwrap().split('=').next().unwrap();
        let prop = "IFCAREAMEASURE(0.015626),$";
        assert!(file.contains(prop));
        let definitions = format!("#90001=IFCSIUNIT(*,.AREAUNIT.,.MILLI.,.SQUARE_METRE.);
#90002=IFCSIUNIT(*,.AREAUNIT.,.CENTI.,.SQUARE_METRE.);
#90003=IFCMEASUREWITHUNIT(IFCAREAMEASURE(0.0001),#7);
#90004=IFCCONVERSIONBASEDUNIT(#90005,.AREAUNIT.,'square cm',#90003);
#90005=IFCDIMENSIONALEXPONENTS(2,0,0,0,0,0,0);
#90006=IFCQUANTITYAREA('CableArea',$,#90001,15626.,$);
#90007=IFCELEMENTQUANTITY('1sX8GUQwhuxthwbWIUcFY8',$,'Design',$,$,(#90006));
#90008=IFCRELDEFINESBYPROPERTIES('1sX8GUQwhuxthwbWIUcFY9',$,$,$,({tray}),#90007);\n");
        for at in ["DATA;\n", "ENDSEC;\nEND-ISO"] {
            let text = if at.starts_with("DATA") {
                file.replace(at, &format!("{at}{definitions}"))
            } else {
                file.replace(at, &format!("{definitions}{at}"))
            };
            assert!(text.contains("#90008="));
            for (prop_value, quantity) in [
                ("0.015626),$", "#90001,15626."),
                ("15626.),#90001", "$,1.56260E-2"),
                ("1.5626E-2),$", "#90002,156.260"),
                ("156.26),#90004", "#90001,15626."),
            ] {
                let mut data = text.replace(prop, &format!("IFCAREAMEASURE({prop_value}"))
                    .replace("#90001,15626.,$", &format!("{quantity},$"));
                for _ in 0..2 {
                    let q = import_ifc(&data).unwrap();
                    let rep = crate::mepeng::analyze_cable_trays(&q, &Default::default());
                    assert!(rep.rows[0].area_from_tag);
                    assert_eq!(rep.rows[0].cable_area_mm2, 15626.);
                    assert_eq!(rep.rows[0].fill_pct, 62.504);
                    data = export_ifc4(&q, "again");
                }
            }
            for distinct in ["15626.25", "15626.000001", "15626.0000000000001"] {
                let bad = text.replace("#90001,15626.,", &format!("#90001,{distinct},"));
                let err = import_ifc(&bad).err().expect("a distinct area must be rejected");
                assert!(err.contains("CableArea") && err.contains("충돌"), "{err}");
            }
        }
    }

    #[test]
    fn ifc_tray_section_keeps_the_overfill_boundary_twice() {
        for (width, height) in [
            (149.9996_f32, 100_f32),
            (f32::from_bits(150_f32.to_bits() - 1), 100.),
            (150., 100.),
            (f32::from_bits(150_f32.to_bits() + 1), 100.),
            (150., 99.9996),
            (150., 100.0004),
        ] {
            let mut p = Project::blank();
            let id = p.add(0, Kind::Tray { a:p2(0.,0.), b:p2(3000.,0.), w:width, h:height, z:3200., sys: crate::model::TraySys::Power });
            p.get_mut(id).unwrap().note = "A=9000MM2".into();
            let over = f64::from(width) * f64::from(height) < 15000.;
            let expected = (900000. / f64::from(width * height)) as f32;
            for round in 0..=2 {
                let Kind::Tray { w, h, .. } = p.elements[0].kind else { panic!("lost tray") };
                assert_eq!((w,h), (width,height), "round {round}");
                let rep = crate::mepeng::analyze_cable_trays(&p, &Default::default());
                assert_eq!(rep.rows[0].fill_pct, expected);
                let gate = crate::bimcheck::evaluate_bim_gates(&p, &Default::default());
                assert_eq!(gate.defects.iter().filter(|d| d.code=="TRAY_OVERFILL").count(), usize::from(over));
                if round == 2 { break; }
                let file = export_ifc4(&p, "edge");
                let area = file.lines().find(|s| s.contains("IFCQUANTITYAREA('CrossSectionArea'")).unwrap();
                let declared = area.split(',').nth(3).unwrap().parse::<f64>().unwrap();
                assert_eq!(declared, (f64::from(width) / 1000.) * (f64::from(height) / 1000.));
                p = import_ifc(&file).unwrap();
            }
        }
    }

    // fix-5a2 F5 keeps this test's intent: the cable area a person wrote is the input, and
    // nothing the program computes (the fill, the default area) turns into one. The note
    // is written as it is; a change another program made to the typed value alone is
    // reported and the note followed; a file of another program (no PlanBOM_Note) gives
    // the typed value.
    #[test]
    fn ifc_cable_area_is_an_input_not_a_cached_fill() {
        let mut p = Project::blank();
        p.next_id = 10002;
        let panel = p.add(0, Kind::Panel { p:p2(6000.,0.), w:400., d:300., h:1800., rot:0., name:"P1".into() });
        let tray = p.add(0, Kind::Tray { a:p2(6000.,0.), b:p2(6000.,3000.), w:250., h:100., z:3200., sys: crate::model::TraySys::Power });
        p.add(0, Kind::Light { p:p2(6000.,3000.), w:600., d:600., z:2700., rot:0. });
        p.get_mut(tray).unwrap().note = "AUTOROUTE A=20000MM2".into();
        let check = |mut file: String, area: f32, actual: bool, differs: usize| {
            for round in 0..2 {
                let (q, report) = import_ifc_report(&file).unwrap();
                assert_eq!(report.note_tag_differs.len(), if round == 0 { differs } else { 0 }, "{}", report.summary());
                let rep = crate::mepeng::analyze_cable_trays(&q, &Default::default());
                let row = &rep.rows[0];
                assert_eq!((row.panel_id, row.area_from_tag, row.cable_area_mm2), (Some(panel), actual, area));
                assert!((row.fill_pct - area / 250.).abs() < 0.001);
                assert!((row.feeder_len_m - 3.).abs() < 0.001);
                let g = crate::bimcheck::evaluate_bim_gates(&q, &Default::default());
                let defect = g.defects.iter().find(|d| d.code == "TRAY_OVERFILL");
                assert_eq!(defect.is_some(), area > 15000.);
                if let Some(d) = defect {
                    assert!(d.measured.contains("A 태그 케이블 단면적"));
                    assert!(d.measured.split('%').next().unwrap().parse::<f32>().unwrap() > 60.);
                }
                file = export_ifc4(&q, "again");
            }
        };
        let file = export_ifc4(&p, "test");
        assert!(file.contains("IFCTEXT('AUTOROUTE A=20000MM2')"), "the note as written");
        let prop = "IFCAREAMEASURE(0.02),$";
        assert!(file.contains(prop));
        check(file.clone(), 20000., true, 0);
        // another program changed (or removed) only the typed value: the note is followed
        check(file.replace(prop, "IFCAREAMEASURE(0.0003),$"), 20000., true, 1);
        check(file.replace(prop, "$,$"), 20000., true, 1);
        // a file of another program: no PlanBOM_Note, the typed value is the input
        let other = |f: String| f.replace("'PlanBOM_Note'", "'Other'");
        check(other(file.replace(prop, "IFCAREAMEASURE(0.0003),$")), 300., true, 0);
        check(other(file.replace(prop, "IFCAREAMEASURE(0.015),$")), 15000., true, 0);
        check(other(file.replace(prop, "IFCAREAMEASURE(0.015001),$")), 15001., true, 0);
        check(other(file.replace(prop, "IFCAREAMEASURE(10000.),#990001")
            .replace("DATA;\n", "DATA;\n#990001=IFCSIUNIT(*,.AREAUNIT.,.MILLI.,.SQUARE_METRE.);\n")), 10000., true, 0);
        // no area anywhere: the default is used and never written back as an input
        let none = other(file.replace(prop, "$,$"));
        check(none.clone(), 12000., false, 0);
        let again = export_ifc4(&import_ifc(&none).unwrap(), "again");
        assert!(!again.contains("'CableArea'") && !again.contains("A=12000"), "a computed area became an input");
    }

    #[test]
    fn ifc_height_input_and_legacy_assumption_stay_distinct() {
        let mut p = Project::blank();
        p.levels.truncate(1);
        p.levels[0].height = 5200.;
        p.add(0, Kind::Room { a:p2(0.,0.), b:p2(3000.,4000.), name:"Rm".into(), num:"1".into() });
        let file = export_ifc4(&p, "height");
        let explicit = file.replace("IFCLENGTHMEASURE(5200.0),$", "IFCLENGTHMEASURE(5.2),#990001")
            .replace("DATA;\n", "DATA;\n#990001=IFCSIUNIT(*,.LENGTHUNIT.,$,.METRE.);\n");
        assert_ne!(file, explicit);
        for (mut text, value, assumed) in [(file.clone(),5200.,false), (explicit,5200.,false),
            // stage 5 O4: a legacy file has neither PlanBOM's pset nor the standard quantity
            (file.replace("Pset_PlanBOM_Storey","Legacy").replace("'GrossHeight'","'Unused'"),4000.,true)] {
            for _ in 0..2 {
                let q = import_ifc(&text).unwrap();
                assert_eq!(q.levels[0].height, value);
                assert_eq!(!q.ifc_assumed_heights.is_empty(), assumed);
                assert_eq!(q.elements.len(), 1);
                text = export_ifc4(&q, "height");
                assert_eq!(text.contains("'AssumedStoreyHeight'"), assumed);
            }
        }
    }

    #[test]
    fn ifc_preserves_automatic_sleeve_provenance_without_overwriting_manual_text() {
        let mut p = Project::blank();
        p.add(0, Kind::Wall { a: p2(2000., 0.), b: p2(2000., 4000.), t: 200., h: 3500., wt: WallType::Int200 });
        p.add(0, Kind::Pipe { a: p2(0., 1466.6666), b: p2(4000., 1466.6666), dia: 100., z: 2700., sys: PipeSys::Fire });
        crate::autobim::macro_auto_sleeves(&mut p, None).unwrap();
        let auto = p.elements.iter().find(|e| crate::mepeng::managed_bwo(e)).unwrap();
        let mut text = export_ifc4(&p, "sleeve");
        for _ in 0..2 {
            let q = import_ifc(&text).unwrap();
            let mark = q.get(auto.id).unwrap();
            assert_eq!(mark.note, auto.note);
            assert!(crate::mepeng::managed_bwo(mark));
            text = export_ifc4(&q, "sleeve");
        }
        for edited in ["BWO-P DN250", "BWO-P DN200 USER", "S-17"] {
            let mut q = import_ifc(&text.replace("'BWO-P DN200'", &format!("'{edited}'"))).unwrap();
            for _ in 0..2 {
                let out = crate::autobim::macro_auto_sleeves(&mut q, None).unwrap();
                assert!(out.warn);
                let mark = q.get(auto.id).unwrap();
                assert!(!crate::mepeng::managed_bwo(mark));
                assert!(matches!(&mark.kind, Kind::Text { s, .. } if s == edited));
                q = import_ifc(&export_ifc4(&q, "manual")).unwrap();
            }
        }
    }

    #[test]
    fn ifc_routing_inputs_and_merged_sleeve_bind_to_real_products() {
        let mut p = Project::blank();
        p.next_id = 200;
        let wall = p.add(0, Kind::Wall { a:p2(2000.,0.), b:p2(2000.,4000.), t:200., h:3500., wt:WallType::Int200 });
        let duct = p.add(0, Kind::Duct { a:p2(0.,1000.), b:p2(4000.,1000.), w:400., h:300., z:2700., sys:DuctSys::Return });
        let pipe = p.add(0, Kind::Pipe { a:p2(0.,1000.), b:p2(4000.,1000.), dia:50., z:2300., sys:PipeSys::HwReturn });
        p.get_mut(duct).unwrap().note = "AUTOROUTE Q=8800CMH ZONE=2".into();
        p.get_mut(pipe).unwrap().note = "AUTOROUTE Q=90.8LPM".into();
        let sleeve = p.add(0, Kind::Text { p:p2(2000.,1000.), s:"BWO-D 500x400".into(), size:2.5 });
        p.get_mut(sleeve).unwrap().note = format!("BWO wall=#{wall} svc=#{duct},#{pipe}");
        p.elements.reverse();
        let rt = roundtrip_compare(&p).unwrap();
        assert_eq!((rt.matched, rt.compared), (3, 3));
        let mut file = export_ifc4(&p, "sleeve");
        for _ in 0..2 {
            assert_eq!(file.matches("=IFCRELASSIGNSTOPRODUCT(").count(), 3);
            let q = import_ifc(&file).unwrap();
            for id in [duct, pipe] {
                assert_eq!(crate::mepeng::note_val_unit(&q.get(id).unwrap().note, "Q"),
                    crate::mepeng::note_val_unit(&p.get(id).unwrap().note, "Q"));
            }
            assert_eq!(q.get(sleeve).unwrap().note, p.get(sleeve).unwrap().note);
            let missing = import_ifc(&file.replace("'BWO Wall'", "'Other'")).unwrap();
            assert!(missing.get(sleeve).is_none());
            let remapped = import_ifc(&file.replace("'ModelId'", "'OldId'")).unwrap();
            let marker = remapped.elements.iter().find(|e| matches!(e.kind, Kind::Text { .. })).unwrap();
            let (w, service) = crate::mepeng::bwo_marker_ids(&marker.note).unwrap();
            assert!(matches!(remapped.get(w).unwrap().kind, Kind::Wall { .. }));
            assert_eq!(service.len(), 2);
            assert!(service.iter().all(|&id| remapped.get(id).unwrap().cat().is_linear_mep()));
            file = export_ifc4(&q, "sleeve");
        }
    }

    #[test]
    fn ifc_riser_quantity_and_landing_ids_survive() {
        let mut p = Project::blank();
        p.levels = (0..3).map(|i| crate::model::Level { name: format!("{}F", i + 1), elev: i as f32 * 3900., height: 3900. }).collect();
        for (level, dia) in [80., 65., 50.].into_iter().enumerate() {
            let id = p.add(level, Kind::Pipe { a: p2(0., 0.), b: p2(200., 0.), dia, z: 2800., sys: PipeSys::HwSupply });
            p.get_mut(id).unwrap().note = "RISER 1F->3F HW-S OUT=200,0 END=B".into();
        }
        p.elements.reverse();
        let file = export_ifc4(&p, "RS");
        assert_eq!(file.matches("IFCQUANTITYLENGTH('RiserLength',$,$,3900.0000,$)").count(), 2);
        let q = import_ifc(&file).unwrap();
        let links = |model: &Project| crate::mepnet::riser_links(model).into_iter()
            .map(|l| (l.lower, l.upper, l.w, l.len_mm)).collect::<Vec<_>>();
        assert_eq!(links(&p).len(), 2);
        assert_eq!(links(&q), links(&p));
        let price = |m: &Project| crate::kestimate::compute_korean_estimate(m, &Default::default()).summary.grand_total;
        assert_eq!(price(&p), price(&q));
    }

    #[test]
    fn ifc_systems_and_storey_spaces_survive() {
        let mut p = Project::blank();
        p.next_id = 601;
        p.levels = [("2F", 3900.), ("1F", 0.)].into_iter().map(|(name, elev)| crate::model::Level { name:name.into(), elev, height:3900. }).collect();
        for (i, sys) in PipeSys::ALL.into_iter().enumerate() {
            let y = i as f32 * 500.;
            p.add(i % 2, Kind::Pipe { a:p2(0.,y), b:p2(3000.,y), dia:65., z:2600., sys });
        }
        for (i, sys) in DuctSys::ALL.into_iter().enumerate() {
            let y = i as f32 * 800.;
            p.add(i % 2, Kind::Duct { a:p2(0.,y), b:p2(3000.,y), w:400., h:250., z:3000., sys });
            p.add(i % 2, Kind::Terminal { p:p2(3000.,y), size:500., z:2700., flow:450., sys });
        }
        for i in 0..2 {
            p.add(i, Kind::Room { a:p2(5000.,3000.), b:p2(200.,100.), name:format!("실 O'Brien, {i}"), num:format!("A-{i}") });
        }
        let file = export_ifc4(&p, "Rooms");
        assert_eq!(file.matches("=IFCSPACE(").count(),2);
        let q = import_ifc(&file).unwrap();
        assert_eq!(q.elements.len(),p.elements.len());
        assert!(p.elements.iter().all(|e| q.get(e.id).is_some()));
        let rt = roundtrip_compare(&p).unwrap();
        assert_eq!(rt.compared, p.elements.len());
        assert_eq!(rt.matched,rt.compared,"{:?}",rt.differs);
        for e in q.elements.iter().filter(|e| matches!(e.kind,Kind::Room{..})) {
            if let Kind::Room { name, num, .. } = &e.kind {
                let i = 1-e.level;
                assert_eq!(name,&format!("실 O'Brien, {i}"));
                assert_eq!(num,&format!("A-{i}"));
            }
        }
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
        for m in ["SP-D1", "SP-D2"] {
            assert!(imported.elements.iter().any(|e| e.mark == m), "spool tag {m} not restored");
        }
    }

    #[test]
    fn ifc_pset_holds_only_model_values_and_terminal_flow_in_si() {
        let mut p = Project::blank();
        p.add(0, Kind::Duct { a: p2(0.0, 0.0), b: p2(3000.0, 0.0), w: 800.0, h: 300.0, z: 2800.0, sys: DuctSys::Supply });
        p.add(0, Kind::Pipe { a: p2(0.0, 0.0), b: p2(3000.0, 0.0), dia: 50.0, z: 2600.0, sys: PipeSys::Fire });
        p.add(0, Kind::Terminal { p: p2(1000.0, 0.0), size: 400.0, flow: 360.0, z: 2700.0, sys: DuctSys::Supply });
        p.add(0, Kind::Sprinkler { p: p2(2000.0, 0.0), z: 2700.0 });
        let ifc = export_ifc4(&p, "PsetTest");
        for invented in ["VelocityMps", "PressureDropPaPerM", "SeismicZone", "KDS-Zone", "'FlowRate'"] {
            assert!(!ifc.contains(invented), "IFC still carries {invented}");
        }
        // 360 CMH = 0.1 m3/s, written once (the terminal only).
        assert_eq!(ifc.matches("'DesignAirFlowRate'").count(), 1, "{ifc}");
        assert!(ifc.contains("IFCVOLUMETRICFLOWRATEMEASURE(0.100000)"));
        let back = import_ifc(&ifc).expect("import");
        let flow = back
            .elements
            .iter()
            .find_map(|e| match &e.kind {
                Kind::Terminal { flow, .. } => Some(*flow),
                _ => None,
            })
            .expect("terminal");
        assert!((flow - 360.0).abs() < 0.01, "flow {flow}");
    }

    fn terminal_flow_and_mark(p: &Project) -> (f32, String) {
        p.elements
            .iter()
            .find_map(|e| match &e.kind {
                Kind::Terminal { flow, .. } => Some((*flow, e.mark.clone())),
                _ => None,
            })
            .expect("terminal")
    }

    #[test]
    fn terminal_without_airflow_stays_without_airflow_through_ifc() {
        let mut p = Project::blank();
        p.add(0, Kind::Terminal { p: p2(1000.0, 0.0), size: 600.0, flow: 0.0, z: 2700.0, sys: DuctSys::Supply });
        let ifc = export_ifc4(&p, "ZeroFlow");
        assert!(!ifc.contains("'DesignAirFlowRate'"), "{ifc}");
        let back = import_ifc(&ifc).expect("import");
        let (flow, _) = terminal_flow_and_mark(&back);
        assert_eq!(flow, 0.0, "an airflow the file does not have must not be invented");
        // TAB keeps saying the model has no airflow, and the re-export still omits it.
        let tab = crate::hvacload::export_tab_balancing_csv(&back);
        assert!(tab.contains("유량 없음") && !tab.contains("300 CMH 가정"), "{tab}");
        assert!(!tab.contains("설계값=모델의 디퓨저 풍량"), "{tab}");
        assert!(!export_ifc4(&back, "ZeroFlow2").contains("'DesignAirFlowRate'"));
        // A terminal from another tool (no PlanBOM property set at all) also has no airflow.
        let foreign: String = ifc.lines().filter(|l| !l.contains("Pset_PlanBOM_MEP")).collect::<Vec<_>>().join("\n");
        let (flow, _) = terminal_flow_and_mark(&import_ifc(&foreign).expect("import foreign"));
        assert_eq!(flow, 0.0);
    }

    #[test]
    fn old_ifc_flow_rate_is_read_as_cmh() {
        let mut p = Project::blank();
        p.add(0, Kind::Terminal { p: p2(1000.0, 0.0), size: 600.0, flow: 360.0, z: 2700.0, sys: DuctSys::Supply });
        let new = export_ifc4(&p, "OldFlow");
        let new_prop = "IFCPROPERTYSINGLEVALUE('DesignAirFlowRate',$,IFCVOLUMETRICFLOWRATEMEASURE(0.100000),$)";
        assert!(new.contains(new_prop), "{new}");
        // Files written before stage 1 carried FlowRate as a plain CMH number.
        let old = new.replace(new_prop, "IFCPROPERTYSINGLEVALUE('FlowRate',$,IFCREAL(550.0000),$)");
        let (flow, _) = terminal_flow_and_mark(&import_ifc(&old).expect("import old"));
        assert!((flow - 550.0).abs() < 0.01, "flow {flow}");
    }

    #[test]
    fn spool_tag_is_restored_as_the_mark() {
        let mut p = Project::blank();
        let id = p.add(0, Kind::Terminal { p: p2(1000.0, 0.0), size: 600.0, flow: 360.0, z: 2700.0, sys: DuctSys::Supply });
        p.elements.iter_mut().find(|e| e.id == id).unwrap().mark = "SP-1".into();
        let ifc = export_ifc4(&p, "Spool");
        assert!(ifc.contains("'SpoolTag',$,IFCLABEL('SP-1')"), "{ifc}");
        let (_, mark) = terminal_flow_and_mark(&import_ifc(&ifc).expect("import"));
        assert_eq!(mark, "SP-1");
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
            topic_type:"Clash".into(),overlap_mm:Some(85.0),
            point_mm:Some([2500.0, 1500.0, 2700.0]),camera:Some(bcf_camera_for_box([2500.0, 1500.0, 2700.0],[2500.0, 1500.0, 2700.0])),comments:vec![],ifc_project:String::new(),ifc_file:String::new(),
            selection_guids: vec![ifc_global_id("elem:2"), ifc_global_id("elem:3")],
            snapshot_png: vec![137,80,78,71],
        };
        let bytes = export_bcf_zip(&[issue]).unwrap();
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
    fn export_cobie24_csvs_and_json_cover_10_sheets() {
        let p = sample_project();
        let csvs = export_cobie24_csvs(&p, "T", "2027-01-05T09:30:00");
        assert_eq!(csvs.len(), 10);
        let expected_names = [
            "cobie_Contact.csv",
            "cobie_Zone.csv",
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
            // O12: one U+FEFF first, then the header
            let body = found.1.strip_prefix('\u{feff}').expect("starts with U+FEFF");
            assert!(body.starts_with("Name,CreatedBy,CreatedOn") || body.starts_with("Email,CreatedBy,CreatedOn"));
        }
        let (summary, json_str) = export_cobie24_json(&p, "CobieTest", "2027-01-05T09:30:00");
        assert_eq!(summary.facility_name, "CobieTest");
        assert_eq!(summary.floor_count, p.levels.len());
        // stage 5 decision 10: managed assets only by default
        let assets = p.elements.iter().filter(|e| matches!(e.kind, Kind::Door { .. } | Kind::Window { .. } | Kind::Equip { .. } | Kind::Panel { .. } | Kind::Terminal { .. } | Kind::Sprinkler { .. } | Kind::Light { .. })).count();
        assert_eq!(summary.component_count, assets);
        let parsed: serde_json::Value = serde_json::from_str(&json_str).expect("valid JSON");
        assert_eq!(parsed["standard"], "COBie 2.4");
        assert_eq!(parsed["sheets"]["Facility"].as_array().unwrap().len(), 1);
        assert_eq!(parsed["sheets"]["Component"].as_array().unwrap().len(), assets);
        let zip_bytes = export_cobie24_zip(&p, "CobieTest", "2027-01-05T09:30:00").unwrap();
        let entries = crate::ziputil::list_zip_entries(&zip_bytes).expect("list cobie zip");
        assert_eq!(entries.len(), 11);
    }

    #[test]
    fn export_time_stamps_are_the_real_utc_time() {
        let before = iso8601_utc_from_unix(crate::platform::unix_time_secs().unwrap());
        let ifc = export_ifc4(&sample_project(), "Stamp");
        let step = crate::stepout::export_project_step(&sample_project(), None);
        let bcf_xml = {
            let issue = BcfIssue {
                topic_guid: String::new(),
                title: "t".into(),
                priority: "Normal".into(),
                status: "Open".into(),
                description: "d".into(),
                author: "PlanBOM".into(),
                level_name: "L1".into(),
                topic_type:"Clash".into(),overlap_mm:Some(1.0),
                point_mm:Some([0.0, 0.0, 0.0]),camera:Some(bcf_camera_for_box([0.0, 0.0, 0.0],[0.0, 0.0, 0.0])),comments:vec![],ifc_project:String::new(),ifc_file:String::new(),
                selection_guids: Vec::new(),
                snapshot_png: vec![137,80,78,71],
            };
            let zip = export_bcf_zip(&[issue]).unwrap();
            String::from_utf8_lossy(&zip).to_string()
        };
        let after = iso8601_utc_from_unix(crate::platform::unix_time_secs().unwrap());
        let stamp_of = |text: &str, key: &str, end: char| -> String {
            let i = text.find(key).unwrap_or_else(|| panic!("{key} missing")) + key.len();
            text[i..].chars().take_while(|c| *c != end).collect()
        };
        for (what, got) in [
            ("IFC", stamp_of(&ifc, ".ifc','", '\'')),
            ("STEP", stamp_of(&step, ".step','", '\'')),
            ("BCF", stamp_of(&bcf_xml, "<CreationDate>", '<')),
        ] {
            assert!(got.ends_with('Z') && got.len() == 20, "{what}: {got}");
            assert!(got >= before && got <= after, "{what}: {got} not in {before}..{after}");
        }
        // IfcOwnerHistory.CreationDate (seconds since 1970) is the export time, not 0.
        let history = stamp_of(&ifc, "IFCOWNERHISTORY(", ')');
        let h = split_step_args(&history);
        assert_eq!(h.len(), 8);
        assert_eq!((h[3], h[4], h[5], h[6]), ("$", h[7], h[0], h[1]), "stage 5 O3: no change action");
        let created: i64 = h[7].parse().expect("CreationDate");
        assert!(created > 0);
        let created = iso8601_utc_from_unix(created);
        assert!(created >= before && created <= after, "CreationDate {created} not in {before}..{after}");
    }

    #[test]
    fn cobie_descriptions_leave_out_routing_tags() {
        let mut p = Project::blank();
        let tagged = |p: &mut Project, kind: Kind, note: &str| {
            let id = p.add(0, kind);
            let i = p.index_of(id).unwrap();
            p.elements[i].note = note.into();
        };
        tagged(&mut p, Kind::Pipe { a: p2(0.0, 0.0), b: p2(4000.0, 0.0), dia: 50.0, z: 2900.0, sys: PipeSys::Fire }, "AUTOROUTE HEADS=12 SLOPE=0.5%");
        tagged(&mut p, Kind::Pipe { a: p2(0.0, 1000.0), b: p2(4000.0, 1000.0), dia: 65.0, z: 2800.0, sys: PipeSys::HwSupply }, "AUTOROUTE Q=120LPM");
        tagged(&mut p, Kind::Duct { a: p2(0.0, 2000.0), b: p2(4000.0, 2000.0), w: 400.0, h: 300.0, z: 3000.0, sys: DuctSys::Supply }, "AUTOROUTE Q=900CMH");
        tagged(&mut p, Kind::Tray { a: p2(0.0, 3000.0), b: p2(4000.0, 3000.0), w: 300.0, h: 100.0, z: 3200.0, sys: crate::model::TraySys::Power }, "AUTOROUTE A=3000MM2");
        tagged(&mut p, Kind::Equip { p: p2(1000.0, 5000.0), w: 1200.0, d: 600.0, h: 300.0, rot: 0.0, et: EquipType::Ahu, name: "AHU-1".into() }, "ZONE=1 FZ=1 CHW=150");
        tagged(&mut p, Kind::Room { a: p2(0.0, 0.0), b: p2(6000.0, 6000.0), name: "사무실".into(), num: "S1".into() }, "ZONE=1");
        p.cobie.include_segments = true;
        let (_, json) = export_cobie24_json(&p, "T", "2027-01-05T09:30:00Z");
        let v: serde_json::Value = serde_json::from_str(&json).unwrap();
        for sheet in ["Component", "Space"] {
            for row in v["sheets"][sheet].as_array().unwrap() {
                let d = row["Description"].as_str().unwrap();
                for tag in ["AUTOROUTE", "HEADS=", "Q=", "A=", "ZONE=", "FZ=", "CHW=", "SLOPE", "RISER"] {
                    assert!(!d.contains(tag), "{sheet} description leaks {tag}: {d}");
                }
                assert!(!d.trim().is_empty(), "{sheet}: {row}");
            }
        }
        let space = &v["sheets"]["Space"][0];
        // stage 5 O6: the Description is the room name, the number is the Name and RoomTag
        assert_eq!((space["Description"].as_str(), space["Name"].as_str(), space["RoomTag"].as_str()), (Some("사무실"), Some("S1"), Some("S1")));
        // deliverables-2: a person's words stay, the tags around them go
        let mut q = Project::blank();
        tagged(&mut q, Kind::Equip { p: p2(1000.0, 5000.0), w: 1200.0, d: 600.0, h: 300.0, rot: 0.0, et: EquipType::Ahu, name: "AHU-7".into() }, "ZONE=1 2층 증축 때 교체 예정 CHW=150");
        tagged(&mut q, Kind::Room { a: p2(0.0, 0.0), b: p2(6000.0, 6000.0), name: "회의실".into(), num: "대".into() }, "천장 누수 이력");
        tagged(&mut q, Kind::Pipe { a: p2(0.0, 0.0), b: p2(0.0, 200.0), dia: 100.0, z: 2900.0, sys: PipeSys::Fire }, "RISER L1->L2 FP OUT=0.0,200.0 ZONE=1 밸브실 확인");
        q.cobie.include_segments = true;
        let (_, qjson) = export_cobie24_json(&q, "T", "2027-01-05T09:30:00Z");
        let qv: serde_json::Value = serde_json::from_str(&qjson).unwrap();
        let descs: Vec<String> = ["Component", "Space"].iter().flat_map(|s| qv["sheets"][*s].as_array().unwrap().iter().map(|r| r["Description"].as_str().unwrap().to_string())).collect();
        assert!(descs.iter().any(|d| d.ends_with(" - 2층 증축 때 교체 예정")), "{descs:?}");
        assert!(descs.iter().any(|d| d == "회의실 - 천장 누수 이력"), "{descs:?}");
        assert!(descs.iter().any(|d| d.ends_with(" - 밸브실 확인")), "{descs:?}");
        assert!(descs.iter().all(|d| !d.contains("ZONE") && !d.contains("CHW") && !d.contains("RISER") && !d.contains("->")), "{descs:?}");
        assert_eq!(user_note("BWO wall=#3 svc=#9"), "");
        assert_eq!(user_note("TIE_IN:CHW-1 OUT=1.0,2.0"), "");
        assert_eq!(user_note("AUTOROUTE DUCT Q=900CMH"), "");
        assert_eq!(user_note("NWD S.nwd #12"), "");
        assert_eq!(user_note("BWO-SLAB risers ZONE=2"), "");
        let attrs = v["sheets"]["Attribute"].as_array().unwrap();
        let has = |name: &str, val: &str, unit: &str| {
            attrs.iter().any(|a| a["Name"] == name && a["Value"] == val && a["Unit"] == unit)
        };
        assert!(has("SprinklerHeads", "12", "count"), "{attrs:?}");
        assert!(has("RouteFlow", "120", "LPM"), "{attrs:?}");
        assert!(has("RouteFlow", "900", "CMH"), "{attrs:?}");
        assert!(has("CableArea", "3000", "MM2"), "{attrs:?}");
    }

    #[test]
    fn cobie_has_no_invented_asset_data() {
        let mut p = sample_project();
        p.cobie.include_segments = true;
        let (_, json_str) = export_cobie24_json(&p, "CobieTest", "2027-01-05T09:30:00");
        let v: serde_json::Value = serde_json::from_str(&json_str).unwrap();
        let types = v["sheets"]["Type"].as_array().unwrap();
        assert!(!types.is_empty());
        for t in types {
            for col in ["Manufacturer", "ModelNumber", "ExpectedLife", "WarrantyDurationUnit"] {
                assert_eq!(t[col], COBIE_NA, "Type.{col} must not be invented: {t}");
            }
        }
        let comps = v["sheets"]["Component"].as_array().unwrap();
        assert!(!comps.is_empty());
        for c in comps {
            assert_eq!(c["SerialNumber"], COBIE_NA, "{c}");
            assert_eq!(c["InstallationDate"], COBIE_NA, "{c}");
            assert_eq!(c["CreatedOn"], "2027-01-05T09:30:00");
            assert_eq!(c["BarCode"], COBIE_NA, "the IFC GlobalId is not a barcode: {c}");
        }
        let mut with_room = p.clone();
        with_room.add(0, Kind::Room { a: p2(0.0, 0.0), b: p2(8_000.0, 6_800.0), name: "RM-S1".into(), num: "101".into() });
        let (_, rj) = export_cobie24_json(&with_room, "CobieTest", "2027-01-05T09:30:00Z");
        let rv: serde_json::Value = serde_json::from_str(&rj).unwrap();
        let spaces = rv["sheets"]["Space"].as_array().unwrap();
        assert!(!spaces.is_empty());
        for sp in spaces {
            assert_eq!(sp["UsableHeight"], COBIE_NA, "storey height is not the usable height: {sp}");
            assert_eq!(sp["NetArea"], COBIE_NA, "net area is not known: {sp}");
            // stage 5 O6: the space of elements in no room has no area
            if !sp["Name"].as_str().unwrap().ends_with("-UNASSIGNED") {
                assert_ne!(sp["GrossArea"], COBIE_NA, "{sp}");
            }
        }
        assert_eq!(v["sheets"]["Facility"][0]["SiteName"], COBIE_NA);
        assert!(!json_str.contains("SN-"), "no made-up serial numbers");
        assert!(!json_str.contains("2026-12-28"), "no fixed creation date");
        assert!(!json_str.contains("\"Manufacturer\": \"PlanBOM\""));

        // A diffuser without airflow gets no DesignFlow row (no '0.0 CMH').
        let mut flows = Project::blank();
        flows.add(0, Kind::Terminal { p: p2(0.0, 0.0), size: 600.0, flow: 0.0, z: 2700.0, sys: DuctSys::Supply });
        flows.add(0, Kind::Terminal { p: p2(3000.0, 0.0), size: 600.0, flow: 450.0, z: 2700.0, sys: DuctSys::Supply });
        let (_, fj) = export_cobie24_json(&flows, "CobieTest", "2027-01-05T09:30:00Z");
        assert_eq!(fj.matches("\"DesignFlow\"").count(), 1, "{fj}");
        assert!(fj.contains("\"450.0\"") && !fj.contains("\"0.0\""), "{fj}");

        // Without a clock the creation date is unknown, not a constant.
        let (_, no_clock) = export_cobie24_json(&p, "CobieTest", "");
        let v: serde_json::Value = serde_json::from_str(&no_clock).unwrap();
        assert_eq!(v["sheets"]["Facility"][0]["CreatedOn"], COBIE_NA);
        let csvs = export_cobie24_csvs(&p, "T", "");
        let comp_csv = &csvs.iter().find(|(n, _)| n == "cobie_Component.csv").unwrap().1;
        assert!(!comp_csv.contains("SN-"));
    }

    #[test]
    fn iso8601_from_unix_seconds() {
        assert_eq!(iso8601_utc_from_unix(0), "1970-01-01T00:00:00Z");
        assert_eq!(iso8601_utc_from_unix(951_782_400), "2000-02-29T00:00:00Z");
        assert_eq!(iso8601_utc_from_unix(1_798_416_000 + 3_723), "2026-12-28T01:02:03Z");
        assert_eq!(iso8601_utc_from_unix(-1), "1969-12-31T23:59:59Z");
        let now = cobie_created_on_now();
        assert!((now.len() == 20 && now.ends_with('Z')) || now == COBIE_NA, "{now}");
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
            topic_type:"Clash".into(),overlap_mm:Some(55.0),
            point_mm:Some([2000.0, 1000.0, 2700.0]),camera:Some(bcf_camera_for_box([2000.0, 1000.0, 2700.0],[2000.0, 1000.0, 2700.0])),comments:vec![],ifc_project:String::new(),ifc_file:String::new(),
            selection_guids: vec![g1.clone(), g2.clone()],
            // a PNG header of 2x2 pixels (the reader looks at its size)
            snapshot_png: [&b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR\0\0\0\x02\0\0\0\x02"[..], &[8, 2, 0, 0, 0]].concat(),
        };
        let zip = export_bcf_zip(&[issue]).unwrap();
        let topics = import_bcf(&zip).expect("import_bcf roundtrip").topics;
        assert_eq!(topics.len(), 1);
        let t = &topics[0];
        assert_eq!(t.guid, "aaaaaaaa-bbbb-4ccc-8ddd-eeeeeeeeeeee");
        assert_eq!(t.topic_type, "Clash");
        assert_eq!(t.status, "Open");
        assert_eq!(t.priority, "High");
        assert_eq!(t.title, "Pipe vs Duct Clash");
        assert_eq!(t.author, "Engineer");
        assert_eq!(t.viewpoints.len(), 1);
        let vp = &t.viewpoints[0];
        assert!(!vp.snapshot.is_empty());
        assert_eq!(vp.selection, vec![g1, g2]);
        let Some(BcfCamera::Perspective { pos, .. }) = vp.camera else { panic!("{:?}", vp.camera) };
        let cam = pos.map(|c| c * 1000.0);
        // rule 9 (5): a point is 2 m away: 2000*2.5/3.96737 = 1260.28, 2000*1.8/3.96737 = 907.40
        assert!((cam[0] - 3260.28).abs() < 1.0, "{cam:?}");
        assert!((cam[1] - (-260.28)).abs() < 1.0, "{cam:?}");
        assert!((cam[2] - 3607.40).abs() < 1.0, "{cam:?}");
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

        let topics = import_bcf(&out).expect("import deflated bcf").topics;
        assert_eq!(topics.len(), 1);
        let t = &topics[0];
        assert_eq!(t.title, "Beam Clearance");
        assert_eq!(t.status, "Active");
        assert_eq!(t.assigned_to, "Bob");
        let Some(BcfCamera::Perspective { pos, .. }) = t.viewpoints[0].camera else { panic!() };
        assert_eq!(pos.map(|c| (c * 1000.0).round()), [3500.0, 2000.0, 4200.0]);
        assert_eq!(t.viewpoints[0].selection, vec!["0123456789ABCDEFGHIJKL".to_string()]);
        assert_eq!(t.comments.len(), 1);
        assert_eq!(t.comments[0].author, "Bob");
        assert_eq!(t.comments[0].comment, "Will lower duct by 150mm");
    }

    /// Stage 5 O11: a BCF archive is read leniently and says what it left out.
    #[test]
    fn o11_bcf_import_reads_what_it_wants_and_says_what_it_left() {
        let markup = |t: &str| format!("<?xml version=\"1.0\"?><Markup><Topic Guid=\"g\"><Title>{t}</Title></Topic></Markup>").into_bytes();
        let (a, b) = (markup("first"), markup("second"));
        let zip = crate::ziputil::stored_zip_bytes(&[
            ("bcf.version", b"<Version VersionId=\"2.1\"/>"),
            ("t1/markup.bcf", &a),
            ("t1/markup.bcf", &b),
            ("../t2/markup.bcf", &b),
            ("Documents/spec.txt", b"not a topic"),
        ], None).unwrap();
        let BcfImport { topics, warnings, .. } = import_bcf(&zip).unwrap();
        assert_eq!(topics.iter().map(|t| (t.guid.as_str(), t.title.as_str())).collect::<Vec<_>>(), [("g", "first")]);
        assert_eq!(warnings.len(), 2, "{warnings:?}");
        assert!(warnings.iter().any(|w| w.contains("..")) && warnings.iter().any(|w| w.contains("같은 이름")), "{warnings:?}");
        assert!(import_bcf(b"").unwrap_err().contains("빈 파일"));
        // the export is stamped with a real date (not 0, which is no date)
        let out = export_bcf_zip(&[]).unwrap();
        assert_ne!(u16::from_le_bytes([out[12], out[13]]), 0);
    }

    /// A light hangs under its height in IFC too, and still reads back at that height.
    #[test]
    fn v11_ifc_light_hangs_under_its_height() {
        let mut p = Project::blank();
        p.add(0, Kind::Light { p: p2(3000.0, 1000.0), w: 1200.0, d: 300.0, z: 2700.0, rot: 0.0 });
        let ifc = export_ifc4(&p, "light");
        let solid = ifc.lines().find(|l| l.contains("IFCEXTRUDEDAREASOLID(")).unwrap();
        assert!(solid.trim_end().ends_with(",70.000);"), "{solid}");
        let pos = solid.split('#').nth(3).unwrap().split(',').next().unwrap();
        let axis = ifc.lines().find(|l| l.starts_with(&format!("#{pos}="))).unwrap();
        let pt = axis.split('#').nth(2).unwrap().split(',').next().unwrap().trim_end_matches(')');
        let point = ifc.lines().find(|l| l.starts_with(&format!("#{pt}="))).unwrap();
        assert!(point.contains("(0.000,0.000,-70.000)"), "{point}");
        let back = import_ifc(&ifc).unwrap();
        let z = back.elements.iter().find_map(|e| match e.kind { Kind::Light { z, .. } => Some(z), _ => None }).unwrap();
        assert_eq!(z, 2700.0);
    }

    /// One column 200 wide and 400 deep, 3000 high, placed at (5000, 0): the box it must give.
    const O5_BOX: ([f32; 3], [f32; 3]) = ([4900.0, -200.0, 0.0], [5100.0, 200.0, 3000.0]);

    fn o5_one(f: &mut MiniIfc, item: u32) -> IfcSolids {
        let at = f.ax3([5000.0, 0.0, 0.0], None, None);
        f.beam(at, &[item]);
        import_ifc_solids(&f.text()).unwrap()
    }

    /// The eight corners of the column about its own origin, numbered 1.. in this order.
    fn o5_corners() -> Vec<[f64; 3]> {
        (0..8).map(|i| [if i & 1 == 0 { -100.0 } else { 100.0 }, if i & 2 == 0 { -200.0 } else { 200.0 }, if i & 4 == 0 { 0.0 } else { 3000.0 }]).collect()
    }
    const O5_QUADS: [[usize; 4]; 6] = [[0, 2, 3, 1], [4, 5, 7, 6], [0, 1, 5, 4], [2, 6, 7, 3], [0, 4, 6, 2], [1, 3, 7, 5]];

    fn o5_list(f: &mut MiniIfc) -> u32 {
        let c: Vec<String> = o5_corners().iter().map(|p| format!("({:.1},{:.1},{:.1})", p[0], p[1], p[2])).collect();
        f.push(&format!("IFCCARTESIANPOINTLIST3D(({}),$)", c.join(",")))
    }

    fn o5_brep(f: &mut MiniIfc) -> u32 {
        let pts: Vec<u32> = o5_corners().iter().map(|p| f.pt(p)).collect();
        let faces: Vec<String> = O5_QUADS
            .iter()
            .map(|q| {
                let l = f.push(&format!("IFCPOLYLOOP(({}))", q.iter().map(|i| format!("#{}", pts[*i])).collect::<Vec<_>>().join(",")));
                let b = f.push(&format!("IFCFACEOUTERBOUND(#{l},.T.)"));
                format!("#{}", f.push(&format!("IFCFACE((#{b}))")))
            })
            .collect();
        let shell = f.push(&format!("IFCCLOSEDSHELL(({}))", faces.join(",")));
        f.push(&format!("IFCFACETEDBREP(#{shell})"))
    }

    fn o5_extrusion(f: &mut MiniIfc, profile: &str) -> u32 {
        let prof = f.push(profile);
        let pos = f.ax3([0.0; 3], None, None);
        let d = f.dir(&[0.0, 0.0, 1.0]);
        f.push(&format!("IFCEXTRUDEDAREASOLID(#{prof},#{pos},#{d},3000.)"))
    }

    fn o5_identity_map(f: &mut MiniIfc, inner: u32, origin: [f64; 3], scale: &str) -> u32 {
        let o = f.ax3([0.0; 3], None, None);
        let rep = f.push(&format!("IFCSHAPEREPRESENTATION($,'Body','SweptSolid',(#{inner}))"));
        let map = f.push(&format!("IFCREPRESENTATIONMAP(#{o},#{rep})"));
        let lo = f.pt(&origin);
        let t = f.push(&format!("IFCCARTESIANTRANSFORMATIONOPERATOR3D($,$,#{lo},{scale},$)"));
        f.push(&format!("IFCMAPPEDITEM(#{map},#{t})"))
    }

    /// Stage 5 O5: the same column written as an I section, a rectangle, a BREP, triangles,
    /// polygons, a surface model, an outline, a mapped item and a boolean gives one box
    /// within 1 mm (rule test 26 is the I section).
    #[test]
    fn o5_one_column_many_ways_one_box() {
        let near = |b: &([f32; 3], [f32; 3])| (0..3).all(|k| (b.0[k] - O5_BOX.0[k]).abs() <= 1.0 && (b.1[k] - O5_BOX.1[k]).abs() <= 1.0);
        let mut cases: Vec<(&str, MiniIfc, u32)> = vec![];
        let mut f = MiniIfc::mm();
        let i = o5_extrusion(&mut f, "IFCISHAPEPROFILEDEF(.AREA.,$,$,200.,400.,8.,13.,$,$,$)");
        cases.push(("I", f, i));
        let mut f = MiniIfc::mm();
        let i = o5_extrusion(&mut f, "IFCRECTANGLEPROFILEDEF(.AREA.,$,$,200.,400.)");
        cases.push(("rectangle", f, i));
        let mut f = MiniIfc::mm();
        let i = o5_brep(&mut f);
        cases.push(("brep", f, i));
        let mut f = MiniIfc::mm();
        let l = o5_list(&mut f);
        let tris: Vec<String> = O5_QUADS.iter().flat_map(|q| [format!("({},{},{})", q[0] + 1, q[1] + 1, q[2] + 1), format!("({},{},{})", q[0] + 1, q[2] + 1, q[3] + 1)]).collect();
        let i = f.push(&format!("IFCTRIANGULATEDFACESET(#{l},$,.T.,({}),$)", tris.join(",")));
        cases.push(("triangles", f, i));
        let mut f = MiniIfc::mm();
        let l = o5_list(&mut f);
        let faces: Vec<String> = O5_QUADS.iter().map(|q| format!("#{}", f.push(&format!("IFCINDEXEDPOLYGONALFACE(({},{},{},{}))", q[0] + 1, q[1] + 1, q[2] + 1, q[3] + 1)))).collect();
        let i = f.push(&format!("IFCPOLYGONALFACESET(#{l},.T.,({}),$)", faces.join(",")));
        cases.push(("polygons", f, i));
        let mut f = MiniIfc::mm();
        let b = o5_brep(&mut f);
        let shell = f.0[f.0.len() - 1].trim_start_matches("IFCFACETEDBREP(").trim_end_matches(')').to_string();
        let _ = b;
        let i = f.push(&format!("IFCSHELLBASEDSURFACEMODEL(({shell}))"));
        cases.push(("surface model", f, i));
        let mut f = MiniIfc::mm();
        let pts: Vec<String> = [[-100.0, -200.0], [100.0, -200.0], [100.0, 200.0], [-100.0, 200.0], [-100.0, -200.0]].iter().map(|p| format!("#{}", f.pt(p))).collect();
        let pl = f.push(&format!("IFCPOLYLINE(({}))", pts.join(",")));
        let i = o5_extrusion(&mut f, &format!("IFCARBITRARYCLOSEDPROFILEDEF(.AREA.,$,#{pl})"));
        cases.push(("outline", f, i));
        let mut f = MiniIfc::mm();
        let inner = o5_extrusion(&mut f, "IFCRECTANGLEPROFILEDEF(.AREA.,$,$,200.,400.)");
        let i = o5_identity_map(&mut f, inner, [0.0; 3], "$");
        cases.push(("mapped", f, i));
        for (name, prof) in [
            ("L", "IFCLSHAPEPROFILEDEF(.AREA.,$,$,400.,200.,10.,$,$,$)"),
            ("U", "IFCUSHAPEPROFILEDEF(.AREA.,$,$,400.,200.,8.,13.,$,$,$)"),
            ("T", "IFCTSHAPEPROFILEDEF(.AREA.,$,$,400.,200.,8.,13.,$,$,$,$,$)"),
            ("C", "IFCCSHAPEPROFILEDEF(.AREA.,$,$,400.,200.,3.2,20.,$)"),
            // a Z section is held by twice its flange width (each flange reaches out)
            ("Z", "IFCZSHAPEPROFILEDEF(.AREA.,$,$,400.,100.,8.,13.,$,$)"),
            ("asymmetric I", "IFCASYMMETRICISHAPEPROFILEDEF(.AREA.,$,$,150.,400.,8.,13.,$,200.,13.,$,$,$,$,$)"),
            ("ellipse", "IFCELLIPSEPROFILEDEF(.AREA.,$,$,100.,200.)"),
        ] {
            let mut f = MiniIfc::mm();
            let i = o5_extrusion(&mut f, prof);
            cases.push((name, f, i));
        }
        // the lower and the upper half, joined
        let mut f = MiniIfc::mm();
        let low = o5_extrusion(&mut f, "IFCRECTANGLEPROFILEDEF(.AREA.,$,$,200.,400.)").to_string();
        let n = f.0.len();
        f.0[n - 1] = f.0[n - 1].replace(",3000.)", ",1500.)");
        let up_at = f.ax3([-100.0, -200.0, 1500.0], None, None);
        let up = f.push(&format!("IFCBLOCK(#{up_at},200.,400.,1500.)"));
        let i = f.push(&format!("IFCBOOLEANRESULT(.UNION.,#{low},#{up})"));
        cases.push(("union", f, i));
        let mut f = MiniIfc::mm();
        let first = o5_extrusion(&mut f, "IFCRECTANGLEPROFILEDEF(.AREA.,$,$,200.,400.)");
        let cut_at = f.ax3([-50.0, -50.0, 1000.0], None, None);
        let cut = f.push(&format!("IFCBLOCK(#{cut_at},100.,100.,100.)"));
        let i = f.push(&format!("IFCBOOLEANRESULT(.DIFFERENCE.,#{first},#{cut})"));
        cases.push(("boolean", f, i));
        for (name, mut f, item) in cases {
            let s = o5_one(&mut f, item);
            assert_eq!((s.boxes.len(), s.unreadable), (1, 0), "{name}: {s:?}");
            assert!(near(&s.boxes[0]), "{name}: {:?}", s.boxes[0]);
        }
    }

    /// Rule test 27: a cube of 100 mapped at (1000, 1000, 1000) twice as large.
    #[test]
    fn o5_mapped_cube_scaled_twice() {
        let mut f = MiniIfc::mm();
        let at = f.ax3([0.0; 3], None, None);
        let cube = f.push(&format!("IFCBLOCK(#{at},100.,100.,100.)"));
        let m = o5_identity_map(&mut f, cube, [1000.0, 1000.0, 1000.0], "2.");
        let at = f.ax3([0.0; 3], None, None);
        f.beam(at, &[m]);
        let s = import_ifc_solids(&f.text()).unwrap();
        assert_eq!(s.boxes.len(), 1, "{s:?}");
        assert!(near_box(&s.boxes[0], [1000.0; 3], [1200.0; 3]), "{:?}", s.boxes[0]);
    }

    /// One element whose body is what `build` pushes, placed at the origin.
    fn f1_read(build: impl FnOnce(&mut MiniIfc) -> u32) -> IfcSolids {
        let mut f = MiniIfc::mm();
        let item = build(&mut f);
        let at = f.ax3([0.0; 3], None, None);
        f.beam(at, &[item]);
        import_ifc_solids(&f.text()).unwrap()
    }
    /// A block `x` by `y` by `z` from the origin, mapped by the operator `op` (its `#o`
    /// written as the origin point), with the map origin `origin`.
    fn f1_mapped_block(f: &mut MiniIfc, size: [f64; 3], origin: u32, op: &str) -> u32 {
        let at = f.ax3([0.0; 3], None, None);
        let block = f.push(&format!("IFCBLOCK(#{at},{:.1},{:.1},{:.1})", size[0], size[1], size[2]));
        let rep = f.push(&format!("IFCSHAPEREPRESENTATION($,'Body','CSG',(#{block}))"));
        let map = f.push(&format!("IFCREPRESENTATIONMAP(#{origin},#{rep})"));
        let o = f.pt(&[0.0, 0.0, 0.0]);
        let t = f.push(&op.replace("#o", &format!("#{o}")));
        f.push(&format!("IFCMAPPEDITEM(#{map},#{t})"))
    }
    /// The rectangle 0..300 by 0..100 as a polyline, derived by the 2D operator `op`
    /// (`#o` for its origin) and pushed up 1000.
    fn f1_derived(f: &mut MiniIfc, op: &str) -> u32 {
        let pts: Vec<u32> = [[0.0, 0.0], [300.0, 0.0], [300.0, 100.0], [0.0, 100.0], [0.0, 0.0]].iter().map(|p| f.pt(p)).collect();
        let list: Vec<String> = pts.iter().map(|p| format!("#{p}")).collect();
        let line = f.push(&format!("IFCPOLYLINE(({}))", list.join(",")));
        let parent = f.push(&format!("IFCARBITRARYCLOSEDPROFILEDEF(.AREA.,$,#{line})"));
        let o = f.pt(&[0.0, 0.0]);
        let t = f.push(&op.replace("#o", &format!("#{o}")));
        let prof = f.push(&format!("IFCDERIVEDPROFILEDEF(.AREA.,$,#{parent},#{t},$)"));
        let pos = f.ax3([0.0; 3], None, None);
        let up = f.dir(&[0.0, 0.0, 1.0]);
        f.push(&format!("IFCEXTRUDEDAREASOLID(#{prof},#{pos},#{up},1000.)"))
    }
    fn f1_one_box(s: &IfcSolids, what: &str, mn: [f32; 3], mx: [f32; 3]) {
        assert_eq!((s.boxes.len(), s.unreadable), (1, 0), "{what}: {s:?}");
        let b = s.boxes[0];
        assert!((0..3).all(|k| (b.0[k] - mn[k]).abs() <= 1.0 && (b.1[k] - mx[k]).abs() <= 1.0), "{what}: {b:?}, expected {mn:?}..{mx:?}");
    }

    /// fix-5a2 F1: the axes of operators, placements and profile positions by IFC4.exp
    /// (IfcBaseAxis, IfcFirstProjAxis, IfcSecondProjAxis, IfcBuildAxes, IfcBuild2Axes), the
    /// review's files b03, b04, b05, c13, c14 and e06 within 1 mm.
    #[test]
    fn f1_axes_follow_ifc4_express() {
        let id = |f: &mut MiniIfc| f.ax3([0.0; 3], None, None);
        // b03: Axis2 = -y is kept, a mirror
        let s = f1_read(|f| {
            let (x, y, z) = (f.dir(&[1.0, 0.0, 0.0]), f.dir(&[0.0, -1.0, 0.0]), f.dir(&[0.0, 0.0, 1.0]));
            let o = id(f);
            f1_mapped_block(f, [1000.0, 600.0, 200.0], o, &format!("IFCCARTESIANTRANSFORMATIONOPERATOR3D(#{x},#{y},#o,$,#{z})"))
        });
        f1_one_box(&s, "b03", [0.0, -600.0, 0.0], [1000.0, 0.0, 200.0]);
        // b04: Axis3 tilted, no Axis1: x = (1,0,0), y = (0,0.8,-0.6)
        let s = f1_read(|f| {
            let z = f.dir(&[0.0, 0.6, 0.8]);
            let o = id(f);
            f1_mapped_block(f, [2000.0, 10.0, 10.0], o, &format!("IFCCARTESIANTRANSFORMATIONOPERATOR3D($,$,#o,$,#{z})"))
        });
        f1_one_box(&s, "b04", [0.0, 0.0, -6.0], [2000.0, 14.0, 8.0]);
        // b05: Axis3 = (1,0,0), no Axis1: x = (0,1,0), y = (0,0,1)
        let s = f1_read(|f| {
            let z = f.dir(&[1.0, 0.0, 0.0]);
            let o = id(f);
            f1_mapped_block(f, [2000.0, 10.0, 10.0], o, &format!("IFCCARTESIANTRANSFORMATIONOPERATOR3D($,$,#o,$,#{z})"))
        });
        f1_one_box(&s, "b05", [0.0, 0.0, 0.0], [10.0, 2000.0, 10.0]);
        // c13: 2D Axis1 (1,0), Axis2 (0,-1): y flipped
        let s = f1_read(|f| {
            let (a, b) = (f.dir(&[1.0, 0.0]), f.dir(&[0.0, -1.0]));
            f1_derived(f, &format!("IFCCARTESIANTRANSFORMATIONOPERATOR2D(#{a},#{b},#o,$)"))
        });
        f1_one_box(&s, "c13", [0.0, -100.0, 0.0], [300.0, 0.0, 1000.0]);
        // c14: 2D Axis2 (0,-1) alone: a half turn
        let s = f1_read(|f| {
            let b = f.dir(&[0.0, -1.0]);
            f1_derived(f, &format!("IFCCARTESIANTRANSFORMATIONOPERATOR2D($,#{b},#o,$)"))
        });
        f1_one_box(&s, "c14", [-300.0, -100.0, 0.0], [0.0, 0.0, 1000.0]);
        // 2D Axis1 (0,1) alone: a quarter turn
        let s = f1_read(|f| {
            let a = f.dir(&[0.0, 1.0]);
            f1_derived(f, &format!("IFCCARTESIANTRANSFORMATIONOPERATOR2D(#{a},$,#o,$)"))
        });
        f1_one_box(&s, "2D Axis1 only", [-100.0, 0.0, 0.0], [0.0, 300.0, 1000.0]);
        // e06: a solid placed with Axis (1,0,0) and no RefDirection: x = (0,1,0), y = (0,0,1)
        let s = f1_read(|f| {
            let pos = f.ax3([0.0; 3], Some([1.0, 0.0, 0.0]), None);
            let prof = f.push("IFCRECTANGLEPROFILEDEF(.AREA.,$,$,100.,200.)");
            let up = f.dir(&[0.0, 0.0, 1.0]);
            f.push(&format!("IFCEXTRUDEDAREASOLID(#{prof},#{pos},#{up},1000.)"))
        });
        f1_one_box(&s, "e06", [0.0, -50.0, -100.0], [1000.0, 50.0, 100.0]);
        // the element placement goes by the same rules: Axis (-1,0,0) and no RefDirection
        // gives no x axis (IfcFirstProjAxis takes (1,0,0), whose part square to Z is nothing)
        let mut f = MiniIfc::mm();
        let at = f.ax3([0.0; 3], None, None);
        let block = f.push(&format!("IFCBLOCK(#{at},1000.,100.,200.)"));
        let place = f.ax3([0.0; 3], Some([-1.0, 0.0, 0.0]), None);
        f.beam(place, &[block]);
        let s = import_ifc_solids(&f.text()).unwrap();
        assert_eq!((s.boxes.len(), s.unreadable), (0, 1), "{s:?}");
        assert!(s.unread.keys().any(|k| k.contains("기본 x축이 z축과 평행")), "{:?}", s.unread);
        // a profile position turned by its RefDirection (IfcBuild2Axes)
        let s = f1_read(|f| {
            let p = f.pt(&[0.0, 0.0]);
            let d = f.dir(&[0.0, 1.0]);
            let a2 = f.push(&format!("IFCAXIS2PLACEMENT2D(#{p},#{d})"));
            let prof = f.push(&format!("IFCRECTANGLEPROFILEDEF(.AREA.,$,#{a2},300.,100.)"));
            let pos = f.ax3([0.0; 3], None, None);
            let up = f.dir(&[0.0, 0.0, 1.0]);
            f.push(&format!("IFCEXTRUDEDAREASOLID(#{prof},#{pos},#{up},1000.)"))
        });
        f1_one_box(&s, "2D position", [-50.0, -150.0, 0.0], [50.0, 150.0, 1000.0]);
    }

    /// fix-5a2 F1: parallel or zero-length axes are not read; the element is counted as
    /// unread with why, and the others are still read.
    #[test]
    fn f1_parallel_and_zero_axes_are_unread_with_why() {
        let cases: Vec<(&str, Box<dyn Fn(&mut MiniIfc) -> u32>)> = vec![
            ("x축이 z축과 평행", Box::new(|f: &mut MiniIfc| {
                let pos = f.ax3([0.0; 3], Some([0.0, 0.0, 1.0]), Some([0.0, 0.0, 2.0]));
                let prof = f.push("IFCRECTANGLEPROFILEDEF(.AREA.,$,$,100.,200.)");
                let up = f.dir(&[0.0, 0.0, 1.0]);
                f.push(&format!("IFCEXTRUDEDAREASOLID(#{prof},#{pos},#{up},1000.)"))
            })),
            ("길이 0인 축", Box::new(|f: &mut MiniIfc| {
                let pos = f.ax3([0.0; 3], Some([0.0, 0.0, 0.0]), None);
                let prof = f.push("IFCRECTANGLEPROFILEDEF(.AREA.,$,$,100.,200.)");
                let up = f.dir(&[0.0, 0.0, 1.0]);
                f.push(&format!("IFCEXTRUDEDAREASOLID(#{prof},#{pos},#{up},1000.)"))
            })),
            ("x축이 z축과 평행", Box::new(|f: &mut MiniIfc| {
                let (x, z) = (f.dir(&[1.0, 0.0, 0.0]), f.dir(&[-1.0, 0.0, 0.0]));
                let o = f.ax3([0.0; 3], None, None);
                f1_mapped_block(f, [100.0, 100.0, 100.0], o, &format!("IFCCARTESIANTRANSFORMATIONOPERATOR3D(#{x},$,#o,$,#{z})"))
            })),
            ("y축이 z축, x축과 평행", Box::new(|f: &mut MiniIfc| {
                let (x, y) = (f.dir(&[1.0, 0.0, 0.0]), f.dir(&[1.0, 0.0, 0.0]));
                let o = f.ax3([0.0; 3], None, None);
                f1_mapped_block(f, [100.0, 100.0, 100.0], o, &format!("IFCCARTESIANTRANSFORMATIONOPERATOR3D(#{x},#{y},#o,$,$)"))
            })),
            ("길이 0인 축", Box::new(|f: &mut MiniIfc| {
                let a = f.dir(&[0.0, 0.0]);
                f1_derived(f, &format!("IFCCARTESIANTRANSFORMATIONOPERATOR2D(#{a},$,#o,$)"))
            })),
        ];
        for (why, build) in cases {
            let mut f = MiniIfc::mm();
            let item = build(&mut f);
            let at = f.ax3([0.0; 3], None, None);
            f.beam(at, &[item]);
            // a good element beside it
            let at = f.ax3([0.0; 3], None, None);
            let block = f.push(&format!("IFCBLOCK(#{at},100.,100.,100.)"));
            let at = f.ax3([5000.0, 0.0, 0.0], None, None);
            f.beam(at, &[block]);
            let s = import_ifc_solids(&f.text()).unwrap();
            assert_eq!((s.boxes.len(), s.unreadable), (1, 1), "{why}: {s:?}");
            // the reason itself, right after the entity name (not "기본 x축이 ...")
            assert!(s.unread.keys().any(|k| k.contains(&format!("({why})"))), "{why}: {:?}", s.unread);
        }
    }

    /// fix-5a2 F2: a map origin off the default is read as target x origin (IfcOpenShell,
    /// web-ifc) and counted for the run record; the default origin is not counted.
    #[test]
    fn f2_a_map_origin_is_target_times_origin_and_counted() {
        let s = f1_read(|f| {
            let o = f.ax3([500.0, 0.0, 0.0], None, None);
            f1_mapped_block(f, [1000.0, 600.0, 200.0], o, "IFCCARTESIANTRANSFORMATIONOPERATOR3D($,$,#o,$,$)")
        });
        f1_one_box(&s, "b01", [500.0, 0.0, 0.0], [1500.0, 600.0, 200.0]);
        assert_eq!(s.mapped_origin, 1);
        let s = f1_read(|f| {
            let o = f.ax3([0.0; 3], None, Some([0.0, 1.0, 0.0]));
            f1_mapped_block(f, [1000.0, 600.0, 200.0], o, "IFCCARTESIANTRANSFORMATIONOPERATOR3D($,$,#o,$,$)")
        });
        f1_one_box(&s, "b02", [-600.0, 0.0, 0.0], [0.0, 1000.0, 200.0]);
        assert_eq!(s.mapped_origin, 1);
        // the origin turns the map, then the target moves it: the move is not turned
        let s = f1_read(|f| {
            let o = f.ax3([0.0; 3], None, Some([0.0, 1.0, 0.0]));
            let t = f.pt(&[2000.0, 0.0, 0.0]);
            f1_mapped_block(f, [1000.0, 600.0, 200.0], o, &format!("IFCCARTESIANTRANSFORMATIONOPERATOR3D($,$,#{t},$,$)"))
        });
        f1_one_box(&s, "turned, then moved", [1400.0, 0.0, 0.0], [2000.0, 1000.0, 200.0]);
        let s = f1_read(|f| {
            let o = f.ax3([0.0; 3], Some([0.0, 0.0, 1.0]), Some([1.0, 0.0, 0.0]));
            f1_mapped_block(f, [1000.0, 600.0, 200.0], o, "IFCCARTESIANTRANSFORMATIONOPERATOR3D($,$,#o,$,$)")
        });
        f1_one_box(&s, "default origin written out", [0.0, 0.0, 0.0], [1000.0, 600.0, 200.0]);
        assert_eq!(s.mapped_origin, 0);
    }

    /// fix-5a2 7: the IFC body of every kind is the box of its solids: pipes at their outside
    /// diameter (114.3 for DN100), diffusers with their necks. The nominal size and the
    /// diffuser size come back, and the round trip still matches all.
    #[test]
    fn f7_ifc_bodies_are_the_solids_and_sizes_come_back() {
        let (p, ids) = crate::solids::tests::every_kind();
        let file = export_ifc4(&p, "f7");
        assert!(file.contains("IFCCIRCLEPROFILEDEF(.AREA.,$,") && file.contains(",57.150)"), "DN100: radius 57.15");
        assert!(file.contains("IFCPROPERTYSINGLEVALUE('NominalDiameter',$,IFCLENGTHMEASURE(100.0),$)"));
        // the boxes a reader of the file finds, one for each body item, against those of the
        // solids (walls, doors and windows are left out by the reader)
        let got = import_ifc_solids(&file).unwrap();
        let key = |b: ([f32; 3], [f32; 3])| [b.0, b.1].concat().iter().map(|v| (v * 10.0).round() as i64).collect::<Vec<_>>();
        let mut want: Vec<Vec<i64>> = vec![];
        for e in &p.elements {
            if matches!(e.kind, Kind::Wall { .. } | Kind::Door { .. } | Kind::Window { .. }) {
                continue;
            }
            // one box for each body item: a diffuser's face and neck are two
            want.extend(crate::solids::element_solids(&p, None, e).iter().map(|s| key(s.bbox())));
        }
        let mut have: Vec<Vec<i64>> = got.boxes.iter().map(|b| key(*b)).collect();
        want.sort();
        have.sort();
        // within 0.1 mm each way
        assert_eq!(have.len(), want.len(), "{have:?}\n{want:?}");
        for (h, w) in have.iter().zip(&want) {
            assert!(h.iter().zip(w).all(|(a, b)| (a - b).abs() <= 1), "IFC {h:?} vs solids {w:?}");
        }
        // what comes back
        let q = import_ifc(&file).unwrap();
        let back = |id: u64| q.elements.iter().find(|e| e.id == id).map(|e| e.kind.clone()).unwrap();
        let [_, _, _, _, _, pipe, _, term, ..] = ids[..] else { panic!() };
        assert!(matches!(back(pipe), Kind::Pipe { dia, .. } if dia == 100.0), "{:?}", back(pipe));
        assert!(matches!(back(term), Kind::Terminal { size, z, .. } if size == 600.0 && z == 2700.0), "{:?}", back(term));
        let rt = roundtrip_compare(&p).unwrap();
        assert_eq!(rt.matched, rt.compared, "{}", rt.why_summary());
        // another program's pipe, a circle of 57.15 with no PlanBOM size, is taken as drawn
        let other = file.replace("'NominalDiameter'", "'Other'");
        let q = import_ifc(&other).unwrap();
        assert!(q.elements.iter().any(|e| matches!(e.kind, Kind::Pipe { dia, .. } if (dia - 114.3).abs() < 0.01)));
    }

    /// Fix item 11 (M18): a tapered extrusion grows to its end profile, 200 by 400 at the foot
    /// and 600 by 800 at the top, 3000 up; the box is the end profile's, not the foot's.
    #[test]
    fn f11_a_tapered_extrusion_reaches_its_end_profile() {
        let mut f = MiniIfc::mm();
        let foot = f.push("IFCRECTANGLEPROFILEDEF(.AREA.,$,$,200.,400.)");
        let top = f.push("IFCRECTANGLEPROFILEDEF(.AREA.,$,$,600.,800.)");
        let at = f.ax3([0.0; 3], None, None);
        let up = f.dir(&[0.0, 0.0, 1.0]);
        let i = f.push(&format!("IFCEXTRUDEDAREASOLIDTAPERED(#{foot},#{at},#{up},3000.,#{top})"));
        let place = f.ax3([1000.0, 2000.0, 0.0], None, None);
        f.beam(place, &[i]);
        let s = import_ifc_solids(&f.text()).unwrap();
        assert_eq!((s.boxes.len(), s.unreadable), (1, 0), "{s:?}");
        assert!(near_box(&s.boxes[0], [700.0, 1600.0, 0.0], [1300.0, 2400.0, 3000.0]), "{:?}", s.boxes[0]);
        // turned upside down the other way: the wide end is at the foot
        let mut f = MiniIfc::mm();
        let foot = f.push("IFCRECTANGLEPROFILEDEF(.AREA.,$,$,600.,800.)");
        let top = f.push("IFCRECTANGLEPROFILEDEF(.AREA.,$,$,200.,400.)");
        let at = f.ax3([0.0; 3], None, None);
        let up = f.dir(&[0.0, 0.0, 1.0]);
        let i = f.push(&format!("IFCEXTRUDEDAREASOLIDTAPERED(#{foot},#{at},#{up},3000.,#{top})"));
        let place = f.ax3([0.0; 3], None, None);
        f.beam(place, &[i]);
        let s = import_ifc_solids(&f.text()).unwrap();
        assert!(near_box(&s.boxes[0], [-300.0, -400.0, 0.0], [300.0, 400.0, 3000.0]), "{:?}", s.boxes[0]);
    }

    /// Curves that bulge past their points and a swept pipe: the box holds them.
    #[test]
    fn o5_arcs_and_swept_disks_are_held() {
        // an arc of a circle of radius 100, closed by its chord
        let mut f = MiniIfc::mm();
        // at 30°, 90° and 150° of a circle of 100: the points reach ±86.6 only
        let pl = f.push("IFCCARTESIANPOINTLIST2D(((86.6025,50.),(0.,100.),(-86.6025,50.)),$)");
        let c = f.push(&format!("IFCINDEXEDPOLYCURVE(#{pl},(IFCARCINDEX((1,2,3)),IFCLINEINDEX((3,1))),.F.)"));
        let i = o5_extrusion(&mut f, &format!("IFCARBITRARYCLOSEDPROFILEDEF(.AREA.,$,#{c})"));
        let at = f.ax3([0.0; 3], None, None);
        f.beam(at, &[i]);
        let s = import_ifc_solids(&f.text()).unwrap();
        assert_eq!(s.boxes.len(), 1, "{s:?}");
        let b = s.boxes[0];
        assert!(b.0[0] <= -99.5 && b.1[0] >= 99.5 && b.1[1] >= 99.5, "the square around the whole circle: {b:?}");
        // a pipe of radius 50 along 1000 of x
        let mut f = MiniIfc::mm();
        let (a, z) = (f.pt(&[0.0, 0.0, 0.0]), f.pt(&[1000.0, 0.0, 0.0]));
        let pl = f.push(&format!("IFCPOLYLINE((#{a},#{z}))"));
        let i = f.push(&format!("IFCSWEPTDISKSOLID(#{pl},50.,$,$,$)"));
        let at = f.ax3([0.0; 3], None, None);
        f.beam(at, &[i]);
        let s = import_ifc_solids(&f.text()).unwrap();
        assert!(near_box(&s.boxes[0], [-50.0, -50.0, -50.0], [1050.0, 50.0, 50.0]), "{s:?}");
    }

    /// Broken shapes say why and never stop the reading; other elements still give boxes.
    #[test]
    fn o5_broken_shapes_are_named_not_fatal() {
        let mut f = MiniIfc::mm();
        // a mapped item whose own representation maps itself again
        let o = f.ax3([0.0; 3], None, None);
        let n = f.0.len() as u32;
        let (rep, map, lo, t, item) = (n + 1, n + 2, n + 3, n + 4, n + 5);
        f.push(&format!("IFCSHAPEREPRESENTATION($,'Body','MappedRepresentation',(#{item}))"));
        f.push(&format!("IFCREPRESENTATIONMAP(#{o},#{rep})"));
        f.push("IFCCARTESIANPOINT((0.,0.,0.))");
        f.push(&format!("IFCCARTESIANTRANSFORMATIONOPERATOR3D($,$,#{lo},$,$)"));
        assert_eq!(f.push(&format!("IFCMAPPEDITEM(#{map},#{t})")), item);
        let at = f.ax3([0.0; 3], None, None);
        f.beam(at, &[item]);
        // twenty booleans inside one another
        let at = f.ax3([0.0; 3], None, None);
        let mut b = f.push(&format!("IFCBLOCK(#{at},100.,100.,100.)"));
        for _ in 0..20 {
            b = f.push(&format!("IFCBOOLEANRESULT(.UNION.,#{b},#{b})"));
        }
        let at = f.ax3([0.0; 3], None, None);
        f.beam(at, &[b]);
        // a kind this reader does not read, and one good column
        let adv = f.push("IFCADVANCEDBREP(#1)");
        let at = f.ax3([0.0; 3], None, None);
        f.beam(at, &[adv]);
        let good = o5_extrusion(&mut f, "IFCRECTANGLEPROFILEDEF(.AREA.,$,$,200.,400.)");
        let s = o5_one(&mut f, good);
        assert_eq!((s.boxes.len(), s.unreadable), (1, 3), "{s:?}");
        let keys: Vec<&String> = s.unread.keys().collect();
        assert!(keys.iter().any(|k| k.contains("자기 자신을 다시 참조")), "{keys:?}");
        assert!(keys.iter().any(|k| k.contains("8단 넘게 겹침")), "{keys:?}");
        assert_eq!(s.unread.get("IFCADVANCEDBREP"), Some(&1), "{keys:?}");
        assert!(s.unread_list().contains("IFCADVANCEDBREP 1개"), "{}", s.unread_list());
        // an empty file and a file of nothing
        assert!(import_ifc_solids("").is_err());
        assert!(import_ifc_solids(&MiniIfc::mm().text().replace("#1=IFCSIUNIT(*,.LENGTHUNIT.,.MILLI.,.METRE.);\n#2=IFCUNITASSIGNMENT((#1));", "")).is_err());
    }

    /// A thin covering of no type standing up is a wall panel by its least width across,
    /// also when it is turned in plan; a thin flat one is a ceiling.
    #[test]
    fn o5_untyped_coverings_by_their_least_width() {
        let mut f = MiniIfc::mm();
        let s = std::f64::consts::FRAC_1_SQRT_2;
        let pos = f.ax3([0.0; 3], None, None);
        let panel = f.rect_solid(3000.0, 50.0, [0.0, 0.0], [s, s], pos, [0.0, 0.0, 1.0], 2500.0);
        let at = f.ax3([0.0; 3], None, None);
        let lp = f.push(&format!("IFCLOCALPLACEMENT($,#{at})"));
        f.elem("IFCCOVERING", &format!("#{lp}"), &[panel]);
        let pos = f.ax3([0.0; 3], None, None);
        let plate = f.rect_solid(3000.0, 2000.0, [0.0, 0.0], [1.0, 0.0], pos, [0.0, 0.0, 1.0], 20.0);
        let at = f.ax3([0.0, 0.0, 2700.0], None, None);
        let lp = f.push(&format!("IFCLOCALPLACEMENT($,#{at})"));
        f.elem("IFCCOVERING", &format!("#{lp}"), &[plate]);
        let r = import_ifc_solids(&f.text()).unwrap();
        assert_eq!((r.walls_skipped, r.coverings.len(), r.boxes.len()), (1, 1, 0), "{r:?}");
    }

    /// 5A-3 (byte cut audit): a property value whose only `)` comes before its `(`
    /// (`'a)'(`, a broken file) is read as no value; the slice ran backwards and
    /// panicked (it did in m12 too).
    #[test]
    fn f5a3_a_value_with_the_paren_before_is_no_panic() {
        let mut p = Project::blank();
        p.add(0, Kind::Duct { a: p2(0., 0.), b: p2(3000., 0.), w: 400., h: 300., z: 2800., sys: DuctSys::Supply });
        let ifc = export_ifc4(&p, "t");
        let at = ifc.find("IFCPROPERTYSINGLEVALUE('ModelId',$,").expect("a ModelId property") + "IFCPROPERTYSINGLEVALUE('ModelId',$,".len();
        let stop = at + ifc[at..].find(",$)").unwrap();
        for bad in ["'a)'(", ")(", "'가)'(😀"] {
            let broken = format!("{}{bad}{}", &ifc[..at], &ifc[stop..]);
            let got = std::panic::catch_unwind(|| import_ifc(&broken).map(|q| q.elements.len()));
            assert!(got.is_ok(), "{bad}");
        }
    }
}
