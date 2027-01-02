//! Compartment boundaries are wall axes (doors closed). Exterior flood fill
//! uses wall coordinates, so a narrow opening does not vanish at a grid snap.
use crate::model::{p2, Kind, Project, P2};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Zone {
    pub level: usize,
    pub area_m2: f64,
    pub covered_m2: f64,
    pub heads: usize,
    pub needed: usize,
    pub max_mm: Option<f64>,
    pub farthest: P2,
    pub gap: Option<P2>,
    pub verdict: String,
}
#[derive(Default, Clone, Debug, Serialize, Deserialize)]
pub struct Coverage {
    pub zones: Vec<Zone>,
    pub not_checked: Vec<usize>,
    pub fallback: Vec<usize>,
    pub excluded: usize,
    pub near_wall: Vec<u64>,
    pub heads: usize,
    pub diagonal: bool,
    /// Levels whose walls could not be resolved into exact compartments.
    /// Every zone on such a level is left for review (one entry per level).
    #[serde(default)]
    pub reviews: Vec<Review>,
    /// Heads that no checked zone holds, per level: (level, heads). On a level
    /// without zones these are all its heads (heads in rooms left out by name aside).
    #[serde(default)]
    pub unchecked: Vec<(usize, usize)>,
    /// Heads in rooms left out by name and in no zone: not checked, not counted.
    #[serde(default)]
    pub excluded_heads: usize,
}
/// Why a whole level is left for review, and where to look.
#[derive(Default, Clone, Debug, Serialize, Deserialize)]
pub struct Review {
    pub level: usize,
    /// `slanted_wall` or `grid_limit`.
    pub kind: String,
    pub ids: Vec<u64>,
    pub at: Option<P2>,
    pub message: String,
    /// Heads on the level; a level without heads does not set the overall status.
    #[serde(default)]
    pub heads: usize,
}
impl Coverage {
    /// Heads to check: all heads but those in rooms left out by name.
    pub fn target_heads(&self) -> usize {
        self.heads - self.excluded_heads.min(self.heads)
    }
    /// Heads to check that no zone holds.
    pub fn missed_heads(&self) -> usize {
        self.unchecked.iter().map(|u| u.1).sum()
    }
    /// Share of the heads to check that some zone holds (1 when all were).
    pub fn checked_share(&self) -> f64 {
        let (t, m) = (self.target_heads(), self.missed_heads());
        if t == 0 { 1. } else { (t - m.min(t)) as f64 / t as f64 }
    }
    /// Whether some head to check is in no zone (on any level, checked or not).
    pub fn heads_left_unchecked(&self) -> bool {
        !self.unchecked.is_empty()
    }
    /// A level without zones and without heads (walls or rooms only): heads may be missing.
    pub fn headless_level_unchecked(&self) -> bool {
        self.not_checked.iter().any(|&l| !self.unchecked.iter().any(|u| u.0 == l))
    }
    pub fn totals(&self) -> (f64, f64) {
        self.zones
            .iter()
            .fold((0., 0.), |(h, a), z| (h + z.covered_m2, a + z.area_m2))
    }
    pub fn note(&self, p: &Project) -> String {
        let (h, a) = self.totals();
        let names = |v: &[usize]| v.iter().map(|&l| p.level_name(l)).collect::<Vec<_>>().join("/");
        let mut s = format!(
            "벽 구획 {}곳, {:.3}/{:.3} m2, 2100 mm (내화구조 확인 시 2300 mm), 미충족 {}곳",
            self.zones.len(),
            h,
            a,
            self.zones.iter().filter(|z| z.verdict == "fail").count()
        );
        if self.zones.iter().any(|z| z.verdict == "preliminary") {
            s.push_str(", 내화구조 확인 필요")
        }
        let pending = self.zones.iter().filter(|z| z.verdict == "needs_review").count();
        if pending > 0 {
            s.push_str(&format!(", 구획 경계 확인 필요 {pending}곳"));
        }
        // Keep the worst location visible even if area rounds to full credit
        // or the list of defects is truncated in a large report. A zone left
        // for review because of its level is not itself the problem spot.
        if let Some(z) = self.zones.iter().max_by(|a, b| {
            let rank = |z: &Zone| match z.verdict.as_str() {
                "fail" => 2,
                "pass" => 0,
                "needs_review" if self.reviews.iter().any(|r| r.level == z.level) => 0,
                _ => 1,
            };
            // Equal distances: the lowest storey, then the name and the
            // location, so the storey order in the file does not matter.
            let elev = |z: &Zone| p.levels.get(z.level).map_or(0., |l| l.elev);
            let at = |z: &Zone| z.gap.unwrap_or(z.farthest);
            rank(a)
                .cmp(&rank(b))
                .then_with(|| a.max_mm.unwrap_or(-1.).total_cmp(&b.max_mm.unwrap_or(-1.)))
                .then_with(|| elev(b).total_cmp(&elev(a)))
                .then_with(|| p.level_name(b.level).cmp(&p.level_name(a.level)))
                .then_with(|| at(b).x.total_cmp(&at(a).x))
                .then_with(|| at(b).y.total_cmp(&at(a).y))
        }) {
            s.push_str(&format!(", {} {}", p.level_name(z.level), z.distance_note()));
        }
        if !self.fallback.is_empty() {
            s.push_str(&format!(
                ", {} {}",
                names(&self.fallback),
                crate::fabspool::SPRINKLER_OUTSIDE_ROOMS_NOTE
            ))
        }
        if !self.not_checked.is_empty() {
            s.push_str(&format!(", {} 점검 구역 없음", names(&self.not_checked)))
        }
        // heads no zone holds; a level left for review names them in its own words
        for &(l, n) in &self.unchecked {
            if self.reviews.iter().any(|r| r.level == l) {
                continue;
            }
            if self.zones.iter().any(|z| z.level == l) {
                s.push_str(&format!(", {} 구획에 들지 않은 헤드 {n}개", p.level_name(l)))
            } else {
                s.push_str(&format!(", {} 헤드 {n}개 점검 못함", p.level_name(l)))
            }
        }
        if self.excluded > 0 {
            s.push_str(&format!(", 이름으로 제외 {}실, 확인 필요", self.excluded))
        }
        if self.excluded_heads > 0 {
            s.push_str(&format!(", 제외 실의 헤드 {}개는 점검 대상에서 뺌", self.excluded_heads))
        }
        if !self.near_wall.is_empty() {
            s.push_str(&format!(", 벽 면 100 mm 미만 헤드 {:?}", self.near_wall))
        }
        for r in &self.reviews {
            s.push_str(", ");
            s.push_str(&r.message);
        }
        s
    }
}
/// A small uncovered spot can round to full area credit. Surface the same
/// coverage reason in the studio and in the command log, regardless of score.
pub fn warning(card: &crate::bimcheck::BimScorecard) -> Option<&str> {
    card.defects.iter().find(|d| d.code == "SPRINKLER_COVERAGE_GAP")?;
    card.check("COVERAGE").map(|c| c.reason.as_str())
}

