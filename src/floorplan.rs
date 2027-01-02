//! Pure floor layout for the automatic design (stage 2 work order, A3): rooms and
//! corridors, mechanical rooms and AHU zones, risers, panels, sprinkler heads, diffusers,
//! lights and the heights of every service, worked out before any element exists.
//! [`plan_level`] changes nothing, so hand calculations and input checks can call it;
//! [`apply_level_plan`] then adds the elements to a project.

use crate::airflow;
use crate::hvacload::{room_load_for_box, RoomUsageKind};
use crate::model::{p2, DuctSys, EquipType, Kind, Project, WallType, P2};
use serde::{Deserialize, Serialize};

/// Largest airflow one AHU zone may serve (CMH).
pub const ZONE_MAX_CMH: f32 = 18_000.0;
/// Largest floor area of one AHU zone, and of one fire zone (m2).
pub const ZONE_MAX_M2: f32 = 3_000.0;
/// Smallest side of a room (mm).
pub const ROOM_MIN_MM: f32 = 2_500.0;
/// Width split off a bay for a mechanical room (mm).
pub const MECH_W_MM: f32 = 4_000.0;
/// A bay at least this wide gives up only `MECH_W_MM` to the mechanical room (mm).
pub const MECH_SPLIT_MIN_BAY_MM: f32 = 6_500.0;
/// Head grid pitch (mm): heads at the centres of cells no wider than this.
pub const HEAD_PITCH_MM: f32 = 2_969.0;
const EXT_T: f32 = 250.0;
const INT_T: f32 = 150.0;
/// Diffusers and lights keep this far from the room's sides (mm).
const EDGE_MM: f32 = 425.0;
/// A diffuser or light closer than this to a head in both x and y overlaps it (mm).
const HEAD_GAP_MM: f32 = 395.0;
/// Lights keep this far from diffusers and other lights in both x and y (mm).
const LIGHT_GAP_MM: f32 = 650.0;
/// Diffusers (600 mm) overlap closer than this in both x and y (mm).
const DIFFUSER_GAP_MM: f32 = 600.0;
/// Free space kept between a vertical link and a fire pipe (mm).
pub const FIRE_CLEAR_MM: f32 = 50.0;
/// Half the width of the cable drop from a tray to a light (the narrowest tray, mm).
const LIGHT_DROP_HALF_MM: f32 = 75.0;

/// Neck diameter of a diffuser (mm): the round neck that carries `cmh` at 4 m/s,
/// rounded up to 50 mm (450 CMH 200, 550 250, 650 250, 900 300).
pub fn neck_mm(cmh: f32) -> f32 {
    let area_m2 = cmh.max(0.0) / 3600.0 / 4.0;
    let d = (4.0 * area_m2 / std::f32::consts::PI).sqrt() * 1000.0;
    ((d / 50.0 - 1e-4).ceil() * 50.0).max(50.0)
}

/// A fire pipe centre line in plan with its outside diameter (mm).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FireLine {
    pub a: P2,
    pub b: P2,
    pub od: f32,
}

/// Fire pipes of a level as plan lines.
pub fn level_fire_lines(proj: &Project, level: usize) -> Vec<FireLine> {
    proj.elements
        .iter()
        .filter(|e| e.level == level)
        .filter_map(|e| match &e.kind {
            Kind::Pipe { a, b, dia, sys: crate::model::PipeSys::Fire, .. } => Some(FireLine { a: *a, b: *b, od: crate::mepdim::steel_width(*dia) }),
            _ => None,
        })
        .collect()
}

/// The outlines diffusers and lights keep off (dispatch 1.4, geometry-12) as lines for
/// [`clear_of_fire`]: a box is its long centre line, wide enough (half diagonal of its
/// short side) to cover the corners. A column also adds 300 mm so a 600 mm diffuser or
/// light body stays off it; an AHU or panel keeps only the drops off its top.
pub fn keep_out_lines(proj: &Project, level: usize) -> Vec<FireLine> {
    let line = |p: P2, w: f32, d: f32, rot: f32, extra: f32| {
        let (sn, cs) = rot.sin_cos();
        let (long, short, dir) = if w >= d { (w, d, p2(cs, sn)) } else { (d, w, p2(-sn, cs)) };
        let run = (long - short) * 0.5;
        FireLine { a: p2(p.x - dir.x * run, p.y - dir.y * run), b: p2(p.x + dir.x * run, p.y + dir.y * run), od: 2.0 * (short * 0.5 * std::f32::consts::SQRT_2 + extra) }
    };
    proj.elements
        .iter()
        .filter(|e| e.level == level)
        .filter_map(|e| match &e.kind {
            Kind::Column { p, w, d, .. } => Some(line(*p, *w, *d, 0.0, 300.0)),
            Kind::Equip { p, w, d, rot, et: crate::model::EquipType::Ahu, .. } => Some(line(*p, *w, *d, *rot, 0.0)),
            Kind::Panel { p, w, d, rot, .. } => Some(line(*p, *w, *d, *rot, 0.0)),
            _ => None,
        })
        .collect()
}

/// True when `p` keeps `half` + the pipe radius + [`FIRE_CLEAR_MM`] from every fire pipe.
fn clear_of_fire(p: P2, half: f32, fire: &[FireLine]) -> bool {
    fire.iter().all(|f| crate::model::seg_dist(p, f.a, f.b) >= half + f.od * 0.5 + FIRE_CLEAR_MM - 0.01)
}

/// Height of the AHUs the plan places (mm).
pub const AHU_H_MM: f32 = 1600.0;

/// What the rooms are used for; decides the room names and so the loads.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RoomUsage {
    #[default]
    Office,
    Cleanroom,
    Datacenter,
    Ward,
}

impl RoomUsage {
    pub fn kind(self) -> RoomUsageKind {
        match self {
            RoomUsage::Office => RoomUsageKind::Office,
            RoomUsage::Cleanroom => RoomUsageKind::Cleanroom,
            RoomUsage::Datacenter => RoomUsageKind::DataCenter,
            RoomUsage::Ward => RoomUsageKind::HospitalWard,
        }
    }
    /// Word the room names start with; `hvacload::infer_room_usage_known` reads it back.
    pub fn room_word(self) -> &'static str {
        match self {
            RoomUsage::Office => "사무실",
            RoomUsage::Cleanroom => "클린룸",
            RoomUsage::Datacenter => "서버실",
            RoomUsage::Ward => "병실",
        }
    }
}

