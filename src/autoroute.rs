//! Orthogonal MEP auto-routing solver and duct sheet-metal BOM calculator.
//! Pure Rust: 100% compatible with both desktop and `wasm32`.

use crate::model::*;
use std::collections::BTreeMap;

/// Galvanized sheet steel density in kg / (m^2 * mm).
pub const GI_STEEL_DENSITY: f32 = 7.85;
/// Default fabrication seam / loss multiplier (12%).
pub const SEAM_LOSS_FACTOR: f32 = 1.12;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SheetMetalSpec {
    pub thickness_mm: f32,
    pub area_m2: f32,
    pub weight_kg: f32,
    pub flanges: usize,
    pub hangers: usize,
}

#[derive(Clone, Debug, Default)]
pub struct SheetMetalSummary {
    pub duct_count: usize,
    pub total_area_m2: f32,
    pub total_weight_kg: f32,
    pub total_flanges: usize,
    pub total_hangers: usize,
    /// Key is thickness label (e.g. "0.5T", "0.6T", "0.8T", "1.0T", "1.2T") -> weight kg.
    pub by_gauge_kg: BTreeMap<String, f32>,
}

/// Standard rectangular duct sheet-metal thickness gauge by longest side (mm).
pub fn gauge_for_side(max_side_mm: f32) -> f32 {
    if max_side_mm <= 450.0 {
        0.5
    } else if max_side_mm <= 750.0 {
        0.6
    } else if max_side_mm <= 1500.0 {
        0.8
    } else if max_side_mm <= 2100.0 {
        1.0
    } else {
        1.2
    }
}

/// Compute developed sheet-metal area, thickness gauge, steel weight, flanges and hangers
/// for one straight rectangular duct segment.
pub fn duct_sheet_metal_spec(w_mm: f32, h_mm: f32, len_mm: f32) -> SheetMetalSpec {
    let max_side = w_mm.max(h_mm);
    let thickness_mm = gauge_for_side(max_side);
    let perim_m = 2.0 * (w_mm.max(0.0) + h_mm.max(0.0)) / 1000.0;
    let len_m = len_mm.max(0.0) / 1000.0;
    let area_m2 = perim_m * len_m * SEAM_LOSS_FACTOR;
    let weight_kg = area_m2 * thickness_mm * GI_STEEL_DENSITY;
    let flanges = (len_m / 1.2).ceil().max(1.0) as usize;
    let hangers = (len_m / 2.0).ceil().max(1.0) as usize;
    SheetMetalSpec {
        thickness_mm,
        area_m2,
        weight_kg,
        flanges,
        hangers,
    }
}

/// Aggregate sheet-metal BOM across all ducts in a project.
pub fn sheet_metal_summary(proj: &Project) -> SheetMetalSummary {
    let mut sum = SheetMetalSummary::default();
    for e in &proj.elements {
        if let Kind::Duct { a, b, w, h, .. } = &e.kind {
            let spec = duct_sheet_metal_spec(*w, *h, a.dist(*b));
            sum.duct_count += 1;
            sum.total_area_m2 += spec.area_m2;
            sum.total_weight_kg += spec.weight_kg;
            sum.total_flanges += spec.flanges;
            sum.total_hangers += spec.hangers;
            let key = format!("{:.1}T", spec.thickness_mm);
            *sum.by_gauge_kg.entry(key).or_insert(0.0) += spec.weight_kg;
        }
    }
    sum
}

fn seg_hits_rect(a: P2, b: P2, c: P2, hw: f32, hd: f32) -> bool {
    let steps = 16;
    for i in 0..=steps {
        let t = i as f32 / steps as f32;
        let p = a.lerp(b, t);
        if (p.x - c.x).abs() <= hw && (p.y - c.y).abs() <= hd {
            return true;
        }
    }
    false
}

/// External rectangular obstacle in plan coordinates (e.g. linked NWD member AABB).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ObstacleBox {
    pub cx: f32,
    pub cy: f32,
    pub hw: f32,
    pub hd: f32,
}

/// Compute an orthogonal (Manhattan) path from `start` to `end` on `level`,
/// detouring around column obstacles when the direct L-shape intersects one.
pub fn route_orthogonal(proj: &Project, level: usize, start: P2, end: P2) -> Vec<(P2, P2)> {
    route_orthogonal_with_obstacles(proj, level, start, end, &[])
}