#[derive(Clone, Copy)]
struct Rect {
    a: P2,
    b: P2,
}
impl Rect {
    fn new(a: P2, b: P2) -> Self {
        Self {
            a: p2(a.x.min(b.x), a.y.min(b.y)),
            b: p2(a.x.max(b.x), a.y.max(b.y)),
        }
    }
    fn contains(self, q: P2) -> bool {
        q.x >= self.a.x && q.x < self.b.x && q.y >= self.a.y && q.y < self.b.y
    }
    fn center(self) -> P2 {
        (self.a + self.b) * 0.5
    }
}
fn distance(c: P2, heads: &[P2]) -> f32 {
    heads
        .iter()
        .fold(f32::INFINITY, |d, &h| {
            let r = h - c;
            d.min(r.x * r.x + r.y * r.y)
        })
        .sqrt()
}
fn measure(heads: &[P2], a: P2, d: P2, r: f32, depth: u8) -> f64 {
    let c = a + d * 0.5;
    let mid = distance(c, heads);
    let area = d.x as f64 * d.y as f64;
    let half = (d.x * d.x + d.y * d.y).sqrt() * 0.5;
    if mid + half <= r || mid - half > r || depth == 3 {
        return if mid <= r { area } else { 0. };
    }
    let t = d * 0.5;
    [a, a + p2(t.x, 0.), a + p2(0., t.y), a + t]
        .into_iter()
        .map(|q| measure(heads, q, t, r, depth + 1))
        .sum()
}
/// Squared distances are compared in f64, separately from the area samples.
/// A head's nearest region is the intersection of the rectangle with its
/// pairwise bisector half-planes. Distance to that head is convex there,
/// hence a maximum occurs at a vertex (corner, wall crossing or Voronoi
/// vertex). The same argument applies to each piece of a nonconvex zone.
type Point = (f64, f64);

fn squared(a: Point, b: Point) -> f64 {
    (a.0 - b.0).powi(2) + (a.1 - b.1).powi(2)
}

