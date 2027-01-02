//! Fabrication spooling, standard-length splitting, fitting topology extraction,
//! Compartment damper candidates, sprinkler coverage and fire pipe bracing.
//! Pure Rust: 100% compatible with both desktop and `wasm32` (no `std::fs`).

use crate::model::{seg_intersect, Kind, Project, P2};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Standard rectangular duct fabrication length (mm).
pub const DUCT_STD_LEN_MM: f32 = 1500.0;
/// Standard pipe fabrication length (mm).
pub const PIPE_STD_LEN_MM: f32 = 6000.0;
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

/// Outcome of the rough sprinkler grid check (adaptive cells in wall compartments).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SprinklerCoverageStatus {
    /// No heads, or nothing to check (no rooms and no walls).
    #[default]
    NotApplicable,
    /// Every zone either passes or has an outline the exact distance check
    /// cannot settle (diagonal walls, an oversized grid). Not a coverage pass.
    NeedsReview,
    /// An uncovered location, a distance over 2100 mm without a fire-resistance
    /// declaration, or levels left unchecked.
    NotCovered,
    /// The rough check found no gap. Not a coverage pass.
    RoughCheckNoGapFound,
}

impl SprinklerCoverageStatus {
    /// Code used in MCP replies.
    pub fn code(self) -> &'static str {
        match self {
            Self::NotApplicable => "not_applicable",
            Self::NeedsReview => "needs_review",
            Self::NotCovered => "not_covered",
            Self::RoughCheckNoGapFound => "rough_check_no_gap_found",
        }
    }

    /// Korean label used in the CSV, MCP and PlanScript.
    pub fn label(self) -> &'static str {
        match self {
            Self::NotApplicable => "해당 없음",
            Self::NeedsReview => "확인 필요",
            Self::NotCovered => "미충족",
            Self::RoughCheckNoGapFound => "간이 점검에서 빈 곳을 찾지 못함",
        }
    }
}

/// Scope note attached to every coverage result.
pub const SPRINKLER_COVERAGE_SCOPE_NOTE: &str =
    "250~31.25 mm 간이 점검, NFPC 103 살수 계산 아님. 무대부와 특수가연물 1.7 m, 보·덕트 가림 미지원";
/// Added when the zones are rooms: the rest of the floor was not looked at.
pub const SPRINKLER_OUTSIDE_ROOMS_NOTE: &str = "벽이 닫히지 않아 실만 점검";

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct FabSpoolReport {
    pub pieces: Vec<SpoolPiece>,
    pub duct_spools: usize,
    pub pipe_spools: usize,
    pub fittings_count: usize,
    pub fire_dampers_fd: usize,
    pub sprinkler_heads_needed: usize,
    /// Heads in the model.
    #[serde(default)]
    pub sprinkler_heads_present: usize,
    /// Result of the rough grid check. It is never a pass: the best result is
    /// "no gap found by the rough check". Not an NFPC 103 coverage calculation.
    #[serde(default)]
    pub sprinkler_coverage_status: SprinklerCoverageStatus,
    /// Compartments with uncovered points or an unverified radius.
    pub uncovered_zones: usize,
    /// Compartments left for review (slanted wall or grid limit), counted apart
    /// from the uncovered ones.
    #[serde(default)]
    pub review_zones: usize,
    /// Zones checked (rooms, or the wall outline of each level when the model has no rooms).
    #[serde(default)]
    pub coverage_zones_checked: usize,
    /// Levels with rooms, walls or heads where no zone was checked.
    #[serde(default)]
    pub coverage_levels_not_checked: Vec<usize>,
    /// Korean summary of the coverage result and why it is not ok.
    #[serde(default)]
    pub coverage_note: String,
    pub four_way: usize,
    pub nonfire_runs: usize,
    pub nonfire_transverse: usize,
    pub nonfire_longitudinal: usize,
    pub brace_runs: Vec<BraceRun>,
    /// Pipe, duct and tray fittings (the tray count includes the communication ones).
    pub fitting_counts: [usize; 3],
    /// Communication tray fittings (4C W2), also in `fitting_counts[2]`; not written when 0.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub comm_tray_fittings: usize,
    pub by_owner: BTreeMap<u64, Vec<String>>,
    pub damper_note: String,
    pub unconfirmed_walls: usize,
    pub coverage: crate::coverage::Coverage,
    pub seismic_braces_transverse: usize,
    pub seismic_braces_longitudinal: usize,
}

pub const SEISMIC_TRANSVERSE_NOTE: &str = "소방시설의 내진설계 기준 제10조, 양 끝 1.8 m와 12 m 간격, 예비";
pub const SEISMIC_LONGITUDINAL_NOTE: &str = "소방시설의 내진설계 기준 제10조, 24 m 간격, 예비";
pub const NONFIRE:&str="비구조요소 내진 지지, 건축주 협의 대상 (KDS 41 17 00 18.1.1(3) 원문 대조 전), 선택 시 수평 직선 구간별 12/24 m 가정, 예시 단가";
pub const DAMPER: &str =
    "건축물의 피난ㆍ방화구조 등의 기준에 관한 규칙 제14조, FIRE_WALL과 층간 풍도, 반도체공장 예외 확인 필요";
use crate::mepnet::{
    self,
    graph::{FireRole, PipeGraph},
    RunClass,
};
use crate::model::{DuctSys, PipeSys};
use std::collections::BTreeSet;