/// What to lay out on one level.
#[derive(Clone, Debug, PartialEq)]
pub struct LevelSpec {
    pub engineering: crate::engineering::Inputs,
    pub width_mm: f32,
    pub depth_mm: f32,
    /// Storey height H (mm).
    pub height_mm: f32,
    pub rooms_x: usize,
    pub rooms_y: usize,
    pub corridor_mm: f32,
    /// Diffuser spacing that sets the smallest diffuser grid (mm).
    pub spacing_mm: f32,
    pub cmh_per_terminal: f32,
    pub usage: RoomUsage,
    /// Mechanical rooms, AHU zones, risers and fixtures; `false` lays out walls, doors,
    /// columns and rooms only.
    pub services: bool,
    /// AHUs, diffusers and chilled water.
    pub include_duct: bool,
    /// Sprinkler heads and fire pipes.
    pub include_pipe: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PlanRoom {
    pub a: P2,
    pub b: P2,
    pub name: String,
    pub usage: RoomUsageKind,
    pub mech: bool,
    pub corridor: bool,
    /// Supply air the room needs (CMH), from `hvacload::room_load_for_box`.
    pub required_cmh: f32,
    pub chw_lpm: f32,
}

impl PlanRoom {
    pub fn w(&self) -> f32 {
        self.b.x - self.a.x
    }
    pub fn d(&self) -> f32 {
        self.b.y - self.a.y
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PlanWall {
    pub a: P2,
    pub b: P2,
    pub t: f32,
    pub wt: WallType,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PlanDoor {
    /// Index into [`LevelPlan::walls`].
    pub wall: usize,
    /// Distance of the door centre from the wall's start (mm).
    pub d: f32,
    pub w: f32,
    pub h: f32,
}

/// One AHU zone: a run of bays with its mechanical room in the first south room.
#[derive(Clone, Debug, PartialEq)]
pub struct PlanZone {
    pub x0: f32,
    pub x1: f32,
    /// Mechanical room start x (`X` in the work order) and width.
    pub mech_x: f32,
    pub mech_w: f32,
    pub ahu: P2,
    pub ahu_w: f32,
    pub ahu_d: f32,
    /// Airflow of the diffusers in the zone (CMH).
    pub cmh: f32,
    /// Chilled water of the zone's rooms (LPM).
    pub chw_lpm: f32,
    pub panel: P2,
    pub chw_supply_riser: P2,
    pub chw_return_riser: P2,
    pub drain_riser: P2,
    pub fire_zone: usize,
}

/// A run of AHU zones with one fire riser, at most `ZONE_MAX_M2`.
#[derive(Clone, Debug, PartialEq)]
pub struct PlanFireZone {
    pub x0: f32,
    pub x1: f32,
    pub riser: P2,
    pub heads: usize,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Fixture {
    pub p: P2,
    /// Index into [`LevelPlan::rooms`].
    pub room: usize,
    pub zone: usize,
    pub fire_zone: usize,
}

/// Service heights above the floor (mm). H = storey height, Hd = tallest duct used.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Heights {
    /// Duct height the sizes aim at.
    pub h0: f32,
    /// Tallest duct the sizes give (0 without ducts).
    pub hd: f32,
    /// H - 250
    pub tray: f32,
    /// H - 400 - Hd/2
    pub duct: f32,
    /// H - 550 - Hd
    pub fire: f32,
    /// H - 700 - Hd: ceiling, diffusers, heads, lights
    pub ceiling: f32,
    /// Ceiling - 200: chilled water in the mechanical room
    pub hydronic: f32,
    /// Condensate drain, 150 above the floor
    pub drain: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PlanIssue {
    pub code: &'static str,
    pub message: String,
    pub critical: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct LevelPlan {
    pub width_mm: f32,
    pub depth_mm: f32,
    pub height_mm: f32,
    /// Room depth (mm).
    pub rd: f32,
    pub walls: Vec<PlanWall>,
    pub doors: Vec<PlanDoor>,
    pub columns: Vec<P2>,
    pub rooms: Vec<PlanRoom>,
    pub zones: Vec<PlanZone>,
    pub fire_zones: Vec<PlanFireZone>,
    pub diffusers: Vec<Fixture>,
    pub cmh_per_terminal: f32,
    /// Diffuser spacing the grid was chosen with (mm).
    pub spacing_mm: f32,
    pub heads: Vec<Fixture>,
    pub lights: Vec<Fixture>,
    /// 300 x 300 lights of rooms with no room for a 600 x 600 one.
    pub small_lights: Vec<Fixture>,
    pub heights: Heights,
    /// Problems that do not stop the layout (low ceiling, fixtures with no room left).
    pub issues: Vec<PlanIssue>,
    /// What was assumed or left out, for the result text.
    pub notes: Vec<String>,
    pub include_duct: bool,
    pub include_pipe: bool,
}

/// Ids of what [`apply_level_plan`] added.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PlacedIds {
    pub walls: Vec<u64>,
    pub doors: Vec<u64>,
    pub columns: Vec<u64>,
    pub rooms: Vec<u64>,
    pub ahus: Vec<u64>,
    pub panels: Vec<u64>,
    pub diffusers: Vec<u64>,
    pub heads: Vec<u64>,
    pub lights: Vec<u64>,
    /// 2d 2.2: the diffuser places not filled: (room, cell centre, half width and half
    /// depth of the cell, diffusers the room's grid had).
    pub missing_diffusers: Vec<(String, P2, (f32, f32), usize)>,
}

impl PlacedIds {
    pub fn count(&self) -> usize {
        self.walls.len()
            + self.doors.len()
            + self.columns.len()
            + self.rooms.len()
            + self.ahus.len()
            + self.panels.len()
            + self.diffusers.len()
            + self.heads.len()
            + self.lights.len()
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Band {
    /// A row of rooms: south (below its corridor) or north, and which pair of rows.
    Rooms { north: bool, pair: usize },
    Corridor,
}

/// Bands from the bottom up: `[rooms, corridor, rooms]` repeated, an odd last row as
/// `[corridor, rooms]`. Returns the bands with their y ranges, and the room depth.
fn bands(depth: f32, ry: usize, corridor: f32) -> (Vec<(Band, f32, f32)>, f32) {
    let with_corr = ry >= 2 && corridor > 0.0;
    let nc = if with_corr { ry.div_ceil(2) } else { 0 };
    let rd = (depth - nc as f32 * corridor) / ry as f32;
    let mut out = Vec::new();
    let mut y = 0.0f32;
    let mut push = |b: Band, h: f32, out: &mut Vec<(Band, f32, f32)>| {
        out.push((b, y, y + h));
        y += h;
    };
    if !with_corr {
        for r in 0..ry {
            push(Band::Rooms { north: false, pair: r }, rd, &mut out);
        }
        return (out, rd);
    }
    let mut left = ry;
    let mut pair = 0;
    while left > 0 {
        if left >= 2 {
            push(Band::Rooms { north: false, pair }, rd, &mut out);
            push(Band::Corridor, corridor, &mut out);
            push(Band::Rooms { north: true, pair }, rd, &mut out);
            left -= 2;
        } else {
            push(Band::Corridor, corridor, &mut out);
            push(Band::Rooms { north: true, pair }, rd, &mut out);
            left -= 1;
        }
        pair += 1;
    }
    (out, rd)
}

/// Bays of each zone: `nz` zones over `rx` bays, the first zones taking one more.
fn zone_bays(rx: usize, nz: usize) -> Vec<(usize, usize)> {
    let base = rx / nz;
    let extra = rx % nz;
    let mut out = Vec::new();
    let mut start = 0;
    for q in 0..nz {
        let n = base + usize::from(q < extra);
        out.push((start, start + n));
        start += n;
    }
    out
}

/// Mechanical room of a zone: start x and width, and how many bays of the south row it
/// takes (1, or 2 when a bay is narrower than `MECH_W_MM`).
fn mech_room(bay_w: f32, bays: (usize, usize)) -> Result<(f32, f32, usize), String> {
    let x = bays.0 as f32 * bay_w;
    if bay_w >= MECH_SPLIT_MIN_BAY_MM {
        Ok((x, MECH_W_MM, 1))
    } else if bay_w >= MECH_W_MM {
        Ok((x, bay_w, 1))
    } else if bays.1 - bays.0 >= 2 {
        let span = 2.0 * bay_w;
        let w = if span >= MECH_SPLIT_MIN_BAY_MM { MECH_W_MM } else { span };
        Ok((x, w, 2))
    } else {
        Err(format!(
            "기계실 폭 부족: 베이 폭 {bay_w:.0} mm < {MECH_W_MM:.0} mm이고 합칠 베이가 없음"
        ))
    }
}

fn head_grid(r: &PlanRoom) -> Vec<P2> {
    let (w, d) = (r.w(), r.d());
    let nx = (w / HEAD_PITCH_MM).ceil().max(1.0) as usize;
    let ny = (d / HEAD_PITCH_MM).ceil().max(1.0) as usize;
    let mut out = Vec::with_capacity(nx * ny);
    for j in 0..ny {
        for i in 0..nx {
            out.push(p2(r.a.x + (i as f32 + 0.5) * w / nx as f32, r.a.y + (j as f32 + 0.5) * d / ny as f32));
        }
    }
    out
}

/// Diffuser grid of a room: the fewest diffusers that give the room its air, on a grid
/// at least as fine as the requested spacing in both directions (including corridors) whose cells are at least
/// 1200 mm each way. Ties: cells nearest square, then fewer columns. When no grid has
/// cells that large, the fewest is returned and [`room_fixtures`] reports it.
pub fn diffuser_grid(w: f32, d: f32, required_cmh: f32, cmh_each: f32, spacing: f32, _corridor: bool) -> (usize, usize) {
    let count=|x:f32,y:f32| ((f64::from(x)/f64::from(y)).ceil() as usize).max(1);
    let n=count(required_cmh,cmh_each);
    let (nx0,ny0)=(count(w,spacing),count(d,spacing));
    let mut best: Option<(usize, f32, usize, usize)> = None;
    let mut fallback: Option<(usize, usize, usize)> = None;
    // columns past width / 1200 + 1 only make narrower cells (router-14: a tiny airflow
    // each made this loop run for seconds)
    let top = nx0.max(n.min(((w / MIN_CELL_MM).floor() as usize).max(1) + 1));
    for nx in nx0..=top {
        let ny = ny0.max(n.div_ceil(nx));
        if fallback.is_none_or(|(c, _, _)| nx.saturating_mul(ny) < c) {
            fallback = Some((nx.saturating_mul(ny), nx, ny));
        }
        if w / (nx as f32) < MIN_CELL_MM || d / (ny as f32) < MIN_CELL_MM {
            continue;
        }
        let count = nx * ny;
        let aspect = ((w / nx as f32) / (d / ny as f32)).ln().abs();
        let better = match best {
            None => true,
            Some((bc, ba, bnx, _)) => {
                count < bc || (count == bc && (aspect < ba - 1e-6 || ((aspect - ba).abs() <= 1e-6 && nx < bnx)))
            }
        };
        if better {
            best = Some((count, aspect, nx, ny));
        }
    }
    match (best, fallback) {
        (Some((_, _, nx, ny)), _) => (nx, ny),
        (None, Some((_, nx, ny))) => (nx, ny),
        (None, None) => (nx0, ny0),
    }
}

/// Smallest diffuser cell (mm) either way.
const MIN_CELL_MM: f32 = 1200.0;

fn overlaps(p: P2, q: P2, gap: f32) -> bool {
    (p.x - q.x).abs() < gap && (p.y - q.y).abs() < gap
}

fn inside_edge(p: P2, r: &PlanRoom) -> bool {
    p.x - r.a.x >= EDGE_MM - 0.01 && r.b.x - p.x >= EDGE_MM - 0.01 && p.y - r.a.y >= EDGE_MM - 0.01 && r.b.y - p.y >= EDGE_MM - 0.01
}

/// Where a diffuser goes when its grid point is taken: the smallest move along either
/// side of the room (50 mm steps; at equal moves the long side first, + before -) that
/// keeps it off the heads and the other diffusers, inside the room's edge, and its neck
/// (`neck` mm) clear of the fire pipes by the pipe radius + 50 mm. Where a fire main and
/// a branch cross at the grid point no move along one side is clear; then the smallest
/// move along both sides (sum of the two, the long side's share larger first) is used.
fn move_diffuser(p: P2, r: &PlanRoom, heads: &[P2], placed: &[P2], fire: &[FireLine], neck: f32) -> Option<P2> {
    let ok = |q: P2| {
        inside_edge(q, r)
            && !heads.iter().any(|h| overlaps(q, *h, HEAD_GAP_MM))
            && !placed.iter().any(|o| overlaps(q, *o, DIFFUSER_GAP_MM))
            && clear_of_fire(q, neck * 0.5, fire)
    };
    if ok(p) {
        return Some(p);
    }
    let long_x = r.w() >= r.d();
    let steps = (r.w().max(r.d()) / 50.0).ceil() as usize;
    for k in 1..=steps {
        for along_x in [long_x, !long_x] {
            for sgn in [1.0, -1.0] {
                let off = sgn * 50.0 * k as f32;
                let q = if along_x { p2(p.x + off, p.y) } else { p2(p.x, p.y + off) };
                if ok(q) {
                    return Some(q);
                }
            }
        }
    }
    for k in 2..=steps {
        for i in (1..k).rev() {
            let (dl, ds) = (50.0 * i as f32, 50.0 * (k - i) as f32);
            for (sl, ss) in [(1.0, 1.0), (1.0, -1.0), (-1.0, 1.0), (-1.0, -1.0)] {
                let q = if long_x { p2(p.x + sl * dl, p.y + ss * ds) } else { p2(p.x + ss * ds, p.y + sl * dl) };
                if ok(q) {
                    return Some(q);
                }
            }
        }
    }
    None
}

/// Diffusers of one grid line along the room's long side (`long_x`), each kept in its
/// cell (1.2): the whole line may move sideways (50 mm steps up to `max_side`, half the
/// side of a cell) and each diffuser along the line by at most `max_along` (half the
/// cell's length), off the heads, the other diffusers and the fire pipes. Of the answers
/// the one whose largest move (side or along) is smallest is used (+ before -). When no
/// side offset fits every diffuser, the offset that fits the most is used and the others
/// are `None` (FIXTURE_NO_ROOM).
fn place_line(pts: &[P2], r: &PlanRoom, heads: &[P2], placed: &[P2], fire: &[FireLine], neck: f32, long_x: bool, max_side: f32, max_along: f32, spacing:f32) -> Vec<Option<P2>> {
    let ok = |q: P2, acc: &[P2]| {
        inside_edge(q, r) && !heads.iter().any(|h| overlaps(q, *h, HEAD_GAP_MM)) && !acc.iter().any(|o| overlaps(q, *o, DIFFUSER_GAP_MM)) && clear_of_fire(q, neck * 0.5, fire)
    };
    let steps = |m: f32| (m.max(0.0) / 50.0 + 1e-3).floor() as i32;
    let order = |n: i32| -> Vec<f32> { std::iter::once(0.0).chain((1..=n).flat_map(|k| [50.0 * k as f32, -50.0 * k as f32])).collect() };
    let try_side = |off: f32| -> (Vec<Option<P2>>, f32) {
        let mut acc: Vec<P2> = placed.to_vec();
        let mut out = Vec::new();
        let mut worst = off.abs();
        let side=|p:P2|if long_x{p.y}else{p.x};
        let along=|p:P2|if long_x{p.x}else{p.y};
        if placed.last().is_some_and(|q|side(pts[0])+off-side(*q)>spacing+0.01) {return (vec![None;pts.len()],worst)}
        let mut last=None;
        for p in pts {
            let base = if long_x { p2(p.x, p.y + off) } else { p2(p.x + off, p.y) };
            let q = order(steps(max_along)).into_iter().map(|m| if long_x { p2(base.x + m, base.y) } else { p2(base.x, base.y + m) }).find(|q| last.is_none_or(|x:f32|along(*q)-x<=spacing+0.01) && ok(*q, &acc));
            if let Some(q) = q {
                last=Some(along(q));
                worst = worst.max(if long_x { (q.x - p.x).abs() } else { (q.y - p.y).abs() });
                acc.push(q);
            }
            out.push(q);
        }
        (out, worst)
    };
    let mut best: Option<(Vec<Option<P2>>, f32)> = None;
    let mut most: Option<(Vec<Option<P2>>, usize)> = None;
    for off in order(steps(max_side)) {
        if best.as_ref().is_some_and(|(_, w)| off.abs() >= *w - 1e-3) {
            break;
        }
        let (line, worst) = try_side(off);
        let n = line.iter().filter(|q| q.is_some()).count();
        if n == pts.len() {
            if best.as_ref().is_none_or(|(_, w)| worst < *w - 1e-3) {
                best = Some((line, worst));
            }
        } else if most.as_ref().is_none_or(|(_, m)| n > *m) {
            most = Some((line, n));
        }
    }
    best.map(|b| b.0).or_else(|| most.map(|m| m.0)).unwrap_or_else(|| vec![None; pts.len()])
}

/// [`move_diffuser`] along the line only (`along_x`): the smallest move, + before -.
fn move_along(p: P2, r: &PlanRoom, heads: &[P2], placed: &[P2], fire: &[FireLine], neck: f32, along_x: bool) -> Option<P2> {
    let ok = |q: P2| {
        inside_edge(q, r)
            && !heads.iter().any(|h| overlaps(q, *h, HEAD_GAP_MM))
            && !placed.iter().any(|o| overlaps(q, *o, DIFFUSER_GAP_MM))
            && clear_of_fire(q, neck * 0.5, fire)
    };
    let steps = (r.w().max(r.d()) / 50.0).ceil() as usize;
    for k in 0..=steps {
        for sgn in [1.0, -1.0] {
            let off = sgn * 50.0 * k as f32;
            let q = if along_x { p2(p.x + off, p.y) } else { p2(p.x, p.y + off) };
            if ok(q) {
                return Some(q);
            }
        }
    }
    None
}

/// Tallest duct `airflow::suggest` gives at `h0` for any airflow a piece of a zone can
/// carry: `cmh_each` x 1 .. n up to the zone's airflow (a smaller airflow may need a
/// taller duct), or the zone airflow alone when `cmh_each` is not positive.
pub fn tallest_duct(zone_cmh: f32, cmh_each: f32, h0: f32) -> f32 {
    let lim = airflow::Limits::default();
    if zone_cmh <= 0.0 {
        return 0.0;
    }
    if !(cmh_each.is_finite() && cmh_each > 0.0) {
        return airflow::suggest(zone_cmh as f64, h0, &lim).1;
    }
    let n = ((zone_cmh / cmh_each) - 1e-3).ceil().max(1.0) as usize;
    (1..=n).map(|k| airflow::suggest(((k as f32 * cmh_each).min(zone_cmh)) as f64, h0, &lim).1).fold(0.0f32, f32::max)
}

/// Height rules (A3): try `h0` = 400 .. 200 for the first that leaves the ceiling at
/// least 2400 mm, otherwise the one with the highest ceiling. Hd is [`tallest_duct`] of
/// every zone.
pub fn choose_heights(height_mm: f32, zone_cmh: &[f32], cmh_each: f32) -> Heights {
    let mut best: Option<Heights> = None;
    for h0 in [400.0f32, 350.0, 300.0, 250.0, 200.0] {
        let hd = zone_cmh.iter().map(|q| tallest_duct(*q, cmh_each, h0)).fold(0.0f32, f32::max);
        let hs = heights_with(height_mm, h0, hd);
        if hs.ceiling >= 2400.0 {
            return hs;
        }
        if best.is_none_or(|b| hs.ceiling > b.ceiling) {
            best = Some(hs);
        }
    }
    best.unwrap_or_else(|| heights_with(height_mm, 400.0, 0.0))
}

/// Services stacked over fixtures hung at `c` in a storey of `h` (1.6): fire c + 150,
/// duct bottom c + 300 (centre c + 300 + Hd/2), tray H - 250, chilled water c - 200,
/// drain 150. Each system that does not fit under the tray (ducts need H >= c + 700 + Hd,
/// fire pipes H >= c + 550, trays H >= c + 400) is named with the storey it needs.
pub fn stack_heights(h: f32, c: f32, h0: f32, hd: f32) -> StackedHeights {
    let hs = Heights { h0, hd, tray: h - 250.0, duct: c + 300.0 + hd * 0.5, fire: c + 150.0, ceiling: c, hydronic: c - 200.0, drain: 150.0 };
    let need = |what: &str, n: f32| (h + 0.5 < n).then(|| format!("{what} 공간 부족: 기구 높이 {c:.0} mm에서 필요한 층고 {n:.0} mm, 지금 층고 {h:.0} mm"));
    StackedHeights { hs, duct: if hd > 0.0 { need("덕트", c + 700.0 + hd) } else { None }, fire: need("소화배관", c + 550.0), tray: need("트레이", c + 400.0) }
}

/// [`stack_heights`]: the heights and, per system, why it has no room (`None` = fits).
#[derive(Clone, Debug, PartialEq)]
pub struct StackedHeights {
    pub hs: Heights,
    pub duct: Option<String>,
    pub fire: Option<String>,
    pub tray: Option<String>,
}

fn heights_with(h: f32, h0: f32, hd: f32) -> Heights {
    let ceiling = h - 700.0 - hd;
    Heights { h0, hd, tray: h - 250.0, duct: h - 400.0 - hd * 0.5, fire: h - 550.0 - hd, ceiling, hydronic: ceiling - 200.0, drain: 150.0 }
}

/// Ceiling problems: below 2400 a warning, below 2100 critical (`CEILING_LOW`).
pub fn ceiling_issues(hs: &Heights) -> Vec<PlanIssue> {
    if hs.ceiling < 2100.0 {
        vec![PlanIssue { code: "CEILING_LOW", message: format!("천장 높이 {:.0} mm < 2100 mm (덕트 높이 {:.0} mm)", hs.ceiling, hs.hd), critical: true }]
    } else if hs.ceiling < 2400.0 {
        vec![PlanIssue { code: "CEILING_LOW", message: format!("천장 높이 {:.0} mm < 2400 mm (덕트 높이 {:.0} mm)", hs.ceiling, hs.hd), critical: false }]
    } else {
        Vec::new()
    }
}

/// Can a `size` x `size` light go at `q` in room `r`: inside the edge, off the heads, the
/// diffusers and the other lights (`(centre, size)`), and its cable drop clear of `lines`
/// (fire pipes, and ducts once they are routed) by half the line + 50 mm?
fn light_spot_ok(q: P2, size: f32, r: &PlanRoom, heads: &[P2], diffusers: &[P2], lights: &[(P2, f32)], lines: &[FireLine]) -> bool {
    let edge = EDGE_MM - (600.0 - size) * 0.5;
    q.x - r.a.x >= edge - 0.01
        && r.b.x - q.x >= edge - 0.01
        && q.y - r.a.y >= edge - 0.01
        && r.b.y - q.y >= edge - 0.01
        && !diffusers.iter().any(|o| overlaps(q, *o, (size + 600.0) * 0.5 + 50.0))
        && !lights.iter().any(|(o, s)| overlaps(q, *o, (size + s) * 0.5 + 50.0))
        && !heads.iter().any(|h| overlaps(q, *h, HEAD_GAP_MM - (600.0 - size) * 0.5))
        && clear_of_fire(q, LIGHT_DROP_HALF_MM, lines)
}

/// The points of room `r` on a 100 mm grid, nearest to `near` first.
fn room_grid_near(r: &PlanRoom, near: P2) -> Vec<P2> {
    let nxg = (r.w() / 100.0).floor() as usize;
    let nyg = (r.d() / 100.0).floor() as usize;
    let mut pts: Vec<P2> = (0..=nyg).flat_map(|j| (0..=nxg).map(move |i| (i, j))).map(|(i, j)| p2(r.a.x + i as f32 * 100.0, r.a.y + j as f32 * 100.0)).collect();
    pts.sort_by(|p, q| p.dist(near).total_cmp(&q.dist(near)));
    pts
}

/// Fixtures of one room: heads, diffusers (none in a mechanical room) and lights.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RoomFixtures {
    pub heads: Vec<P2>,
    pub diffusers: Vec<P2>,
    /// Original cell centres, for stable AHU assignment after obstacle avoidance.
    diffuser_cells: Vec<P2>,
    /// 600 x 600 lights.
    pub lights: Vec<P2>,
    /// 300 x 300 lights, used when a room has no room for a 600 x 600 one.
    pub small_lights: Vec<P2>,
    pub issues: Vec<PlanIssue>,
    /// 2d 2.2: the grid cells (centre, 2g 5.2: half width and half depth as the layout
    /// wrote them) where a diffuser could not go.
    pub missing_diffusers: Vec<(P2, f32, f32)>,
    pub planned_diffusers: usize,
    /// The diffuser grid needs cells under 1200 mm (only when `cap_cells` is false):
    /// no diffusers were placed and the plan must fail with this reason.
    pub grid_err: Option<String>,
}

/// How [`room_fixtures`] places one room.
#[derive(Clone, Copy, Debug)]
pub struct FixtureOpts<'a> {
    pub cmh_each: f32,
    pub spacing: f32,
    /// Fire pipes already on the level; diffuser necks and light drops keep clear of them.
    pub fire: &'a [FireLine],
    /// When the grid needs cells under 1200 mm, place the most diffusers that keep
    /// 1200 mm (at least one) and report the shortfall instead of failing.
    pub cap_cells: bool,
    /// Heads already in the room: kept, none added, and the diffusers and lights keep
    /// off them instead of off a new grid.
    pub heads: Option<&'a [P2]>,
    /// Diffusers already in the room: kept, none added; the lights keep off them.
    pub diffusers: Option<&'a [P2]>,
}

/// Lay out the fixtures of one room (A3): heads on a grid no coarser than 2970 mm,
/// diffusers for the room's required air moved off the heads and the fire pipes
/// ([`move_diffuser`]), one light per diffuser (one in a mechanical room) kept off the
/// heads, diffusers and fire pipes. A light with no spot next to its diffuser is looked
/// for over the room on a 100 mm grid; a room that still has no light gets one 300 x 300
/// light when there is room for it.
pub fn room_fixtures(r: &PlanRoom, o: &FixtureOpts) -> RoomFixtures {
    let mut out = RoomFixtures::default();
    let heads: Vec<P2> = match o.heads {
        Some(h) => h.to_vec(),
        None => {
            out.heads = head_grid(r);
            out.heads.clone()
        }
    };
    let old_diffusers: Vec<P2> = o.diffusers.map(|d| d.to_vec()).unwrap_or_default();
    if !r.mech && o.diffusers.is_none() {
        let (w, d) = (r.w(), r.d());
        let (mut nx, mut ny) = diffuser_grid(w, d, r.required_cmh, o.cmh_each, o.spacing, r.corridor);
        let (cw, ch) = (w / nx as f32, d / ny as f32);
        if cw < MIN_CELL_MM || ch < MIN_CELL_MM {
            if !o.cap_cells {
                out.grid_err = Some(format!("{}: 디퓨저 칸 {cw:.0} x {ch:.0} mm, 한 변이 1200 mm 미만 ({nx}x{ny}개)", r.name));
                return out;
            }
            nx = ((w / MIN_CELL_MM).floor() as usize).clamp(1, nx.max(1));
            ny = ((d / MIN_CELL_MM).floor() as usize).clamp(1, ny.max(1));
            out.issues.push(PlanIssue {
                code: "DIFFUSER_CELL_SMALL",
                message: format!(
                    "{}: 디퓨저 칸이 1200 mm 미만이 되어 {}개만 설치 (필요 {:.0}, 설치 {:.0} CMH)",
                    r.name,
                    nx * ny,
                    r.required_cmh,
                    (nx * ny) as f32 * o.cmh_each
                ),
                critical: false,
            });
        }
        let (cw, ch) = (w / nx as f32, d / ny as f32);
        let neck = neck_mm(o.cmh_each);
        // one line of the grid along the room's long side at a time, so a line that has
        // to move sideways moves as a whole and one duct branch still feeds it
        let long_x = w >= d;
        let (lines, per) = if long_x { (ny, nx) } else { (nx, ny) };
        let (side_cell, along_cell) = if long_x { (ch, cw) } else { (cw, ch) };
        for j in 0..lines {
            let pts: Vec<P2> = (0..per)
                .map(|i| if long_x { (i, j) } else { (j, i) })
                .map(|(i, j)| p2(r.a.x + (i as f32 + 0.5) * cw, r.a.y + (j as f32 + 0.5) * ch))
                .collect();
            let line = place_line(&pts, r, &heads, &out.diffusers, o.fire, neck, long_x, side_cell * 0.5, along_cell * 0.5, o.spacing);
            out.planned_diffusers += pts.len();
            for (p, q) in pts.iter().zip(line) {
                if q.is_none() {
                    out.missing_diffusers.push((*p, cw * 0.5, ch * 0.5));
                }
                match q {
                    Some(q) => {out.diffusers.push(q);out.diffuser_cells.push(*p);},
                    None => out.issues.push(PlanIssue {
                        code: "FIXTURE_NO_ROOM",
                        message: format!("{}: ({:.0}, {:.0}) 디퓨저 간격과 헤드, 소화배관 이격을 함께 만족하는 자리가 없음", r.name, p.x, p.y),
                        critical: true,
                    }),
                }
            }
        }
    }
    // lights: (size, centre) pairs keep a gap of half the sizes + 50 mm
    let all_diffusers: Vec<P2> = out.diffusers.iter().chain(old_diffusers.iter()).copied().collect();
    let light_ok = |q: P2, size: f32, lights: &[(P2, f32)]| light_spot_ok(q, size, r, &heads, &all_diffusers, lights, o.fire);
    let grid_near = |near: P2| room_grid_near(r, near);
    let mut lights: Vec<(P2, f32)> = Vec::new();
    let wanted: Vec<P2> = if r.mech {
        vec![p2(r.a.x + r.w() * 0.5, r.a.y + 0.7 * r.d())]
    } else if o.diffusers.is_some() {
        old_diffusers.clone()
    } else {
        out.diffusers.clone()
    };
    let offsets = [(750.0, 0.0), (-750.0, 0.0), (0.0, 750.0), (0.0, -750.0), (1200.0, 0.0), (-1200.0, 0.0), (0.0, 1200.0), (0.0, -1200.0)];
    let mut unplaced = 0usize;
    for dp in wanted.iter().copied() {
        let first: Vec<P2> = if r.mech { vec![dp] } else { offsets.iter().map(|(ox, oy)| p2(dp.x + ox, dp.y + oy)).collect() };
        let spot = first.into_iter().find(|&q| light_ok(q, 600.0, &lights)).or_else(|| grid_near(dp).into_iter().find(|&q| light_ok(q, 600.0, &lights)));
        match spot {
            Some(q) => lights.push((q, 600.0)),
            None => unplaced += 1,
        }
    }
    if lights.is_empty() && !wanted.is_empty() {
        let c = p2((r.a.x + r.b.x) * 0.5, (r.a.y + r.b.y) * 0.5);
        if let Some(q) = grid_near(c).into_iter().find(|&q| light_ok(q, 300.0, &lights)) {
            lights.push((q, 300.0));
            unplaced -= 1;
            out.issues.push(PlanIssue { code: "LIGHT_SMALL", message: format!("{}: 600 x 600 조명 자리가 없어 300 x 300 조명 1개", r.name), critical: false });
        }
    }
    if unplaced > 0 {
        out.issues.push(PlanIssue { code: "LIGHT_NO_ROOM", message: format!("{}: 조명 {unplaced}개를 놓을 자리가 없음", r.name), critical: false });
    }
    for (q, s) in lights {
        if s < 600.0 {
            out.small_lights.push(q);
        } else {
            out.lights.push(q);
        }
    }
    out
}

fn check_spec(s: &LevelSpec) -> Vec<String> {
    let mut errs = Vec::new();
    if !(s.width_mm.is_finite() && s.width_mm >= 4000.0) || !(s.depth_mm.is_finite() && s.depth_mm >= 4000.0) {
        errs.push(format!("층 너비/깊이는 4000 mm 이상이어야 함 (너비 {:.0}, 깊이 {:.0})", s.width_mm, s.depth_mm));
    }
    if !(1..=10).contains(&s.rooms_x) {
        errs.push(format!("rooms_x {}: 1~10이어야 함", s.rooms_x));
    }
    if !(1..=8).contains(&s.rooms_y) {
        errs.push(format!("rooms_y {}: 1~8이어야 함", s.rooms_y));
    }
    if !(s.corridor_mm.is_finite() && s.corridor_mm >= 0.0) {
        errs.push(format!("복도 폭 {:.0} mm: 0 이상이어야 함", s.corridor_mm));
    }
    if !(s.height_mm.is_finite() && s.height_mm > 0.0) {
        errs.push(format!("층고 {:.0} mm: 0보다 커야 함", s.height_mm));
    }
    if s.services {
        if !(s.spacing_mm.is_finite() && s.spacing_mm >= 1000.0) {
            errs.push(format!("디퓨저 간격 {:.0} mm: 1000 mm 이상이어야 함", s.spacing_mm));
        }
        if !(s.cmh_per_terminal.is_finite() && s.cmh_per_terminal > 0.0) {
            errs.push(format!("디퓨저 풍량 {:.1} CMH: 0보다 커야 함", s.cmh_per_terminal));
        }
    }
    errs
}

const COLUMN_MM: f32 = 500.;
const WIDTH_STEPS_PER_MM: f32 = 10.;

fn box_load(s: &LevelSpec, a: P2, b: P2, usage: RoomUsageKind) -> crate::hvacload::RoomLoadResult {
    let outside = (b.x - a.x)
        * ((a.y.abs() < 0.01) as i32 + ((s.depth_mm - b.y).abs() < 0.01) as i32) as f32
        + (b.y - a.y)
            * ((a.x.abs() < 0.01) as i32 + ((s.width_mm - b.x).abs() < 0.01) as i32) as f32;
    room_load_for_box(
        usage,
        b.x - a.x,
        b.y - a.y,
        s.height_mm,
        crate::hvacload::Envelope::planned(outside * s.height_mm * 1e-6),
        crate::hvacload::LoadInputs::for_room(&s.engineering, usage),
    )
}

// The existing room area contract measures centre lines. Compute usable
// floor space separately so a wall and a column are never deducted twice.
// Generated columns are disjoint (the minimum bay is 2500 mm).
fn clear_area(s: &LevelSpec, bay: f32, a: P2, b: P2) -> f64 {
    let offset = |gap: f32| f64::from(if gap.abs() < 0.02 { EXT_T } else { INT_T }) * 0.5;
    let x0 = f64::from(a.x) + offset(a.x);
    let y0 = f64::from(a.y) + offset(a.y);
    let x1 = f64::from(b.x) - offset(s.width_mm - b.x);
    let y1 = f64::from(b.y) - offset(s.depth_mm - b.y);
    let overlap = |lo: f64, hi: f64, c: f32| {
        let half = f64::from(COLUMN_MM) * 0.5;
        (hi.min(f64::from(c) + half) - lo.max(f64::from(c) - half)).max(0.)
    };
    let occupied = columns(s.rooms_x, bay, s.depth_mm)
        .into_iter()
        .map(|c| overlap(x0, x1, c.x) * overlap(y0, y1, c.y))
        .sum::<f64>();
    ((x1 - x0) * (y1 - y0) - occupied) / 1e6
}

fn ahu_depth(cmh: f32) -> f32 {
    (((cmh / 9000. / 1.2) * 1000. / 50.).ceil() * 50.).clamp(900., 3000.)
}
fn ahu_y(rd: f32, depth: f32) -> f32 {
    (rd - INT_T * 0.5 - 900. - depth * 0.5).min(2200.)
}

// A smaller room can lose a feasible grid when a cell falls below
// MIN_CELL_MM. Search each possible column count independently. For a
// fixed count the required rows, air and AHU depth never increase as
// the partition moves east. Check the lower cell limit after locating
// the first passing tenth of a millimetre (the dimension report unit).
fn minimum_plant(
    s: &LevelSpec,
    room: &PlanRoom,
    mx: f32,
    other: usize,
    limit: f32,
) -> Option<(f32, f32)> {
    let depth = room.d();
    let position = |step: u32| {
        let plant = step as f32 / WIDTH_STEPS_PER_MM;
        let a = p2(mx + plant, room.a.y);
        (
            plant,
            room.b.x - a.x,
            box_load(s, a, room.b, room.usage).supply_cmh,
        )
    };
    let count = |v: f32, each: f32| (f64::from(v) / f64::from(each)).ceil().max(1.) as usize;
    let start = (MECH_W_MM * WIDTH_STEPS_PER_MM) as u32;
    let mut best = None;
    let max_step = (limit * WIDTH_STEPS_PER_MM).ceil() as u32;
    let max_nx = (room.w() / MIN_CELL_MM).floor() as usize;
    let min_ny = count(depth, s.spacing_mm);
    let min_nx = count(position(max_step).1, s.spacing_mm);
    for nx in min_nx..=max_nx {
        let feasible = |step| {
            let (plant, w, q) = position(step);
            if count(w, s.spacing_mm) > nx {
                return false;
            }
            let ny = min_ny.max(count(q, s.cmh_per_terminal).div_ceil(nx));
            if depth / (ny as f32) < MIN_CELL_MM {
                return false;
            }
            let zone = (other.saturating_add(nx.saturating_mul(ny))) as f32 * s.cmh_per_terminal;
            let d = ahu_depth(zone);
            if zone > ZONE_MAX_CMH + 0.01 || depth < 2200. + d * 0.5 + 900. {
                return false;
            }
            // The 600 mm panel strip only faces the AHU when their
            // y projections overlap. Keep the existing 900 mm aisle.
            let across = (depth - 1800. - ahu_y(depth, d)).abs() < 300. + d * 0.5;
            !across || plant - 250. - 125. - (2000. + 2600. * 0.5) >= PANEL_FRONT_MM
        };
        let mut hi = best.unwrap_or(max_step);
        if !feasible(hi) {
            continue;
        }
        let mut lo = start;
        while hi > lo + 1 {
            let mid = lo + (hi - lo) / 2;
            if feasible(mid) {
                hi = mid
            } else {
                lo = mid
            }
        }
        let (_, w, _) = position(hi);
        if w >= ROOM_MIN_MM && w / (nx as f32) >= MIN_CELL_MM {
            best = Some(hi);
        }
    }
    let step = best?;
    let (plant, _, _) = position(step);
    let (_, w, q) = position(step - 1);
    let (nx, ny) = diffuser_grid(w, depth, q, s.cmh_per_terminal, s.spacing_mm, false);
    Some((plant, (other + nx * ny) as f32 * s.cmh_per_terminal))
}

/// Lay out one level (A3). Nothing is changed; errors carry the numbers that broke a rule.
pub fn plan_level(s: &LevelSpec) -> Result<LevelPlan, Vec<String>> {
    let errs = check_spec(s);
    if !errs.is_empty() {
        return Err(errs);
    }
    let (w, dpt, rx, ry) = (s.width_mm, s.depth_mm, s.rooms_x, s.rooms_y);
    let (bands, rd) = bands(dpt, ry, s.corridor_mm);
    let bay_w = w / rx as f32;
    let mut notes = Vec::new();
    if ry == 1 && s.corridor_mm > 0.0 {
        notes.push("rooms_y=1이라 복도를 만들지 않음".to_string());
    } else if ry >= 2 && s.corridor_mm <= 0.0 {
        notes.push("복도 폭 0: 실을 복도 없이 쌓음".to_string());
    }
    if bay_w < ROOM_MIN_MM || rd < ROOM_MIN_MM {
        return Err(vec![format!(
            "실 크기 {bay_w:.0} x {rd:.0} mm: 가로와 세로 모두 {ROOM_MIN_MM:.0} mm 이상이어야 함 (너비 {w:.0} / {rx}, (깊이 {dpt:.0} - 복도) / {ry})"
        )]);
    }
    if !s.services {
        let rooms = layout_rooms(s, &bands, bay_w, &[])?;
        let (walls, doors) = layout_walls(s, &bands, &rooms, bay_w, &[]);
        return Ok(LevelPlan {
            width_mm: w,
            depth_mm: dpt,
            height_mm: s.height_mm,
            rd,
            walls,
            doors,
            columns: columns(rx, bay_w, dpt),
            rooms,
            zones: Vec::new(),
            fire_zones: Vec::new(),
            diffusers: Vec::new(),
            cmh_per_terminal: s.cmh_per_terminal,
            spacing_mm: s.spacing_mm,
            heads: Vec::new(),
            lights: Vec::new(),
            small_lights: Vec::new(),
            heights: heights_with(s.height_mm, 400.0, 0.0),
            issues: Vec::new(),
            notes,
            include_duct: false,
            include_pipe: false,
        });
    }
    // zones: the fewest that keep every zone within 18,000 CMH and 3,000 m2
    let mut last = String::new();
    let requested=s.engineering.0.get("room_limits");
    let width=requested.and_then(|v|v["mech_width_mm"].as_f64()).map(|v|v as f32);
    let mut expansion = vec![None; rx];
    let mut blocked = false;
    // After all possible zone splits, an overload due to rounding up
    // terminal ratings or spacing may use at most one more spacing bay.
    // Preserve an explicit width and the original thermal capacity check.
    let rest = bay_w - MECH_W_MM;
    let aligned_rest = ((rest / s.spacing_mm).ceil() - 1.) * s.spacing_mm;
    let can_expand = width.is_none() && s.include_duct && rest > ROOM_MIN_MM
        && bay_w >= MECH_SPLIT_MIN_BAY_MM;
    for (nz,aligned) in (1..=rx).map(|n|(n,false)).chain(can_expand.then_some((rx,true))) {
        if aligned && (blocked || expansion.iter().all(Option::is_none)) { break; }
        let bays = zone_bays(rx, nz);
        let mut mechs = Vec::new();
        let mut bad = None;
        for &b in &bays {
            match mech_room(bay_w, b) {
                Ok((x,w,n)) => {
                    let desired = width.or_else(|| expansion[mechs.len()].map(|(mw,_,_)|mw)).unwrap_or(w);
                    let leftover=n as f32 * bay_w-desired;
                    if desired<MECH_W_MM || leftover<0. || (leftover>0. && leftover<ROOM_MIN_MM) || (w<n as f32*bay_w && leftover<ROOM_MIN_MM) {
                        return Err(vec![format!("기계실 지정 폭 {desired:.1} mm, 사용 가능 폭 {:.1} mm, 남은 실 폭 {leftover:.1} mm, 일반실은 최소 {ROOM_MIN_MM:.0} mm 필요", n as f32*bay_w)]);
                    }
                    mechs.push((x,desired,n))
                },
                Err(e) => {
                    bad = Some(e);
                    break;
                }
            }
        }
        if let Some(e) = bad {
            last = e;
            continue;
        }
        let rooms = layout_rooms(s, &bands, bay_w, &mechs)?;
        // every zone needs a room left to condition once its mechanical room is cut out
        for (q, &(b0, b1)) in bays.iter().enumerate() {
            let (x0, x1) = (b0 as f32 * bay_w, b1 as f32 * bay_w);
            let inz = |r: &&PlanRoom| {
                let c = (r.a.x + r.b.x) * 0.5;
                c >= x0 - 0.01 && c < x1 - 0.01
            };
            let all = rooms.iter().filter(|r| !r.corridor).filter(inz).count();
            let kept = rooms.iter().filter(|r| !r.corridor && !r.mech).filter(inz).count();
            if kept == 0 {
                return Err(vec![format!(
                    "구역 {nz}개 중 구역 {}: 공조할 실이 남지 않음 (실 {all}개가 모두 기계실, 베이 폭 {bay_w:.0} mm, 실 {}x{}개)",
                    q + 1,
                    s.rooms_x,
                    s.rooms_y
                )]);
            }
        }
        let mut heads: Vec<Fixture> = Vec::new();
        let mut diffusers: Vec<Fixture> = Vec::new();
        let mut lights: Vec<Fixture> = Vec::new();
        let mut small_lights: Vec<Fixture> = Vec::new();
        let mut issues: Vec<PlanIssue> = Vec::new();
        let zone_of = |x: f32| bays.iter().position(|&(b0, b1)| x >= b0 as f32 * bay_w - 0.01 && x < b1 as f32 * bay_w - 0.01).unwrap_or(bays.len() - 1);
        for (ri, r) in rooms.iter().enumerate() {
            let f = room_fixtures(r, &FixtureOpts { cmh_each: s.cmh_per_terminal, spacing: s.spacing_mm, fire: &[], cap_cells: false, heads: None, diffusers: None });
            if let Some(e) = f.grid_err {
                return Err(vec![e]);
            }
            issues.extend(f.issues);
            small_lights.extend(f.small_lights.iter().map(|&p| Fixture { p, room: ri, zone: zone_of(p.x), fire_zone: 0 }));
            heads.extend(f.heads.iter().map(|&p| Fixture { p, room: ri, zone: zone_of(p.x), fire_zone: 0 }));
            diffusers.extend(f.diffusers.iter().zip(&f.diffuser_cells).map(|(&p,cell)| Fixture { p, room: ri, zone: zone_of(cell.x), fire_zone: 0 }));
            lights.extend(f.lights.iter().map(|&p| Fixture { p, room: ri, zone: zone_of(p.x), fire_zone: 0 }));
        }
        let mut zones = Vec::new();
        let mut over = Vec::new();
        for (q, &(b0, b1)) in bays.iter().enumerate() {
            let (x0, x1) = (b0 as f32 * bay_w, b1 as f32 * bay_w);
            let cmh = diffusers.iter().filter(|f| f.zone == q).count() as f32 * s.cmh_per_terminal;
            let area = (x1 - x0) * dpt / 1e6;
            if cmh > ZONE_MAX_CMH + 0.01 || area > ZONE_MAX_M2 + 0.01 {
                over.push(format!("구역 {} {cmh:.0} CMH / {area:.0} m2", q + 1));
                if !aligned && nz==rx && area<=ZONE_MAX_M2 && can_expand {
                    // Changing a partition must not conceal a thermal overload.
                    let assigned=|r:&&PlanRoom|!r.mech && !r.corridor && r.a.x>=x0-0.01 && r.b.x<=x1+0.01;
                    let heat: f32=rooms.iter().filter(assigned).map(|r|r.required_cmh).sum();
                    let hall=diffusers.iter().filter(|f|f.zone==q && rooms[f.room].corridor).count() as f32*s.cmh_per_terminal;
                    if heat + hall <= ZONE_MAX_CMH {
                        let target = rooms.iter().enumerate().find(|(_,r)| assigned(r) && r.a.y.abs()<0.01);
                        let candidate = target.and_then(|(ri,r)| {
                            let other = diffusers.iter().filter(|f| f.zone==q && f.room!=ri).count();
                            let limit = bay_w - aligned_rest.max(ROOM_MIN_MM);
                            minimum_plant(s,r,mechs[q].0,other,limit)
                        });
                        if let Some((mw,prev))=candidate {
                            expansion[q]=Some((mw,prev,cmh));
                        } else {
                            blocked=true;
                            if let Some((ri,r))=target {
                                // Retain the auditable lower bound even when no
                                // partition in the allowed interval can succeed.
                                let other=diffusers.iter().filter(|f| f.zone==q && f.room!=ri).count();
                                let kept=aligned_rest.max(ROOM_MIN_MM);
                                let cells=|d:f32| (f64::from(d)/f64::from(s.spacing_mm)).ceil() as usize;
                                let lower=(other+cells(kept)*cells(r.d())) as f32*s.cmh_per_terminal;
                                over.push(format!("구역 {} 기계실 확대 불가. 인접 실 폭 최소 {kept:.1} mm, 한 열 축소 가정 격자 하한 {lower:.0} CMH (적용 안 함). 디퓨저 칸 최소 {MIN_CELL_MM:.0} mm, 분전반 전면 {PANEL_FRONT_MM:.0} mm, AHU 용량을 함께 만족할 폭이 없음",q+1));
                            } else {
                                over.push(format!("구역 {} 기계실 확대 불가. 조정할 인접 실이 없음",q+1));
                            }
                        }
                    } else {
                        blocked = true;
                        // A counterfactual lower bound, never an accepted layout.
                        // One more spacing column can go to the plant only in
                        // the first row. Normal rooms elsewhere keep their size.
                        let grid = rooms.iter().filter(assigned).map(|r| {
                            let width = if r.a.y.abs() < 0.01 { aligned_rest } else { r.w() };
                            (width / s.spacing_mm).ceil() * ((r.b.y - r.a.y) / s.spacing_mm).ceil()
                        }).sum::<f32>();
                        let lower = grid * s.cmh_per_terminal + hall;
                        over.push(format!("구역 {} 일반실 필요 풍량과 복도 배정량 합 {:.1} CMH가 한도 초과. 기계실 확대 불가. 한 열 축소 가정 격자 하한 {lower:.0} CMH (적용 안 함)", q + 1, heat + hall));
                    }
                }
            }
            // chilled water of the zone's rooms; a corridor counts by the length in the zone
            let chw_lpm: f32 = rooms
                .iter()
                .enumerate()
                .filter(|(_,r)| !r.mech)
                .map(|(idx,r)| {
                    // A shared corridor is served in proportion to its diffusers,
                    // as in mepnet::terminal_lpm. Room areas alone can split a cell.
                    let (all,own)=diffusers.iter().filter(|f|f.room==idx)
                        .fold((0usize,0usize),|(n,m),f|(n+1,m+usize::from(f.zone==q)));
                    let share = if all>0 {own as f32 / all as f32}
                        else {((r.b.x.min(x1) - r.a.x.max(x0)) / r.w()).max(0.0)};
                    r.chw_lpm * share
                })
                .sum::<f32>()
                + 0.0; // an empty sum is -0.0
            let (mx, mw, _) = mechs[q];
            let ahu_d = ahu_depth(cmh);
            zones.push(PlanZone {
                x0,
                x1,
                mech_x: mx,
                mech_w: mw,
                // The door clearance starts at the corridor wall face.
                // Keep the centreline feasibility check below and offset the
                // equipment by at most half the wall thickness in a short bay.
                ahu: p2(mx + 2000.0, ahu_y(rd, ahu_d)),
                ahu_w: 2600.0,
                ahu_d,
                cmh,
                chw_lpm,
                panel: p2(mx + mw - 250.0, rd - 1800.0),
                chw_supply_riser: p2(mx + 900.0, rd - 600.0),
                chw_return_riser: p2(mx + 1200.0, rd - 600.0),
                drain_riser: p2(mx + 1500.0, rd - 600.0),
                fire_zone: 0,
            });
        }
        if !over.is_empty() {
            last = format!("구역 {nz}개: {}", over.join(", "));
            continue;
        }
        let mech_area: f32=mechs.iter().map(|m|m.1*rd/1e6).sum();
        let original=mech_room(bay_w,(0,rx)).map(|m|m.1*rd/1e6).unwrap_or(0.);
        if aligned || width.is_some() || nz>1 || bay_w<MECH_SPLIT_MIN_BAY_MM {
            notes.push(format!("기계실 {}개, {}. AHU당 최대 {ZONE_MAX_CMH:.0} CMH, {ZONE_MAX_M2:.0} m2. 한 구역 기본안 대비 기계실 {original:.2} -> {mech_area:.2} m2, 나머지 공간 {:.2} -> {:.2} m2 (복도 포함, 층별). 일반실 {}개.",
                nz,if width.is_some(){"지정 폭 유지"}else{"자동 배치"},w*dpt/1e6-original,w*dpt/1e6-mech_area,rooms.iter().filter(|r|!r.corridor&&!r.mech).count()));
        }
        for (i,&(mx,mw,_)) in mechs.iter().enumerate() {
            if !aligned && width.is_none() { break; }
            let Some(r) = rooms.iter().find(|r| !r.mech && !r.corridor && r.a.y.abs()<0.01 && (r.a.x-mx-mw).abs()<0.02) else { continue };
            let clear=clear_area(s,bay_w,r.a,r.b);
            if let Some((_,prev,base))=expansion[i] {
                let before=clear_area(s,bay_w,p2(mx+MECH_W_MM,r.a.y),r.b);
                notes.push(format!("구역 {} 자동 기계실 폭 {MECH_W_MM:.1} -> {mw:.1} mm, 인접 실 폭 {rest:.1} -> {:.1} mm, 면적 {:.2} -> {:.2} m2. 벽·기둥 공제 후 {before} -> {clear} m2. 기본 배치 {base:.0} CMH가 AHU 용량 초과. 직전 {:.1} mm에서 {prev:.0} CMH, 최대 간격 {:.1} mm와 정격·설비 여유를 반영한 최소 폭에서 {:.0} CMH. 실 면적 확인 필요",i+1,r.w(),rest*rd/1e6,r.w()*rd/1e6,mw-1./WIDTH_STEPS_PER_MM,s.spacing_mm,zones[i].cmh));
            } else if width.is_some() {
                notes.push(format!("구역 {} 기계실 지정 폭 {mw:.1} mm 유지. 인접 실 경계 {:.5} m2, 벽·기둥 공제 후 {clear} m2",i+1,r.w()*rd/1e6));
            }
        }
        let mut errs = Vec::new();
        for (q, z) in zones.iter().enumerate() {
            let need = 2200.0 + z.ahu_d * 0.5 + 900.0;
            if rd < need {
                errs.push(format!("구역 {} AHU 깊이 {:.0} mm: 실 깊이 {rd:.0} mm < 2200 + {:.0}/2 + 900 = {need:.0} mm", q + 1, z.ahu_d, z.ahu_d));
            }
        }
        if !errs.is_empty() {
            return Err(errs);
        }
        // fire zones: AHU zones in order, at most 3,000 m2 each, one riser each
        let mut fire_zones: Vec<PlanFireZone> = Vec::new();
        let mut acc = 0.0f32;
        for q in 0..zones.len() {
            let area = (zones[q].x1 - zones[q].x0) * dpt / 1e6;
            if fire_zones.is_empty() || acc + area > ZONE_MAX_M2 + 0.01 {
                fire_zones.push(PlanFireZone { x0: zones[q].x0, x1: zones[q].x1, riser: p2(zones[q].mech_x + 500.0, rd - 600.0), heads: 0 });
                acc = 0.0;
            }
            acc += area;
            let k = fire_zones.len() - 1;
            fire_zones[k].x1 = zones[q].x1;
            zones[q].fire_zone = k;
        }
        for list in [&mut heads, &mut diffusers, &mut lights, &mut small_lights] {
            for f in list.iter_mut() {
                f.fire_zone = zones[f.zone].fire_zone;
            }
        }
        for f in &heads {
            fire_zones[f.fire_zone].heads += 1;
        }
        let zone_cmh: Vec<f32> = if s.include_duct { zones.iter().map(|z| z.cmh).collect() } else { Vec::new() };
        let heights = choose_heights(s.height_mm, &zone_cmh, s.cmh_per_terminal);
        issues.extend(ceiling_issues(&heights));
        let (walls, doors) = layout_walls(s, &bands, &rooms, bay_w, &mechs);
        issues.extend(mech_issues(&rooms, &mechs, &zones, &doors, bay_w));
        let corridors = bands.iter().filter(|b| matches!(b.0, Band::Corridor)).count();
        let back_to_back = bands.windows(2).filter(|w| matches!(w[0].0, Band::Rooms { .. }) && matches!(w[1].0, Band::Rooms { .. })).count();
        if corridors >= 2 {
            notes.push(format!("복도 {corridors}개: 맞붙은 실 줄 사이 {back_to_back}곳과 두 복도에 닿는 실에 출입 구획 문을 두어 모든 실이 주 출입문에서 닿게 함"));
        }
        for i in unreachable_rooms(&rooms, &walls, &doors) {
            issues.push(PlanIssue { code: "ROOM_UNREACHABLE", message: format!("{}: 주 출입문에서 문으로 닿지 않음", rooms[i].name), critical: true });
        }
        if !s.include_duct {
            notes.push("덕트 제외: AHU, 디퓨저, 냉온수 배관을 만들지 않음".to_string());
            diffusers.clear();
        }
        if !s.include_pipe {
            notes.push("배관 제외: 헤드, 소화·냉온수·응축수 배관과 배관 입상을 만들지 않음".to_string());
            heads.clear();
        }
        return Ok(LevelPlan {
            width_mm: w,
            depth_mm: dpt,
            height_mm: s.height_mm,
            rd,
            walls,
            doors,
            columns: columns(rx, bay_w, dpt),
            rooms,
            zones,
            fire_zones,
            diffusers,
            cmh_per_terminal: s.cmh_per_terminal,
            spacing_mm: s.spacing_mm,
            heads,
            lights,
            small_lights,
            heights,
            issues,
            notes,
            include_duct: s.include_duct,
            include_pipe: s.include_pipe,
        });
    }
    Err(vec![format!("구역을 {rx}개까지 나눠도 구역당 {ZONE_MAX_CMH:.0} CMH, {ZONE_MAX_M2:.0} m2 이하로 만들 수 없음 ({last})")])
}

fn columns(rx: usize, bay_w: f32, depth: f32) -> Vec<P2> {
    let mut out = Vec::new();
    for ix in 0..=rx {
        for y in [0.0, depth] {
            out.push(p2(ix as f32 * bay_w, y));
        }
    }
    out
}

/// Rooms of every band. `mechs[q]` is zone q's mechanical room (start x, width, bays),
/// placed in the first (bottom) row of rooms.
fn layout_rooms(s: &LevelSpec, bands: &[(Band, f32, f32)], bay_w: f32, mechs: &[(f32, f32, usize)]) -> Result<Vec<PlanRoom>, Vec<String>> {
    let word = s.usage.room_word();
    let mut rooms = Vec::new();
    let mut corridors = 0usize;
    let mut first_row = true;
    let ry_pairs = s.rooms_y.div_ceil(2);
    let mk = |a: P2, b: P2, name: String, usage: RoomUsageKind, mech: bool, corridor: bool| -> PlanRoom {
        let load = box_load(s, a, b, usage);
        PlanRoom { a, b, name, usage, mech, corridor, required_cmh: load.supply_cmh, chw_lpm: load.chilled_water_lpm }
    };
    for &(band, y0, y1) in bands {
        match band {
            Band::Corridor => {
                corridors += 1;
                let name = if corridors == 1 { "복도".to_string() } else { format!("복도 {corridors}") };
                rooms.push(mk(p2(0.0, y0), p2(s.width_mm, y1), name, RoomUsageKind::Lobby, false, true));
            }
            Band::Rooms { north, pair } => {
                let side = if north { "N" } else { "S" };
                let suffix = |ix: usize| {
                    if ry_pairs > 1 || s.rooms_y > 2 {
                        format!("{side}{}-{}", ix + 1, pair + 1)
                    } else {
                        format!("{side}{}", ix + 1)
                    }
                };
                // cuts in x: bay lines, with the mechanical rooms in the first row
                let mut ix = 0usize;
                while ix < s.rooms_x {
                    let x0 = ix as f32 * bay_w;
                    let mech = if first_row { mechs.iter().position(|m| (m.0 - x0).abs() < 0.5) } else { None };
                    match mech {
                        Some(q) => {
                            let (mx, mw, nb) = mechs[q];
                            let span_end = mx + nb as f32 * bay_w;
                            rooms.push(mk(p2(mx, y0), p2(mx + mw, y1), format!("기계실 {}", q + 1), RoomUsageKind::Mechanical, true, false));
                            if span_end - (mx + mw) > 0.5 {
                                let rest = span_end - (mx + mw);
                                if rest < ROOM_MIN_MM {
                                    return Err(vec![format!("기계실 옆 실 폭 {rest:.0} mm < {ROOM_MIN_MM:.0} mm")]);
                                }
                                rooms.push(mk(p2(mx + mw, y0), p2(span_end, y1), format!("{word} {}", suffix(ix)), s.usage.kind(), false, false));
                            }
                            ix += nb;
                        }
                        None => {
                            rooms.push(mk(p2(x0, y0), p2(x0 + bay_w, y1), format!("{word} {}", suffix(ix)), s.usage.kind(), false, false));
                            ix += 1;
                        }
                    }
                }
                first_row = false;
            }
        }
    }
    if let Some(limits)=s.engineering.0.get("room_limits"){
        let ordinary=rooms.iter().filter(|r|!r.corridor && !r.mech);
        let min=|k:&str|limits[k].as_f64().unwrap_or(0.);
        if let Some(named)=limits["area_by_room_m2"].as_object() {
            for (name, minimum) in named {
                let Some(room)=ordinary.clone().find(|r| &r.name==name) else {
                    return Err(vec![format!("필수 일반실 {name} 누락. 실 이름과 기계실 배치 확인 필요")]);
                };
                let area=(room.b.x-room.a.x) as f64*(room.b.y-room.a.y) as f64/1e6;
                if area<minimum.as_f64().unwrap_or(0.) {
                    return Err(vec![format!("{name} 계획 {area:.4} m2, 요구 최소 {minimum} m2. 기계실 확대 불가")]);
                }
            }
        }
        let count=ordinary.clone().count();
        if (count as f64)<min("min_rooms"){
            return Err(vec![format!("일반실 {count}개, 최소 {:.0}개 필요. 기계실로 전환할 여유 공간 부족",min("min_rooms"))]);
        }
        for r in ordinary {
            let (dx,dy)=((r.b.x-r.a.x) as f64,(r.b.y-r.a.y) as f64);
            let area=dx*dy/1e6;
            if let Some(required)=limits["min_clear_area_m2"].as_f64() {
                let clear=clear_area(s,bay_w,r.a,r.b);
                if clear < required {
                    return Err(vec![format!("{} 실 경계 {area:.5} m2, 벽·기둥 공제 후 {clear} m2, 요구 최소 {required} m2. 기계실 확대 불가",r.name)]);
                }
            }
            if dx<min("min_width_mm") || dy<min("min_depth_mm") || area<min("min_area_m2"){
                return Err(vec![format!("{} 공간 부족. 계획 {:.2} x {:.2} mm, {:.4} m2. 요구 최소 {:.2} x {:.2} mm, {:.4} m2. 기계실 확대 불가",r.name,dx,dy,area,min("min_width_mm"),min("min_depth_mm"),min("min_area_m2"))]);
            }
        }
    }
    Ok(rooms)
}

/// Smallest clear space in front of a panel (mm).
pub const PANEL_FRONT_MM: f32 = 900.0;

/// Warnings about the mechanical rooms: rooms they took whole, a main entrance that opens
/// into one, and a panel with less than [`PANEL_FRONT_MM`] clear in front of it (it faces
/// west, towards the AHU or the room's west wall).
fn mech_issues(rooms: &[PlanRoom], mechs: &[(f32, f32, usize)], zones: &[PlanZone], doors: &[PlanDoor], bay_w: f32) -> Vec<PlanIssue> {
    let mut out = Vec::new();
    let whole = mechs.iter().filter(|m| m.1 >= m.2 as f32 * bay_w - 0.5).count();
    if whole > 0 {
        out.push(PlanIssue {
            code: "MECH_WHOLE_ROOM",
            message: format!(
                "기계실 {}개 중 {whole}개가 남측 실을 통째로 차지함 (베이 폭 {bay_w:.0} mm < {MECH_SPLIT_MIN_BAY_MM:.0} mm, 실 {}개 중 공조 실 {}개)",
                mechs.len(),
                rooms.iter().filter(|r| !r.corridor).count(),
                rooms.iter().filter(|r| !r.corridor && !r.mech).count()
            ),
            critical: false,
        });
    }
    // the main entrance is the last door, on wall 0 (the south wall from x = 0)
    if let Some(main) = doors.last().filter(|d| d.wall == 0) {
        if let Some(r) = rooms.iter().find(|r| r.mech && main.d >= r.a.x - 0.5 && main.d <= r.b.x + 0.5 && r.a.y < 0.5) {
            out.push(PlanIssue { code: "MAIN_DOOR_MECH", message: format!("주 출입문 (x {:.0})이 {}로 열림", main.d, r.name), critical: false });
        }
    }
    for (q, z) in zones.iter().enumerate() {
        let front = z.panel.x - 125.0;
        let ahu_x1 = z.ahu.x + z.ahu_w * 0.5;
        let faces_ahu = (z.panel.y - z.ahu.y).abs() < 300.0 + z.ahu_d * 0.5 && ahu_x1 < front;
        let (gap, what) = if faces_ahu { (front - ahu_x1, "AHU 옆면") } else { (front - z.mech_x - INT_T * 0.5, "기계실 벽") };
        if gap < PANEL_FRONT_MM {
            out.push(PlanIssue { code: "PANEL_CLEARANCE", message: format!("구역 {} 분전반 앞 여유 {gap:.0} mm < {PANEL_FRONT_MM:.0} mm ({what})", q + 1), critical: false });
        }
    }
    out
}

/// Walls and doors. Rooms open onto their corridor in the middle of that wall; a
/// mechanical room's door is 1200 wide at `X + 2600`. The main entrance is on the south
/// wall in bay `floor(rooms_x / 2)`, in the middle of its part that is not a mechanical room.
fn layout_walls(s: &LevelSpec, bands: &[(Band, f32, f32)], rooms: &[PlanRoom], bay_w: f32, mechs: &[(f32, f32, usize)]) -> (Vec<PlanWall>, Vec<PlanDoor>) {
    let (w, d) = (s.width_mm, s.depth_mm);
    let mut walls = vec![
        PlanWall { a: p2(0.0, 0.0), b: p2(w, 0.0), t: EXT_T, wt: WallType::Ext300 },
        PlanWall { a: p2(w, 0.0), b: p2(w, d), t: EXT_T, wt: WallType::Ext300 },
        PlanWall { a: p2(w, d), b: p2(0.0, d), t: EXT_T, wt: WallType::Ext300 },
        PlanWall { a: p2(0.0, d), b: p2(0.0, 0.0), t: EXT_T, wt: WallType::Ext300 },
    ];
    let mut doors = Vec::new();
    // band boundaries
    let mut boundary: Vec<(f32, usize)> = Vec::new();
    for win in bands.windows(2) {
        let y = win[0].2;
        boundary.push((y, walls.len()));
        walls.push(PlanWall { a: p2(0.0, y), b: p2(w, y), t: INT_T, wt: WallType::Int200 });
    }
    // partitions between neighbouring rooms of a row
    let mut partitions: Vec<(usize, f32)> = Vec::new();
    for r in rooms.iter().filter(|r| !r.corridor) {
        if r.b.x < w - 0.5 {
            partitions.push((walls.len(), r.d()));
            walls.push(PlanWall { a: p2(r.b.x, r.a.y), b: p2(r.b.x, r.b.y), t: INT_T, wt: WallType::Int200 });
        }
    }
    // room doors on the corridor side
    let corridor_ys: Vec<(f32, f32)> = rooms.iter().filter(|r| r.corridor).map(|r| (r.a.y, r.b.y)).collect();
    if corridor_ys.is_empty() {
        // no corridor: a door in the middle of every partition, and one between each pair
        // of rows in the entrance bay, so every room (mechanical rooms too) can be reached
        // from the main entrance
        for &(wi, len) in &partitions {
            doors.push(PlanDoor { wall: wi, d: len * 0.5, w: 900.0, h: 2100.0 });
        }
        let x = (s.rooms_x / 2) as f32 * bay_w + bay_w * 0.5;
        for &(_, wi) in &boundary {
            doors.push(PlanDoor { wall: wi, d: x, w: 900.0, h: 2100.0 });
        }
    }
    // the entrance bay (the main door's bay)
    let bay = s.rooms_x / 2;
    let (b0, b1) = (bay as f32 * bay_w, (bay + 1) as f32 * bay_w);
    let in_bay = |r: &PlanRoom| r.a.x < (b0 + b1) * 0.5 && r.b.x > (b0 + b1) * 0.5;
    for r in rooms.iter().filter(|r| !r.corridor) {
        // every corridor side of the room; a room of the entrance bay between two
        // corridors opens onto both, so the corridors are joined (1.5)
        let sides: Vec<f32> = corridor_ys
            .iter()
            .filter_map(|&(c0, c1)| {
                if (r.b.y - c0).abs() < 0.5 {
                    Some(r.b.y)
                } else if (r.a.y - c1).abs() < 0.5 {
                    Some(r.a.y)
                } else {
                    None
                }
            })
            .collect();
        for (k, y) in sides.into_iter().enumerate() {
            if k > 0 && !in_bay(r) {
                break;
            }
            let Some(&(_, wi)) = boundary.iter().find(|(by, _)| (by - y).abs() < 0.5) else { continue };
            let (dx, dw) = if r.mech { (r.a.x + 2600.0, 1200.0) } else { ((r.a.x + r.b.x) * 0.5, 900.0) };
            doors.push(PlanDoor { wall: wi, d: dx, w: dw, h: 2100.0 });
        }
    }
    // with corridors, rows back to back (no corridor between) get a door in the entrance
    // bay, so the rows of the next corridor are reached (1.5)
    if !corridor_ys.is_empty() {
        let x = (b0 + b1) * 0.5;
        for (win, &(_, wi)) in bands.windows(2).zip(&boundary) {
            if matches!(win[0].0, Band::Rooms { .. }) && matches!(win[1].0, Band::Rooms { .. }) {
                doors.push(PlanDoor { wall: wi, d: x, w: 900.0, h: 2100.0 });
            }
        }
    }
    // main entrance
    let mech_end = mechs.iter().filter(|m| m.0 < b1 - 0.5 && m.0 + m.1 > b0 + 0.5).map(|m| m.0 + m.1).fold(b0, f32::max);
    let cx = if mech_end < b1 - 0.5 { (mech_end + b1) * 0.5 } else { (b0 + b1) * 0.5 };
    doors.push(PlanDoor { wall: 0, d: cx, w: 1200.0, h: 2200.0 });
    keep_doors_off_partitions(&walls, &mut doors);
    (walls, doors)
}

/// A door keeps half its width + half the wall thickness from the end of every wall that
/// meets its wall (1.5): it is moved off along its wall, to the side of its centre.
fn keep_doors_off_partitions(walls: &[PlanWall], doors: &mut [PlanDoor]) {
    for dr in doors.iter_mut() {
        let host = &walls[dr.wall];
        let len = host.a.dist(host.b).max(1.0);
        let u = p2((host.b.x - host.a.x) / len, (host.b.y - host.a.y) / len);
        // positions along the host where another wall's end touches it
        let mut ends: Vec<(f32, f32)> = Vec::new();
        for (k, o) in walls.iter().enumerate() {
            if k == dr.wall {
                continue;
            }
            for q in [o.a, o.b] {
                let t = (q.x - host.a.x) * u.x + (q.y - host.a.y) * u.y;
                let off = ((q.x - host.a.x) * u.y - (q.y - host.a.y) * u.x).abs();
                if off <= host.t * 0.5 + 1.0 && t > 0.5 && t < len - 0.5 {
                    ends.push((t, o.t));
                }
            }
        }
        for _ in 0..4 {
            let Some(&(t, ot)) = ends.iter().find(|(t, ot)| (dr.d - t).abs() < dr.w * 0.5 + ot * 0.5 - 0.5) else { break };
            let gap = dr.w * 0.5 + ot * 0.5;
            dr.d = if dr.d >= t { t + gap } else { t - gap };
        }
    }
}

/// Rooms of a plan no door path reaches from the main door (the door in the outer wall).
pub fn unreachable_rooms(rooms: &[PlanRoom], walls: &[PlanWall], doors: &[PlanDoor]) -> Vec<usize> {
    let room_at = |q: P2| rooms.iter().position(|r| q.x > r.a.x && q.x < r.b.x && q.y > r.a.y && q.y < r.b.y);
    let mut adj: Vec<Vec<usize>> = vec![Vec::new(); rooms.len()];
    let mut start = Vec::new();
    for d in doors {
        let wl = &walls[d.wall];
        let len = wl.a.dist(wl.b).max(1.0);
        let (ux, uy) = ((wl.b.x - wl.a.x) / len, (wl.b.y - wl.a.y) / len);
        let c = p2(wl.a.x + ux * d.d, wl.a.y + uy * d.d);
        let k = wl.t * 0.5 + 50.0;
        match (room_at(p2(c.x - uy * k, c.y + ux * k)), room_at(p2(c.x + uy * k, c.y - ux * k))) {
            (Some(i), Some(j)) => {
                adj[i].push(j);
                adj[j].push(i);
            }
            (Some(i), None) | (None, Some(i)) => start.push(i),
            _ => {}
        }
    }
    let mut seen = vec![false; rooms.len()];
    let mut st = start;
    for &i in &st {
        seen[i] = true;
    }
    while let Some(i) = st.pop() {
        for &j in &adj[i] {
            if !seen[j] {
                seen[j] = true;
                st.push(j);
            }
        }
    }
    (0..rooms.len()).filter(|&i| !seen[i]).collect()
}

/// Add the planned elements to `level` (which must exist): [`apply_level_base`], then the
/// planned diffusers and lights. AHUs carry `ZONE=` and `CHW=` tags, panels, diffusers
/// and lights `ZONE=`, heads `FZ=` (fire zone), so the routers keep each zone to its own
/// source. The automatic design uses [`apply_level_base`] and [`place_level_fixtures`]
/// instead, so the diffusers and lights keep clear of the fire pipes routed in between.
pub fn apply_level_plan(proj: &mut Project, level: usize, plan: &LevelPlan) -> PlacedIds {
    let mut ids = apply_level_base(proj, level, plan);
    let c = plan.heights.ceiling;
    for f in &plan.diffusers {
        ids.diffusers.push(add_diffuser(proj, level, plan, f.p, f.zone, c));
    }
    for (f, size) in plan.lights.iter().map(|f| (f, 600.0)).chain(plan.small_lights.iter().map(|f| (f, 300.0))) {
        ids.lights.push(add_light(proj, level, f.p, f.zone, size, c));
    }
    ids
}

fn add_diffuser(proj: &mut Project, level: usize, plan: &LevelPlan, p: P2, zone: usize, c: f32) -> u64 {
    let id = proj.add(level, Kind::Terminal { p, size: 600.0, flow: plan.cmh_per_terminal, z: c, sys: DuctSys::Supply });
    if let Some(e) = proj.get_mut(id) {
        e.note = format!("ZONE={}", zone + 1);
    }
    id
}

fn add_light(proj: &mut Project, level: usize, p: P2, zone: usize, size: f32, c: f32) -> u64 {
    let id = proj.add(level, Kind::Light { p, w: size, d: size, z: c, rot: 0.0 });
    if let Some(e) = proj.get_mut(id) {
        e.note = format!("ZONE={}", zone + 1);
    }
    id
}

/// Walls, doors, columns, rooms, AHUs, panels and heads of the plan (no diffusers or lights).
pub fn apply_level_base(proj: &mut Project, level: usize, plan: &LevelPlan) -> PlacedIds {
    let mut ids = PlacedIds::default();
    let h = plan.height_mm;
    for wl in &plan.walls {
        ids.walls.push(proj.add(level, Kind::Wall { a: wl.a, b: wl.b, t: wl.t, h, wt: wl.wt }));
    }
    for dr in &plan.doors {
        if let Some(&host) = ids.walls.get(dr.wall) {
            ids.doors.push(proj.add(level, Kind::Door { host, d: dr.d, w: dr.w, h: dr.h, flip: false }));
        }
    }
    for &p in &plan.columns {
        ids.columns.push(proj.add(level, Kind::Column { p, w: COLUMN_MM, d: COLUMN_MM, h }));
    }
    // 2c 2.3: room numbers from the storey's name (`2F` -> 201, `B1` -> B101)
    let tag = proj.storey_tag(level);
    let reserved: std::collections::BTreeSet<String> = proj.elements.iter().filter_map(|e| match &e.kind {
        Kind::Room { num, .. } => Some(num.clone()), _ => None
    }).collect();
    let mut serial = 1;
    for r in &plan.rooms {
        while reserved.contains(&format!("{tag}{serial:02}")) { serial += 1; }
        ids.rooms.push(proj.add(level, Kind::Room { a: r.a, b: r.b, name: r.name.clone(), num: format!("{tag}{serial:02}") }));
        serial += 1;
    }
    let c = plan.heights.ceiling;
    for (q, z) in plan.zones.iter().enumerate() {
        if plan.include_duct {
            let name = equip_name(proj, level, "AHU", q + 1);
            let id = proj.add(level, Kind::Equip { p: z.ahu, w: z.ahu_w, d: z.ahu_d, h: AHU_H_MM, rot: 0.0, et: EquipType::Ahu, name: name.clone() });
            if let Some(e) = proj.get_mut(id) {
                e.mark = name;
                e.note = format!("ZONE={} CHW={:.1}LPM", q + 1, z.chw_lpm);
            }
            ids.ahus.push(id);
        }
        let name = equip_name(proj, level, "EP", q + 1);
        let id = proj.add(level, Kind::Panel { p: z.panel, w: 250.0, d: 600.0, h: 1800.0, rot: 0.0, name });
        if let Some(e) = proj.get_mut(id) {
            e.note = format!("ZONE={}", q + 1);
        }
        ids.panels.push(id);
    }
    for f in &plan.heads {
        let id = proj.add(level, Kind::Sprinkler { p: f.p, z: c });
        if let Some(e) = proj.get_mut(id) {
            e.note = format!("FZ={}", f.fire_zone + 1);
        }
        ids.heads.push(id);
    }
    ids
}

/// Codes of the fixture problems [`room_fixtures`] reports; [`place_level_fixtures`] reports
/// them again for the places it really uses.
pub const FIXTURE_CODES: [&str; 4] = ["FIXTURE_NO_ROOM", "LIGHT_NO_ROOM", "LIGHT_SMALL", "DIFFUSER_CELL_SMALL"];

/// Place the plan's diffusers and lights on `level` again room by room, now keeping
/// clear of the fire pipes already routed there (`level_fire_lines`). The number of
/// diffusers in each room is the plan's; only where they sit changes. Returns the ids
/// added and the problems (a diffuser with no spot is critical).
pub fn place_level_fixtures(proj: &mut Project, level: usize, plan: &LevelPlan) -> (PlacedIds, Vec<PlanIssue>) {
    let mut fire = level_fire_lines(proj, level);
    fire.extend(keep_out_lines(proj, level));
    let mut ids = PlacedIds::default();
    let mut issues = Vec::new();
    let c = plan.heights.ceiling;
    let zone_of = |x: f32| plan.zones.iter().position(|z| x >= z.x0 - 0.01 && x < z.x1 - 0.01).unwrap_or(plan.zones.len().saturating_sub(1));
    for r in &plan.rooms {
        let f = room_fixtures(r, &FixtureOpts { cmh_each: plan.cmh_per_terminal, spacing: plan.spacing_mm, fire: &fire, cap_cells: false, heads: None, diffusers: None });
        // 2g 5.2: a run with no ducts places no diffusers: their places are not problems
        issues.extend(f.issues.into_iter().filter(|i| plan.include_duct || i.code != "FIXTURE_NO_ROOM"));
        if plan.include_duct {
            for &(p, hx, hy) in &f.missing_diffusers {
                ids.missing_diffusers.push((r.name.clone(), p, (hx, hy), f.planned_diffusers));
            }
            for (&p,cell) in f.diffusers.iter().zip(&f.diffuser_cells) {
                ids.diffusers.push(add_diffuser(proj, level, plan, p, zone_of(cell.x), c));
            }
        }
        for (p, size) in f.lights.iter().map(|p| (*p, 600.0)).chain(f.small_lights.iter().map(|p| (*p, 300.0))) {
            ids.lights.push(add_light(proj, level, p, zone_of(p.x), size, c));
        }
    }
    (ids, issues)
}

/// Move the lights on `level` whose cable drop would pass through a duct or pipe routed
/// after them (the lights are placed before the ducts): each goes to the nearest spot of
/// its room on a 100 mm grid that keeps the light rules and clears every duct and pipe
/// by half its width + 50 mm. Returns how many moved and the lights left in place.
pub fn clear_lights(proj: &mut Project, level: usize, plan: &LevelPlan) -> (usize, Vec<PlanIssue>) {
    let mut lines = level_fire_lines(proj, level);
    lines.extend(keep_out_lines(proj, level));
    for e in proj.elements.iter().filter(|e| e.level == level) {
        match &e.kind {
            Kind::Duct { a, b, w, .. } => lines.push(FireLine { a: *a, b: *b, od: *w }),
            Kind::Pipe { a, b, dia, sys, .. } if *sys != crate::model::PipeSys::Fire => lines.push(FireLine { a: *a, b: *b, od: crate::mepdim::clearance(*sys,*dia) }),
            _ => {}
        }
    }
    let inside = |p: P2, r: &PlanRoom| p.x >= r.a.x - 0.5 && p.x <= r.b.x + 0.5 && p.y >= r.a.y - 0.5 && p.y <= r.b.y + 0.5;
    let lights: Vec<(u64, P2, f32)> = proj
        .elements
        .iter()
        .filter(|e| e.level == level)
        .filter_map(|e| match &e.kind {
            Kind::Light { p, w, .. } => Some((e.id, *p, *w)),
            _ => None,
        })
        .collect();
    let mut moved = 0usize;
    let mut issues = Vec::new();
    for (id, p, size) in lights {
        if clear_of_fire(p, LIGHT_DROP_HALF_MM, &lines) {
            continue;
        }
        let Some(r) = plan.rooms.iter().find(|r| inside(p, r)) else { continue };
        let mut heads = Vec::new();
        let mut diffusers = Vec::new();
        let mut others = Vec::new();
        for e in proj.elements.iter().filter(|e| e.level == level && e.id != id) {
            match &e.kind {
                Kind::Sprinkler { p, .. } if inside(*p, r) => heads.push(*p),
                Kind::Terminal { p, .. } if inside(*p, r) => diffusers.push(*p),
                Kind::Light { p, w, .. } if inside(*p, r) => others.push((*p, *w)),
                _ => {}
            }
        }
        match room_grid_near(r, p).into_iter().find(|&q| light_spot_ok(q, size, r, &heads, &diffusers, &others, &lines)) {
            Some(q) => {
                if let Some(e) = proj.get_mut(id) {
                    if let Kind::Light { p, .. } = &mut e.kind {
                        *p = q;
                    }
                }
                moved += 1;
            }
            None => issues.push(PlanIssue {
                code: "LIGHT_NO_ROOM",
                message: format!("{}: 조명 #{id}의 케이블 수직 구간이 덕트나 배관에 걸리고 옮길 자리가 없음", r.name),
                critical: false,
            }),
        }
    }
    (moved, issues)
}

/// What [`settle_fixtures`] did.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Settled {
    pub moved: usize,
    pub rounds: usize,
    /// Vertical links still blocked after the last round (in the simulated routes).
    pub blocked: usize,
    pub issues: Vec<PlanIssue>,
}

/// The plan step (1.1) shared by the pipeline, AUTO_TERMINALS and AUTO_MEP_SYSTEM: run
/// `route` on a copy of the project (nothing is made in `proj`), find the vertical links
/// it would leave blocked, and move the lights in `movable` whose drop is blocked or
/// whose body blocks another drop to the nearest spot of their room that keeps the light
/// rules and clears every duct and pipe of the copy; then again, up to 6 rounds. Only
/// lights in `movable` move (fixtures the user placed never do). The spots tried for a
/// light are not tried twice.
pub fn settle_fixtures(proj: &mut Project, level: usize, rooms: &[PlanRoom], movable: &std::collections::BTreeSet<u64>, route: &mut dyn FnMut(&mut Project)) -> Settled {
    let inside = |p: P2, r: &PlanRoom| p.x >= r.a.x - 0.5 && p.x <= r.b.x + 0.5 && p.y >= r.a.y - 0.5 && p.y <= r.b.y + 0.5;
    let mut out = Settled::default();
    let mut tried: std::collections::BTreeMap<u64, Vec<P2>> = std::collections::BTreeMap::new();
    for round in 0..6 {
        let mut sim = proj.clone();
        route(&mut sim);
        let links = crate::mepnet::vertical_links(&sim);
        let blocked: Vec<crate::mepnet::BlockedLink> = crate::mepnet::blocked_links(&sim, &links, 1.0, &[]).into_iter().filter(|b| b.link.level == level).collect();
        out.rounds = round + 1;
        out.blocked = blocked.len();
        let mut todo: Vec<u64> = Vec::new();
        for b in &blocked {
            for id in b.link.fixture.into_iter().chain(match b.by {
                crate::mepnet::Blocker::Fixture(id, crate::mepnet::FixKind::Light) => Some(id),
                _ => None,
            }) {
                if movable.contains(&id) && !todo.contains(&id) && matches!(proj.get(id).map(|e| &e.kind), Some(Kind::Light { .. })) {
                    todo.push(id);
                }
            }
        }
        if todo.is_empty() {
            break;
        }
        let mut lines: Vec<FireLine> = keep_out_lines(&sim, level);
        for e in sim.elements.iter().filter(|e| e.level == level) {
            match &e.kind {
                Kind::Duct { a, b, w, .. } => lines.push(FireLine { a: *a, b: *b, od: *w }),
                Kind::Pipe { a, b, dia, sys, .. } => lines.push(FireLine { a: *a, b: *b, od: crate::mepdim::clearance(*sys,*dia) }),
                _ => {}
            }
        }
        let mut any = false;
        for id in todo {
            let Some(Kind::Light { p, w, .. }) = proj.get(id).map(|e| e.kind.clone()) else { continue };
            let Some(r) = rooms.iter().find(|r| inside(p, r)) else { continue };
            let (mut heads, mut diffusers, mut others) = (Vec::new(), Vec::new(), Vec::new());
            for e in proj.elements.iter().filter(|e| e.level == level && e.id != id) {
                match &e.kind {
                    Kind::Sprinkler { p, .. } if inside(*p, r) => heads.push(*p),
                    Kind::Terminal { p, .. } if inside(*p, r) => diffusers.push(*p),
                    Kind::Light { p, w, .. } if inside(*p, r) => others.push((*p, *w)),
                    _ => {}
                }
            }
            let seen = tried.entry(id).or_default();
            seen.push(p);
            let spot = room_grid_near(r, p).into_iter().filter(|q| !seen.iter().any(|s| s.dist(*q) < 1.0)).find(|&q| light_spot_ok(q, w, r, &heads, &diffusers, &others, &lines));
            match spot {
                Some(q) => {
                    seen.push(q);
                    if let Some(Kind::Light { p, .. }) = proj.get_mut(id).map(|e| &mut e.kind) {
                        *p = q;
                    }
                    out.moved += 1;
                    any = true;
                }
                None => out.issues.push(PlanIssue { code: "LIGHT_NO_ROOM", message: format!("{}: 조명 #{id}의 케이블 수직 구간이 막히고 옮길 자리가 없음", r.name), critical: false }),
            }
        }
        if !any {
            break;
        }
    }
    out.issues.sort_by(|a, b| a.message.cmp(&b.message));
    out.issues.dedup();
    out
}

/// 2c: "AHU-201" from the storey's number (`storey_tag`, as the room numbers) and the
/// zone; the next free number when another storey has the same number, so no name is
/// in the model twice.
pub fn equip_name(proj: &Project, level: usize, prefix: &str, zone: usize) -> String {
    let tag = proj.storey_tag(level);
    let taken = |n: &str| proj.elements.iter().any(|e| matches!(&e.kind, Kind::Equip { name, .. } | Kind::Panel { name, .. } if name == n));
    (zone..).map(|k| format!("{prefix}-{tag}{k:02}")).find(|n| !taken(n)).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn office() -> LevelSpec {
        LevelSpec {
            engineering: Default::default(),
            width_mm: 24_000.0,
            depth_mm: 16_000.0,
            height_mm: 3_900.0,
            rooms_x: 3,
            rooms_y: 2,
            corridor_mm: 2_400.0,
            spacing_mm: 4_000.0,
            cmh_per_terminal: 550.0,
            usage: RoomUsage::Office,
            services: true,
            include_duct: true,
            include_pipe: true,
        }
    }

    fn rooms_sized(p: &LevelPlan, w: f32, d: f32) -> Vec<usize> {
        (0..p.rooms.len()).filter(|&i| !p.rooms[i].mech && (p.rooms[i].w() - w).abs() < 1.0 && (p.rooms[i].d() - d).abs() < 1.0).collect()
    }

    fn installed(p: &LevelPlan, room: usize) -> usize {
        p.diffusers.iter().filter(|f| f.room == room).count()
    }

    /// Which rooms the main entrance reaches through the planned doors.
    fn reachable(p: &LevelPlan) -> Vec<bool> {
        let room_at = |q: P2| p.rooms.iter().position(|r| q.x > r.a.x && q.x < r.b.x && q.y > r.a.y && q.y < r.b.y);
        let edges: Vec<(Option<usize>, Option<usize>)> = p
            .doors
            .iter()
            .map(|d| {
                let wl = &p.walls[d.wall];
                let len = wl.a.dist(wl.b);
                let (ux, uy) = ((wl.b.x - wl.a.x) / len, (wl.b.y - wl.a.y) / len);
                let c = p2(wl.a.x + ux * d.d, wl.a.y + uy * d.d);
                let k = wl.t * 0.5 + 50.0;
                (room_at(p2(c.x - uy * k, c.y + ux * k)), room_at(p2(c.x + uy * k, c.y - ux * k)))
            })
            .collect();
        let mut seen = vec![false; p.rooms.len()];
        let mut grew = true;
        while grew {
            grew = false;
            for &(x, y) in &edges {
                let open = |r: Option<usize>, seen: &[bool]| r.map_or(true, |i| seen[i]);
                for (from, to) in [(x, y), (y, x)] {
                    if let Some(t) = to {
                        if open(from, &seen) && !seen[t] {
                            seen[t] = true;
                            grew = true;
                        }
                    }
                }
            }
        }
        seen
    }

    /// Stage 2 fix (router-14): a tiny airflow per diffuser does not stall the grid
    /// search, and the cells stay at least 1,200 mm with the shortfall reported.
    #[test]
    fn tiny_airflow_each_is_quick() {
        let t0 = std::time::Instant::now();
        let (nx, ny) = diffuser_grid(8_000.0, 6_800.0, 1_608.1, 1e-7, 4_000.0, false);
        assert!(t0.elapsed().as_secs_f32() < 0.5, "{:?}", t0.elapsed());
        assert!(nx >= 1 && ny >= 1);
        let p = plan_level(&office()).expect("office");
        let r = &p.rooms[rooms_sized(&p, 8_000.0, 6_800.0)[0]];
        let t0 = std::time::Instant::now();
        let f = room_fixtures(r, &FixtureOpts { cmh_each: 1e-7, spacing: 4_000.0, fire: &[], cap_cells: true, heads: None, diffusers: None });
        assert!(t0.elapsed().as_secs_f32() < 0.5, "{:?}", t0.elapsed());
        assert!(!f.diffusers.is_empty() && f.diffusers.len() <= 6 * 5, "{:?}", f.issues);
        assert!(f.issues.iter().any(|i| i.code == "DIFFUSER_CELL_SMALL" && i.message.contains("필요 1488")), "{:?}", f.issues);
    }

    /// Stage 2 fix: every room, mechanical rooms too, can be reached from the main
    /// entrance, with a corridor and without one (doors in the partitions and one between
    /// each pair of rows).
    #[test]
    fn every_room_is_reachable_through_the_doors() {
        let cases = [
            ("office", office()),
            ("no corridor", LevelSpec { corridor_mm: 0.0, ..office() }),
            ("one row", LevelSpec { rooms_y: 1, depth_mm: 8_000.0, ..office() }),
            ("three rows, no corridor", LevelSpec { rooms_y: 3, depth_mm: 24_000.0, corridor_mm: 0.0, ..office() }),
            ("80x50", LevelSpec { width_mm: 80_000.0, depth_mm: 50_000.0, rooms_x: 8, rooms_y: 2, ..office() }),
        ];
        for (name, spec) in cases {
            let p = plan_level(&spec).unwrap_or_else(|e| panic!("{name}: {e:?}"));
            let seen = reachable(&p);
            let missed: Vec<&str> = p.rooms.iter().zip(&seen).filter(|(_, s)| !**s).map(|(r, _)| r.name.as_str()).collect();
            assert!(missed.is_empty(), "{name}: {missed:?} not reachable");
            assert!(p.rooms.iter().any(|r| r.mech), "{name}: no mechanical room");
        }
    }

    /// Stage 2 fix (router-12): a zone with no room left to condition is an error with
    /// the numbers; mechanical rooms that take whole rooms and a main entrance into one
    /// are reported; an empty chilled-water sum is 0.0, not -0.0.
    #[test]
    fn mechanical_rooms_that_take_every_room_are_reported() {
        // a 6 m bay is narrower than 6.5 m, so its mechanical room is the whole room
        let e = plan_level(&LevelSpec { width_mm: 6_000.0, depth_mm: 8_000.0, rooms_x: 1, rooms_y: 1, ..office() }).expect_err("nothing left");
        assert!(e.iter().any(|m| m.contains("공조할 실이 남지 않음") && m.contains("실 1개가 모두 기계실") && m.contains("6000 mm")), "{e:?}");
        let e = plan_level(&LevelSpec { width_mm: 60_000.0, depth_mm: 30_000.0, rooms_x: 10, rooms_y: 1, usage: RoomUsage::Datacenter, ..office() });
        if let Err(e) = &e {
            assert!(e.iter().any(|m| m.contains("공조할 실이 남지 않음") || m.contains("구역을")), "{e:?}");
        } else {
            panic!("10x1 server floor with every room a mechanical room planned: {e:?}");
        }
        // 60x32 m, 10x2 cleanroom: the south rooms are all mechanical rooms
        let p = plan_level(&LevelSpec { width_mm: 60_000.0, depth_mm: 32_000.0, rooms_x: 10, rooms_y: 2, corridor_mm: 2_400.0, spacing_mm: 3_000.0, cmh_per_terminal: 900.0, usage: RoomUsage::Cleanroom, ..office() }).expect("cleanroom plan");
        let mechs = p.rooms.iter().filter(|r| r.mech).count();
        let whole = p.issues.iter().find(|i| i.code == "MECH_WHOLE_ROOM").unwrap_or_else(|| panic!("{mechs} mech rooms, {:?}", p.issues));
        assert!(!whole.critical && whole.message.contains(&format!("기계실 {mechs}개 중")), "{}", whole.message);
        let door = p.issues.iter().find(|i| i.code == "MAIN_DOOR_MECH").unwrap_or_else(|| panic!("{:?}", p.issues));
        assert!(door.message.contains("주 출입문") && door.message.contains("기계실"), "{}", door.message);
        // the default office has none of these
        let p = plan_level(&office()).expect("office");
        assert!(!p.issues.iter().any(|i| ["MECH_WHOLE_ROOM", "MAIN_DOOR_MECH", "PANEL_CLEARANCE"].contains(&i.code)), "{:?}", p.issues);
        assert!(p.zones.iter().all(|z| z.chw_lpm.is_sign_positive()));
    }

    /// Stage 2 fix (outputs-14): a panel facing the AHU closer than 900 mm is reported.
    #[test]
    fn panel_front_clearance_is_reported() {
        let spec = LevelSpec { width_mm: 6_500.0, depth_mm: 26_800.0, rooms_x: 1, rooms_y: 4, corridor_mm: 3_800.0, height_mm: 3_400.0, spacing_mm: 4_500.0, cmh_per_terminal: 400.0, usage: RoomUsage::Datacenter, ..office() };
        let p = plan_level(&spec).expect("plan");
        let i = p.issues.iter().find(|i| i.code == "PANEL_CLEARANCE").unwrap_or_else(|| panic!("{:?}", p.issues));
        assert!(i.message.contains("325 mm < 900 mm") && i.message.contains("AHU 옆면"), "{}", i.message);
    }

    /// A7: room air, diffuser grids and room areas of the default office.
    #[test]
    fn office_room_air_and_diffusers_match_the_hand_calculation() {
        let p = plan_level(&office()).expect("office plan");
        let big = rooms_sized(&p, 8_000.0, 6_800.0);
        assert_eq!(big.len(), 5);
        for &i in &big {
            let corner = p.rooms[i].a.x==0. || p.rooms[i].b.x==24_000.;
            // UA = (8 or 14.8) x 3.9 x (0.75 x 0.24 + 0.25 x 1.5).
            let expected=if corner{1511.22}else{1488.37};
            assert!((p.rooms[i].required_cmh - expected).abs() < 0.1, "{}", p.rooms[i].required_cmh);
            assert_eq!(installed(&p, i), 4);
        }
        assert_eq!(diffuser_grid(8_000.0, 6_800.0, 1_488.4, 550.0, 4_000.0, false), (2, 2));
        let small = rooms_sized(&p, 4_000.0, 6_800.0);
        assert_eq!(small.len(), 1);
        assert!((p.rooms[small[0]].required_cmh - 744.19).abs() < 0.1, "{}", p.rooms[small[0]].required_cmh);
        assert_eq!(diffuser_grid(4_000.0, 6_800.0, 744.19, 550.0, 4_000.0, false), (1, 2));
        // 250 CMH each: 7 would be 7x1 with 1143 mm cells, so 8 as 4x2
        assert_eq!(diffuser_grid(8_000.0, 6_800.0, 1_608.1, 250.0, 3_600.0, false), (4, 2));
        assert_eq!(installed(&p, small[0]), 2);
        let corr: Vec<usize> = (0..p.rooms.len()).filter(|&i| p.rooms[i].corridor).collect();
        assert_eq!(corr.len(), 1);
        assert!((p.rooms[corr[0]].w() - 24_000.0).abs() < 1.0 && (p.rooms[corr[0]].d() - 2_400.0).abs() < 1.0);
        assert!((p.rooms[corr[0]].required_cmh - 1_305.68).abs() < 0.1, "{}", p.rooms[corr[0]].required_cmh);
        assert_eq!(installed(&p, corr[0]), 6);
        // 27.2 + 27.2 + 5 x 54.4 + 57.6 = 384.0 m2 = 24 x 16
        let area: f32 = p.rooms.iter().map(|r| r.w() * r.d() * 1e-6).sum();
        assert!((area - 384.0).abs() < 0.01, "{area}");
        // 5 x 4 + 2 + 6 = 28 diffusers at 550 CMH. Depth 15400/10800 m rounded up to 50 mm.
        assert_eq!(p.diffusers.len(), 28);
        assert_eq!(p.zones.len(), 1);
        assert!((p.zones[0].cmh - 15_400.0).abs() < 0.1);
        assert_eq!(p.zones[0].ahu_d, 1_450.0);
        assert!((p.zones[0].chw_lpm - 135.45).abs() < 0.05, "{}", p.zones[0].chw_lpm);
    }

    /// A7: a diffuser on a head moves along the room's long side by 400 (1,333 -> 1,733).
    #[test]
    fn diffuser_moves_off_the_head() {
        // Isolate a three-column, one-row grid with a head in the first cell.
        let p = plan_level(&LevelSpec{spacing_mm:6800.,..office()}).expect("office plan");
        let i = rooms_sized(&p, 8_000.0, 6_800.0)[0];
        let r = &p.rooms[i];
        let mut xs: Vec<f32> = p.diffusers.iter().filter(|f| f.room == i).map(|f| f.p.x - r.a.x).collect();
        xs.sort_by(|a, b| a.total_cmp(b));
        assert!((xs[0] - 1_733.3).abs() < 1.0, "{xs:?}");
        for f in p.diffusers.iter().filter(|f| f.room == i) {
            assert!((f.p.y - r.a.y - 3_400.0).abs() < 1.0);
        }
    }

    /// A7: every point of a room is within 2,100 mm of a head (1,750 / 1,511 / 1,794).
    #[test]
    fn head_reach_matches_the_hand_calculation() {
        let p = plan_level(&office()).expect("office plan");
        let corr = (0..p.rooms.len()).find(|&i| p.rooms[i].corridor).expect("corridor");
        let cases = [(rooms_sized(&p, 8_000.0, 6_800.0)[0], 1_750.0f32), (rooms_sized(&p, 4_000.0, 6_800.0)[0], 1_511.0), (corr, 1_794.0)];
        for (i, want) in cases {
            let r = &p.rooms[i];
            let heads: Vec<P2> = p.heads.iter().filter(|h| h.room == i).map(|h| h.p).collect();
            let mut worst = 0.0f32;
            let (nx, ny) = (200usize, 200usize);
            for a in 0..=nx {
                for b in 0..=ny {
                    let q = p2(r.a.x + r.w() * a as f32 / nx as f32, r.a.y + r.d() * b as f32 / ny as f32);
                    let near = heads.iter().map(|h| h.dist(q)).fold(f32::INFINITY, f32::min);
                    worst = worst.max(near);
                }
            }
            assert!((worst - want).abs() < 1.0 && worst <= 2_100.0, "{}: {worst}", r.name);
        }
    }

    /// A7: rooms that are too shallow stop the plan with the numbers.
    #[test]
    fn too_many_room_rows_is_an_error() {
        let errs = plan_level(&LevelSpec { rooms_y: 6, ..office() }).expect_err("1467 mm rooms");
        assert!(errs.iter().any(|e| e.contains("1467")), "{errs:?}");
    }

    /// A7: storey 3,300 leaves a 2,250 ceiling (warning), 3,000 a 1,950 ceiling (critical).
    #[test]
    fn low_storeys_flag_the_ceiling() {
        let hs = choose_heights(3_300.0, &[11_000.0], 550.0);
        assert_eq!(hs.hd, 350.0);
        assert_eq!(hs.ceiling, 2_250.0);
        let is = ceiling_issues(&hs);
        assert!(is.len() == 1 && !is[0].critical && is[0].code == "CEILING_LOW", "{is:?}");
        let hs = choose_heights(3_000.0, &[11_000.0], 550.0);
        assert_eq!(hs.ceiling, 1_950.0);
        let is = ceiling_issues(&hs);
        assert!(is.len() == 1 && is[0].critical, "{is:?}");
        // the default storey has room for 400 high ducts
        let hs = choose_heights(3_900.0, &[11_000.0], 550.0);
        assert!(hs.ceiling >= 2_400.0 && ceiling_issues(&hs).is_empty(), "{hs:?}");
    }

    /// Fixtures never overlap and every room (not a mechanical room) gets its air.
    #[test]
    fn fixtures_do_not_overlap_and_rooms_get_their_air() {
        // the built models of every preset, 80x50 m 8x2 and 3 storeys are checked in
        // autobim (built_models_keep_the_fixture_and_sizing_invariants)
        for usage in [RoomUsage::Office, RoomUsage::Cleanroom, RoomUsage::Datacenter, RoomUsage::Ward] {
            for (w, d, rx, ry) in [(24_000.0, 16_000.0, 3, 2), (80_000.0, 50_000.0, 8, 2), (80_000.0, 50_000.0, 8, 4), (30_000.0, 20_000.0, 4, 3)] {
                let s = LevelSpec { width_mm: w, depth_mm: d, rooms_x: rx, rooms_y: ry, usage, ..office() };
                let p = match plan_level(&s) {
                    Ok(p) => p,
                    // 4,000 m2 of cleanroom or server room needs more than 8 zones of 18,000 CMH
                    Err(e) if w==80000. && ry==4 && usage==RoomUsage::Office => {
                        // Three unsplit rooms x (3x3) plus 1x3 and 4 or 6 corridor cells.
                        assert!(e[0].contains("18700 CMH") && e[0].contains("19800 CMH"),"{e:?}");
                        plan_level(&LevelSpec{cmh_per_terminal:490.,..s.clone()}).unwrap()
                    }
                    Err(e) if w == 80_000.0 && usage != RoomUsage::Office && e.iter().any(|m| m.starts_with("구역을 8개까지 나눠도")) => continue,
                    Err(e) => panic!("{usage:?} {w}x{d}: {e:?}"),
                };
                for (i, r) in p.rooms.iter().enumerate() {
                    if r.mech {
                        assert_eq!(installed(&p, i), 0);
                        continue;
                    }
                    let air = installed(&p, i) as f32 * p.cmh_per_terminal;
                    assert!(air + 0.01 >= r.required_cmh, "{usage:?} {}: {air} < {}", r.name, r.required_cmh);
                }
                // tests-9: gaps written out, not taken from the code: a 600 mm diffuser
                // or a light and a head closer than 395 mm in x and y touch; diffusers
                // (600 mm) closer than 600 mm overlap; lights keep 650 mm from diffusers
                for f in &p.diffusers {
                    for h in &p.heads {
                        assert!(!overlaps(f.p, h.p, 395.0), "{usage:?} diffuser {:?} on head {:?}", f.p, h.p);
                    }
                    for o in &p.diffusers {
                        assert!(std::ptr::eq(f, o) || !overlaps(f.p, o.p, 600.0));
                    }
                }
                for l in &p.lights {
                    for h in &p.heads {
                        assert!(!overlaps(l.p, h.p, 395.0));
                    }
                    for f in &p.diffusers {
                        assert!(!overlaps(l.p, f.p, 650.0));
                    }
                }
            }
        }
    }
}