fn clip(cell: &mut Vec<Point>, buffer: &mut Vec<Point>, h: Point, other: Point) {
    let n = (other.0 - h.0, other.1 - h.1);
    let mid = ((h.0 + other.0) * 0.5, (h.1 + other.1) * 0.5);
    let side = |p: Point| (p.0 - mid.0) * n.0 + (p.1 - mid.1) * n.1;
    buffer.clear();
    let mut prev = *cell.last().unwrap();
    let mut s = side(prev);
    for &p in cell.iter() {
        let t = side(p);
        if (s < 0. && t > 0.) || (s > 0. && t < 0.) {
            let u = s / (s - t);
            buffer.push((prev.0 + u * (p.0 - prev.0), prev.1 + u * (p.1 - prev.1)));
        }
        if t <= 0. {
            buffer.push(p);
        }
        prev = p;
        s = t;
    }
    std::mem::swap(cell, buffer);
}

/// Sites binned on a square grid, so a piece's candidates are found near it
/// instead of among every head of a large hall.
struct SiteGrid {
    x0: f64,
    y0: f64,
    size: f64,
    nx: usize,
    ny: usize,
    cells: Vec<Vec<u32>>,
}
impl SiteGrid {
    fn new(sites: &[Point]) -> Self {
        let (mut x0, mut y0, mut x1, mut y1) = (f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY);
        for &(x, y) in sites {
            (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x), y1.max(y));
        }
        let (w, h) = (x1 - x0 + 1., y1 - y0 + 1.);
        let size = (w * h / sites.len() as f64).sqrt().max(1.);
        let nx = ((w / size) as usize + 1).min(4096);
        let ny = ((h / size) as usize + 1).min(4096);
        let size = (w / nx as f64).max(h / ny as f64).max(1e-3);
        let mut g = Self { x0, y0, size, nx, ny, cells: vec![vec![]; nx * ny] };
        for (i, &p) in sites.iter().enumerate() {
            let (cx, cy) = g.cell(p);
            g.cells[cy * nx + cx].push(i as u32);
        }
        g
    }
    fn cell(&self, p: Point) -> (usize, usize) {
        let c = |v: f64, o: f64, n: usize| (((v - o) / self.size).floor().max(0.) as usize).min(n - 1);
        (c(p.0, self.x0, self.nx), c(p.1, self.y0, self.ny))
    }
}

fn farthest_point(parts: &[Rect], heads: &[P2]) -> Option<(f64, P2)> {
    let mut sites: Vec<Point> = heads.iter().map(|h| (h.x as f64, h.y as f64)).collect();
    sites.sort_unstable_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.total_cmp(&b.1)));
    sites.dedup();
    let grid = (sites.len() > 12).then(|| SiteGrid::new(&sites));
    let mut best = -1.;
    let mut point = (0., 0.);
    let mut cell = Vec::with_capacity(10);
    let mut buffer = Vec::with_capacity(10);
    let mut local = Vec::new();
    let mut found: Vec<u32> = Vec::new();
    for part in parts {
        let (x0, y0) = (part.a.x as f64, part.a.y as f64);
        let (x1, y1) = (part.b.x as f64, part.b.y as f64);
        let corners = [(x0, y0), (x1, y0), (x1, y1), (x0, y1)];
        // A site whose nearest point on this piece is farther than another
        // site's most distant corner cannot own any point of the piece.
        let candidates = if let Some(g) = &grid {
            // The same bound and the same sites, in the same order, as a scan
            // over every site; the grid only skips sites that cannot matter.
            let far = |h: Point| corners.iter().map(|&p| squared(h, p)).fold(0., f64::max);
            let centre = ((x0 + x1) * 0.5, (y0 + y1) * 0.5);
            let (ci, cj) = g.cell(centre);
            let mut bound = f64::INFINITY;
            for r in 0..g.nx.max(g.ny) {
                // Unvisited cells are at least (r - 1) cells from the centre,
                // and a site's farthest corner is no nearer than the centre.
                let gap = (r as f64 - 1.).max(0.) * g.size;
                if gap * gap > bound * (1. + 1e-9) + 1. {
                    break;
                }
                let (i0, i1) = (ci.saturating_sub(r), (ci + r).min(g.nx - 1));
                let (j0, j1) = (cj.saturating_sub(r), (cj + r).min(g.ny - 1));
                for j in j0..=j1 {
                    for i in i0..=i1 {
                        if i.abs_diff(ci) != r && j.abs_diff(cj) != r {
                            continue;
                        }
                        for &k in &g.cells[j * g.nx + i] {
                            bound = bound.min(far(sites[k as usize]));
                        }
                    }
                }
            }
            let reach = bound.sqrt() * (1. + 1e-9) + 1e-6;
            let (i0, j0) = g.cell((x0 - reach, y0 - reach));
            let (i1, j1) = g.cell((x1 + reach, y1 + reach));
            found.clear();
            for j in j0..=j1 {
                for i in i0..=i1 {
                    found.extend(g.cells[j * g.nx + i].iter().copied().filter(|&k| {
                        let h = sites[k as usize];
                        squared(h, (h.0.clamp(x0, x1), h.1.clamp(y0, y1))) <= bound
                    }));
                }
            }
            found.sort_unstable();
            local.clear();
            local.extend(found.iter().map(|&k| sites[k as usize]));
            &local
        } else {
            &sites
        };
        for &h in candidates {
            cell.clear();
            cell.extend(corners);
            for &other in candidates {
                if h != other {
                    clip(&mut cell, &mut buffer, h, other);
                    if cell.is_empty() {
                        break;
                    }
                }
            }
            for &p in &cell {
                if squared(p, h) < best {
                    continue;
                }
                // Evaluate the nearest distance again at shared vertices,
                // avoiding an outward round-off from one of the neighbours.
                let d = candidates.iter().map(|&q| squared(p, q)).fold(f64::INFINITY, f64::min);
                if d > best || (d == best && p < point) {
                    best = d;
                    point = p;
                }
            }
        }
    }
    (best >= 0. && best.is_finite()).then(|| (best.sqrt(), p2(point.0 as f32, point.1 as f32)))
}