#[derive(Default, Debug, Clone, Serialize, Deserialize)]
pub struct BraceRun {
    pub level: usize,
    pub system: String,
    pub role: String,
    pub length_mm: f64,
    pub transverse: usize,
    pub longitudinal: usize,
    pub four_way: usize,
    pub nonfire: bool,
    pub selected: bool,
}
/// 07g: a run length in whole tenths of a millimetre, the drawing grid. Every brace
/// threshold and spacing is compared on this one value: the f32 coordinates of a moved,
/// rotated or reordered copy put a merged length a few hundredths of a millimetre either
/// side of its drawn value (24,000 mm as 23,999.98 or 24,000.02), and a length exactly
/// on a threshold (3,700 mm branch, 24,000 mm spacing) then flipped its count. A relative
/// tolerance did not fit the grid either: 1e-5 of 24,000 mm is 0.24 mm and swallowed
/// 24,000.1 and 24,000.2. Rounding to 0.1 mm keeps drawn tenths apart and absorbs noise
/// under 0.05 mm (f32 at 3e5 mm coordinates is 0.03 mm; spans are taken in f64 from the
/// line's own start, see `Straight::group`).
fn tenths(mm: f64) -> i64 {
    (mm * 10.).round() as i64
}
/// 07g: braces at `each` mm spacing over `mm` mm (already on the 0.1 mm grid), at least one.
fn spaced(mm: f64, each: f64) -> usize {
    let (n, e) = (tenths(mm), tenths(each));
    if n <= 0 { 0 } else { ((n + e - 1) / e).max(1) as usize }
}
pub fn brace_counts(mm: f64, branch: bool, from_riser: bool, vertical: bool) -> (usize, usize, usize) {
    let mm = tenths(mm) as f64 / 10.;
    if vertical {
        return (0, 0, if mm <= 1000. { 0 } else { spaced(mm, 8000.) });
    }
    if mm <= 0. || (from_riser && mm <= 1200.) || (branch && mm < 3700.) {
        return (0, 0, 0);
    }
    let t = if mm < 6000. {
        1
    } else {
        (1 + spaced(mm - 3600., 12000.)).max(2)
    };
    (t, if branch { 0 } else { spaced(mm, 24000.) }, 0)
}
/// Project intervals on a canonical direction, also for diagonal lines. Union
/// touching segments and duplicates, preserving level, height and fire role.
#[derive(Default)]
struct Straight {
    lines: BTreeMap<(usize, i32, i64, i64, u8), Vec<(f64, f64, bool, usize)>>,
    /// 07g: horizontal pieces by (level, height, role): angle, direction, ends, riser.
    pieces: BTreeMap<(usize, i64, u8), Vec<(f64, P2, P2, P2, bool)>>,
}
impl Straight {
    fn add(&mut self, l: usize, a: P2, b: P2, z: f32, role: u8, riser: bool) {
        // 07g: one direction per piece, whichever end it was drawn from. The old test
        // d.x == 0 split a line along the y axis whose pieces differ by f32 noise in x
        // (d.x about +-5e-8) into a +y and a -y line. Directions within 1e-6 of an axis
        // are that axis; `group` then finds the pieces of each line.
        let mut d = (b - a).norm();
        if d.x.abs() <= 1e-6 {
            d = crate::model::p2(0., 1.)
        } else if d.y.abs() <= 1e-6 {
            d = crate::model::p2(1., 0.)
        } else if d.x < 0. {
            d = -d
        }
        self.pieces.entry((l, (z / 10.).round() as i64, role)).or_default().push((d.y.atan2(d.x) as f64, d, a, b, riser));
    }
    /// 07g: pieces on one line are found by geometry, not by rounded keys. The longest
    /// piece starts a line; a piece joins the first line (longest first) whose axis both of
    /// its ends lie within 1 mm of, at an angle within what f32 noise allows for its length.
    /// Rounding angle and offset put pieces of one line on either side of a rounding edge
    /// when a model was moved, rotated or drawn in another order, and a 10 mm piece has an
    /// angle noise of 1e-3 rad far from the origin; each part was braced on its own.
    fn group(&mut self) {
        let mut next = 0i64;
        for ((l, z, role), mut v) in std::mem::take(&mut self.pieces) {
            let len = |x: &(f64, P2, P2, P2, bool)| x.2.dist(x.3);
            v.sort_by(|x, y| len(y).total_cmp(&len(x)).then(x.0.total_cmp(&y.0)).then(x.2.x.total_cmp(&y.2.x)).then(x.2.y.total_cmp(&y.2.y)));
            // Lines as (origin, direction, member indices).
            let mut lines: Vec<(P2, P2, Vec<usize>)> = vec![];
            for (k, x) in v.iter().enumerate() {
                let tol = (0.2 / len(x).max(1e-3) as f64).max(1e-4);
                let off = |o: P2, d: P2, q: P2| d.cross(q - o).abs();
                let at = lines.iter().position(|(o, d, _)| {
                    let turn = (d.x * x.1.y - d.y * x.1.x).abs() as f64;
                    turn <= tol && off(*o, *d, x.2) <= 1. && off(*o, *d, x.3) <= 1.
                });
                match at {
                    Some(n) => lines[n].2.push(k),
                    None => lines.push((x.2, x.1, vec![k])),
                }
            }
            for (o, d, members) in lines {
                next += 1;
                let spans = self.lines.entry((l, 0, next, z, role)).or_default();
                // Positions along the line in f64 from its own start: an f32 dot product of
                // coordinates near 3e5 mm (a model far from the origin) is off by 0.03 mm
                // per end before any rounding.
                let at = |q: P2| (q.x as f64 - o.x as f64) * d.x as f64 + (q.y as f64 - o.y as f64) * d.y as f64;
                for k in members {
                    let (_, _, a, b, riser) = v[k];
                    let (a, b) = (at(a), at(b));
                    spans.push((a.min(b), a.max(b), riser, l))
                }
            }
        }
    }
    fn vertical(&mut self, g: &PipeGraph, e: &mepnet::graph::Edge) {
        let [i, j] = e.ends;
        let (a, b) = (g.nodes[i], g.nodes[j]);
        self.lines
            .entry((
                usize::MAX,
                0,
                (a.p.x * 2.).round() as i64,
                (a.p.y * 2.).round() as i64,
                4,
            ))
            .or_default()
            .push((a.z.min(b.z) as f64, a.z.max(b.z) as f64, false, e.level));
    }
    fn collect(mut self, p: &Project, runs: &crate::runtable::RunTable, class: RunClass, r: &mut FabSpoolReport) {
        self.group();
        for ((_, _, _, _, role), mut spans) in self.lines {
            spans.sort_by(|x, y| x.0.total_cmp(&y.0));
            let mut it = spans.into_iter().peekable();
            while let Some((a, mut b, mut riser, l)) = it.next() {
                while it.peek().is_some_and(|next| next.0 <= b + 1.) {
                    let (_, hi, stub, _) = it.next().unwrap();
                    b = b.max(hi);
                    riser |= stub
                }
                // 07g: one length on the 0.1 mm grid for every threshold and spacing below.
                let len = tenths(b - a) as f64 / 10.;
                let nf = class != RunClass::Pipe(PipeSys::Fire);
                let selected = !nf || crate::mepdim::selected(p, runs, l, "seismic_nonfire");
                let (t, z, v) = if nf {
                    r.nonfire_runs += 1;
                    if selected {
                        (spaced(len, 12000.), spaced(len, 24000.), 0)
                    } else {
                        (0, 0, 0)
                    }
                } else if role == 3 {
                    (0, 0, 0)
                } else {
                    brace_counts(len, role == 2, riser, role == 4)
                };
                let label = match role {
                    0 => "비소방",
                    1 => "교차·주관",
                    2 => "가지 65A 이상",
                    3 => "가지 65A 미만 또는 접속관",
                    _ => "수직",
                };
                r.brace_runs.push(BraceRun {
                    level: l,
                    system: class.label(),
                    role: format!("{label}{}", if riser { " 입상 분기" } else { "" }),
                    length_mm: len,
                    transverse: t,
                    longitudinal: z,
                    four_way: v,
                    nonfire: nf,
                    selected,
                });
            }
        }
    }
}
fn topology(p: &Project, table: &crate::runtable::RunTable, class: RunClass, r: &mut FabSpoolReport) {
    let g = mepnet::pipe_graph(p, class);
    let fire = class == RunClass::Pipe(PipeSys::Fire);
    let roles = if fire {
        let mut roots = g.fire_roots(p);
        if roots.is_empty() {
            roots.extend(g.open_ends().first().copied())
        }
        let heads = p
            .elements
            .iter()
            .filter(|e| matches!(e.kind, Kind::Sprinkler { .. }))
            .flat_map(|e| g.device_nodes(e.id))
            .collect();
        g.classify(&g.walk(roots), &heads).0
    } else {
        vec![]
    };
    let mut runs = Straight::default();
    if fire {
        let stub_nodes: BTreeSet<_> = g
            .sources
            .iter()
            .copied()
            .chain(g.edges.iter().filter(|e| e.riser).flat_map(|e| e.ends))
            .collect();
        // 07g: a joint node takes the position of whichever run reached it first, which
        // follows the storage order; a branch end up to JOIN_MM off the main can become the
        // joint and tilt the main pieces on either side of it. The pieces are laid on the
        // line and height of their own drawn pipe instead, as for the other classes below.
        let own: BTreeMap<u64, (P2, P2, f32)> = p
            .elements
            .iter()
            .filter_map(mepnet::run_of)
            .filter(|x| x.class == class)
            .map(|x| (x.id, (x.a, x.b, x.z)))
            .collect();
        for (k, e) in g.edges.iter().enumerate() {
            if e.vertical {
                runs.vertical(&g, e);
                continue;
            }
            let role = match roles[k] {
                FireRole::Main | FireRole::Extension => 1,
                FireRole::Branch if e.w >= 65. => 2,
                _ => 3,
            };
            let [a, b] = e.ends.map(|i| g.nodes[i]);
            let (pa, pb, z) = match own.get(&e.id) {
                Some(&(s, t, z)) if s.dist(t) > 0.001 => {
                    let d = (t - s).norm();
                    let on = |q: P2| s + d * (q - s).dot(d);
                    (on(a.p), on(b.p), z)
                }
                _ => (a.p, b.p, a.z),
            };
            runs.add(e.level, pa, pb, z, role, e.ends.iter().any(|n| stub_nodes.contains(n)));
        }
    } else {
        for x in p
            .elements
            .iter()
            .filter_map(mepnet::run_of)
            .filter(|x| x.class == class)
        {
            runs.add(x.level, x.a, x.b, x.z, 0, false)
        }
    }
    runs.collect(p, table, class, r);
    // 07b: fittings are counted on the graph where fixture stubs are part of their parent.
    let g = mepnet::fitting_graph(p, class);
    let mut points: Vec<_> = (0..g.nodes.len()).filter(|&i| g.adj[i].len() >= 2).collect();
    points.sort_by(|&a, &b| {
        let (x, y) = (g.nodes[a], g.nodes[b]);
        x.z.total_cmp(&y.z)
            .then(x.p.x.total_cmp(&y.p.x))
            .then(x.p.y.total_cmp(&y.p.y))
            .then_with(|| {
                g.adj[a]
                    .iter()
                    .map(|v| g.edges[v.1].id)
                    .min()
                    .cmp(&g.adj[b].iter().map(|v| g.edges[v.1].id).min())
            })
    });
    for i in points {
        let pieces: Vec<(&str, String)> = if let Some(two) = g.corner_drop_fittings(i) {
            two.into()
        } else {
            let Some((kind, spec, red)) = g.fitting(i) else {
                continue;
            };
            std::iter::once((kind, spec)).chain(red.map(|s| ("레듀서", s))).collect()
        };
        let owner_edge = g.adj[i].iter().map(|&(_, k)| &g.edges[k]).min_by_key(|e| e.id).unwrap();
        let owner = owner_edge.id;
        let level = owner_edge.level;
        for (name, spec) in pieces {
            let cat = match class {
                RunClass::Pipe(_) => 0,
                RunClass::Duct(_) => 1,
                RunClass::Tray(_) => 2,
            };
            r.fittings_count += 1;
            r.fitting_counts[cat] += 1;
            if class == RunClass::Tray(crate::model::TraySys::Comm) {
                r.comm_tray_fittings += 1;
            }
            let tag = format!("F-{:03}", r.fittings_count);
            r.by_owner
                .entry(owner)
                .or_default()
                .push(format!("{tag} {name} {spec}"));
            r.pieces.push(SpoolPiece {
                tag,
                level,
                kind: name.into(),
                spec,
                system: class.label(),
                qty: 1.,
                unit: "EA".into(),
                length_mm: 0.,
            })
        }
    }
}
pub fn damper_locations(p: &Project) -> (Vec<(usize, String, DuctSys, f32, f32)>, usize) {
    let mut crossings = BTreeMap::new();
    let mut result = vec![];
    let mut walls = BTreeMap::<usize, Vec<_>>::new();
    for wall in &p.elements {
        if let Kind::Wall { a, b, h, .. } = wall.kind {
            let fire = crate::engineering::tag(&wall.kind, &wall.note, "FIRE_WALL") == Some("1")
                || wall.note.split_whitespace().any(|s| s == "FIRE_WALL");
            walls.entry(wall.level).or_default().push((wall.id, a, b, h, fire))
        }
    }
    for duct in &p.elements {
        if let Kind::Duct { a, b, z, h, w, sys } = duct.kind {
            for &(id, u, v, height, fire) in walls.get(&duct.level).into_iter().flatten() {
                if z - h * 0.5 >= height || z + h * 0.5 <= 0. {
                    continue;
                }
                if let Some(q) = seg_intersect(a, b, u, v) {
                    let entry = crossings
                        .entry((
                            duct.level,
                            id,
                            sys,
                            (q.x * 10.).round() as i64,
                            (q.y * 10.).round() as i64,
                            (z * 10.).round() as i64,
                        ))
                        .or_insert((false, false, fire, w, h));
                    for c in [a, b] {
                        let side = (v - u).cross(c - u);
                        entry.0 |= side < 0.;
                        entry.1 |= side > 0.
                    }
                }
            }
        }
    }
    let mut missed = 0;
    for ((l, id, sys, _, _, _), (left, right, fire, w, h)) in crossings {
        if left && right {
            if fire {
                result.push((l, format!("FIRE_WALL #{id}"), sys, w, h))
            } else {
                missed += 1
            }
        }
    }
    for link in mepnet::riser_links(p) {
        let RunClass::Duct(sys) = link.class else { continue };
        let lo = p.levels[link.lower_level].elev;
        let hi = p.levels[p.get(link.upper).unwrap().level].elev;
        for level in p.levels.iter().filter(|l| l.elev > lo && l.elev <= hi) {
            result.push((
                link.lower_level,
                format!("{} 바닥 입상 #{}", level.name, link.upper),
                sys,
                link.w,
                link.h,
            ))
        }
    }
    (result, missed)
}
pub fn compartment_limit(storey: usize, sprinklers: bool, finish: Option<bool>) -> usize {
    (if storey <= 10 {
        1000
    } else if finish == Some(true) {
        500
    } else {
        200
    }) * if sprinklers { 3 } else { 1 }
}
pub fn fire_compartments(p: &Project) -> Vec<String> {
    let mut map = BTreeMap::<usize, (bool, f64)>::new();
    for e in &p.elements {
        let v = map.entry(e.level).or_default();
        match e.kind {
            Kind::Sprinkler { .. } => v.0 = true,
            Kind::Room { a, b, .. } => v.1 += ((a.x - b.x) * (a.y - b.y)).abs() as f64 / 1e6,
            _ => (),
        }
    }
    let mut keys: Vec<_> = map
        .keys()
        .copied()
        .filter(|&l| {
            p.levels
                .get(l)
                .is_some_and(|x| x.elev >= 0. && !x.name.contains("지하") && !x.name.starts_with('B'))
        })
        .collect();
    keys.sort_by(|&a, &b| p.levels[a].elev.total_cmp(&p.levels[b].elev));
    map.iter()
        .map(|(&l, &(heads, m2))| {
            let s = keys.iter().position(|&x| x == l).map_or(0, |i| i + 1);
            let finish = crate::engineering::input(p, l, "fire_finish_noncombustible").and_then(|v| v.as_bool());
            let limit = compartment_limit(s, heads, finish);
            let area = p
                .run_table
                .row(l)
                .map_or(m2, |x| (x.width_mm * x.depth_mm) as f64 / 1e6)
                .max(m2);
            format!(
                "{} {:.2} m2, {} m2 이내마다 {}{}{}",
                p.level_name(l),
                area,
                limit,
                if heads {
                    "헤드 설치 가정"
                } else {
                    "자동소화 미확인"
                },
                if s > 10 && finish.is_none() {
                    " 마감 확인 필요"
                } else {
                    ""
                },
                if area > limit as f64 {
                    " 구획 확인 필요"
                } else {
                    ""
                }
            )
        })
        .collect()
}
pub fn analyze_fab_spools(proj: &Project) -> FabSpoolReport {
    let mut r = quantities(proj, &proj.run_table);
    let c = crate::coverage::sprinkler_coverage(proj);
    r.sprinkler_heads_present = c.heads;
    r.sprinkler_heads_needed = c.zones.iter().map(|z| z.needed).sum();
    r.coverage_zones_checked = c.zones.len();
    r.coverage_levels_not_checked = c.not_checked.clone();
    r.uncovered_zones = c.zones.iter().filter(|z| z.verdict != "pass" && z.verdict != "needs_review").count();
    r.review_zones = c.zones.iter().filter(|z| z.verdict == "needs_review").count();
    // A real gap, or a walled level without heads (heads may be missing), is
    // not covered. Any head to check that no zone holds, on a level that could
    // not be checked or beside checked rooms, leaves the check for review.
    // Heads only in rooms left out by name leave nothing to check.
    let headed_review = c.reviews.iter().any(|r| r.heads > 0);
    use SprinklerCoverageStatus::*;
    r.sprinkler_coverage_status = if c.heads == 0 {
        NotApplicable
    } else if r.uncovered_zones > 0 || c.headless_level_unchecked() {
        NotCovered
    } else if c.target_heads() == 0 {
        NotApplicable
    } else if r.review_zones > 0 || headed_review || c.heads_left_unchecked() {
        NeedsReview
    } else {
        RoughCheckNoGapFound
    };
    r.coverage_note = format!(
        "{}: {}{}, {SPRINKLER_COVERAGE_SCOPE_NOTE}",
        r.sprinkler_coverage_status.label(),
        if c.heads == 0 { "헤드 없음, " } else { "" },
        c.note(proj)
    );
    r.coverage = c;
    r
}
pub(crate) fn quantities(proj: &Project, table: &crate::runtable::RunTable) -> FabSpoolReport {
    let mut r = FabSpoolReport::default();
    let mut classes = BTreeSet::new();
    for x in proj.elements.iter().filter_map(mepnet::run_of) {
        classes.insert(x.class);
        let (n, prefix, kind, spec, std) = match x.class {
            RunClass::Pipe(_) => (
                &mut r.pipe_spools,
                "P",
                "배관 직관",
                format!("{}A", x.w),
                PIPE_STD_LEN_MM,
            ),
            RunClass::Duct(_) => (
                &mut r.duct_spools,
                "D",
                "덕트 직관",
                format!("{}x{}", x.w, x.h),
                DUCT_STD_LEN_MM,
            ),
            RunClass::Tray(_) => continue,
        };
        let mut left = x.len();
        while left > 0.5 {
            *n += 1;
            r.pieces.push(SpoolPiece {
                tag: format!("{prefix}-{:03}", *n),
                system: x.class.label(),
                kind: kind.into(),
                spec: spec.clone(),
                level: x.level,
                length_mm: left.min(std),
                qty: 1.,
                unit: "EA".into(),
            });
            left -= std
        }
    }
    for class in classes {
        topology(proj, table, class, &mut r)
    }
    let (dampers, unknown) = damper_locations(proj);
    r.unconfirmed_walls = unknown;
    r.damper_note = format!("{DAMPER}. 방화구획 정보 없음, 벽 관통 {unknown}곳 확인 필요");
    let mut dampers = dampers;
    dampers.sort_by(|u, v| (&u.1, proj.level_name(u.0)).cmp(&(&v.1, proj.level_name(v.0))));
    for (level, spec, _, _, _) in dampers {
        r.fire_dampers_fd += 1;
        r.pieces.push(SpoolPiece {
            tag: format!("FD-{:03}", r.fire_dampers_fd),
            system: "덕트".into(),
            kind: "방화댐퍼".into(),
            spec,
            level,
            length_mm: 0.,
            qty: 1.,
            unit: "EA".into(),
        })
    }
    let mut grouped = BTreeMap::<(usize, bool), [usize; 4]>::new();
    for b in &r.brace_runs {
        let v = grouped.entry((b.level, b.nonfire)).or_default();
        v[0] += b.transverse;
        v[1] += b.longitudinal;
        v[2] += b.four_way;
        v[3] += 1
    }
    for ((l, nf), [t, z, v, n]) in grouped {
        if nf {
            r.nonfire_transverse += t;
            r.nonfire_longitudinal += z
        } else {
            r.seismic_braces_transverse += t;
            r.seismic_braces_longitudinal += z;
            r.four_way += v
        }
        for (key, kind, qty, note) in [
            ("T", "횡방향 내진 버팀대", t, SEISMIC_TRANSVERSE_NOTE),
            ("L", "종방향 내진 버팀대", z, SEISMIC_LONGITUDINAL_NOTE),
            (
                "V",
                "4방향 내진 버팀대",
                v,
                "소방시설의 내진설계 기준 제11조, 1 m 초과 8 m 간격 예비",
            ),
        ] {
            if qty == 0 && !(nf && key == "T") {
                continue;
            }
            r.pieces.push(SpoolPiece {
                tag: format!("{}-{key}-{}", if nf { "NS" } else { "SB" }, proj.level_name(l)),
                level: l,
                system: if nf { "비소방" } else { "소방" }.into(),
                kind: kind.into(),
                qty: qty as f32,
                unit: "EA".into(),
                length_mm: 0.,
                spec: if nf {
                    format!("{NONFIRE}, {n}구간")
                } else {
                    note.into()
                },
            })
        }
    }
    r
}

