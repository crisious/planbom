//! Plant models (AVEVA E3D and PDMS, exported as RVM or DWF) and IFC models (Tekla Structures
//! and others) inside Navisworks files. Their trees hold nothing but plain groups, so what a
//! node is comes from its "Type" or "IfcClass" property, or from the names E3D gives the
//! things that have no name of their own ("TUBE 1 of BRANCH /P-101/B1").
//!
//! A site, a zone, a pipe, a structure, a storey or a steel assembly holds elements; a pipe
//! component, a steel section, a piece of equipment or a steel part is one; a primitive shape,
//! a nozzle or a sub-equipment is a piece of the element it is in.

use crate::nwd::{FxMap, NwModel, NONE, PV};
use crate::nwlink::{Kind, Txt};

/// What a node of the tree is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    /// Nothing is known
    Plain,
    /// It holds elements
    Holds,
    /// One element
    Element,
    /// A piece of the element it is in
    Piece,
}

/// What an element is before its place in the tree is known.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Base {
    Is(Kind),
    /// A pipe component: in an HVAC branch it is a duct one, in a cable way a tray one
    Pipe(Kind),
    /// A steel section: a beam, or a column when it stands
    Section,
    /// Equipment: electrical, lighting or instruments by its place
    Equip,
    /// Only the words of its name and its place tell
    Words,
}