/// The search as first accepted, kept to show the indexed one gives the same bits.
#[cfg(test)]
fn farthest_point_reference(parts: &[Rect], heads: &[P2]) -> Option<(f64, P2)> {
    let mut sites: Vec<Point> = heads.iter().map(|h| (h.x as f64, h.y as f64)).collect();
    sites.sort_unstable_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.total_cmp(&b.1)));
    sites.dedup();
    let mut best = -1.;
    let mut point = (0., 0.);
    let mut cell = Vec::with_capacity(10);
    let mut buffer = Vec::with_capacity(10);
    let mut local = Vec::new();
    for part in parts {
        let (x0, y0) = (part.a.x as f64, part.a.y as f64);
        let (x1, y1) = (part.b.x as f64, part.b.y as f64);
        let corners = [(x0, y0), (x1, y0), (x1, y1), (x0, y1)];
        // A site whose nearest point on this piece is farther than another
        // site's most distant corner cannot own any point of the piece.
        let candidates = if sites.len() > 12 {
            let bound = sites
                .iter()
                .map(|&h| corners.iter().map(|&p| squared(h, p)).fold(0., f64::max))
                .fold(f64::INFINITY, f64::min);
            local.clear();
            local.extend(
                sites
                    .iter()
                    .copied()
                    .filter(|&h| squared(h, (h.0.clamp(x0, x1), h.1.clamp(y0, y1))) <= bound),
            );
            &local
        } else {
            &sites
        };
        for &h in candidates {
            cell.clear();
            cell.extend(corners);
            for &other in candidates {
                if h != other {
                    clip(&mut cell, &mut buffer, h, other);
                    if cell.is_empty() {
                        break;
                    }
                }
            }
            for &p in &cell {
                if squared(p, h) < best {
                    continue;
                }
                // Evaluate the nearest distance again at shared vertices,
                // avoiding an outward round-off from one of the neighbours.
                let d = candidates.iter().map(|&q| squared(p, q)).fold(f64::INFINITY, f64::min);
                if d > best || (d == best && p < point) {
                    best = d;
                    point = p;
                }
            }
        }
    }
    (best >= 0. && best.is_finite()).then(|| (best.sqrt(), p2(point.0 as f32, point.1 as f32)))
}

impl Zone {
    /// For a zone on a level left for review the distance is only a rough
    /// figure; the level's [`Review`] gives the reason and the place.
    pub fn distance_note(&self) -> String {
        let pt = self.gap.unwrap_or(self.farthest);
        let what = match self.verdict.as_str() {
            "fail" => "구획 내 수평거리 미충족",
            "preliminary" => "내화구조 확인 필요",
            "needs_review" => "구획 내 수평거리(층 확인 필요)",
            _ => "구획 내 수평거리",
        };
        let distance = match self.max_mm {
            None if self.heads == 0 => "헤드 없음".into(),
            None => return "최대 거리 확인 필요".into(),
            Some(d) if [2100., 2300.].iter().any(|&r| d != r && (d - r).abs() < 0.0005) => format!("최대 거리 {d} mm"),
            Some(d) => format!("최대 거리 {d:.3} mm"),
        };
        format!("{what} {distance} 위치 ({:.3}, {:.3}) mm", pt.x, pt.y)
    }
}