impl FabSpoolReport {
    /// Allocate once-resolved graph items to the floors billed, even when the
    /// upper and lower connections belong to different budgets.
    pub fn share(&self, scope: &BTreeSet<usize>) -> Self {
        let mut r = Self {
            damper_note: self.damper_note.clone(),
            ..Default::default()
        };
        for piece in &self.pieces {
            if !scope.contains(&piece.level) {
                continue;
            }
            if piece.tag.starts_with("F-") {
                let idx = if piece.system.starts_with("배관") {
                    0
                } else if piece.system.starts_with("덕트") {
                    1
                } else {
                    2
                };
                r.fitting_counts[idx] += 1;
                r.fittings_count += 1;
                if piece.system.starts_with("통신 트레이") {
                    r.comm_tray_fittings += 1;
                }
            } else if piece.tag.starts_with("FD-") {
                r.fire_dampers_fd += 1
            }
        }
        for b in &self.brace_runs {
            if !scope.contains(&b.level) {
                continue;
            }
            if b.nonfire {
                r.nonfire_runs += 1;
                r.nonfire_transverse += b.transverse;
                r.nonfire_longitudinal += b.longitudinal;
                r.brace_runs.push(b.clone())
            } else {
                r.seismic_braces_transverse += b.transverse;
                r.seismic_braces_longitudinal += b.longitudinal;
                r.four_way += b.four_way
            }
        }
        r
    }
}
pub fn export_spool_schedule_csv(proj: &Project) -> String {
    let report = analyze_fab_spools(proj);
    // stage 5 O12: written by csv_file (U+FEFF, csv_text cells; brace specifications can include commas)
    const HEAD: [&str; 8] = ["태그", "계통", "구분", "규격", "층", "길이mm", "수량", "단위"];
    let mut out: Vec<Vec<String>> = Vec::new();
    let s = |v: &str| v.to_string();
    for p in &report.pieces {
        out.push(vec![s(&p.tag), s(&p.system), s(&p.kind), s(&p.spec), proj.level_name(p.level), format!("{:.0}", p.length_mm), format!("{:.0}", p.qty), s(&p.unit)]);
    }
    // the summary keeps the header's 8 columns: one row per item, the count in 수량
    // (deliverables-8; it was one 12-column row)
    let sums: [(&str, usize, &str); 13] = [
        ("덕트스풀", report.duct_spools, "EA"),
        ("배관스풀", report.pipe_spools, "EA"),
        ("피팅", report.fittings_count, "EA"),
        ("방화댐퍼FD", report.fire_dampers_fd, "EA"),
        ("스프링클러필요", report.sprinkler_heads_needed, "EA"),
        ("스프링클러설치", report.sprinkler_heads_present, "EA"),
        ("내진4방향", report.four_way, "EA"),
        ("비소방 횡", report.nonfire_transverse, "EA"),
        ("비소방 종", report.nonfire_longitudinal, "EA"),
        ("미충족구획", report.uncovered_zones, "EA"),
        ("확인필요구획", report.review_zones, "EA"),
        ("내진횡", report.seismic_braces_transverse, "EA"),
        ("내진종", report.seismic_braces_longitudinal, "EA"),
    ];
    let e = String::new;
    for (item, n, unit) in sums {
        out.push(vec![s("요약"), s("전체"), s(item), e(), e(), e(), n.to_string(), s(unit)]);
    }
    out.push(vec![s("요약"), s("전체"), s("살수점검"), s(&report.coverage_note), e(), e(), e(), e()]);
    out.push(vec![s("요약"), s("전체"), s("방화구획"), s(&report.damper_note), e(), e(), e(), e()]);
    for b in &report.brace_runs {
        out.push(vec![s("검산"), s(&b.system), s(&b.role), format!("횡 {} 종 {} 수직 {}", b.transverse, b.longitudinal, b.four_way), proj.level_name(b.level), format!("{:.3}", b.length_mm), e(), s("mm")]);
    }
    crate::model::csv_file(&HEAD, &out)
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
                let fittings_summary = report.by_owner.get(&e.id).cloned().unwrap_or_default();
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
                let fittings_summary = report.by_owner.get(&e.id).cloned().unwrap_or_default();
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
            Kind::Tray { a, b, w, h, z, .. } if a.dist(*b) > 1. => {
                let tag = format!("T-{}", e.id);
                views.push(SpoolIsoView {
                    spool_id: format!("SPOOL-{tag}"),
                    level: e.level,
                    level_name,
                    system_label: "TRAY".into(),
                    total_length_mm: a.dist(*b),
                    segments: vec![SpoolIsoSegment {
                        start_mm: [a.x, a.y, level_elev + z],
                        end_mm: [b.x, b.y, level_elev + z],
                        length_mm: a.dist(*b),
                        size_label: format!("{w}x{h}"),
                        tag,
                    }],
                    fittings_summary: report.by_owner.get(&e.id).cloned().unwrap_or_default(),
                    joint_type: "Joint".into(),
                })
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
        assert_eq!((r.fire_dampers_fd, r.unconfirmed_walls), (0, 1));
        proj.get_mut(id1).unwrap().note = "FIRE_WALL=1".into();
        let r = analyze_fab_spools(&proj);
        assert_eq!(r.fire_dampers_fd, 1);
        assert!(r.sprinkler_heads_needed >= 2);
        assert_eq!(r.sprinkler_coverage_status, SprinklerCoverageStatus::NotApplicable);
        assert_eq!((r.seismic_braces_transverse, r.seismic_braces_longitudinal), (0, 0));
        assert_eq!((r.nonfire_runs, r.nonfire_transverse), (1, 0));

        let csv = export_spool_schedule_csv(&proj);
        assert!(csv.contains("태그,계통,구분,규격,층,길이mm,수량,단위"));
        assert!(csv.contains("FD-001"));
        // the summary is one 8-column row per item (deliverables-8)
        assert!(csv.contains("요약,전체,방화댐퍼FD,,,,1,EA"), "{csv}");
        assert!(csv.contains("요약,전체,살수점검,\"해당 없음: 헤드 없음"), "{csv}");
    }

    #[test]
    fn seismic_braces_count_runs_at_each_height() {
        // code-11: two 12 m DN100 hot-water pipes one above the other (z 2800 and 3400)
        // are two runs: ceil(12/12) = 1 transverse and 1 longitudinal each
        let mut proj = Project::blank();
        for z in [2800.0, 3400.0] {
            proj.add(
                0,
                Kind::Pipe {
                    a: p2(0.0, 0.0),
                    b: p2(12000.0, 0.0),
                    dia: 100.0,
                    z,
                    sys: crate::model::PipeSys::HwSupply,
                },
            );
        }
        let r = analyze_fab_spools(&proj);
        assert_eq!(
            (r.nonfire_runs, r.nonfire_transverse, r.nonfire_longitudinal),
            (2, 0, 0)
        );
        // the same pipe twice at one height is one run
        proj.elements[1].kind = Kind::Pipe {
            a: p2(0.0, 0.0),
            b: p2(12000.0, 0.0),
            dia: 100.0,
            z: 2800.0,
            sys: crate::model::PipeSys::HwSupply,
        };
        let r = analyze_fab_spools(&proj);
        assert_eq!(
            (r.nonfire_runs, r.nonfire_transverse, r.nonfire_longitudinal),
            (1, 0, 0)
        );
    }

    #[test]
    fn seismic_braces_count_straight_runs_per_level() {
        let mut proj = Project::blank();
        // One straight 20 m supply run on level 2 drawn as two 10 m pieces, plus a
        // separate 3 m run on the same line after a 2 m gap.
        for (x0, x1) in [(0.0, 10000.0), (10000.0, 20000.0), (22000.0, 25000.0)] {
            let id = proj.new_id();
            proj.elements.push(Element {
                id,
                level: 1,
                kind: Kind::Duct {
                    a: p2(x0, 4000.0),
                    b: p2(x1, 4000.0),
                    w: 500.0,
                    h: 300.0,
                    z: 3000.0,
                    sys: DuctSys::Supply,
                },
                mark: String::new(),
                note: String::new(),
            });
        }
        let r = analyze_fab_spools(&proj);
        assert_eq!(
            (r.nonfire_runs, r.nonfire_transverse, r.nonfire_longitudinal),
            (2, 0, 0)
        );
        let mut row: crate::runtable::Row = serde_json::from_str("{}").unwrap();
        row.level = 1;
        row.engineering.0.insert("seismic_nonfire".into(), true.into());
        proj.run_table.rows.push(row);
        let r = analyze_fab_spools(&proj);
        assert_eq!(
            (r.nonfire_runs, r.nonfire_transverse, r.nonfire_longitudinal),
            (2, 3, 2)
        );
        let t = r.pieces.iter().find(|p| p.tag == "NS-T-2층").unwrap();
        assert_eq!((t.level, t.qty), (1, 3.));
        assert!(t.spec.contains("건축주 협의"));
        let csv = export_spool_schedule_csv(&proj);
        assert!(csv.contains(&format!(
            "NS-T-2층,비소방,횡방향 내진 버팀대,\"{NONFIRE}, 2구간\",2층,0,3,EA"
        )));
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

    #[test]
    fn coverage_status_is_never_a_pass() {
        use SprinklerCoverageStatus::*;
        // Empty model: nothing to check.
        let r = analyze_fab_spools(&Project::blank());
        assert_eq!(r.sprinkler_coverage_status, NotApplicable, "{}", r.coverage_note);
        assert_eq!(r.coverage_zones_checked, 0);
        assert!(
            r.coverage_note.starts_with("해당 없음: 헤드 없음"),
            "{}",
            r.coverage_note
        );
        let csv = export_spool_schedule_csv(&Project::blank());
        assert!(csv.contains("요약,전체,살수점검,\"해당 없음"), "{csv}");

        // A head but no rooms or walls: the head could not be checked (F7 r4).
        let mut p = Project::blank();
        p.add(
            0,
            Kind::Sprinkler {
                p: p2(1000.0, 1000.0),
                z: 2700.0,
            },
        );
        let r = analyze_fab_spools(&p);
        assert_eq!(r.sprinkler_coverage_status, NeedsReview, "{}", r.coverage_note);
        assert!(r.coverage_note.contains("점검 구역 없음"), "{}", r.coverage_note);

        // A room without heads: not applicable, as verify_nfpc103 says.
        let mut p = Project::blank();
        p.add(
            0,
            Kind::Room {
                a: p2(0.0, 0.0),
                b: p2(3000.0, 3000.0),
                name: "R".into(),
                num: "1".into(),
            },
        );
        assert_eq!(analyze_fab_spools(&p).sprinkler_coverage_status, NotApplicable);

        // One covered room on level 1, a walled level 2 without heads or rooms.
        let mut p = Project::blank();
        p.add(
            0,
            Kind::Room {
                a: p2(0.0, 0.0),
                b: p2(2900.0, 2900.0),
                name: "R".into(),
                num: "1".into(),
            },
        );
        p.add(
            0,
            Kind::Sprinkler {
                p: p2(1450.0, 1450.0),
                z: 2700.0,
            },
        );
        let covered = analyze_fab_spools(&p);
        assert_eq!(
            covered.sprinkler_coverage_status, RoughCheckNoGapFound,
            "{}",
            covered.coverage_note
        );
        assert!(
            covered.coverage_note.starts_with("간이 점검에서 빈 곳을 찾지 못함"),
            "{}",
            covered.coverage_note
        );
        assert!(
            covered.coverage_note.contains(SPRINKLER_OUTSIDE_ROOMS_NOTE),
            "{}",
            covered.coverage_note
        );
        assert!(!covered.coverage_note.contains("ok") && !covered.coverage_note.contains("충족 없음"));
        let json = serde_json::to_string(&covered).unwrap();
        assert!(
            json.contains("\"sprinkler_coverage_status\":\"rough_check_no_gap_found\""),
            "{json}"
        );
        assert!(!json.contains("coverage_ok"), "{json}");
        p.add(
            1,
            Kind::Wall {
                a: p2(0.0, 0.0),
                b: p2(20_000.0, 0.0),
                t: 200.0,
                h: 3000.0,
                wt: WallType::Int200,
            },
        );
        p.add(
            1,
            Kind::Wall {
                a: p2(0.0, 0.0),
                b: p2(0.0, 20_000.0),
                t: 200.0,
                h: 3000.0,
                wt: WallType::Int200,
            },
        );
        let r = analyze_fab_spools(&p);
        assert_eq!(r.sprinkler_coverage_status, NotCovered, "{}", r.coverage_note);
        assert_eq!(r.coverage_levels_not_checked, vec![1]);
        assert!(r.coverage_note.contains("2층"), "{}", r.coverage_note);

        // Fewer heads than needed.
        let mut p = Project::blank();
        p.add(
            0,
            Kind::Room {
                a: p2(0.0, 0.0),
                b: p2(9000.0, 3000.0),
                name: "R".into(),
                num: "1".into(),
            },
        );
        p.add(
            0,
            Kind::Sprinkler {
                p: p2(4500.0, 1500.0),
                z: 2700.0,
            },
        );
        let r = analyze_fab_spools(&p);
        assert!(r.sprinkler_heads_needed > r.sprinkler_heads_present);
        assert_eq!(r.sprinkler_coverage_status, NotCovered, "{}", r.coverage_note);
        assert!(r.coverage_note.starts_with("미충족: "), "{}", r.coverage_note);

        // Open walls only (no rooms): no zone, the head could not be checked (F7 r4).
        let mut p = Project::blank();
        p.add(
            0,
            Kind::Wall {
                a: p2(0.0, 0.0),
                b: p2(4000.0, 0.0),
                t: 200.0,
                h: 3000.0,
                wt: WallType::Int200,
            },
        );
        p.add(
            0,
            Kind::Wall {
                a: p2(0.0, 0.0),
                b: p2(0.0, 4000.0),
                t: 200.0,
                h: 3000.0,
                wt: WallType::Int200,
            },
        );
        p.add(
            0,
            Kind::Sprinkler {
                p: p2(2000.0, 2000.0),
                z: 2700.0,
            },
        );
        let r = analyze_fab_spools(&p);
        assert_eq!(r.sprinkler_coverage_status, NeedsReview, "{}", r.coverage_note);
        assert!(r.coverage_note.contains("점검 구역 없음"), "{}", r.coverage_note);
        assert!(
            !r.coverage_note.contains(SPRINKLER_OUTSIDE_ROOMS_NOTE),
            "{}",
            r.coverage_note
        );
    }
}

#[cfg(test)]
#[path = "tests07/b.rs"]
mod tests07b;
#[cfg(test)]
#[path = "tests07/c.rs"]
mod tests07c;
#[cfg(test)]
#[path = "tests07/d.rs"]
mod tests07d;
#[cfg(test)]
#[path = "tests07/e.rs"]
mod tests07e;
#[cfg(test)]
#[path = "tests07/f.rs"]
mod tests07f;
#[cfg(test)]
#[path = "tests07/h.rs"]
mod tests07h;
#[cfg(test)]
#[path = "tests07/g.rs"]
mod tests07g;
#[cfg(test)]
#[path = "tests07/i.rs"]
mod tests07i;
#[cfg(test)]
#[path = "tests07/j.rs"]
mod tests07j;


fn is_zero(n: &usize) -> bool {
    *n == 0
}
