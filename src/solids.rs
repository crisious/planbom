//! The solids an element is made of, in mm, one list for every writer that needs real shapes:
//! STEP, the section sheet, IFC shapes and (next) BCF viewpoint boxes. The heights follow the
//! 3D view (`view3d::build_faces`); a pipe is as wide as its outer diameter, as in the clash check.
//! A wall is cut where its doors and windows are, like in the 3D view.

use crate::model::{door_leaves, EquipType, Joins, Kind, Project, P2};

/// A base outline pushed along `dir` (a prism), or faces of a modelled part.
#[derive(Clone, Debug, PartialEq)]
pub enum Shape3 {
    Prism { ring: Vec<[f32; 3]>, dir: [f32; 3] },
    Mesh { faces: Vec<Vec<[f32; 3]>>, volume: f64 },
}

#[derive(Clone, Debug, PartialEq)]
pub struct Solid3 {
    pub id: u64,
    /// `WALL`, `DOOR`, … ; a piece of a wall keeps `WALL`.
    pub kind: &'static str,
    pub shape: Shape3,
}

fn sub(a: [f32; 3], b: [f32; 3]) -> [f64; 3] {
    [(a[0] - b[0]) as f64, (a[1] - b[1]) as f64, (a[2] - b[2]) as f64]
}
fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}
fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

impl Solid3 {
    /// mm³
    pub fn volume(&self) -> f64 {
        match &self.shape {
            Shape3::Prism { ring, dir } => {
                let mut n = [0.0; 3];
                for i in 1..ring.len().saturating_sub(1) {
                    let c = cross(sub(ring[i], ring[0]), sub(ring[i + 1], ring[0]));
                    n = [n[0] + c[0], n[1] + c[1], n[2] + c[2]];
                }
                (dot(n, [dir[0] as f64, dir[1] as f64, dir[2] as f64]) * 0.5).abs()
            }
            Shape3::Mesh { volume, .. } => *volume,
        }
    }

    /// Outward faces (each a loop seen counter-clockwise from outside).
    pub fn faces(&self) -> Vec<Vec<[f32; 3]>> {
        match &self.shape {
            Shape3::Mesh { faces, .. } => faces.clone(),
            Shape3::Prism { ring, dir } => {
                let top: Vec<[f32; 3]> = ring.iter().map(|p| [p[0] + dir[0], p[1] + dir[1], p[2] + dir[2]]).collect();
                // the ring turns counter-clockwise seen from where `dir` points, or not
                let mut n = [0.0; 3];
                for i in 1..ring.len().saturating_sub(1) {
                    let c = cross(sub(ring[i], ring[0]), sub(ring[i + 1], ring[0]));
                    n = [n[0] + c[0], n[1] + c[1], n[2] + c[2]];
                }
                let ccw = dot(n, [dir[0] as f64, dir[1] as f64, dir[2] as f64]) > 0.0;
                let (b, t): (Vec<[f32; 3]>, Vec<[f32; 3]>) = if ccw { (ring.clone(), top) } else { (ring.iter().rev().copied().collect(), top.into_iter().rev().collect()) };
                let k = b.len();
                let mut out = vec![b.iter().rev().copied().collect::<Vec<_>>(), t.clone()];
                for i in 0..k {
                    let j = (i + 1) % k;
                    out.push(vec![b[i], b[j], t[j], t[i]]);
                }
                out
            }
        }
    }

    /// The box around the solid, (lowest corner, highest corner).
    pub fn bbox(&self) -> ([f32; 3], [f32; 3]) {
        let mut lo = [f32::MAX; 3];
        let mut hi = [f32::MIN; 3];
        let mut add = |p: &[f32; 3]| {
            for i in 0..3 {
                lo[i] = lo[i].min(p[i]);
                hi[i] = hi[i].max(p[i]);
            }
        };
        match &self.shape {
            Shape3::Prism { ring, dir } => {
                for p in ring {
                    add(p);
                    add(&[p[0] + dir[0], p[1] + dir[1], p[2] + dir[2]]);
                }
            }
            Shape3::Mesh { faces, .. } => faces.iter().flatten().for_each(&mut add),
        }
        (lo, hi)
    }
}

/// A box standing on `z0`, centred on `p`, `w` along the turned x, `d` across.
fn block(id: u64, kind: &'static str, p: P2, w: f32, d: f32, rot: f32, z0: f32, z1: f32) -> Solid3 {
    let (s, c) = rot.sin_cos();
    let (hw, hd) = (w * 0.5, d * 0.5);
    let at = |x: f32, y: f32| [p.x + x * c - y * s, p.y + x * s + y * c, z0];
    let ring = vec![at(-hw, -hd), at(hw, -hd), at(hw, hd), at(-hw, hd)];
    Solid3 { id, kind, shape: Shape3::Prism { ring, dir: [0.0, 0.0, z1 - z0] } }
}