/// Compute an orthogonal (Manhattan) path detouring around both project columns
/// and optional external AABB obstacles (such as linked NWD elements).
pub fn route_orthogonal_with_obstacles(
    proj: &Project,
    level: usize,
    start: P2,
    end: P2,
    extra: &[ObstacleBox],
) -> Vec<(P2, P2)> {
    let clearance = 350.0;
    let mut obstacles: Vec<(P2, f32, f32)> = proj
        .elements
        .iter()
        .filter(|e| e.level == level)
        .filter_map(|e| match &e.kind {
            Kind::Column { p, w, d, .. } => Some((*p, w * 0.5 + clearance, d * 0.5 + clearance)),
            _ => None,
        })
        .collect();
    for ob in extra {
        obstacles.push((p2(ob.cx, ob.cy), ob.hw + clearance, ob.hd + clearance));
    }

    let blocked = |p0: P2, p1: P2| -> bool {
        obstacles.iter().any(|(c, hw, hd)| seg_hits_rect(p0, p1, *c, *hw, *hd))
    };

    let mid_hv = p2(end.x, start.y);
    if !blocked(start, mid_hv) && !blocked(mid_hv, end) {
        let mut out = Vec::new();
        if start.dist(mid_hv) > 1.0 {
            out.push((start, mid_hv));
        }
        if mid_hv.dist(end) > 1.0 {
            out.push((mid_hv, end));
        }
        return if out.is_empty() { vec![(start, end)] } else { out };
    }

    let mid_vh = p2(start.x, end.y);
    if !blocked(start, mid_vh) && !blocked(mid_vh, end) {
        let mut out = Vec::new();
        if start.dist(mid_vh) > 1.0 {
            out.push((start, mid_vh));
        }
        if mid_vh.dist(end) > 1.0 {
            out.push((mid_vh, end));
        }
        return if out.is_empty() { vec![(start, end)] } else { out };
    }

    // Z-shaped detour shifted perpendicular to the main axis
    let off = 1200.0;
    for dir in [1.0, -1.0] {
        let y_det = start.y + off * dir;
        let p1 = p2(start.x, y_det);
        let p2_pt = p2(end.x, y_det);
        if !blocked(start, p1) && !blocked(p1, p2_pt) && !blocked(p2_pt, end) {
            return vec![(start, p1), (p1, p2_pt), (p2_pt, end)];
        }
    }

    vec![(start, mid_hv), (mid_hv, end)]
}

/// Auto-route supply ducts from the first AHU/FCU/Fan on `level` to all terminals on `level`.
pub fn autoroute_level_ducts(proj: &mut Project, level: usize, z: f32) -> usize {
    let source = proj
        .elements
        .iter()
        .find(|e| e.level == level && matches!(e.kind, Kind::Equip { .. }))
        .and_then(|e| match &e.kind {
            Kind::Equip { p, .. } => Some(*p),
            _ => None,
        });
    let Some(src_p) = source else { return 0 };
    let targets: Vec<(P2, f32)> = proj
        .elements
        .iter()
        .filter(|e| e.level == level)
        .filter_map(|e| match &e.kind {
            Kind::Terminal { p, flow, .. } => Some((*p, *flow)),
            _ => None,
        })
        .collect();

    let mut created = 0usize;
    for (dst_p, flow) in targets {
        let w = if flow >= 1000.0 { 600.0 } else if flow >= 500.0 { 450.0 } else { 300.0 };
        let h = 300.0;
        for (a, b) in route_orthogonal(proj, level, src_p, dst_p) {
            let id = proj.new_id();
            proj.elements.push(Element {
                id,
                level,
                kind: Kind::Duct { a, b, w, h, z, sys: DuctSys::Supply },
                mark: String::new(),
                note: "AUTOROUTE".into(),
            });
            created += 1;
        }
    }
    created
}