/// The E3D type behind a code of the "Type" property ("ELBO") or a word of the names ("ELBOW").
fn e3d(w: &str) -> Option<(&'static str, Role, Base)> {
    use Base::*;
    use Kind as K;
    use Role::*;
    let fit = |k: Kind| Pipe(k);
    Some(match w {
        "WORL" | "WORLD" => ("WORL", Holds, Words),
        "SITE" => ("SITE", Holds, Words),
        "ZONE" => ("ZONE", Holds, Words),
        "PIPE" => ("PIPE", Holds, Words),
        "BRAN" | "BRANCH" => ("BRAN", Holds, Words),
        "HVAC" => ("HVAC", Holds, Words),
        "STRU" | "STRUCTURE" => ("STRU", Holds, Words),
        "FRMW" | "FRMWORK" | "FRAMEWORK" => ("FRMW", Holds, Words),
        "SBFR" | "SBFRAMEWORK" | "SUBFRAMEWORK" => ("SBFR", Holds, Words),
        "CWAY" | "CABLEWAY" => ("CWAY", Holds, Words),
        "CWBRAN" => ("CWBRAN", Holds, Words),
        "EQUI" | "EQUIPMENT" => ("EQUI", Element, Equip),
        "SUBE" | "SUBEQUIPMENT" => ("SUBE", Piece, Equip),
        "NOZZ" | "NOZZLE" => ("NOZZ", Piece, Is(K::PipeFitting)),
        "SUBS" | "SUBSTRUCTURE" => ("SUBS", Element, Words),
        "TUBI" | "TUBE" => ("TUBI", Element, fit(K::Pipe)),
        "FTUB" | "FTUBE" => ("FTUB", Element, fit(K::Pipe)),
        "STRT" | "STRAIGHT" => ("STRT", Element, fit(K::Pipe)),
        "ELBO" | "ELBOW" => ("ELBO", Element, fit(K::PipeFitting)),
        "BEND" => ("BEND", Element, fit(K::PipeFitting)),
        "TEE" => ("TEE", Element, fit(K::PipeFitting)),
        "REDU" | "REDUCER" => ("REDU", Element, fit(K::PipeFitting)),
        "FLAN" | "FLANGE" => ("FLAN", Element, fit(K::PipeFitting)),
        "GASK" | "GASKET" => ("GASK", Element, fit(K::PipeFitting)),
        "OLET" => ("OLET", Element, fit(K::PipeFitting)),
        "CAP" => ("CAP", Element, fit(K::PipeFitting)),
        "COUP" | "COUPLING" => ("COUP", Element, fit(K::PipeFitting)),
        "UNIO" | "UNION" => ("UNIO", Element, fit(K::PipeFitting)),
        "CROS" | "CROSS" => ("CROS", Element, fit(K::PipeFitting)),
        "LJSE" => ("LJSE", Element, fit(K::PipeFitting)),
        "WELD" => ("WELD", Element, fit(K::PipeFitting)),
        "FBLI" | "FBLIND" => ("FBLI", Element, fit(K::PipeFitting)),
        "CLOS" | "CLOSURE" => ("CLOS", Element, fit(K::PipeFitting)),
        "PLUG" => ("PLUG", Element, fit(K::PipeFitting)),
        "TAPE" | "TAPER" => ("TAPE", Element, fit(K::PipeFitting)),
        "BRCO" => ("BRCO", Element, fit(K::PipeFitting)),
        "THRE" | "THREEWAY" => ("THRE", Element, fit(K::PipeFitting)),
        "OFST" | "OFFSET" => ("OFST", Element, fit(K::PipeFitting)),
        "PLEN" | "PLENUM" => ("PLEN", Element, fit(K::PipeFitting)),
        "VALV" | "VALVE" => ("VALV", Element, fit(K::PipeAccessory)),
        "VTWA" | "VTWAY" => ("VTWA", Element, fit(K::PipeAccessory)),
        "VFWA" | "VFWAY" => ("VFWA", Element, fit(K::PipeAccessory)),
        "INST" | "INSTRUMENT" => ("INST", Element, fit(K::PipeAccessory)),
        "TRAP" => ("TRAP", Element, fit(K::PipeAccessory)),
        "FILT" | "FILTER" => ("FILT", Element, fit(K::PipeAccessory)),
        "PCOM" | "PCOMPONENT" => ("PCOM", Element, fit(K::PipeAccessory)),
        "ATTA" | "ATTACHMENT" => ("ATTA", Element, fit(K::PipeAccessory)),
        "DAMP" | "DAMPER" => ("DAMP", Element, Is(K::DuctAccessory)),
        "GRIL" | "GRILLE" => ("GRIL", Element, Is(K::Terminal)),
        "GENSEC" => ("GENSEC", Element, Section),
        "SCTN" | "SECTION" => ("SCTN", Element, Section),
        "PANE" | "PANEL" => ("PANE", Element, Is(K::Plate)),
        "GWALL" => ("GWALL", Element, Is(K::Wall)),
        "STWALL" => ("STWALL", Element, Is(K::Wall)),
        "WALL" => ("WALL", Element, Is(K::Wall)),
        "FLOOR" => ("FLOOR", Element, Is(K::Floor)),
        "SCREED" => ("SCREED", Element, Is(K::Floor)),
        "GSLAB" => ("GSLAB", Element, Is(K::Floor)),
        "HANDRA" | "HANDRAIL" => ("HANDRA", Element, Is(K::Stair)),
        "RLADDR" => ("RLADDR", Element, Is(K::Stair)),
        "LADDER" => ("LADDER", Element, Is(K::Stair)),
        "STRFLT" => ("STRFLT", Element, Is(K::Stair)),
        "STAIR" => ("STAIR", Element, Is(K::Stair)),
        "AIDGRO" | "AIDGROUP" => ("AIDGRO", Element, Is(K::Helper)),
        // shapes things are made of
        "BOX" => ("BOX", Piece, Words),
        "CYLI" | "CYLINDER" => ("CYLI", Piece, Words),
        "CONE" => ("CONE", Piece, Words),
        "DISH" => ("DISH", Piece, Words),
        "SNOU" | "SNOUT" => ("SNOU", Piece, Words),
        "PYRA" | "PYRAMID" => ("PYRA", Piece, Words),
        "CTOR" | "CTORUS" => ("CTOR", Piece, Words),
        "RTOR" | "RTORUS" => ("RTOR", Piece, Words),
        "EXTR" | "EXTRUSION" => ("EXTR", Piece, Words),
        "REVO" | "REVOLUTION" => ("REVO", Piece, Words),
        "POHE" | "POLYHE" | "POLYHEDRON" => ("POHE", Piece, Words),
        "SLCY" | "SLCYLINDER" => ("SLCY", Piece, Words),
        "SPHE" | "SPHERE" => ("SPHE", Piece, Words),
        "NBOX" => ("NBOX", Piece, Words),
        "NCYL" | "NCYLINDER" => ("NCYL", Piece, Words),
        "NCON" | "NCONE" => ("NCON", Piece, Words),
        "NDIS" | "NDISH" => ("NDIS", Piece, Words),
        "NSNO" | "NSNOUT" => ("NSNO", Piece, Words),
        "NPYR" | "NPYRAMID" => ("NPYR", Piece, Words),
        "NCTO" | "NCTORUS" => ("NCTO", Piece, Words),
        "NRTO" | "NRTORUS" => ("NRTO", Piece, Words),
        "NXTR" | "NXTRUSION" => ("NXTR", Piece, Words),
        "NREV" | "NREVOLUTION" => ("NREV", Piece, Words),
        "NPOL" | "NPOLYHEDRON" => ("NPOL", Piece, Words),
        "NSLC" | "NSLCYLINDER" => ("NSLC", Piece, Words),
        "GENPRI" => ("GENPRI", Piece, Words),
        "DRAW" | "DRAWING" => ("DRAW", Piece, Words),
        "POGO" | "POLYGON" => ("POGO", Piece, Words),
        "LOOP" => ("LOOP", Piece, Words),
        "VERT" | "VERTEX" => ("VERT", Piece, Words),
        "TMPL" | "TMPLATE" => ("TMPL", Piece, Words),
        "FITT" | "FITTING" => ("FITT", Piece, Words),
        "PFIT" | "PFITTING" => ("PFIT", Piece, Words),
        "FIXI" | "FIXING" => ("FIXI", Piece, Words),
        "JLDA" | "JLDATUM" => ("JLDA", Piece, Words),
        "PLDA" | "PLDATUM" => ("PLDA", Piece, Words),
        "PJOI" | "PJOINT" => ("PJOI", Piece, Words),
        "SJOI" | "SJOINT" => ("SJOI", Piece, Words),
        "PNOD" | "PNODE" => ("PNOD", Piece, Words),
        "SNOD" | "SNODE" => ("SNOD", Piece, Words),
        _ => return None,
    })
}

/// A type of the user's own (":ELIGHT"): what its name suggests.
fn own_type(w: &str) -> bool {
    w.len() > 1 && w.starts_with(':') && w[1..].bytes().all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_' || b == b'-')
}

