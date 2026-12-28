//! Fabrication spooling, standard-length splitting, fitting topology extraction,
//! NFPC fire damper & sprinkler coverage verification, and KDS 41 17 00 seismic bracing.
//! Pure Rust: 100% compatible with both desktop and `wasm32` (no `std::fs`).

use crate::model::{p2, seg_intersect, Kind, Project, P2};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Standard rectangular duct fabrication length (mm).
pub const DUCT_STD_LEN_MM: f32 = 1500.0;
/// Standard pipe fabrication length (mm).
pub const PIPE_STD_LEN_MM: f32 = 6000.0;
/// NFPC sprinkler protection radius / grid check (mm).
pub const SPRINKLER_RADIUS_MM: f32 = 2100.0;
/// NFPC sprinkler max coverage distance for existing head check (mm).
pub const SPRINKLER_CHECK_DIST_MM: f32 = 2300.0;
/// KDS 41 17 00 transverse seismic brace max spacing (mm).
pub const SEISMIC_TRANSVERSE_SPACING_MM: f32 = 12000.0;
/// KDS 41 17 00 longitudinal seismic brace max spacing (mm).
pub const SEISMIC_LONGITUDINAL_SPACING_MM: f32 = 24000.0;

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct SpoolPiece {
    pub tag: String,
    pub system: String,
    pub kind: String,
    pub spec: String,
    pub level: usize,
    pub length_mm: f32,
    pub qty: f32,
    pub unit: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct FabSpoolReport {
    pub pieces: Vec<SpoolPiece>,
    pub duct_spools: usize,
    pub pipe_spools: usize,
    pub fittings_count: usize,
    pub fire_dampers_fd: usize,
    pub sprinkler_heads_needed: usize,
    pub sprinkler_coverage_ok: bool,
    pub uncovered_zones: usize,
    pub seismic_braces_transverse: usize,
    pub seismic_braces_longitudinal: usize,
}

#[derive(Clone)]
struct SegInfo {
    level: usize,
    cat: &'static str,
    system: String,
    spec: String,
    size_key: i32,
    a: P2,
    b: P2,
    len_mm: f32,
}

fn snap_key(level: usize, cat: &'static str, p: P2) -> (usize, &'static str, i32, i32) {
    let grid = 50.0f32;
    (level, cat, (p.x / grid).round() as i32, (p.y / grid).round() as i32)
}

/// Analyze a project for fabrication spools, fittings, NFPC fire dampers & sprinklers,
/// and KDS 41 17 00 seismic braces.
pub fn analyze_fab_spools(proj: &Project) -> FabSpoolReport {
    let mut report = FabSpoolReport::default();

    let mut walls: Vec<(usize, P2, P2)> = Vec::new();
    let mut ducts: Vec<(usize, P2, P2, String, String)> = Vec::new();
    let mut segs: Vec<SegInfo> = Vec::new();
    let mut rooms: Vec<(usize, P2, P2)> = Vec::new();
    let mut sprinklers: Vec<(usize, P2)> = Vec::new();

    let mut d_idx = 0usize;
    let mut p_idx = 0usize;

    for e in &proj.elements {
        match &e.kind {
            Kind::Wall { a, b, .. } => {
                walls.push((e.level, *a, *b));
            }
            Kind::Room { a, b, .. } => {
                let min_p = p2(a.x.min(b.x), a.y.min(b.y));
                let max_p = p2(a.x.max(b.x), a.y.max(b.y));
                rooms.push((e.level, min_p, max_p));
            }
            Kind::Sprinkler { p, .. } => {
                sprinklers.push((e.level, *p));
            }
            Kind::Duct { a, b, w, h, sys, .. } => {
                let len_mm = a.dist(*b);
                if len_mm <= 1.0 {
                    continue;
                }
                let sys_name = sys.name().to_string();
                let spec = format!("{:.0}x{:.0}", w, h);
                let size_key = ((*w).round() as i32) * 10000 + ((*h).round() as i32);

                // Split straight duct into 1,500 mm standard spools
                let mut rem = len_mm;
                while rem > 0.5 {
                    let seg_len = rem.min(DUCT_STD_LEN_MM);
                    d_idx += 1;
                    report.duct_spools += 1;
                    report.pieces.push(SpoolPiece {
                        tag: format!("D-{:03}", d_idx),
                        system: sys_name.clone(),
                        kind: "덕트 직관".into(),
                        spec: spec.clone(),
                        level: e.level,
                        length_mm: seg_len,
                        qty: 1.0,
                        unit: "EA".into(),
                    });
                    rem -= seg_len;
                }

                // KDS 41 17 00 seismic braces for duct
                if len_mm >= 100.0 {
                    report.seismic_braces_transverse +=
                        (len_mm / SEISMIC_TRANSVERSE_SPACING_MM).ceil() as usize;
                    report.seismic_braces_longitudinal +=
                        (len_mm / SEISMIC_LONGITUDINAL_SPACING_MM).ceil() as usize;
                }

                ducts.push((e.level, *a, *b, sys_name.clone(), spec.clone()));
                segs.push(SegInfo {
                    level: e.level,
                    cat: "DUCT",
                    system: sys_name,
                    spec,
                    size_key,
                    a: *a,
                    b: *b,
                    len_mm,
                });
            }
            Kind::Pipe { a, b, dia, sys, .. } => {
                let len_mm = a.dist(*b);
                if len_mm <= 1.0 {
                    continue;
                }
                let sys_name = sys.name().to_string();
                let spec = format!("{}A", dia.round() as i32);
                let size_key = dia.round() as i32;

                // Split straight pipe into 6,000 mm standard spools
                let mut rem = len_mm;
                while rem > 0.5 {
                    let seg_len = rem.min(PIPE_STD_LEN_MM);
                    p_idx += 1;
                    report.pipe_spools += 1;
                    report.pieces.push(SpoolPiece {
                        tag: format!("P-{:03}", p_idx),
                        system: sys_name.clone(),
                        kind: "배관 직관".into(),
                        spec: spec.clone(),
                        level: e.level,
                        length_mm: seg_len,
                        qty: 1.0,
                        unit: "EA".into(),
                    });
                    rem -= seg_len;
                }

                // KDS 41 17 00 seismic braces for pipe
                if len_mm >= 100.0 {
                    report.seismic_braces_transverse +=
                        (len_mm / SEISMIC_TRANSVERSE_SPACING_MM).ceil() as usize;
                    report.seismic_braces_longitudinal +=
                        (len_mm / SEISMIC_LONGITUDINAL_SPACING_MM).ceil() as usize;
                }

                segs.push(SegInfo {
                    level: e.level,
                    cat: "PIPE",
                    system: sys_name,
                    spec,
                    size_key,
                    a: *a,
                    b: *b,
                    len_mm,
                });
            }
            Kind::Tray { a, b, w, h, .. } => {
                let len_mm = a.dist(*b);
                if len_mm <= 1.0 {
                    continue;
                }
                let spec = format!("{:.0}x{:.0}", w, h);
                let size_key = ((*w).round() as i32) * 10000 + ((*h).round() as i32);

                // KDS 41 17 00 seismic braces for tray
                if len_mm >= 100.0 {
                    report.seismic_braces_transverse +=
                        (len_mm / SEISMIC_TRANSVERSE_SPACING_MM).ceil() as usize;
                    report.seismic_braces_longitudinal +=
                        (len_mm / SEISMIC_LONGITUDINAL_SPACING_MM).ceil() as usize;
                }

                segs.push(SegInfo {
                    level: e.level,
                    cat: "TRAY",
                    system: "케이블 트레이".into(),
                    spec,
                    size_key,
                    a: *a,
                    b: *b,
                    len_mm,
                });
            }
            _ => {}
        }
    }

    // 1. Topology-based fitting extraction (Elbow 90, Tee, Reducer)
    // Node entry stores (segment index, outward unit direction from node)
    let mut nodes: BTreeMap<(usize, &'static str, i32, i32), Vec<(usize, P2)>> = BTreeMap::new();
    for (idx, seg) in segs.iter().enumerate() {
        let dir_ab = (seg.b - seg.a).norm();
        nodes
            .entry(snap_key(seg.level, seg.cat, seg.a))
            .or_default()
            .push((idx, dir_ab));
        nodes
            .entry(snap_key(seg.level, seg.cat, seg.b))
            .or_default()
            .push((idx, -dir_ab));
    }

    let mut fit_idx = 0usize;
    for ((level, _cat, _, _), conns) in nodes {
        if conns.len() == 2 {
            let (i0, d0) = conns[0];
            let (i1, d1) = conns[1];
            let s0 = &segs[i0];
            let s1 = &segs[i1];
            let dot = d0.dot(d1).clamp(-1.0, 1.0);
            if dot.abs() < 0.75 {
                fit_idx += 1;
                report.fittings_count += 1;
                report.pieces.push(SpoolPiece {
                    tag: format!("F-{:03}", fit_idx),
                    system: s0.system.clone(),
                    kind: "엘보 90도".into(),
                    spec: s0.spec.clone(),
                    level,
                    length_mm: 0.0,
                    qty: 1.0,
                    unit: "EA".into(),
                });
            } else if s0.size_key != s1.size_key {
                fit_idx += 1;
                report.fittings_count += 1;
                report.pieces.push(SpoolPiece {
                    tag: format!("F-{:03}", fit_idx),
                    system: s0.system.clone(),
                    kind: "레듀서".into(),
                    spec: format!("{}-{}", s0.spec, s1.spec),
                    level,
                    length_mm: 0.0,
                    qty: 1.0,
                    unit: "EA".into(),
                });
            }
        } else if conns.len() >= 3 {
            let s0 = &segs[conns[0].0];
            fit_idx += 1;
            report.fittings_count += 1;
            report.pieces.push(SpoolPiece {
                tag: format!("F-{:03}", fit_idx),
                system: s0.system.clone(),
                kind: "티(T)".into(),
                spec: s0.spec.clone(),
                level,
                length_mm: 0.0,
                qty: 1.0,
                unit: "EA".into(),
            });
        }
    }

    // 2. NFPC Fire Dampers (FD) from wall x duct 2D segment intersection
    let mut fd_idx = 0usize;
    for (w_lvl, wa, wb) in &walls {
        for (d_lvl, da, db, d_sys, d_spec) in &ducts {
            if w_lvl == d_lvl && seg_intersect(*wa, *wb, *da, *db).is_some() {
                fd_idx += 1;
                report.fire_dampers_fd += 1;
                report.pieces.push(SpoolPiece {
                    tag: format!("FD-{:03}", fd_idx),
                    system: d_sys.clone(),
                    kind: "방화댐퍼(FD)".into(),
                    spec: d_spec.clone(),
                    level: *d_lvl,
                    length_mm: 0.0,
                    qty: 1.0,
                    unit: "EA".into(),
                });
            }
        }
    }

    // 3. NFPC Sprinkler coverage verification
    let mut zones = rooms;
    if zones.is_empty() && !walls.is_empty() {
        let mut by_lvl: BTreeMap<usize, (f32, f32, f32, f32)> = BTreeMap::new();
        for (lvl, a, b) in &walls {
            let entry = by_lvl.entry(*lvl).or_insert((
                a.x.min(b.x),
                a.y.min(b.y),
                a.x.max(b.x),
                a.y.max(b.y),
            ));
            entry.0 = entry.0.min(a.x.min(b.x));
            entry.1 = entry.1.min(a.y.min(b.y));
            entry.2 = entry.2.max(a.x.max(b.x));
            entry.3 = entry.3.max(a.y.max(b.y));
        }
        for (lvl, (min_x, min_y, max_x, max_y)) in by_lvl {
            if max_x > min_x && max_y > min_y {
                zones.push((lvl, p2(min_x, min_y), p2(max_x, max_y)));
            }
        }
    }

    let mut needed = 0usize;
    let mut uncovered = 0usize;
    let grid_pitch = SPRINKLER_RADIUS_MM * 2.0; // max spacing between heads for r=2100mm
    for (lvl, min_p, max_p) in &zones {
        let w = (max_p.x - min_p.x).max(0.0);
        let h = (max_p.y - min_p.y).max(0.0);
        let nx = (w / grid_pitch).ceil().max(1.0) as usize;
        let ny = (h / grid_pitch).ceil().max(1.0) as usize;
        let dx = w / nx as f32;
        let dy = h / ny as f32;
        for ix in 0..nx {
            for iy in 0..ny {
                let cx = min_p.x + (ix as f32 + 0.5) * dx;
                let cy = min_p.y + (iy as f32 + 0.5) * dy;
                let pt = p2(cx, cy);
                needed += 1;
                let covered = sprinklers
                    .iter()
                    .any(|(slvl, sp)| slvl == lvl && sp.dist(pt) <= SPRINKLER_CHECK_DIST_MM);
                if !covered {
                    uncovered += 1;
                }
            }
        }
    }
    report.sprinkler_heads_needed = needed;
    report.uncovered_zones = uncovered;
    report.sprinkler_coverage_ok = uncovered == 0;

    // 4. Add seismic brace summary pieces if any
    if report.seismic_braces_transverse > 0 {
        report.pieces.push(SpoolPiece {
            tag: "SB-T-001".into(),
            system: "내진설계".into(),
            kind: "횡방향 내진 버팀대".into(),
            spec: "KDS 12m 간격".into(),
            level: 0,
            length_mm: SEISMIC_TRANSVERSE_SPACING_MM,
            qty: report.seismic_braces_transverse as f32,
            unit: "EA".into(),
        });
    }
    if report.seismic_braces_longitudinal > 0 {
        report.pieces.push(SpoolPiece {
            tag: "SB-L-001".into(),
            system: "내진설계".into(),
            kind: "종방향 내진 버팀대".into(),
            spec: "KDS 24m 간격".into(),
            level: 0,
            length_mm: SEISMIC_LONGITUDINAL_SPACING_MM,
            qty: report.seismic_braces_longitudinal as f32,
            unit: "EA".into(),
        });
    }

    report
}

/// Export fabrication spool & fitting schedule as UTF-8 CSV.
pub fn export_spool_schedule_csv(proj: &Project) -> String {
    let report = analyze_fab_spools(proj);
    let mut out = String::new();
    out.push_str("태그,계통,구분,규격,층,길이mm,수량,단위\n");
    for p in &report.pieces {
        out.push_str(&format!(
            "{},{},{},{},{},{:.0},{:.0},{}\n",
            p.tag, p.system, p.kind, p.spec, p.level, p.length_mm, p.qty, p.unit
        ));
    }
    out.push_str(&format!(
        "요약,전체,덕트스풀={},배관스풀={},피팅={},방화댐퍼FD={},스프링클러필요={},미충족구역={},내진횡={},내진종={}\n",
        report.duct_spools,
        report.pipe_spools,
        report.fittings_count,
        report.fire_dampers_fd,
        report.sprinkler_heads_needed,
        report.uncovered_zones,
        report.seismic_braces_transverse,
        report.seismic_braces_longitudinal
    ));
    out
}

/// 3D segment within a fabrication spool isometric view.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SpoolIsoSegment {
    pub start_mm: [f32; 3],
    pub end_mm: [f32; 3],
    pub length_mm: f32,
    pub size_label: String,
    pub tag: String,
}

/// Isometric fabrication view model for a single spool or connected run.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SpoolIsoView {
    pub spool_id: String,
    pub level: usize,
    pub level_name: String,
    pub system_label: String,
    pub total_length_mm: f32,
    pub segments: Vec<SpoolIsoSegment>,
    pub fittings_summary: Vec<String>,
    pub joint_type: String,
}