/// Auto-route supply pipes from the first Equip on `level` to all sprinklers/terminals on `level`.
pub fn autoroute_level_pipes(proj: &mut Project, level: usize, z: f32) -> usize {
    let source = proj
        .elements
        .iter()
        .find(|e| e.level == level && matches!(e.kind, Kind::Equip { .. }))
        .and_then(|e| match &e.kind {
            Kind::Equip { p, .. } => Some(*p),
            _ => None,
        });
    let Some(src_p) = source else { return 0 };
    let targets: Vec<P2> = proj
        .elements
        .iter()
        .filter(|e| e.level == level)
        .filter_map(|e| match &e.kind {
            Kind::Sprinkler { p, .. } | Kind::Terminal { p, .. } => Some(*p),
            _ => None,
        })
        .collect();
    let mut created = 0usize;
    for dst_p in targets {
        for (a, b) in route_orthogonal(proj, level, src_p, dst_p) {
            let id = proj.new_id();
            proj.elements.push(Element {
                id,
                level,
                kind: Kind::Pipe { a, b, dia: 50.0, z, sys: PipeSys::HwSupply },
                mark: String::new(),
                note: "AUTOROUTE".into(),
            });
            created += 1;
        }
    }
    created
}

/// Auto-route cable trays from the first Panel on `level` to all lights on `level`.
pub fn autoroute_level_trays(proj: &mut Project, level: usize, z: f32) -> usize {
    let source = proj
        .elements
        .iter()
        .find(|e| e.level == level && matches!(e.kind, Kind::Panel { .. } | Kind::Equip { .. }))
        .and_then(|e| match &e.kind {
            Kind::Panel { p, .. } | Kind::Equip { p, .. } => Some(*p),
            _ => None,
        });
    let Some(src_p) = source else { return 0 };
    let targets: Vec<P2> = proj
        .elements
        .iter()
        .filter(|e| e.level == level)
        .filter_map(|e| match &e.kind {
            Kind::Light { p, .. } => Some(*p),
            _ => None,
        })
        .collect();
    let mut created = 0usize;
    for dst_p in targets {
        for (a, b) in route_orthogonal(proj, level, src_p, dst_p) {
            let id = proj.new_id();
            proj.elements.push(Element {
                id,
                level,
                kind: Kind::Tray { a, b, w: 300.0, h: 100.0, z },
                mark: String::new(),
                note: "AUTOROUTE".into(),
            });
            created += 1;
        }
    }
    created
}

// ---------------------------------------------------------------------------
// Phase 4: Brownfield NWD/IFC Tie-In auto-routing
// ---------------------------------------------------------------------------

/// MEP service kind for brownfield Tie-In routing.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum TieInKind {
    Duct,
    Pipe,
    Tray,
}

/// Target connection point on an existing/linked NWD or IFC service.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct TieInPoint {
    pub name: String,
    pub kind: TieInKind,
    pub level: usize,
    pub x_mm: f32,
    pub y_mm: f32,
    pub elev_mm: f32,
    pub size_mm: f32,
}

fn seg_hits_aabb_2d(a: P2, b: P2, min_x: f32, min_y: f32, max_x: f32, max_y: f32) -> bool {
    let steps = 32;
    for i in 0..=steps {
        let t = i as f32 / steps as f32;
        let p = a.lerp(b, t);
        if p.x >= min_x && p.x <= max_x && p.y >= min_y && p.y <= max_y {
            return true;
        }
    }
    false
}