/// What an IFC class is.
fn ifc(c: &str) -> Option<(Role, Kind)> {
    use Kind as K;
    let c = c.strip_suffix("StandardCase").or_else(|| c.strip_suffix("ElementedCase")).unwrap_or(c);
    if !c.starts_with("Ifc") || c.ends_with("Type") {
        return None;
    }
    let k = match c {
        "IfcProject" | "IfcSite" | "IfcBuilding" | "IfcBuildingStorey" | "IfcElementAssembly" | "IfcGroup" | "IfcZone" | "IfcSystem" | "IfcDistributionSystem" | "IfcBuildingSystem" | "IfcSpatialZone" | "IfcFacility" | "IfcFacilityPart" | "IfcBridge" | "IfcBridgePart" | "IfcRoad" | "IfcRoadPart" | "IfcRailway" | "IfcRailwayPart" | "IfcMarineFacility" => {
            return Some((Role::Holds, K::Other))
        }
        "IfcBeam" | "IfcMember" => K::Beam,
        "IfcColumn" => K::Column,
        "IfcPlate" => K::Plate,
        "IfcMechanicalFastener" | "IfcFastener" => K::Bolt,
        "IfcSlab" => K::Floor,
        "IfcWall" => K::Wall,
        "IfcCurtainWall" => K::Curtain,
        "IfcDoor" => K::Door,
        "IfcWindow" => K::Window,
        "IfcRoof" => K::Roof,
        "IfcCovering" => K::Ceiling,
        "IfcStair" | "IfcStairFlight" | "IfcRamp" | "IfcRampFlight" | "IfcRailing" => K::Stair,
        "IfcFooting" | "IfcPile" => K::Foundation,
        "IfcReinforcingBar" | "IfcReinforcingMesh" | "IfcTendon" => K::Rebar,
        "IfcFurnishingElement" | "IfcFurniture" | "IfcSystemFurnitureElement" => K::Furniture,
        "IfcSpace" => K::Room,
        "IfcOpeningElement" | "IfcVirtualElement" | "IfcAnnotation" | "IfcGrid" | "IfcGridAxis" => K::Helper,
        "IfcPipeSegment" => K::Pipe,
        "IfcPipeFitting" => K::PipeFitting,
        "IfcValve" | "IfcFlowMeter" | "IfcFlowInstrument" => K::PipeAccessory,
        "IfcDuctSegment" => K::Duct,
        "IfcDuctFitting" => K::DuctFitting,
        "IfcDamper" | "IfcDuctSilencer" => K::DuctAccessory,
        "IfcAirTerminal" | "IfcFlowTerminal" => K::Terminal,
        "IfcCableCarrierSegment" => K::Tray,
        "IfcCableCarrierFitting" => K::TrayFitting,
        "IfcCableSegment" | "IfcCableFitting" => K::Conduit,
        "IfcLightFixture" | "IfcLamp" => K::Light,
        "IfcElectricDistributionBoard" | "IfcSwitchingDevice" | "IfcTransformer" | "IfcElectricGenerator" | "IfcElectricMotor" => K::Panel,
        "IfcOutlet" | "IfcJunctionBox" | "IfcAlarm" | "IfcSensor" | "IfcCommunicationsAppliance" | "IfcElectricAppliance" => K::Device,
        "IfcFireSuppressionTerminal" => K::Sprinkler,
        "IfcSanitaryTerminal" | "IfcWasteTerminal" => K::Plumbing,
        "IfcPump" | "IfcFan" | "IfcBoiler" | "IfcChiller" | "IfcTank" | "IfcUnitaryEquipment" | "IfcCoil" | "IfcHeatExchanger" | "IfcCompressor" | "IfcCoolingTower" | "IfcAirToAirHeatRecovery" | "IfcHumidifier" | "IfcEvaporator" | "IfcCondenser" | "IfcEnergyConversionDevice" | "IfcFlowMovingDevice" | "IfcFlowStorageDevice" | "IfcFlowTreatmentDevice" | "IfcInterceptor" | "IfcFilter" => K::Equip,
        "IfcGeographicElement" | "IfcCivilElement" => K::Site,
        _ => K::Other,
    };
    Some((Role::Element, k))
}

/// "CYLINDER 2 of SUBEQUIPMENT 14 of EQUIPMENT /P-101" → ("CYLINDER", "SUBEQUIPMENT"): what a
/// thing without a name of its own is, and what the thing it is in is.
fn e3d_name(s: &str) -> Option<(&str, &str)> {
    let at = s.find(" of ")?;
    let head = s[..at].trim_end_matches(|c: char| c.is_ascii_digit());
    if head.len() == at || !head.ends_with(' ') {
        return None;
    }
    let own = head.trim_end();
    let owner = s[at + 4..].split(' ').next()?;
    let known = |w: &str| e3d(w).is_some() || own_type(w);
    (known(own) && known(owner)).then_some((own, owner))
}

/// Words of names that tell what something is, as bits.
const ELEC: u16 = 1;
const INST: u16 = 2;
const LIGHT: u16 = 4;
const CIVIL: u16 = 8;
const FDN: u16 = 16;
const STAIR: u16 = 32;
const GRAT: u16 = 64;
const BOLT: u16 = 128;
const HVAC: u16 = 256;
const CWAY: u16 = 512;
const EQUIP: u16 = 1024;
const TRAY: u16 = 2048;
const SPACE: u16 = 4096;