/// 30-degree isometric projection:
/// `x_2d = (x - y) * cos(30deg)`, `y_2d = (x + y) * sin(30deg) + z`.
pub fn project_iso_point(pt_mm: [f32; 3]) -> [f32; 2] {
    let cos30 = 0.866_025_4_f32;
    let sin30 = 0.5_f32;
    let x = pt_mm[0];
    let y = pt_mm[1];
    let z = pt_mm[2];
    [(x - y) * cos30, (x + y) * sin30 + z]
}

/// Build isometric spool fabrication views from project geometry and a `FabSpoolReport`.
pub fn build_spool_iso_views(proj: &Project, report: &FabSpoolReport) -> Vec<SpoolIsoView> {
    let mut views: Vec<SpoolIsoView> = Vec::new();
    let mut d_idx = 0usize;
    let mut p_idx = 0usize;

    let mut level_fittings: BTreeMap<usize, Vec<String>> = BTreeMap::new();
    for piece in &report.pieces {
        if piece.kind.contains("엘보")
            || piece.kind.contains("티")
            || piece.kind.contains("레듀서")
            || piece.kind.contains("플랜지")
            || piece.kind.contains("용접")
            || piece.kind.contains("방화댐퍼")
        {
            level_fittings
                .entry(piece.level)
                .or_default()
                .push(format!("{} {} {}", piece.tag, piece.kind, piece.spec));
        }
    }

    for e in &proj.elements {
        let level_elev = proj.levels.get(e.level).map(|l| l.elev).unwrap_or(0.0);
        let level_name = proj
            .levels
            .get(e.level)
            .map(|l| l.name.clone())
            .unwrap_or_else(|| format!("L{}", e.level + 1));

        match &e.kind {
            Kind::Duct { a, b, w, h, z, sys } => {
                let len_mm = a.dist(*b);
                if len_mm <= 1.0 {
                    continue;
                }
                let mut segments = Vec::new();
                let dir = (*b - *a).norm();
                let mut cur = 0.0_f32;
                let mut rem = len_mm;
                let first_id = format!("SPOOL-D-{:03}", d_idx + 1);
                while rem > 0.5 {
                    let seg_len = rem.min(DUCT_STD_LEN_MM);
                    d_idx += 1;
                    let p0 = *a + dir * cur;
                    let p1 = *a + dir * (cur + seg_len);
                    segments.push(SpoolIsoSegment {
                        start_mm: [p0.x, p0.y, level_elev + *z],
                        end_mm: [p1.x, p1.y, level_elev + *z],
                        length_mm: seg_len,
                        size_label: format!("{:.0}x{:.0}", w, h),
                        tag: format!("D-{:03}", d_idx),
                    });
                    cur += seg_len;
                    rem -= seg_len;
                }
                let fittings_summary = level_fittings
                    .get(&e.level)
                    .cloned()
                    .unwrap_or_default();
                views.push(SpoolIsoView {
                    spool_id: first_id,
                    level: e.level,
                    level_name,
                    system_label: format!("DUCT {}", sys.name()),
                    total_length_mm: len_mm,
                    segments,
                    fittings_summary,
                    joint_type: "Flange".to_string(),
                });
            }
            Kind::Pipe { a, b, dia, z, sys } => {
                let len_mm = a.dist(*b);
                if len_mm <= 1.0 {
                    continue;
                }
                let mut segments = Vec::new();
                let dir = (*b - *a).norm();
                let mut cur = 0.0_f32;
                let mut rem = len_mm;
                let first_id = format!("SPOOL-P-{:03}", p_idx + 1);
                let joint_type = if *dia >= 65.0 { "Weld/Flange" } else { "Screw/Union" };
                while rem > 0.5 {
                    let seg_len = rem.min(PIPE_STD_LEN_MM);
                    p_idx += 1;
                    let p0 = *a + dir * cur;
                    let p1 = *a + dir * (cur + seg_len);
                    segments.push(SpoolIsoSegment {
                        start_mm: [p0.x, p0.y, level_elev + *z],
                        end_mm: [p1.x, p1.y, level_elev + *z],
                        length_mm: seg_len,
                        size_label: format!("{}A", dia.round() as i32),
                        tag: format!("P-{:03}", p_idx),
                    });
                    cur += seg_len;
                    rem -= seg_len;
                }
                let fittings_summary = level_fittings
                    .get(&e.level)
                    .cloned()
                    .unwrap_or_default();
                views.push(SpoolIsoView {
                    spool_id: first_id,
                    level: e.level,
                    level_name,
                    system_label: format!("PIPE {}", sys.name()),
                    total_length_mm: len_mm,
                    segments,
                    fittings_summary,
                    joint_type: joint_type.to_string(),
                });
            }
            _ => {}
        }
    }

    views
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{p2, DuctSys, Element, PipeSys, WallType};

    #[test]
    fn splits_duct_and_pipe_standard_lengths() {
        let mut proj = Project::blank();
        let id1 = proj.new_id();
        proj.elements.push(Element {
            id: id1,
            level: 0,
            kind: Kind::Duct {
                a: p2(0.0, 0.0),
                b: p2(4000.0, 0.0), // 1500 + 1500 + 1000 = 3 spools
                w: 500.0,
                h: 300.0,
                z: 3000.0,
                sys: DuctSys::Supply,
            },
            mark: String::new(),
            note: String::new(),
        });
        let id2 = proj.new_id();
        proj.elements.push(Element {
            id: id2,
            level: 0,
            kind: Kind::Pipe {
                a: p2(0.0, 2000.0),
                b: p2(13000.0, 2000.0), // 6000 + 6000 + 1000 = 3 spools
                dia: 50.0,
                z: 3000.0,
                sys: PipeSys::HwSupply,
            },
            mark: String::new(),
            note: String::new(),
        });

        let r = analyze_fab_spools(&proj);
        assert_eq!(r.duct_spools, 3);
        assert_eq!(r.pipe_spools, 3);
        assert!(r.pieces.iter().any(|p| p.tag == "D-001"));
        assert!(r.pieces.iter().any(|p| p.tag == "P-001"));
    }

    #[test]
    fn detects_elbow_and_tee_fittings() {
        let mut proj = Project::blank();
        // L-shape elbow at (3000, 0)
        let id1 = proj.new_id();
        proj.elements.push(Element {
            id: id1,
            level: 0,
            kind: Kind::Duct {
                a: p2(0.0, 0.0),
                b: p2(3000.0, 0.0),
                w: 400.0,
                h: 300.0,
                z: 3000.0,
                sys: DuctSys::Supply,
            },
            mark: String::new(),
            note: String::new(),
        });
        let id2 = proj.new_id();
        proj.elements.push(Element {
            id: id2,
            level: 0,
            kind: Kind::Duct {
                a: p2(3000.0, 0.0),
                b: p2(3000.0, 3000.0),
                w: 400.0,
                h: 300.0,
                z: 3000.0,
                sys: DuctSys::Supply,
            },
            mark: String::new(),
            note: String::new(),
        });
        // Add 3rd branch to turn into Tee at (3000, 0)
        let r_elbow = analyze_fab_spools(&proj);
        assert_eq!(r_elbow.fittings_count, 1);
        assert!(r_elbow.pieces.iter().any(|p| p.kind == "엘보 90도"));

        let id3 = proj.new_id();
        proj.elements.push(Element {
            id: id3,
            level: 0,
            kind: Kind::Duct {
                a: p2(3000.0, 0.0),
                b: p2(6000.0, 0.0),
                w: 400.0,
                h: 300.0,
                z: 3000.0,
                sys: DuctSys::Supply,
            },
            mark: String::new(),
            note: String::new(),
        });
        let r_tee = analyze_fab_spools(&proj);
        assert_eq!(r_tee.fittings_count, 1);
        assert!(r_tee.pieces.iter().any(|p| p.kind == "티(T)"));
    }

    #[test]
    fn detects_fire_damper_sprinkler_and_seismic_braces() {
        let mut proj = Project::blank();
        let id1 = proj.new_id();
        proj.elements.push(Element {
            id: id1,
            level: 0,
            kind: Kind::Wall {
                a: p2(5000.0, 0.0),
                b: p2(5000.0, 8000.0),
                t: 200.0,
                h: 3200.0,
                wt: WallType::Int200,
            },
            mark: String::new(),
            note: String::new(),
        });
        let id2 = proj.new_id();
        proj.elements.push(Element {
            id: id2,
            level: 0,
            kind: Kind::Duct {
                a: p2(0.0, 4000.0),
                b: p2(24000.0, 4000.0),
                w: 500.0,
                h: 300.0,
                z: 3000.0,
                sys: DuctSys::Supply,
            },
            mark: String::new(),
            note: String::new(),
        });
        let id3 = proj.new_id();
        proj.elements.push(Element {
            id: id3,
            level: 0,
            kind: Kind::Room {
                a: p2(0.0, 0.0),
                b: p2(8000.0, 4000.0),
                name: "사무실".into(),
                num: "101".into(),
            },
            mark: String::new(),
            note: String::new(),
        });

        let r = analyze_fab_spools(&proj);
        assert_eq!(r.fire_dampers_fd, 1);
        assert!(r.sprinkler_heads_needed >= 2);
        assert!(!r.sprinkler_coverage_ok);
        assert_eq!(r.seismic_braces_transverse, 2); // 24m / 12m
        assert_eq!(r.seismic_braces_longitudinal, 1); // 24m / 24m

        let csv = export_spool_schedule_csv(&proj);
        assert!(csv.contains("태그,계통,구분,규격,층,길이mm,수량,단위"));
        assert!(csv.contains("FD-001"));
        assert!(csv.contains("방화댐퍼FD=1"));
    }

    #[test]
    fn projects_iso_point_30deg() {
        let p0 = project_iso_point([0.0, 0.0, 1000.0]);
        assert!((p0[0] - 0.0).abs() < 1e-3);
        assert!((p0[1] - 1000.0).abs() < 1e-3);

        let px = project_iso_point([1000.0, 0.0, 0.0]);
        assert!((px[0] - 866.0254).abs() < 1e-2);
        assert!((px[1] - 500.0).abs() < 1e-2);

        let py = project_iso_point([0.0, 1000.0, 0.0]);
        assert!((py[0] + 866.0254).abs() < 1e-2);
        assert!((py[1] - 500.0).abs() < 1e-2);
    }

    #[test]
    fn builds_spool_iso_views_with_segments_and_fittings() {
        let mut proj = Project::blank();
        let id1 = proj.new_id();
        proj.elements.push(Element {
            id: id1,
            level: 0,
            kind: Kind::Duct {
                a: p2(0.0, 0.0),
                b: p2(3200.0, 0.0),
                w: 500.0,
                h: 300.0,
                z: 2800.0,
                sys: DuctSys::Supply,
            },
            mark: String::new(),
            note: String::new(),
        });
        let id2 = proj.new_id();
        proj.elements.push(Element {
            id: id2,
            level: 0,
            kind: Kind::Duct {
                a: p2(3200.0, 0.0),
                b: p2(3200.0, 2000.0),
                w: 500.0,
                h: 300.0,
                z: 2800.0,
                sys: DuctSys::Supply,
            },
            mark: String::new(),
            note: String::new(),
        });
        let id3 = proj.new_id();
        proj.elements.push(Element {
            id: id3,
            level: 0,
            kind: Kind::Pipe {
                a: p2(0.0, 1000.0),
                b: p2(7500.0, 1000.0),
                dia: 80.0,
                z: 2500.0,
                sys: PipeSys::HwSupply,
            },
            mark: String::new(),
            note: String::new(),
        });

        let report = analyze_fab_spools(&proj);
        let views = build_spool_iso_views(&proj, &report);
        assert_eq!(views.len(), 3);
        assert_eq!(views[0].segments.len(), 3); // 1500 + 1500 + 200
        assert_eq!(views[0].joint_type, "Flange");
        assert!(!views[0].fittings_summary.is_empty());
        assert_eq!(views[2].segments.len(), 2); // 6000 + 1500
        assert_eq!(views[2].joint_type, "Weld/Flange");
    }
}