/// Time spent in [`farthest_point`], for the separate cost measurement.
#[cfg(test)]
pub static PEAK_NANOS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

fn inspect(level: usize, parts: &[Rect], heads: &[P2], resistant: Option<bool>) -> Zone {
    let mut z = Zone {
        level,
        heads: heads.len(),
        ..Default::default()
    };
    let r = if resistant == Some(true) { 2300. } else { 2100. };
    let (mut lo, mut hi) = (parts[0].a, parts[0].b);
    for &part in parts {
        let Rect { a, b } = part;
        let d = b - a;
        lo = p2(lo.x.min(a.x), lo.y.min(a.y));
        hi = p2(hi.x.max(b.x), hi.y.max(b.y));
        z.area_m2 += d.x as f64 * d.y as f64 / 1e6;
        if heads.is_empty() {
            z.gap.get_or_insert(part.center());
            continue;
        }
        let nx = (d.x / 250.).ceil() as usize;
        let ny = (d.y / 250.).ceil() as usize;
        let step = p2(d.x / nx as f32, d.y / ny as f32);
        for x in (0..nx).step_by(10) {
            for y in (0..ny).step_by(10) {
                let center = a + p2((x as f32 + 5.) * step.x, (y as f32 + 5.) * step.y);
                let candidates;
                let near = if heads.len() > 12 {
                    let radius = distance(center, heads) + 3540.;
                    candidates = heads
                        .iter()
                        .copied()
                        .filter(|h| h.dist(center) <= radius)
                        .collect::<Vec<_>>();
                    &candidates[..]
                } else {
                    heads
                };
                for i in x..nx.min(x + 10) {
                    for j in y..ny.min(y + 10) {
                        z.covered_m2 += measure(near, a + p2(i as f32 * step.x, j as f32 * step.y), step, r, 0) * 1e-6;
                    }
                }
            }
        }
    }
    let pitch = 2100. * 2f32.sqrt();
    z.needed = (((hi.x - lo.x) / pitch).ceil() as usize) * (((hi.y - lo.y) / pitch).ceil() as usize);
    z.covered_m2 = z.covered_m2.min(z.area_m2);
    if !heads.is_empty() {
        #[cfg(test)]
        let t0 = std::time::Instant::now();
        let peak = farthest_point(parts, heads);
        #[cfg(test)]
        PEAK_NANOS.fetch_add(t0.elapsed().as_nanos() as u64, std::sync::atomic::Ordering::Relaxed);
        if let Some((d, pt)) = peak {
            z.max_mm = Some(d);
            z.farthest = pt;
            z.gap = (d > r as f64).then_some(pt);
        }
    }
    z.verdict = match z.max_mm {
        None if !heads.is_empty() => "needs_review",
        Some(d) if d <= r as f64 => "pass",
        Some(d) if d <= 2300. && resistant.is_none() => "preliminary",
        _ => "fail",
    }
    .into();
    z
}
/// Coordinate-compressed flood fill. Each cell stores the walls to its left
/// and below. A sentinel perimeter always belongs to the exterior.
/// `Err(cells)` when the compressed grid is over the 2,000,000-cell limit.
fn interior(walls: &[(P2, P2, f32)], excluded: &[Rect]) -> Result<Vec<Vec<Rect>>, usize> {
    if walls.len() < 3 {
        return Ok(vec![]);
    }
    let (mut xs, mut ys) = (vec![], vec![]);
    for &(a, b, _) in walls {
        xs.extend([a.x, b.x]);
        ys.extend([a.y, b.y]);
        if a.x != b.x && a.y != b.y {
            let n = (a.dist(b) / 250.).ceil().min(1000.) as usize;
            for i in 1..n {
                let q = a + (b - a) * (i as f32 / n as f32);
                xs.push(q.x);
                ys.push(q.y)
            }
        }
    }
    for r in excluded {
        xs.extend([r.a.x, r.b.x]);
        ys.extend([r.a.y, r.b.y])
    }
    for v in [&mut xs, &mut ys] {
        v.sort_by(f32::total_cmp);
        v.dedup();
        v.push(v[v.len() - 1] + 500.);
        v.insert(0, v[0] - 500.)
    }
    let (nx, ny) = (xs.len() - 1, ys.len() - 1);
    if nx.saturating_mul(ny) > GRID_LIMIT {
        return Err(nx.saturating_mul(ny));
    }
    let mut edges = vec![0u8; nx * ny];
    for &(a, b, _) in walls {
        let x = |p: f32| xs.partition_point(|&v| v < p);
        let y = |p: f32| ys.partition_point(|&v| v < p);
        let (x0, x1, y0, y1) = (x(a.x.min(b.x)), x(a.x.max(b.x)), y(a.y.min(b.y)), y(a.y.max(b.y)));
        if x0 == x1 {
            for j in y0..y1 {
                edges[j * nx + x0] |= 1
            }
        } else if y0 == y1 {
            for i in x0..x1 {
                edges[y0 * nx + i] |= 2
            }
        } else {
            for j in y0..y1 {
                let q = a.x + (b.x - a.x) * ((ys[j] + ys[j + 1]) * 0.5 - a.y) / (b.y - a.y);
                let i = x(q);
                edges[j * nx + i] |= 1;
                if j > y0 {
                    let prev = x(a.x + (b.x - a.x) * ((ys[j - 1] + ys[j]) * 0.5 - a.y) / (b.y - a.y));
                    for k in prev.min(i)..prev.max(i) {
                        edges[j * nx + k] |= 2
                    }
                }
            }
        }
    }
    let mut out = vec![];
    let mut visited = vec![false; nx * ny];
    for start in 0..edges.len() {
        if visited[start] {
            continue;
        }
        let mut stack = vec![start];
        visited[start] = true;
        let mut parts = vec![];
        while let Some(i) = stack.pop() {
            let (x, y) = (i % nx, i / nx);
            let r = Rect {
                a: p2(xs[x], ys[y]),
                b: p2(xs[x + 1], ys[y + 1]),
            };
            if start > 0 && !excluded.iter().any(|e| e.contains(r.center())) {
                parts.push(r)
            }
            let mut go = |k: usize| {
                if !visited[k] {
                    visited[k] = true;
                    stack.push(k)
                }
            };
            if x > 0 && edges[i] & 1 == 0 {
                go(i - 1)
            }
            if x + 1 < nx && edges[i + 1] & 1 == 0 {
                go(i + 1)
            }
            if y > 0 && edges[i] & 2 == 0 {
                go(i - nx)
            }
            if y + 1 < ny && edges[i + nx] & 2 == 0 {
                go(i + nx)
            }
        }
        if !parts.is_empty() {
            out.push(parts)
        }
    }
    Ok(out)
}
const GRID_LIMIT: usize = 2_000_000;
fn thousands(n: usize) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, ch) in s.chars().enumerate() {
        if i > 0 && (s.len() - i) % 3 == 0 {
            out.push(',')
        }
        out.push(ch)
    }
    out
}
pub fn sprinkler_coverage(p: &Project) -> Coverage {
    let mut c = Coverage::default();
    let mut levels = BTreeMap::<usize, Vec<_>>::new();
    for e in &p.elements {
        if matches!(e.kind, Kind::Wall { .. } | Kind::Room { .. } | Kind::Sprinkler { .. }) {
            levels.entry(e.level).or_default().push(e)
        }
    }
    for (l, elements) in levels {
        let (mut walls, mut rooms, mut skip, mut heads, mut slanted) = (vec![], vec![], vec![], vec![], vec![]);
        for e in elements {
            match &e.kind {
                Kind::Wall { a, b, t, .. } => {
                    walls.push((*a, *b, *t));
                    if a.x != b.x && a.y != b.y {
                        slanted.push((e.id, *a, *b))
                    }
                }
                Kind::Room { a, b, name, .. } if a.x != b.x && a.y != b.y => {
                    if crate::hvacload::sprinkler_excluded(e, name) {
                        skip.push(Rect::new(*a, *b))
                    } else {
                        rooms.push(Rect::new(*a, *b))
                    }
                }
                Kind::Sprinkler { p, .. } => heads.push((e.id, *p)),
                _ => (),
            }
        }
        c.excluded += skip.len();
        c.heads += heads.len();
        for &(id, h) in &heads {
            if walls
                .iter()
                .any(|&(a, b, t)| crate::model::seg_closest(h, a, b).0.dist(h) - t / 2. < 100.)
            {
                c.near_wall.push(id)
            }
        }
        c.diagonal |= !slanted.is_empty();
        // Name the same wall whatever order the elements were stored in.
        slanted.sort_by_key(|s| s.0);
        let slant_words = slanted.first().map(|&(id, a, b)| {
            let more = if slanted.len() > 1 { format!(" 외 {}개", slanted.len() - 1) } else { String::new() };
            format!("경사벽 {}개 #{id} ({:.1}, {:.1})→({:.1}, {:.1}) mm{more}", slanted.len(), a.x, a.y, b.x, b.y)
        });
        let interior = interior(&walls, &skip);
        let room_count = rooms.len();
        let mut review = None;
        let mut zones = match interior {
            // Too many wall coordinates to resolve compartments: check rooms
            // only, and say so, rather than reporting the walls as open.
            Err(cells) => {
                review = Some(Review {
                    level: l,
                    kind: "grid_limit".into(),
                    // slanted walls on the same level are named too, though no
                    // compartment was built from them
                    ids: slanted.iter().map(|s| s.0).collect(),
                    message: format!(
                        "{} 평면이 복잡해(벽 좌표 격자 {}칸, 한도 {}칸) 벽 구획을 자동으로 확인하지 못함: {}{}, {}",
                        p.level_name(l),
                        thousands(cells),
                        thousands(GRID_LIMIT),
                        if room_count > 0 { format!("실 사각형 {room_count}개로만 점검") } else { "실 사각형이 없어 점검 못함".into() },
                        slant_words.as_ref().map_or(String::new(), |w| format!(", {w} 있음")),
                        if heads.is_empty() { "이 층에 헤드 없음" } else if room_count > 0 { "이 층 구획 전체를 확인 필요로 둠" } else { "이 층을 확인 필요로 둠" }
                    ),
                    ..Default::default()
                });
                rooms.iter().map(|&r| vec![r]).collect()
            }
            Ok(zones) if !slanted.is_empty() => {
                let (_, a, b) = slanted[0];
                let rooms_only = zones.is_empty() && room_count > 0;
                review = Some(Review {
                    level: l,
                    kind: "slanted_wall".into(),
                    ids: slanted.iter().map(|s| s.0).collect(),
                    at: Some((a + b) * 0.5),
                    message: format!(
                        "{} {}: 경사벽 구획은 250 mm 계단 근사라 이 층 구획 전체를 확인 필요로 둠, 경사벽 실은 구획으로 잡히지 않았거나 근사라 수평거리를 점검하지 못했을 수 있음{}",
                        p.level_name(l),
                        slant_words.as_deref().unwrap_or_default(),
                        if rooms_only { format!(", 벽 구획을 찾지 못해 실 사각형 {room_count}개로 점검") } else { String::new() }
                    ),
                    heads: 0,
                });
                if rooms_only {
                    rooms.iter().map(|&r| vec![r]).collect()
                } else {
                    zones
                }
            }
            Ok(zones) => zones,
        };
        if zones.is_empty() && !rooms.is_empty() {
            zones = rooms.into_iter().map(|r| vec![r]).collect();
            c.fallback.push(l)
        }
        if zones.is_empty() && skip.is_empty() {
            c.not_checked.push(l)
        }
        // The test that gives a head to a zone below (any piece contains it), so a
        // head on a shared wall axis is in exactly one zone and counted once.
        let in_zone = |h: P2| zones.iter().flatten().any(|z| z.contains(h));
        let (mut outside, mut left_out) = (0, 0);
        for &(_, h) in &heads {
            if in_zone(h) {
                continue;
            }
            if skip.iter().any(|r| r.contains(h)) {
                left_out += 1
            } else {
                outside += 1
            }
        }
        c.excluded_heads += left_out;
        if outside > 0 {
            c.unchecked.push((l, outside));
        }
        if let Some(mut r) = review.take() {
            r.heads = heads.len();
            if outside > 0 {
                r.message.push_str(&format!(", 구획에 들지 않은 헤드 {outside}개"));
            }
            review = Some(r);
        }
        let uncertain = review.is_some();
        if let Some(r) = review {
            c.reviews.push(r);
        }
        let resistant = crate::engineering::input(p, l, "fire_resistant").and_then(|v| v.as_bool());
        for parts in zones {
            let hs = heads
                .iter()
                .filter_map(|&(_, h)| parts.iter().any(|r| r.contains(h)).then_some(h))
                .collect::<Vec<_>>();
            let mut zone = inspect(l, &parts, &hs, resistant);
            if uncertain && zone.verdict == "pass" {
                zone.verdict = "needs_review".into();
            }
            c.zones.push(zone);
        }
    }
    c
}
#[cfg(test)]
pub fn coverage_cells(x0: f32, y0: f32, x1: f32, y1: f32, heads: &[P2]) -> (usize, usize) {
    let z = inspect(0, &[Rect::new(p2(x0, y0), p2(x1, y1))], heads, None);
    ((z.covered_m2 * 1e6) as usize, (z.area_m2 * 1e6) as usize)
}
#[cfg(test)]
mod indexed_search {
    use super::*;
    struct Rng(u64);
    impl Rng {
        fn next(&mut self) -> u64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            self.0
        }
        fn below(&mut self, n: u64) -> u64 {
            self.next() % n
        }
    }
    fn same(parts: &[Rect], heads: &[P2]) -> bool {
        let bits = |r: Option<(f64, P2)>| r.map(|(d, p)| (d.to_bits(), p.x.to_bits(), p.y.to_bits()));
        let (a, b) = (farthest_point(parts, heads), farthest_point_reference(parts, heads));
        assert_eq!(bits(a), bits(b), "{} parts, {} heads", parts.len(), heads.len());
        heads.len() > 12
    }
    /// Random unions of grid cells with random, duplicated, aligned and
    /// outside heads; both up to 12 heads (no pruning) and above.
    #[test]
    fn same_bits_as_the_full_scan_on_random_zones() {
        let mut rng = Rng(0x9e3779b97f4a7c15);
        let (mut small, mut large) = (0, 0);
        for case in 0..3000 {
            let n = 1 + rng.below(9) as usize;
            let mut xs: Vec<f32> = (0..=n).map(|_| rng.below(40_000) as f32 * if case % 3 == 0 { 0.37 } else { 1. }).collect();
            let mut ys: Vec<f32> = (0..=n).map(|_| rng.below(40_000) as f32).collect();
            for v in [&mut xs, &mut ys] {
                v.sort_by(f32::total_cmp);
                v.dedup();
            }
            if xs.len() < 2 || ys.len() < 2 {
                continue;
            }
            let mut parts = vec![];
            for i in 0..xs.len() - 1 {
                for j in 0..ys.len() - 1 {
                    if parts.is_empty() || rng.below(4) != 0 {
                        parts.push(Rect::new(p2(xs[i], ys[j]), p2(xs[i + 1], ys[j + 1])));
                    }
                }
            }
            let count = match case % 4 {
                0 => 1 + rng.below(12),
                1 => 13 + rng.below(20),
                _ => 1 + rng.below(160),
            } as usize;
            let mut heads = vec![];
            for k in 0..count {
                let h = match rng.below(6) {
                    0 if k > 0 => heads[rng.below(k as u64) as usize],
                    1 => p2(xs[rng.below(xs.len() as u64) as usize], rng.below(40_000) as f32),
                    2 => p2(rng.below(60_000) as f32 - 10_000., rng.below(60_000) as f32 - 10_000.),
                    3 => p2(1000. + 3000. * (k % 7) as f32, 500. + 3000. * (k / 7) as f32),
                    _ => p2(rng.below(4_000_000) as f32 / 100., rng.below(4_000_000) as f32 / 100.),
                };
                heads.push(h);
            }
            if same(&parts, &heads) {
                large += 1
            } else {
                small += 1
            }
        }
        assert!(small > 500 && large > 1500, "{small} {large}");
    }
    /// A 100 m hall with walled columns: many small pieces and many heads.
    #[test]
    fn same_bits_in_a_hall_with_walled_columns() {
        for (columns, pitch) in [(100usize, 3000f32), (300, 2900.), (600, 3100.)] {
            let mut walls = vec![];
            let c = [p2(0., 0.), p2(100_000., 0.), p2(100_000., 100_000.), p2(0., 100_000.)];
            for k in 0..4 {
                walls.push((c[k], c[(k + 1) % 4], 200.));
            }
            let side = (columns as f32).sqrt().ceil() as usize;
            for k in 0..columns {
                let (x, y) = (2000. + 96_000. * (k % side) as f32 / side as f32, 2000. + 96_000. * (k / side) as f32 / side as f32);
                let q = [p2(x, y), p2(x + 600., y), p2(x + 600., y + 600.), p2(x, y + 600.)];
                for i in 0..4 {
                    walls.push((q[i], q[(i + 1) % 4], 100.));
                }
            }
            let zones = interior(&walls, &[]).unwrap();
            let heads: Vec<P2> = (0..34)
                .flat_map(|i| (0..34).map(move |j| p2(1500. + pitch * i as f32, 1500. + pitch * j as f32)))
                .collect();
            for parts in &zones {
                let hs: Vec<P2> = heads.iter().copied().filter(|&h| parts.iter().any(|r| r.contains(h))).collect();
                if !hs.is_empty() {
                    same(parts, &hs);
                }
            }
        }
    }
}