/// A space kept free rather than a thing: "LD05-VOLUME" (the room a ladder needs),
/// "/WALKWAY_ZONE2_ACCESS", "EQ01_MAINTENANCE". Whole words only ("ACCESSORIES" are things),
/// and "VOLUME" only at the end (a "VOLUME BOTTLE" is a thing too).
fn space(u: &str) -> bool {
    let w: Vec<&str> = u.split(|c: char| !c.is_ascii_alphanumeric()).filter(|w| !w.is_empty()).collect();
    // an access platform or ladder is steel to count, an access panel a thing to buy
    let thing = w.iter().any(|w| matches!(*w, "PLATFORM" | "LADDER" | "STAIR" | "STAIRS" | "DOOR" | "HATCH" | "CAGE" | "HANDRAIL" | "GRATING" | "PANEL" | "COVER"));
    w.last().is_some_and(|w| matches!(*w, "VOLUME" | "VOLUMES")) || !thing && w.iter().any(|w| matches!(*w, "ACCESS" | "MAINTENANCE" | "CLEARANCE" | "ESCAPE"))
}

/// See `space`: a name of a space kept free, in any case of letters.
pub fn is_space(name: &str) -> bool {
    space(&name.to_ascii_uppercase())
}

fn words(s: &str) -> u16 {
    let u = s.to_ascii_uppercase();
    let has = |w: &[&str]| w.iter().any(|w| u.contains(w));
    let mut b = 0;
    if space(&u) {
        b |= SPACE;
    }
    // types of the user's own for electrical things: ":EPANEL", ":EEQUI"
    if own_type(&u) && u.starts_with(":E") && has(&["PANEL", "EQUI", "BOX"]) {
        b |= ELEC | EQUIP;
    }
    for (bit, w) in [
        (TRAY, &["TRAY"][..]),
        (ELEC, &["ELEC"]),
        (INST, &["INST_", "_INST", "JB_", "_JB"]),
        (LIGHT, &["LIGHT", "LUMIN", "LAMP"]),
        (CIVIL, &["PAVING", "ROAD", "CURB", "DITCH", "TRENCH"]),
        (FDN, &["FDN", "FOUND", "PILE", "PEDESTAL"]),
        (STAIR, &["LADDER", "STAIR", "HANDRAIL", "RUNG", "CAGE"]),
        (GRAT, &["GRAT", "CHKPL", "CHECKER"]),
        (BOLT, &["BOLT", "_NUT", "WASHER"]),
        (EQUIP, &["EQUI"]),
    ] {
        if has(w) {
            b |= bit;
        }
    }
    b
}

/// What the nodes of a model are.
pub struct Types {
    /// For each node: its type, a text in the book, or NONE
    ty: Vec<u32>,
    /// What each type is: E3D (false) or IFC (true)
    what: FxMap<u32, (Role, Base, bool)>,
    /// For each node: something below it holds elements or is one
    below: Vec<bool>,
    /// Words of the names of the nodes around it, for those that hold elements
    around: Vec<u16>,
    /// The model has types at all
    pub any: bool,
}

impl Types {
    pub fn read(m: &mut NwModel) -> Types {
        let n = m.nodes.len();
        let mut ty = vec![NONE; n];
        let mut what: FxMap<u32, (Role, Base, bool)> = FxMap::default();
        // which properties say the type: "IfcClass", and "Type" in the tabs of AVEVA
        let mut key_is = vec![0u8; m.book.key_count()];
        for (k, x) in key_is.iter_mut().enumerate() {
            *x = match m.book.shown(k as u32) {
                "IfcClass" | "IFC Class" | "IfcType" => 1,
                "Type" | "TYPE" => 2,
                _ => 0,
            };
        }
        let mut plant_tab: FxMap<u32, bool> = FxMap::default();
        for i in 0..n {
            for t in m.node_tabs(i as u32) {
                let Some(tab) = m.book.tabs.get(*t as usize) else { continue };
                for p in m.book.tab_props(*t) {
                    let (Some(k), PV::Str(s)) = (key_is.get(p.key as usize), p.v) else { continue };
                    let ok = match k {
                        1 => ifc(m.book.s(s)).map(|(r, k)| (r, Base::Is(k), true)),
                        2 => {
                            let plant = *plant_tab.entry(tab.internal).or_insert_with(|| {
                                let l = format!("{} {}", m.book.s(tab.internal), m.book.s(tab.name)).to_lowercase();
                                ["aveva", "pdms", "e3d", "rvm", "plant"].iter().any(|w| l.contains(w))
                            });
                            if plant { e3d(m.book.s(s)).map(|(_, r, b)| (r, b, false)) } else { None }
                        }
                        _ => None,
                    };
                    if let Some(x) = ok {
                        ty[i] = s;
                        what.entry(s).or_insert(x);
                    }
                }
            }
        }
        // things without a type: what their names say
        let mut news: Vec<(usize, String, String)> = vec![];
        for i in 1..n {
            if ty[i] != NONE {
                continue;
            }
            if let Some((own, owner)) = e3d_name(m.book.s(m.nodes[i].name)) {
                news.push((i, own.to_string(), owner.to_string()));
            }
        }
        let mut named: FxMap<String, u32> = FxMap::default();
        let mut put = |w: &str, m: &mut NwModel, what: &mut FxMap<u32, (Role, Base, bool)>| -> u32 {
            let (code, x) = match e3d(w) {
                Some((c, r, b)) => (c, (r, b, false)),
                None => (w, (Role::Element, Base::Words, false)),
            };
            let id = *named.entry(code.to_string()).or_insert_with(|| m.book.put(code));
            what.entry(id).or_insert(x);
            id
        };
        for (i, own, owner) in news {
            ty[i] = put(&own, m, &mut what);
            let up = m.nodes[i].parent;
            if up != NONE && up != 0 && ty[up as usize] == NONE {
                ty[up as usize] = put(&owner, m, &mut what);
            }
        }
        let any = ty.iter().any(|t| *t != NONE);
        let mut below = vec![false; n];
        if any {
            for i in (1..n).rev() {
                let up = m.nodes[i].parent;
                let r = what.get(&ty[i]).map(|x| x.0);
                if up != NONE && (below[i] || matches!(r, Some(Role::Holds | Role::Element))) {
                    below[up as usize] = true;
                }
            }
        }
        let mut t = Types { ty, what, below, around: vec![], any };
        if any {
            // the words of the places things are in: "/ELEC_AREA1", "/CIVIL_PAVING"
            let mut around = vec![0u16; n];
            for i in 1..n {
                let up = m.nodes[i].parent;
                let mut b = if up == NONE { 0 } else { around[up as usize] };
                if t.role(i as u32) == Role::Holds {
                    b |= words(m.book.s(m.nodes[i].name));
                    match t.ty.get(i).map(|x| m.book.s(*x)) {
                        Some("HVAC") => b |= HVAC,
                        Some("CWAY" | "CWBRAN") => b |= CWAY,
                        _ => {}
                    }
                }
                around[i] = b;
            }
            t.around = around;
        }
        t
    }