/// Find the closest compatible MEP trunk/terminal/equipment on `target.level`
/// and route an orthogonal path to `target`, detouring around project columns/walls
/// and inflated `external_obstacles` (`[min, max]` 3D AABBs in mm).
/// Returns the number of generated segments.
pub fn route_tie_in(
    proj: &mut Project,
    target: &TieInPoint,
    external_obstacles: &[([f32; 3], [f32; 3])],
    clearance_mm: f32,
) -> Result<usize, String> {
    let dst = p2(target.x_mm, target.y_mm);
    let clearance = clearance_mm.max(0.0);
    let half_size = (target.size_mm * 0.5).max(25.0);
    let z_lo = target.elev_mm - half_size - clearance;
    let z_hi = target.elev_mm + half_size + clearance;

    // 1. Find nearest compatible anchor on target.level
    let mut best: Option<(f32, P2)> = None;
    for e in &proj.elements {
        if e.level != target.level {
            continue;
        }
        let candidate = match (target.kind, &e.kind) {
            (TieInKind::Duct, Kind::Duct { a, b, .. }) => Some(seg_closest(dst, *a, *b).0),
            (TieInKind::Duct, Kind::Terminal { p, .. }) => Some(*p),
            (TieInKind::Duct, Kind::Equip { p, .. }) => Some(*p),
            (TieInKind::Pipe, Kind::Pipe { a, b, .. }) => Some(seg_closest(dst, *a, *b).0),
            (TieInKind::Pipe, Kind::Sprinkler { p, .. }) => Some(*p),
            (TieInKind::Pipe, Kind::Terminal { p, .. }) => Some(*p),
            (TieInKind::Pipe, Kind::Equip { p, .. }) => Some(*p),
            (TieInKind::Tray, Kind::Tray { a, b, .. }) => Some(seg_closest(dst, *a, *b).0),
            (TieInKind::Tray, Kind::Light { p, .. }) => Some(*p),
            (TieInKind::Tray, Kind::Panel { p, .. }) => Some(*p),
            (TieInKind::Tray, Kind::Equip { p, .. }) => Some(*p),
            _ => None,
        };
        if let Some(p) = candidate {
            let d = p.dist(dst);
            if best.map_or(true, |(bd, _)| d < bd) {
                best = Some((d, p));
            }
        }
    }

    let Some((_, src)) = best else {
        return Err(format!(
            "No compatible {:?} anchor found on level {} for Tie-In '{}'",
            target.kind, target.level, target.name
        ));
    };

    // 2. Collect inflated 2D obstacles (project columns/walls + Z-overlapping external AABBs)
    let mut boxes: Vec<(f32, f32, f32, f32)> = Vec::new();
    let pad = half_size + clearance;
    for e in &proj.elements {
        if e.level != target.level {
            continue;
        }
        match &e.kind {
            Kind::Column { p, w, d, .. } => {
                boxes.push((
                    p.x - w * 0.5 - pad,
                    p.y - d * 0.5 - pad,
                    p.x + w * 0.5 + pad,
                    p.y + d * 0.5 + pad,
                ));
            }
            Kind::Wall { a, b, t, .. } => {
                let min_x = a.x.min(b.x) - t * 0.5 - pad;
                let max_x = a.x.max(b.x) + t * 0.5 + pad;
                let min_y = a.y.min(b.y) - t * 0.5 - pad;
                let max_y = a.y.max(b.y) + t * 0.5 + pad;
                boxes.push((min_x, min_y, max_x, max_y));
            }
            _ => {}
        }
    }
    for (mn, mx) in external_obstacles {
        let min_z = mn[2].min(mx[2]);
        let max_z = mn[2].max(mx[2]);
        if max_z < z_lo || min_z > z_hi {
            continue;
        }
        let min_x = mn[0].min(mx[0]) - pad;
        let max_x = mn[0].max(mx[0]) + pad;
        let min_y = mn[1].min(mx[1]) - pad;
        let max_y = mn[1].max(mx[1]) + pad;
        boxes.push((min_x, min_y, max_x, max_y));
    }

    let blocked = |a: P2, b: P2| -> bool {
        boxes
            .iter()
            .any(|&(lx, ly, hx, hy)| seg_hits_aabb_2d(a, b, lx, ly, hx, hy))
    };

    // 3. Build orthogonal path avoiding all obstacles
    let mut path: Option<Vec<(P2, P2)>> = None;

    // Try direct segment if already axis-aligned
    if (src.x - dst.x).abs() < 1.0 || (src.y - dst.y).abs() < 1.0 {
        if !blocked(src, dst) {
            path = Some(vec![(src, dst)]);
        }
    }

    // Try L-shapes
    if path.is_none() {
        for mid in [p2(dst.x, src.y), p2(src.x, dst.y)] {
            if !blocked(src, mid) && !blocked(mid, dst) {
                let mut segs = Vec::new();
                if src.dist(mid) > 1.0 {
                    segs.push((src, mid));
                }
                if mid.dist(dst) > 1.0 {
                    segs.push((mid, dst));
                }
                if !segs.is_empty() {
                    path = Some(segs);
                    break;
                }
            }
        }
    }

    // Try Z-detours with expanding offsets along Y and X
    if path.is_none() {
        let mut offsets: Vec<f32> = Vec::new();
        for step in [600.0, 1200.0, 2000.0, 3000.0, 4500.0, 6000.0] {
            offsets.push(step);
            offsets.push(-step);
        }
        for &(_, ly, _, hy) in &boxes {
            offsets.push(hy + 150.0 - src.y);
            offsets.push(ly - 150.0 - src.y);
        }
        for off in offsets {
            let y_det = src.y + off;
            let p1 = p2(src.x, y_det);
            let p2_pt = p2(dst.x, y_det);
            if !blocked(src, p1) && !blocked(p1, p2_pt) && !blocked(p2_pt, dst) {
                let mut segs = Vec::new();
                if src.dist(p1) > 1.0 {
                    segs.push((src, p1));
                }
                if p1.dist(p2_pt) > 1.0 {
                    segs.push((p1, p2_pt));
                }
                if p2_pt.dist(dst) > 1.0 {
                    segs.push((p2_pt, dst));
                }
                if !segs.is_empty() {
                    path = Some(segs);
                    break;
                }
            }
        }
    }

    if path.is_none() {
        let mut offsets: Vec<f32> = Vec::new();
        for step in [600.0, 1200.0, 2000.0, 3000.0, 4500.0, 6000.0] {
            offsets.push(step);
            offsets.push(-step);
        }
        for &(lx, _, hx, _) in &boxes {
            offsets.push(hx + 150.0 - src.x);
            offsets.push(lx - 150.0 - src.x);
        }
        for off in offsets {
            let x_det = src.x + off;
            let p1 = p2(x_det, src.y);
            let p2_pt = p2(x_det, dst.y);
            if !blocked(src, p1) && !blocked(p1, p2_pt) && !blocked(p2_pt, dst) {
                let mut segs = Vec::new();
                if src.dist(p1) > 1.0 {
                    segs.push((src, p1));
                }
                if p1.dist(p2_pt) > 1.0 {
                    segs.push((p1, p2_pt));
                }
                if p2_pt.dist(dst) > 1.0 {
                    segs.push((p2_pt, dst));
                }
                if !segs.is_empty() {
                    path = Some(segs);
                    break;
                }
            }
        }
    }

    let segs = path.ok_or_else(|| {
        format!(
            "Failed to find collision-free Tie-In path to '{}' ({:.0},{:.0},{:.0})",
            target.name, target.x_mm, target.y_mm, target.elev_mm
        )
    })?;

    // 4. Emit elements into project
    let note = format!("TIE_IN:{}", target.name);
    let mut created = 0usize;
    for (a, b) in segs {
        if a.dist(b) <= 1.0 {
            continue;
        }
        let id = proj.new_id();
        let kind = match target.kind {
            TieInKind::Duct => Kind::Duct {
                a,
                b,
                w: target.size_mm.max(150.0),
                h: (target.size_mm * 0.6).max(150.0),
                z: target.elev_mm,
                sys: DuctSys::Supply,
            },
            TieInKind::Pipe => Kind::Pipe {
                a,
                b,
                dia: target.size_mm.max(25.0),
                z: target.elev_mm,
                sys: PipeSys::ColdWater,
            },
            TieInKind::Tray => Kind::Tray {
                a,
                b,
                w: target.size_mm.max(150.0),
                h: 100.0,
                z: target.elev_mm,
            },
        };
        proj.elements.push(Element {
            id,
            level: target.level,
            kind,
            mark: target.name.clone(),
            note: note.clone(),
        });
        created += 1;
    }
    Ok(created)
}