/// A box along a run from `s0` to `s1` (distances along `a`→`dir`), `w` wide.
#[allow(clippy::too_many_arguments)]
fn seg(id: u64, kind: &'static str, a: P2, dir: P2, s0: f32, s1: f32, w: f32, z0: f32, z1: f32) -> Solid3 {
    let n = dir.perp() * (w * 0.5);
    let (p0, p1) = (a + dir * s0, a + dir * s1);
    let ring = vec![[(p0 - n).x, (p0 - n).y, z0], [(p1 - n).x, (p1 - n).y, z0], [(p1 + n).x, (p1 + n).y, z0], [(p0 + n).x, (p0 + n).y, z0]];
    Solid3 { id, kind, shape: Shape3::Prism { ring, dir: [0.0, 0.0, z1 - z0] } }
}

/// What the solids are called, by kind (`None`: no solid of its own).
pub fn kind_name(k: &Kind) -> Option<&'static str> {
    Some(match k {
        Kind::Wall { .. } => "WALL",
        Kind::Door { .. } => "DOOR",
        Kind::Window { .. } => "WINDOW",
        Kind::Column { .. } => "COLUMN",
        Kind::Duct { .. } => "DUCT",
        Kind::Pipe { .. } => "PIPE",
        Kind::Tray { .. } => "TRAY",
        Kind::Terminal { .. } => "TERMINAL",
        Kind::Equip { .. } => "EQUIP",
        Kind::Sprinkler { .. } => "SPRINKLER",
        Kind::Light { .. } => "LIGHT",
        Kind::Panel { .. } => "PANEL",
        Kind::Room { .. } | Kind::Grid { .. } | Kind::Dim { .. } | Kind::Text { .. } => return None,
    })
}

/// The solids of one element. `joins` lengthens walls, ducts, trays and pipes so corners close,
/// as in the 3D view. An element that should have a solid but has none (a run of no length, a
/// door without its wall) gives an empty list.
/// The pieces of a wall from `s0` to `s1` along `dir`, `h` high, less its openings.
/// Each opening is clipped to the wall first. The wall is then cut into columns at every opening
/// edge; a column keeps what is left of its height once the openings over it are taken away, so
/// openings that overlap or stand one over another are taken away once. Neighbouring columns
/// left with the same heights become one piece, and nothing under 1 mm long or high is kept.
fn out_of_openings(id: u64, a: P2, dir: P2, s0: f32, s1: f32, t: f32, h: f32, elev: f32, opens: &[(f32, f32, f32, f32)]) -> Vec<Solid3> {
    let opens: Vec<(f32, f32, f32, f32)> = opens
        .iter()
        .map(|&(o0, o1, zb, zt)| (o0.max(s0), o1.min(s1), zb.max(0.0), zt.min(h)))
        .filter(|&(o0, o1, zb, zt)| o1 - o0 >= 1.0 && zt - zb >= 1.0)
        .collect();
    let mut cuts = vec![s0, s1];
    cuts.extend(opens.iter().flat_map(|o| [o.0, o.1]));
    cuts.sort_by(f32::total_cmp);
    cuts.dedup_by(|x, y| *x - *y < 1.0);
    if let Some(l) = cuts.last_mut() {
        *l = s1;
    }
    // what stays of the height over each column
    let mut cols: Vec<(f32, f32, Vec<(f32, f32)>)> = vec![];
    for w in cuts.windows(2) {
        let (c0, c1) = (w[0], w[1]);
        let mid = (c0 + c1) * 0.5;
        let mut holes: Vec<(f32, f32)> = opens.iter().filter(|o| o.0 < mid && mid < o.1).map(|o| (o.2, o.3)).collect();
        holes.sort_by(|x, y| x.0.total_cmp(&y.0));
        let (mut keep, mut z) = (vec![], 0.0f32);
        for (zb, zt) in holes {
            if zb - z >= 1.0 {
                keep.push((z, zb));
            }
            z = z.max(zt);
        }
        if h - z >= 1.0 {
            keep.push((z, h));
        }
        match cols.last_mut() {
            Some(last) if last.2 == keep => last.1 = c1,
            _ => cols.push((c0, c1, keep)),
        }
    }
    let mut out = vec![];
    for (c0, c1, keep) in cols {
        for (z0, z1) in keep {
            out.push(seg(id, "WALL", a, dir, c0, c1, t, elev + z0, elev + z1));
        }
    }
    out
}

/// fix-5a2 7: the outside diameter a pipe of nominal size `dia` is drawn with, here and
/// in the IFC body.
pub fn pipe_outer_mm(dia: f32) -> f32 {
    crate::mepdim::steel_width(dia).max(10.0)
}
/// fix-5a2 7: a diffuser is a face 60 high and a neck 0.4 of its size across, 200 high
/// over it, here and in the IFC body.
pub const TERMINAL_FACE_H: f32 = 60.0;
pub const TERMINAL_NECK: f32 = 0.4;
pub const TERMINAL_NECK_H: f32 = 200.0;