    pub fn role(&self, node: u32) -> Role {
        let i = node as usize;
        match self.what.get(&self.ty.get(i).copied().unwrap_or(NONE)) {
            Some(x) => x.0,
            None if self.below.get(i).copied().unwrap_or(false) => Role::Holds,
            None => Role::Plain,
        }
    }

    /// The type of a node as written in the file ("TUBI", "IfcBeam"), or NONE.
    pub fn of(&self, node: u32) -> u32 {
        self.ty.get(node as usize).copied().unwrap_or(NONE)
    }

    /// What an element that starts at this node is, when its type is known: the kind, whether
    /// its shape decides between beam and column, and whether it comes from IFC.
    pub fn element(&self, m: &NwModel, node: u32) -> Option<(Kind, bool, bool)> {
        let &(role, base, from_ifc) = self.what.get(&self.of(node))?;
        if role == Role::Holds {
            return None;
        }
        let at = self.around.get(node as usize).copied().unwrap_or(0);
        let code = m.book.s(self.of(node));
        // "FIXING 1 of PLDATUM 2 of ... /EQUIP_A": the names of the things around are no words
        // of its own; those are in `at` already
        let name = m.name(node);
        let name = e3d_name(name).map_or(name, |x| x.0);
        let own = if matches!(base, Base::Section | Base::Equip | Base::Words) { words(name) | words(code) } else { 0 };
        let all = at | own;
        let by_words = |or: Kind| {
            if all & BOLT != 0 {
                Kind::Bolt
            } else if all & GRAT != 0 {
                Kind::Plate
            } else if all & STAIR != 0 {
                Kind::Stair
            } else if all & FDN != 0 {
                Kind::Foundation
            } else if all & CIVIL != 0 {
                Kind::Site
            } else if all & LIGHT != 0 {
                Kind::Light
            } else {
                or
            }
        };
        // the steel of a lighting pole or by a road is steel all the same
        let steel = |or: Kind| {
            if all & BOLT != 0 {
                Kind::Bolt
            } else if all & GRAT != 0 {
                Kind::Plate
            } else if all & STAIR != 0 {
                Kind::Stair
            } else if all & FDN != 0 {
                Kind::Foundation
            } else {
                or
            }
        };
        // a space kept free (the room a ladder needs, a walkway, a place for maintenance) is
        // drawn as a box: nothing to count, and in the way of seeing. Equipment in a zone of
        // such spaces is one too; steel in it may be a real platform.
        if matches!(base, Base::Equip | Base::Words) && (own & SPACE != 0 || base == Base::Equip && at & SPACE != 0) {
            return Some((Kind::Helper, false, false));
        }
        let equip = || {
            if all & LIGHT != 0 {
                Kind::Light
            } else if all & ELEC != 0 {
                Kind::Panel
            } else if all & INST != 0 {
                Kind::Device
            } else {
                Kind::Equip
            }
        };
        Some(match base {
            Base::Is(k) => (k, false, from_ifc),
            Base::Pipe(k) if at & HVAC != 0 => (
                match k {
                    Kind::Pipe => Kind::Duct,
                    Kind::PipeAccessory => Kind::DuctAccessory,
                    _ => Kind::DuctFitting,
                },
                false,
                false,
            ),
            // cable trays are often drawn with pipe components: "/INST_TRAY_600-1/B1"
            Base::Pipe(k) if at & (CWAY | TRAY) != 0 => (if k == Kind::Pipe { Kind::Tray } else { Kind::TrayFitting }, false, false),
            Base::Pipe(k) => (k, false, false),
            Base::Section => {
                let k = steel(Kind::Beam);
                (k, k == Kind::Beam, false)
            }
            Base::Equip => (equip(), false, false),
            Base::Words if own & EQUIP != 0 => (equip(), false, false),
            // a substructure is a part of a steel structure (a ladder, a platform, a support),
            // unless its own type is a light (":ELIGHT")
            Base::Words if code == "SUBS" && own & LIGHT != 0 => (Kind::Light, false, false),
            Base::Words if code == "SUBS" => (steel(Kind::Beam), false, false),
            Base::Words => (by_words(Kind::Other), false, false),
        })
    }
}