// ---------------------------------------------------------------------------
// Unit tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sheet_metal_gauge_area_and_weight_follow_standard() {
        assert_eq!(gauge_for_side(400.0), 0.5);
        assert_eq!(gauge_for_side(600.0), 0.6);
        assert_eq!(gauge_for_side(1200.0), 0.8);
        assert_eq!(gauge_for_side(1800.0), 1.0);
        assert_eq!(gauge_for_side(2400.0), 1.2);

        let s = duct_sheet_metal_spec(600.0, 400.0, 5000.0);
        assert_eq!(s.thickness_mm, 0.6);
        // perimeter = 2.0m, length = 5.0m, loss = 1.12 -> area = 11.2 m^2
        assert!((s.area_m2 - 11.2).abs() < 1e-3);
        let expected_kg = 11.2 * 0.6 * GI_STEEL_DENSITY;
        assert!((s.weight_kg - expected_kg).abs() < 1e-2);
        assert!(s.flanges >= 4);
        assert!(s.hangers >= 2);
    }

    #[test]
    fn orthogonal_router_detours_around_column() {
        let mut proj = Project::blank();
        let col_id = proj.new_id();
        proj.elements.push(Element {
            id: col_id,
            level: 0,
            kind: Kind::Column { p: p2(2500.0, 0.0), w: 500.0, d: 500.0, h: 4000.0 },
            mark: "C1".into(),
            note: String::new(),
        });
        let segs = route_orthogonal(&proj, 0, p2(0.0, 0.0), p2(5000.0, 0.0));
        assert!(segs.len() >= 2, "expected detour around column, got {segs:?}");
    }

    #[test]
    fn orthogonal_router_detours_around_external_obstacle_aabb() {
        let proj = Project::blank();
        let extra = [ObstacleBox { cx: 2500.0, cy: 0.0, hw: 400.0, hd: 400.0 }];
        let segs = route_orthogonal_with_obstacles(&proj, 0, p2(0.0, 0.0), p2(5000.0, 0.0), &extra);
        assert!(segs.len() >= 2, "expected detour around external AABB, got {segs:?}");
    }

    #[test]
    fn autoroute_connects_equipment_to_terminals() {
        let mut proj = Project::blank();
        let id1 = proj.new_id();
        proj.elements.push(Element {
            id: id1,
            level: 0,
            kind: Kind::Equip { p: p2(0.0, 0.0), w: 1200.0, d: 800.0, h: 1200.0, rot: 0.0, et: EquipType::Ahu, name: "AHU-1".into() },
            mark: "AHU-1".into(),
            note: String::new(),
        });
        let id2 = proj.new_id();
        proj.elements.push(Element {
            id: id2,
            level: 0,
            kind: Kind::Terminal { p: p2(4000.0, 2000.0), size: 600.0, flow: 600.0, z: 2700.0, sys: DuctSys::Supply },
            mark: "D-1".into(),
            note: String::new(),
        });
        let n = autoroute_level_ducts(&mut proj, 0, 2950.0);
        assert!(n >= 1);
        let sm = sheet_metal_summary(&proj);
        assert_eq!(sm.duct_count, n);
        assert!(sm.total_weight_kg > 0.0);
    }

    #[test]
    fn route_tie_in_detours_around_external_obstacle_with_zero_intersections() {
        let mut proj = Project::blank();
        let eq_id = proj.new_id();
        proj.elements.push(Element {
            id: eq_id,
            level: 0,
            kind: Kind::Equip {
                p: p2(0.0, 0.0),
                w: 800.0,
                d: 600.0,
                h: 1000.0,
                rot: 0.0,
                et: EquipType::Pump,
                name: "P-1".into(),
            },
            mark: "P-1".into(),
            note: String::new(),
        });

        let target = TieInPoint {
            name: "EX-TIE-1".into(),
            kind: TieInKind::Pipe,
            level: 0,
            x_mm: 5000.0,
            y_mm: 0.0,
            elev_mm: 2800.0,
            size_mm: 100.0,
        };
        let obstacles = [([2000.0, -500.0, 2400.0], [3000.0, 500.0, 3200.0])];
        let count = route_tie_in(&mut proj, &target, &obstacles, 100.0)
            .expect("should route detour around obstacle");
        assert!(count >= 3, "expected Z-detour with >= 3 segments, got {count}");

        for e in &proj.elements {
            if let Kind::Pipe { a, b, .. } = &e.kind {
                for (mn, mx) in &obstacles {
                    assert!(
                        !seg_hits_aabb_2d(*a, *b, mn[0], mn[1], mx[0], mx[1]),
                        "generated tie-in segment ({a:?} -> {b:?}) intersects obstacle"
                    );
                }
            }
        }
    }
}