pub fn element_solids(proj: &Project, joins: Option<&Joins>, e: &crate::model::Element) -> Vec<Solid3> {
    let elev = proj.levels.get(e.level).map_or(0.0, |l| l.elev);
    let (ea, eb) = joins.and_then(|j| j.ext.get(&e.id).copied()).unwrap_or((0.0, 0.0));
    let id = e.id;
    let run = |a: &P2, b: &P2| -> Option<(P2, f32)> {
        let len = a.dist(*b);
        (len >= 1.0).then(|| ((*b - *a).norm(), len))
    };
    match &e.kind {
        Kind::Wall { a, b, t, h, .. } => {
            let Some((dir, len)) = run(a, b) else { return vec![] };
            let mut opens: Vec<(f32, f32, f32, f32)> = vec![];
            for o in &proj.elements {
                match &o.kind {
                    Kind::Door { host, d, w, h: dh, .. } if *host == id => opens.push((d - w * 0.5, d + w * 0.5, 0.0, *dh)),
                    Kind::Window { host, d, w, h: wh, sill } if *host == id => opens.push((d - w * 0.5, d + w * 0.5, *sill, sill + wh)),
                    _ => {}
                }
            }
            out_of_openings(id, *a, dir, -ea, len + eb, *t, *h, elev, &opens)
        }
        Kind::Door { host, d, w, h, .. } => {
            let Some((c, dir, _, _)) = proj.host_frame(*host, *d) else { return vec![] };
            let n = door_leaves(*w);
            let leaf = w / n as f32;
            let a = c - dir * (w * 0.5);
            (0..n).map(|i| seg(id, "DOOR", a, dir, leaf * i as f32, leaf * (i + 1) as f32, 45.0, elev, elev + h)).collect()
        }
        Kind::Window { host, d, w, h, sill } => {
            let Some((c, dir, _, _)) = proj.host_frame(*host, *d) else { return vec![] };
            vec![seg(id, "WINDOW", c, dir, -w * 0.5, w * 0.5, 30.0, elev + sill, elev + sill + h)]
        }
        Kind::Column { p, w, d, h } => vec![block(id, "COLUMN", *p, *w, *d, 0.0, elev, elev + h)],
        Kind::Duct { a, b, w, h, z, .. } | Kind::Tray { a, b, w, h, z, .. } => {
            let Some((dir, len)) = run(a, b) else { return vec![] };
            let kind = if matches!(e.kind, Kind::Duct { .. }) { "DUCT" } else { "TRAY" };
            vec![seg(id, kind, *a, dir, -ea, len + eb, *w, elev + z - h * 0.5, elev + z + h * 0.5)]
        }
        Kind::Pipe { a, b, dia, z, .. } => {
            let Some((dir, len)) = run(a, b) else { return vec![] };
            let od = pipe_outer_mm(*dia);
            // an octagon around the pipe: its flats touch the outer diameter
            let r = od * 0.5 / (std::f32::consts::PI / 8.0).cos();
            let nv = dir.perp();
            let (ea, eb) = (ea.min(dia * 0.5), eb.min(dia * 0.5));
            let p0 = *a - dir * ea;
            let ring = (0..8)
                .map(|j| {
                    let th = j as f32 * std::f32::consts::TAU / 8.0 + std::f32::consts::PI / 8.0;
                    [p0.x + nv.x * th.cos() * r, p0.y + nv.y * th.cos() * r, elev + z + th.sin() * r]
                })
                .collect();
            let l = len + ea + eb;
            vec![Solid3 { id, kind: "PIPE", shape: Shape3::Prism { ring, dir: [dir.x * l, dir.y * l, 0.0] } }]
        }
        Kind::Terminal { p, size, z, .. } => vec![
            block(id, "TERMINAL", *p, *size, *size, 0.0, elev + z, elev + z + TERMINAL_FACE_H),
            block(id, "TERMINAL", *p, size * TERMINAL_NECK, size * TERMINAL_NECK, 0.0, elev + z + TERMINAL_FACE_H, elev + z + TERMINAL_FACE_H + TERMINAL_NECK_H),
        ],
        Kind::Equip { p, rot, et: EquipType::Custom(pid), w, d, h, .. } => match crate::parts::cached(*pid) {
            Some(mesh) if !mesh.empty => {
                let (cx, cy, bz) = ((mesh.lo.x + mesh.hi.x) * 0.5, (mesh.lo.y + mesh.hi.y) * 0.5, mesh.lo.z);
                let (s, c) = rot.sin_cos();
                let faces = mesh
                    .polys
                    .iter()
                    .filter(|f| f.v.len() >= 3)
                    .map(|f| {
                        f.v.iter()
                            .map(|q| {
                                let (x, y) = (q.x as f32 - cx, q.y as f32 - cy);
                                [p.x + x * c - y * s, p.y + x * s + y * c, elev + q.z as f32 - bz]
                            })
                            .collect()
                    })
                    .collect();
                vec![Solid3 { id, kind: "EQUIP", shape: Shape3::Mesh { faces, volume: mesh.volume } }]
            }
            _ => vec![block(id, "EQUIP", *p, *w, *d, *rot, elev, elev + h)],
        },
        Kind::Equip { p, w, d, h, rot, et, .. } => vec![block(id, "EQUIP", *p, *w, *d, *rot, elev + et.base(), elev + et.base() + h)],
        Kind::Sprinkler { p, z } => vec![block(id, "SPRINKLER", *p, 90.0, 90.0, 0.0, elev + z, elev + z + 120.0)],
        Kind::Light { p, w, d, z, rot } => vec![block(id, "LIGHT", *p, *w, *d, *rot, elev + z - 70.0, elev + z)],
        Kind::Panel { p, w, d, h, rot, .. } => vec![block(id, "PANEL", *p, *w, *d, *rot, elev + 200.0, elev + 200.0 + h)],
        Kind::Room { .. } | Kind::Grid { .. } | Kind::Dim { .. } | Kind::Text { .. } => vec![],
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::model::{p2, DuctSys, PipeSys, TraySys, WallType};

    /// One of every kind with a solid, numbers picked so the volumes can be worked out by hand.
    /// Returns the project and the ids, in the order wall, door, window, column, duct, pipe,
    /// tray, terminal, FCU, AHU, sprinkler, light, panel, part, rotated wall.
    pub(crate) fn every_kind() -> (Project, Vec<u64>) {
        let mut p = Project::blank();
        let wall = p.add(0, Kind::Wall { a: p2(0.0, 0.0), b: p2(5000.0, 0.0), t: 200.0, h: 3000.0, wt: WallType::Int200 });
        let ids = vec![
            wall,
            p.add(0, Kind::Door { host: wall, d: 2500.0, w: 900.0, h: 2100.0, flip: false }),
            p.add(0, Kind::Window { host: wall, d: 4000.0, w: 1000.0, h: 1200.0, sill: 900.0 }),
            p.add(0, Kind::Column { p: p2(8000.0, 0.0), w: 500.0, d: 400.0, h: 3000.0 }),
            p.add(0, Kind::Duct { a: p2(0.0, 2000.0), b: p2(3000.0, 6000.0), w: 400.0, h: 300.0, z: 2700.0, sys: DuctSys::Supply }),
            p.add(0, Kind::Pipe { a: p2(0.0, 3000.0), b: p2(3000.0, 7000.0), dia: 100.0, z: 2600.0, sys: PipeSys::ColdWater }),
            p.add(0, Kind::Tray { a: p2(0.0, 4000.0), b: p2(4000.0, 4000.0), w: 300.0, h: 100.0, z: 2900.0, sys: TraySys::Power }),
            p.add(0, Kind::Terminal { p: p2(1000.0, 1000.0), size: 600.0, flow: 300.0, z: 2700.0, sys: DuctSys::Supply }),
            p.add(0, Kind::Equip { p: p2(6000.0, 6000.0), w: 1200.0, d: 600.0, h: 300.0, rot: 0.0, et: EquipType::Fcu, name: "FCU-1".into() }),
            p.add(0, Kind::Equip { p: p2(9000.0, 6000.0), w: 2000.0, d: 1000.0, h: 1600.0, rot: std::f32::consts::FRAC_PI_2, et: EquipType::Ahu, name: "AHU-1".into() }),
            p.add(0, Kind::Sprinkler { p: p2(2000.0, 1000.0), z: 2800.0 }),
            p.add(0, Kind::Light { p: p2(3000.0, 1000.0), w: 1200.0, d: 300.0, z: 2700.0, rot: std::f32::consts::FRAC_PI_2 }),
            p.add(0, Kind::Panel { p: p2(500.0, -500.0), w: 800.0, d: 250.0, h: 1800.0, rot: 0.0, name: "P-1".into() }),
            // a part that was never made: its box stands in for it
            p.add(0, Kind::Equip { p: p2(12000.0, 0.0), w: 700.0, d: 500.0, h: 900.0, rot: 0.0, et: EquipType::Custom(987_654_321), name: "X".into() }),
            p.add(0, Kind::Wall { a: p2(0.0, 10000.0), b: p2(3000.0, 13000.0), t: 200.0, h: 3000.0, wt: WallType::Int200 }),
        ];
        (p, ids)
    }

    fn of(p: &Project, id: u64) -> Vec<Solid3> {
        element_solids(p, None, p.elements.iter().find(|e| e.id == id).unwrap())
    }
    fn vol(v: &[Solid3]) -> f64 {
        v.iter().map(|s| s.volume()).sum()
    }
    fn near(a: f64, b: f64, tol: f64) -> bool {
        (a - b).abs() <= tol
    }
    fn zr(v: &[Solid3]) -> (f32, f32) {
        v.iter().fold((f32::MAX, f32::MIN), |(lo, hi), s| {
            let (a, b) = s.bbox();
            (lo.min(a[2]), hi.max(b[2]))
        })
    }
    /// Volume from the faces (divergence theorem): positive only when they face outward.
    fn face_volume(s: &Solid3) -> f64 {
        let mut v = 0.0;
        for f in s.faces() {
            let p = |i: usize| [f[i][0] as f64, f[i][1] as f64, f[i][2] as f64];
            for i in 1..f.len() - 1 {
                let (a, b, c) = (p(0), p(i), p(i + 1));
                v += a[0] * (b[1] * c[2] - b[2] * c[1]) - a[1] * (b[0] * c[2] - b[2] * c[0]) + a[2] * (b[0] * c[1] - b[1] * c[0]);
            }
        }
        v / 6.0
    }

    #[test]
    fn v11_volumes_and_boxes_match_the_hand_sums() {
        let (p, ids) = every_kind();
        let [wall, door, window, column, duct, pipe, tray, term, fcu, ahu, spr, light, panel, part, rot] = ids[..] else { panic!() };
        // wall 5000×200×3000 less the door 900×2100 and the window 1000×1200
        let w = of(&p, wall);
        assert_eq!(w.len(), 6, "left, over the door, between, under and over the window, right");
        assert!(near(vol(&w), 3.0e9 - 900.0 * 200.0 * 2100.0 - 1000.0 * 200.0 * 1200.0, 1e3), "{}", vol(&w));
        let d = of(&p, door);
        assert_eq!(d.len(), 1);
        assert!(near(vol(&d), 900.0 * 45.0 * 2100.0, 10.0));
        assert_eq!(zr(&d), (0.0, 2100.0));
        let wi = of(&p, window);
        assert!(near(vol(&wi), 1000.0 * 30.0 * 1200.0, 10.0));
        assert_eq!(zr(&wi), (900.0, 2100.0));
        assert!(near(vol(&of(&p, column)), 500.0 * 400.0 * 3000.0, 10.0));
        // a 3-4-5 duct: 5000 long, centred at 2700
        let du = of(&p, duct);
        assert!(near(vol(&du), 5000.0 * 400.0 * 300.0, 1e3));
        assert_eq!(zr(&du), (2550.0, 2850.0));
        let (lo, hi) = du[0].bbox();
        // the ends are square to the run: corners stick out 200·(4/5) to each side in x
        assert!(near(lo[0] as f64, -160.0, 0.1) && near(hi[0] as f64, 3160.0, 0.1), "{lo:?} {hi:?}");
        // a DN100 pipe, 114.3 outside, 5000 long: an octagon whose flats touch the outside
        let pi = of(&p, pipe);
        let r = 114.3 / 2.0;
        assert!(near(vol(&pi), 8.0 * r * r * (std::f64::consts::PI / 8.0).tan() * 5000.0, 50.0), "{}", vol(&pi));
        let (a, b) = zr(&pi);
        assert!(near(a as f64, 2600.0 - r, 0.01) && near(b as f64, 2600.0 + r, 0.01), "{a} {b}");
        let tr = of(&p, tray);
        assert!(near(vol(&tr), 4000.0 * 300.0 * 100.0, 10.0));
        assert_eq!(zr(&tr), (2850.0, 2950.0));
        // a diffuser: the face 600×600×60 and its neck 240×240×200
        let t = of(&p, term);
        assert_eq!(t.len(), 2);
        assert!(near(vol(&t), 600.0 * 600.0 * 60.0 + 240.0 * 240.0 * 200.0, 10.0));
        assert_eq!(zr(&t), (2700.0, 2960.0));
        assert_eq!(zr(&of(&p, fcu)), (2800.0, 3100.0), "a fan coil hangs from its base height");
        // an air handler turned a quarter: 2000 along y, 1000 along x
        let ah = of(&p, ahu);
        let (lo, hi) = ah[0].bbox();
        assert!(near((hi[0] - lo[0]) as f64, 1000.0, 0.1) && near((hi[1] - lo[1]) as f64, 2000.0, 0.1), "{lo:?} {hi:?}");
        assert_eq!(zr(&ah), (0.0, 1600.0));
        let s = of(&p, spr);
        assert!(near(vol(&s), 90.0 * 90.0 * 120.0, 1.0));
        assert_eq!(zr(&s), (2800.0, 2920.0));
        let l = of(&p, light);
        assert!(near(vol(&l), 1200.0 * 300.0 * 70.0, 10.0));
        assert_eq!(zr(&l), (2630.0, 2700.0), "a light hangs under its height");
        let (lo, hi) = l[0].bbox();
        assert!(near((hi[0] - lo[0]) as f64, 300.0, 0.1), "{lo:?} {hi:?}");
        assert_eq!(zr(&of(&p, panel)), (200.0, 2000.0));
        let pa = of(&p, part);
        assert!(near(vol(&pa), 700.0 * 500.0 * 900.0, 10.0));
        // a wall at 45°: same volume, its box grows by the thickness across
        let ro = of(&p, rot);
        let len = (3000.0f64 * 3000.0 * 2.0).sqrt();
        assert!(near(vol(&ro), len * 200.0 * 3000.0, len * 200.0 * 3000.0 * 1e-5), "{}", vol(&ro));
        let (lo, hi) = ro[0].bbox();
        let h = 100.0 / 2f64.sqrt();
        assert!(near(lo[0] as f64, -h, 0.1) && near(hi[0] as f64, 3000.0 + h, 0.1) && near(lo[1] as f64, 10000.0 - h, 0.1), "{lo:?} {hi:?}");
        // every face list closes outward
        for e in &p.elements {
            for s in element_solids(&p, None, e) {
                assert!(near(face_volume(&s), s.volume(), s.volume() * 1e-4 + 1.0), "{} #{}: {} vs {}", s.kind, s.id, face_volume(&s), s.volume());
            }
        }
    }

    /// A wall 0..len along x, 3000 high and 200 thick, with doors `(d, w, h)` and windows
    /// `(d, w, h, sill)`; its pieces, built with the given end extensions.
    fn wall_with(len: f32, ext: (f32, f32), doors: &[(f32, f32, f32)], wins: &[(f32, f32, f32, f32)]) -> Vec<Solid3> {
        let mut p = Project::blank();
        let wall = p.add(0, Kind::Wall { a: p2(0.0, 0.0), b: p2(len, 0.0), t: 200.0, h: 3000.0, wt: WallType::Int200 });
        for &(d, w, h) in doors {
            p.add(0, Kind::Door { host: wall, d, w, h, flip: false });
        }
        for &(d, w, h, sill) in wins {
            p.add(0, Kind::Window { host: wall, d, w, h, sill });
        }
        let mut j = Joins::default();
        j.ext.insert(wall, ext);
        element_solids(&p, Some(&j), &p.elements[0])
    }

    /// Counts, on a 10 mm grid, how many pieces cover each cell of the wall face and checks it
    /// is 1 where the wall should be and 0 in the holes (`holes` are x0, x1, z0, z1, written out
    /// by hand). Also: no piece under 1 mm long or high, all 200 thick, and the volume.
    fn check_wall(v: &[Solid3], s0: f32, s1: f32, holes: &[(f32, f32, f32, f32)], vol_mm3: f64) {
        let boxes: Vec<_> = v.iter().map(|s| s.bbox()).collect();
        for (lo, hi) in &boxes {
            assert!(hi[0] - lo[0] >= 1.0 && hi[2] - lo[2] >= 1.0, "a piece too small: {lo:?} {hi:?}");
            assert!((hi[1] - lo[1] - 200.0).abs() < 0.01, "{lo:?} {hi:?}");
            assert!(lo[0] >= s0 - 0.01 && hi[0] <= s1 + 0.01 && lo[2] >= -0.01 && hi[2] <= 3000.01, "outside the wall: {lo:?} {hi:?}");
        }
        let (mut over, mut gap, mut filled) = (0, 0, 0);
        let mut x = s0 + 5.0;
        while x < s1 {
            let mut z = 5.0;
            while z < 3000.0 {
                let n = boxes.iter().filter(|(lo, hi)| lo[0] < x && x < hi[0] && lo[2] < z && z < hi[2]).count();
                let hole = holes.iter().any(|&(a, b, c, d)| a < x && x < b && c < z && z < d);
                match (hole, n) {
                    (true, 0) | (false, 1) => {}
                    (true, _) => filled += 1,
                    (false, 0) => gap += 1,
                    _ => over += 1,
                }
                z += 10.0;
            }
            x += 10.0;
        }
        assert_eq!((over, gap, filled), (0, 0, 0), "cells covered twice, left open, filled in a hole; {boxes:?}");
        assert!(near(vol(v), vol_mm3, vol_mm3 * 1e-6 + 10.0), "{} vs {}", vol(v), vol_mm3);
    }

    #[test]
    fn f6_wall_pieces_match_the_hand_sums_in_every_case_of_the_review() {
        let t = 200.0f64;
        let full = |len: f64| len * 3000.0 * t;
        // a small door inside a big one: the big one's hole only
        let v = wall_with(6000.0, (0.0, 0.0), &[(2000.0, 2000.0, 2400.0), (2000.0, 500.0, 2100.0)], &[]);
        check_wall(&v, 0.0, 6000.0, &[(1000.0, 3000.0, 0.0, 2400.0)], full(6000.0) - 2000.0 * 2400.0 * t);
        assert_eq!(v.len(), 3, "left, one lintel over both doors, right");
        // a window over a door in the same place: a band of wall between them
        let v = wall_with(6000.0, (0.0, 0.0), &[(2000.0, 900.0, 2100.0)], &[(2000.0, 900.0, 500.0, 2400.0)]);
        check_wall(&v, 0.0, 6000.0, &[(1550.0, 2450.0, 0.0, 2100.0), (1550.0, 2450.0, 2400.0, 2900.0)], full(6000.0) - 900.0 * 2600.0 * t);
        // a door past the end of the wall: cut at the end
        let v = wall_with(6000.0, (0.0, 0.0), &[(5800.0, 900.0, 2100.0)], &[]);
        check_wall(&v, 0.0, 6000.0, &[(5350.0, 6000.0, 0.0, 2100.0)], full(6000.0) - 650.0 * 2100.0 * t);
        // a window whose sill is above the wall: no hole at all
        let v = wall_with(6000.0, (0.0, 0.0), &[], &[(3000.0, 1000.0, 500.0, 3200.0)]);
        check_wall(&v, 0.0, 6000.0, &[], full(6000.0));
        assert_eq!(v.len(), 1);
        // a window reaching over the top of the wall: the hole stops at the top
        let v = wall_with(6000.0, (0.0, 0.0), &[], &[(3000.0, 1000.0, 1500.0, 2000.0)]);
        check_wall(&v, 0.0, 6000.0, &[(2500.0, 3500.0, 2000.0, 3000.0)], full(6000.0) - 1000.0 * 1000.0 * t);
        // an opening wider than the wall: cut at both ends
        let v = wall_with(2000.0, (0.0, 0.0), &[(1000.0, 2500.0, 2100.0)], &[]);
        check_wall(&v, 0.0, 2000.0, &[(0.0, 2000.0, 0.0, 2100.0)], full(2000.0) - 2000.0 * 2100.0 * t);
        assert_eq!(v.len(), 1, "only the lintel");
        // a door higher than the wall: no lintel of height 0
        let v = wall_with(6000.0, (0.0, 0.0), &[(3000.0, 900.0, 3300.0)], &[]);
        check_wall(&v, 0.0, 6000.0, &[(2550.0, 3450.0, 0.0, 3000.0)], full(6000.0) - 900.0 * 3000.0 * t);
        assert_eq!(v.len(), 2);
        // a window of width 0: nothing cut, no piece of length 0
        let v = wall_with(6000.0, (0.0, 0.0), &[], &[(3000.0, 0.0, 1200.0, 900.0)]);
        check_wall(&v, 0.0, 6000.0, &[], full(6000.0));
        // two doors that overlap in part, and a window wholly inside the second door
        let v = wall_with(6000.0, (0.0, 0.0), &[(2000.0, 1000.0, 2100.0), (2600.0, 1000.0, 2400.0)], &[(2800.0, 400.0, 600.0, 1000.0)]);
        let holes = [(1500.0, 2100.0, 0.0, 2100.0), (2100.0, 3100.0, 0.0, 2400.0)];
        check_wall(&v, 0.0, 6000.0, &holes, full(6000.0) - (600.0 * 2100.0 + 1000.0 * 2400.0) * t);
        // the two windows of the first test, then one more past the last: order does not matter
        let v = wall_with(6000.0, (0.0, 0.0), &[(4000.0, 900.0, 2100.0)], &[(1000.0, 1000.0, 1200.0, 900.0), (5000.0, 600.0, 600.0, 1200.0)]);
        let holes = [(500.0, 1500.0, 900.0, 2100.0), (3550.0, 4450.0, 0.0, 2100.0), (4700.0, 5300.0, 1200.0, 1800.0)];
        check_wall(&v, 0.0, 6000.0, &holes, full(6000.0) - (1000.0 * 1200.0 + 900.0 * 2100.0 + 600.0 * 600.0) * t);
        // end extensions from the joins: the wall runs -150..6250 and the openings near the ends
        // are cut there
        let v = wall_with(6000.0, (150.0, 250.0), &[(100.0, 900.0, 2100.0), (6100.0, 900.0, 2100.0)], &[]);
        check_wall(&v, -150.0, 6250.0, &[(-150.0, 550.0, 0.0, 2100.0), (5650.0, 6250.0, 0.0, 2100.0)], 6400.0 * 3000.0 * t - (700.0 + 600.0) * 2100.0 * t);
        let (lo, hi) = v.iter().map(|s| s.bbox()).fold(([f32::MAX; 3], [f32::MIN; 3]), |(a, b), (l, h)| ([a[0].min(l[0]), 0.0, 0.0], [b[0].max(h[0]), 0.0, 0.0]));
        assert_eq!((lo[0], hi[0]), (-150.0, 6250.0), "both ends reach their joins");
        // a plain wall with its joins: one piece
        let v = wall_with(6000.0, (100.0, 100.0), &[], &[]);
        assert_eq!(v.len(), 1);
        check_wall(&v, -100.0, 6100.0, &[], 6200.0 * 3000.0 * t);
    }

    #[test]
    fn f6_a_pipe_reaches_no_more_than_half_its_size_into_a_join() {
        let mut p = Project::blank();
        let pipe = p.add(0, Kind::Pipe { a: p2(0.0, 0.0), b: p2(4000.0, 0.0), dia: 100.0, z: 2600.0, sys: PipeSys::ColdWater });
        let small = p.add(0, Kind::Pipe { a: p2(0.0, 1000.0), b: p2(4000.0, 1000.0), dia: 100.0, z: 2600.0, sys: PipeSys::ColdWater });
        let mut j = Joins::default();
        j.ext.insert(pipe, (500.0, 300.0));
        j.ext.insert(small, (20.0, 30.0));
        let at = |id: u64| element_solids(&p, Some(&j), p.elements.iter().find(|e| e.id == id).unwrap());
        let r = 114.3 / 2.0;
        let area = 8.0 * r * r * (std::f64::consts::PI / 8.0).tan();
        let v = at(pipe);
        let (lo, hi) = v[0].bbox();
        assert!(near(lo[0] as f64, -50.0, 0.01) && near(hi[0] as f64, 4050.0, 0.01), "cut to 50 at each end: {lo:?} {hi:?}");
        assert!(near(vol(&v), area * 4100.0, 50.0), "{}", vol(&v));
        let (lo, hi) = at(small)[0].bbox();
        assert!(near(lo[0] as f64, -20.0, 0.01) && near(hi[0] as f64, 4030.0, 0.01), "a short extension stays: {lo:?} {hi:?}");
    }

    #[test]
    fn f6_a_wide_door_has_two_leaves() {
        let mut p = Project::blank();
        let wall = p.add(0, Kind::Wall { a: p2(0.0, 0.0), b: p2(6000.0, 0.0), t: 200.0, h: 3000.0, wt: WallType::Int200 });
        let wide = p.add(0, Kind::Door { host: wall, d: 2000.0, w: 1600.0, h: 2100.0, flip: false });
        let narrow = p.add(0, Kind::Door { host: wall, d: 4500.0, w: 900.0, h: 2100.0, flip: false });
        let v = of(&p, wide);
        assert_eq!(v.len(), 2, "two leaves of 800");
        let mut xs: Vec<_> = v.iter().map(|s| { let (lo, hi) = s.bbox(); (lo[0], hi[0]) }).collect();
        xs.sort_by(|a, b| a.0.total_cmp(&b.0));
        assert_eq!(xs, vec![(1200.0, 2000.0), (2000.0, 2800.0)]);
        assert!(near(vol(&v), 1600.0 * 45.0 * 2100.0, 10.0));
        assert_eq!(of(&p, narrow).len(), 1);
    }

    #[test]
    fn v11_no_solid_where_there_is_nothing() {
        let mut p = Project::blank();
        let text = p.add(0, Kind::Text { p: p2(0.0, 0.0), s: "BWO wall=#1 svc=#2".into(), size: 250.0 });
        let lonely = p.add(0, Kind::Door { host: 999, d: 100.0, w: 900.0, h: 2100.0, flip: false });
        let short = p.add(0, Kind::Duct { a: p2(0.0, 0.0), b: p2(0.5, 0.0), w: 400.0, h: 300.0, z: 2700.0, sys: DuctSys::Supply });
        for id in [text, lonely, short] {
            assert!(of(&p, id).is_empty(), "#{id}");
        }
        assert_eq!(kind_name(&p.elements[0].kind), None, "a sleeve mark is a note, not a solid");
    }

    /// The 3D view and the clash check keep their own shapes; these tests hold them to the same
    /// heights. (The 3D view draws a pipe by its nominal size, inside the outer one.)
    #[test]
    fn v11_heights_agree_with_the_3d_view_and_the_clash_check() {
        let (p, ids) = every_kind();
        let cc = eframe::CreationContext::_new_kittest(eframe::egui::Context::default());
        let mut app = crate::app::App::new(&cc, Some("x.png".into()), None, None);
        app.replace_project(p.clone(), None);
        app.ensure_joins();
        let faces = app.build_faces();
        for &id in &ids {
            let e = p.elements.iter().find(|e| e.id == id).unwrap();
            let (z0, z1) = zr(&element_solids(&p, Some(&app.joins), e));
            let (f0, f1) = faces.iter().filter(|f| f.id == id).flat_map(|f| f.pts.iter()).fold((f32::MAX, f32::MIN), |(a, b), q| (a.min(q.z), b.max(q.z)));
            if matches!(e.kind, Kind::Pipe { .. }) {
                assert!(z0 <= f0 && z1 >= f1, "pipe #{id}: {z0}..{z1} holds the view's {f0}..{f1}");
            } else {
                assert!((z0 - f0).abs() < 0.5 && (z1 - f1).abs() < 0.5, "#{id}: {z0}..{z1} vs 3D {f0}..{f1}");
            }
            if let Some(c) = crate::clash::own_solid(&p, e) {
                // the clash check takes a diffuser by its face only
                let top = if matches!(e.kind, Kind::Terminal { .. }) { z0 + 60.0 } else { z1 };
                assert!((c.z.0 - z0).abs() < 0.01 && (c.z.1 - top).abs() < 0.01, "#{id}: {z0}..{top} vs clash {:?}", c.z);
            }
        }
    }
}