/// What the properties of the element at a node say, in the words of plant and steel BOMs.
#[derive(Default)]
pub struct Said {
    pub family: Option<Txt>,
    pub typ: Option<Txt>,
    pub size: Option<Txt>,
    pub mark: Option<Txt>,
    /// As written; the unit is not said (mm in models from Tekla)
    pub len: f64,
    /// kg
    pub kg: f64,
}

/// Properties that matter for plant and IFC elements, by the name they are shown with.
#[derive(Clone, Copy, PartialEq)]
pub enum Key {
    No,
    Desc,
    Spref,
    Group,
    Spec,
    Arrive,
    Leave,
    Bore,
    Profile,
    ObjectType,
    BoltName,
    BoltSize,
    BoltLength,
    Length,
    NetWeight,
    Weight,
    Mark,
    Tag,
}

pub fn keys(m: &NwModel) -> Vec<Key> {
    (0..m.book.key_count() as u32)
        .map(|k| match m.book.shown(k) {
            "Description" => Key::Desc,
            "Spref" | "SPREF" => Key::Spref,
            ":MR_GROUP OF SPREF" | "MR_GROUP" => Key::Group,
            "Pipe Spec" | "PSPEC" => Key::Spec,
            "Arrive Bore" | "ABORE" | "P1 BORE" => Key::Arrive,
            "Leave Bore" | "LBORE" | "P2 BORE" => Key::Leave,
            "Bore" | "BORE" | "NominalDiameter" => Key::Bore,
            "Profile" | "PROFILE" => Key::Profile,
            "ObjectType" => Key::ObjectType,
            "Bolt Name" => Key::BoltName,
            "Bolt size" => Key::BoltSize,
            "Bolt length" => Key::BoltLength,
            "Length" | "NominalLength" => Key::Length,
            "NetWeight" => Key::NetWeight,
            "Weight" | "GrossWeight" => Key::Weight,
            "Part_Mark" | "Assembly/Cast unit Mark" => Key::Mark,
            "Tag" => Key::Tag,
            _ => Key::No,
        })
        .collect()
}

/// A number and what follows it: "227.4 kg" → (227.4, "kg"), "+12.518" → (12.518, "").
pub fn amount(s: &str) -> Option<(f64, &str)> {
    let s = s.trim();
    let end = s.find(|c: char| !(c.is_ascii_digit() || matches!(c, '.' | '-' | '+' | 'e' | 'E'))).unwrap_or(s.len());
    // "e" may begin the unit after all
    let mut end = end;
    while end > 0 && !s[..end].ends_with(|c: char| c.is_ascii_digit() || c == '.') {
        end -= 1;
    }
    let v: f64 = s[..end].parse().ok()?;
    v.is_finite().then_some((v, s[end..].trim()))
}

/// Millimetres of a length written with its unit ("100mm", "4in", "0.1m").
fn mm(s: &str) -> Option<f64> {
    let (v, u) = amount(s)?;
    Some(match u.to_ascii_lowercase().as_str() {
        "" | "mm" => v,
        "cm" => v * 10.0,
        "m" => v * 1000.0,
        "in" | "\"" | "inch" => v * 25.4,
        "ft" | "'" => v * 304.8,
        _ => return None,
    })
}

/// "100mm" → "Ø100", "4in" → "4\"".
fn bore(s: &str) -> Option<String> {
    let trimmed = s.trim();
    let rest = if trimmed.len() >= 2 && trimmed[..2].eq_ignore_ascii_case("dn") {
        trimmed[2..].trim_start()
    } else if trimmed.len() >= 3 && trimmed[..3].eq_ignore_ascii_case("nps") {
        trimmed[3..].trim_start()
    } else {
        trimmed
    };
    let (v, u) = amount(rest)?;
    if v <= 0.0 {
        return None;
    }
    let n = |v: f64| if (v - v.round()).abs() < 0.01 { format!("{:.0}", v) } else { format!("{v}") };
    match u.to_ascii_lowercase().as_str() {
        "in" | "\"" | "inch" => Some(format!("{}\"", n(v))),
        "" if trimmed.len() >= 2 && trimmed[..2].eq_ignore_ascii_case("dn") => Some(format!("Ø{}", n(v))),
        "" if trimmed.len() >= 3 && trimmed[..3].eq_ignore_ascii_case("nps") => Some(format!("Ø{}", n(v))),
        _ => mm(rest).map(|v| format!("Ø{}", n(v))),
    }
}

/// kg of a weight written with its unit ("227.4 kg", "1.2 t").
fn kg(s: &str) -> Option<f64> {
    let (v, u) = amount(s)?;
    Some(match u.to_ascii_lowercase().as_str() {
        "" | "kg" => v,
        "t" | "ton" | "tonne" => v * 1000.0,
        "lb" | "lbs" => v * 0.453_592_37,
        "g" => v / 1000.0,
        _ => return None,
    })
}

/// A text that says something: not "unset", "-" or "Undefined".
fn says(s: &str) -> bool {
    let s = s.trim();
    !s.is_empty() && !matches!(s, "-" | "unset" | "Unset" | "UNSET" | "Undefined" | "NOTDEFINED" | "=0/0" | "*")
}

/// The end of a reference: "/JIS-SPEC/100x50C" → "100x50C", "/CS150" → "CS150".
fn tail(s: &str) -> &str {
    s.trim().rsplit('/').next().unwrap_or(s).trim()
}

/// What the properties of an element say.
pub fn said(m: &NwModel, keys: &[Key], node: u32, kind: Kind, from_ifc: bool) -> Said {
    let mut out = Said::default();
    let (mut arrive, mut leave, mut bore_at, mut profile, mut otype, mut desc, mut group, mut spec, mut spref) = (None, None, None, None, None, None, None, None, None);
    let (mut bolt_name, mut bolt_size, mut bolt_len, mut net, mut weight, mut mark, mut len) = (None, None, None, None, None, None, None);
    let text = |s: u32| -> Option<u32> { says(m.book.s(s)).then_some(s) };
    for t in m.node_tabs(node) {
        for p in m.book.tab_props(*t) {
            let k = keys.get(p.key as usize).copied().unwrap_or(Key::No);
            if k == Key::No {
                continue;
            }
            match p.v {
                PV::Str(s) => {
                    let Some(s) = text(s) else { continue };
                    let slot = match k {
                        Key::Desc => &mut desc,
                        Key::Spref => &mut spref,
                        Key::Group => &mut group,
                        Key::Spec => &mut spec,
                        Key::Arrive => &mut arrive,
                        Key::Leave => &mut leave,
                        Key::Bore => &mut bore_at,
                        Key::Profile => &mut profile,
                        Key::ObjectType => &mut otype,
                        Key::BoltName => &mut bolt_name,
                        Key::BoltSize => &mut bolt_size,
                        Key::BoltLength => &mut bolt_len,
                        Key::Length => &mut len,
                        Key::NetWeight => &mut net,
                        Key::Weight => &mut weight,
                        Key::Mark | Key::Tag if !from_ifc => continue,
                        Key::Mark => &mut mark,
                        Key::Tag => continue,
                        Key::No => continue,
                    };
                    slot.get_or_insert(s);
                }
                PV::Len(v) | PV::Num(v) if k == Key::Length && out.len == 0.0 && v > 0.0 => out.len = v * m.unit_mm.unwrap_or(1.0),
                _ => {}
            }
        }
    }
    let s = |i: Option<u32>| i.map(|i| m.book.s(i));
    if from_ifc {
        let name = m.name(node);
        out.typ = if says(name) { Some(Txt::Old(m.nodes[node as usize].name)) } else { otype.map(Txt::Old) };
        out.size = if kind == Kind::Bolt {
            bolt_name.map(Txt::Old).or_else(|| match (s(bolt_size).and_then(amount), s(bolt_len).and_then(amount)) {
                (Some((d, _)), Some((l, _))) => Some(Txt::New(format!("M{d:.0}×{l:.0}"))),
                (Some((d, _)), None) => Some(Txt::New(format!("M{d:.0}"))),
                _ => None,
            })
        } else {
            profile.or(otype).or(desc).map(Txt::Old)
        };
        out.mark = mark.map(Txt::Old);
        if out.len == 0.0 && kind != Kind::Bolt {
            out.len = s(len).and_then(amount).map_or(0.0, |x| x.0);
        }
        out.kg = s(net).or(s(weight)).and_then(kg).unwrap_or(0.0);
    } else {
        let piping = kind.is_service() && !matches!(kind, Kind::Equip | Kind::Panel | Kind::Device | Kind::Light);
        if piping {
            out.family = s(spec).map(|x| Txt::New(tail(x).to_string()));
            out.typ = group.map(Txt::Old);
            // a tray is as wide as the bore of the pipe it is drawn with
            let tray = matches!(kind, Kind::Tray | Kind::TrayFitting);
            let b = |x: &str| bore(x).map(|v| if tray { v.trim_start_matches('Ø').to_string() } else { v });
            let a = s(arrive).or(s(bore_at)).and_then(b);
            let l = s(leave).and_then(b);
            out.size = match (a, l) {
                (Some(a), Some(l)) if a != l => Some(Txt::New(format!("{a}-{l}"))),
                (Some(a), _) => Some(Txt::New(a)),
                (None, l) => l.map(Txt::New),
            };
        } else if matches!(kind, Kind::Equip | Kind::Panel | Kind::Device | Kind::Light) {
            let tag = m.name(node).trim_start_matches('/');
            out.typ = desc.map(Txt::Old).or_else(|| says(tag).then(|| Txt::New(tag.to_string())));
            out.mark = says(tag).then(|| Txt::New(tag.to_string()));
        } else if let Some(r) = s(spref) {
            // a steel section: its profile
            let p = tail(r);
            if says(p) {
                out.size = Some(Txt::New(p.replace(['x', 'X'], "×")));
            }
        }
    }
    out
}

/// Fit a length written without its unit to the size of the element (the diagonal of its box,
/// mm): the unit that makes it as long as the element is, or nothing.
pub fn fit_length(v: f64, diagonal_mm: f64) -> f64 {
    if v <= 0.0 || diagonal_mm <= 0.0 {
        return 0.0;
    }
    [1.0, 1000.0, 25.4, 304.8, 10.0]
        .into_iter()
        .map(|u| v * u)
        .filter(|l| (0.5..=1.25).contains(&(l / diagonal_mm)))
        .min_by(|a, b| (a / diagonal_mm).ln().abs().total_cmp(&(b / diagonal_mm).ln().abs()))
        .unwrap_or(0.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_of_e3d_say_what_things_are() {
        assert_eq!(e3d_name("CYLINDER 2 of SUBEQUIPMENT 14 of EQUIPMENT /P-101"), Some(("CYLINDER", "SUBEQUIPMENT")));
        assert_eq!(e3d_name("TUBE 1 of BRANCH /P-101/B1"), Some(("TUBE", "BRANCH")));
        assert_eq!(e3d_name(":ELIGHT 1 of :EEQUI /#12A_L101-01"), Some((":ELIGHT", ":EEQUI")));
        // names of other programs that happen to look a little like it
        assert_eq!(e3d_name("Copy 2 of Door"), None);
        assert_eq!(e3d_name("Level 1 of 3"), None);
        assert_eq!(e3d_name("/P-101"), None);
        assert_eq!(e3d_name("TUBE of BRANCH /X"), None);
    }

    #[test]
    fn spaces_kept_free_are_no_things() {
        for s in ["/STRUC_ZONE1:LD05-VOLUME", "/1A-100_STR_EL32800-VOLUME", "/WALKWAY_ZONE2_ACCESS", "/EQ_ZONE3_ACCESS/EQ01", "/AREA4/EQ01_MAINTENANCE", "/AREA5/ACCESS"] {
            assert!(space(s), "{s}");
            assert!(words(s) & SPACE != 0, "{s}");
        }
        for s in ["/V-2101_VOLUME_BOTTLE", "/PIPING_ACCESSORIES", "/P-101", "SUBSTRUCTURE", ":ELIGHT", "/STRUC_ACCESS-PLATFORM-VOLUMETRIC", "Access Panel 600x600"] {
            assert!(!space(s), "{s}");
        }
        assert!(words(":ELIGHT") & LIGHT != 0);
    }

    #[test]
    fn amounts_are_read_with_their_units() {
        assert_eq!(amount("227.4 kg"), Some((227.4, "kg")));
        assert_eq!(amount("+12.518"), Some((12.518, "")));
        assert_eq!(amount("5546.000000"), Some((5546.0, "")));
        assert_eq!(amount("100mm"), Some((100.0, "mm")));
        assert_eq!(amount("unset"), None);
        assert_eq!(bore("100mm").as_deref(), Some("Ø100"));
        assert_eq!(bore("4in").as_deref(), Some("4\""));
        assert_eq!(bore("0mm"), None);
        assert_eq!(kg("1.2 t"), Some(1200.0));
        assert_eq!(fit_length(5546.0, 5600.0), 5546.0);
        assert_eq!(fit_length(5.546, 5600.0), 5546.0);
        assert_eq!(fit_length(5546.0, 120.0), 0.0);
    }

    #[test]
    fn ifc_classes_are_known() {
        assert_eq!(ifc("IfcBeam"), Some((Role::Element, Kind::Beam)));
        assert_eq!(ifc("IfcWallStandardCase"), Some((Role::Element, Kind::Wall)));
        assert_eq!(ifc("IfcElementAssembly").map(|x| x.0), Some(Role::Holds));
        assert_eq!(ifc("IfcBeamType"), None);
        assert_eq!(ifc("Beam"), None);
    }

    #[test]
    fn phase4_plant_bore_weight_and_ifc_mep_mapping() {
        // DN / NPS / mm / inch bore normalization
        assert_eq!(bore("DN150").as_deref(), Some("Ø150"));
        assert_eq!(bore("NPS 6").as_deref(), Some("Ø6"));
        assert_eq!(bore("250 mm").as_deref(), Some("Ø250"));
        assert_eq!(bore("2\"").as_deref(), Some("2\""));
        assert_eq!(bore("0 in"), None);

        // Weight unit normalization (kg / t / g / lb)
        assert!((kg("250 kg").unwrap() - 250.0).abs() < 1e-6);
        assert!((kg("0.5 t").unwrap() - 500.0).abs() < 1e-6);
        assert!((kg("1500 g").unwrap() - 1.5).abs() < 1e-6);

        // Additional IFC piping/ducting/equipment classes
        assert_eq!(ifc("IfcPipeSegment"), Some((Role::Element, Kind::Pipe)));
        assert_eq!(ifc("IfcDuctSegment"), Some((Role::Element, Kind::Duct)));
        assert_eq!(ifc("IfcColumn"), Some((Role::Element, Kind::Column)));
    }
}
