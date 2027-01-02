//! Split physical runs at the contacts selected by the model. Connections are
//! retained even where no extra length is billed (e.g. a pump at pipe height).
use super::*;
use std::collections::VecDeque;

#[derive(Clone, Copy, Debug)]
pub struct Node {
    pub p: P2,
    pub z: f32,
}
#[derive(Clone, Debug)]
pub struct Contact {
    pub ids: [u64; 2],
    pub points: [Node; 2],
}
#[derive(Clone, Debug)]
pub struct Edge {
    pub id: u64,
    pub level: usize,
    pub class: RunClass,
    pub ends: [usize; 2],
    // Unit vector from ends[0] to ends[1] before nearby contacts are
    // collapsed. A shared node is a connectivity key, not a new duct axis.
    axis: [f32; 3],
    pub len_mm: f32,
    pub w: f32,
    pub h: f32,
    pub vertical: bool,
    pub riser: bool,
}
#[derive(Default, Debug)]
pub struct PipeGraph {
    pub nodes: Vec<Node>,
    pub edges: Vec<Edge>,
    pub pairs: Vec<Contact>,
    pub adj: Vec<Vec<(usize, usize)>>,
    pub devices: BTreeMap<u64, Vec<usize>>,
    pub sources: BTreeSet<usize>,
    pub outlets: BTreeSet<usize>,
    pub discarded: usize,
    /// 07a: nodes where a vertical link drops into a box fixture (AHU, fan, panel), with
    /// the outline of that box.
    pub box_drops: BTreeMap<usize, Quad>,
}
#[derive(Default)]
struct Builder {
    g: PipeGraph,
    parent: Vec<usize>,
    cuts: BTreeMap<u64, Vec<(f32, usize)>>,
    contacted: BTreeSet<([u64; 2], [usize; 2])>,
}
impl Builder {
    fn node(&mut self, x: Node) -> usize {
        let i = self.parent.len();
        self.parent.push(i);
        self.g.nodes.push(x);
        i
    }
    fn find(&mut self, mut i: usize) -> usize {
        while self.parent[i] != i {
            self.parent[i] = self.parent[self.parent[i]];
            i = self.parent[i]
        }
        i
    }
    fn cut(&mut self, n: &LevelNet, r: &Run, along: f32) -> usize {
        let d = r.len();
        // 07j: `along` is measured on `r` from a point within JOIN_MM of it, so the
        // run's own ends give the coordinate size for the margin.
        let x = if along.min(d - along) <= JOIN_MM + grid_margin([r.a, r.b]) {
            if along <= d * 0.5 {
                0.
            } else {
                d
            }
        } else {
            along
        };
        if let Some(i) = self
            .cuts
            .get(&r.id)
            .and_then(|v| v.iter().find(|(a, _)| (*a - x).abs() < 0.01))
        {
            return i.1;
        }
        let i = self.node(Node {
            p: r.a + (r.b - r.a) * (x / d.max(0.001)),
            z: n.elev + r.base,
        });
        self.cuts.entry(r.id).or_default().push((x, i));
        i
    }
    fn end(&mut self, n: &LevelNet, r: &Run, k: usize) -> usize {
        self.cut(n, r, r.len() * k as f32)
    }
    fn join(&mut self, a: u64, u: usize, b: u64, v: usize) {
        if self
            .contacted
            .insert(if a < b { ([a, b], [u, v]) } else { ([b, a], [v, u]) })
        {
            self.g.pairs.push(Contact {
                ids: [a, b],
                points: [self.g.nodes[u], self.g.nodes[v]],
            });
        }
        let i = self.find(u);
        let j = self.find(v);
        self.parent[i.max(j)] = i.min(j);
    }
    fn vertical(&mut self, r: &Run, u: usize, v: usize, id: u64, w: f32, h: f32, len_mm: f32, riser: bool) {
        if len_mm < 0.001 {
            self.join(r.id, u, id, v);
            return;
        }
        self.g.pairs.push(Contact {
            ids: [r.id, id],
            points: [self.g.nodes[u], self.g.nodes[v]],
        });
        self.g.edges.push(Edge {
            id: r.id,
            level: r.level,
            class: r.class,
            ends: [u, v],
            len_mm,
            w,
            h,
            axis: [0., 0., (self.g.nodes[v].z - self.g.nodes[u].z).signum()],
            vertical: true,
            riser,
        });
    }
    fn finish(mut self) -> PipeGraph {
        let mut map = vec![0; self.parent.len()];
        let mut nodes = Vec::new();
        for i in 0..map.len() {
            let j = self.find(i);
            if j == i {
                map[i] = nodes.len();
                nodes.push(self.g.nodes[i]);
            } else {
                map[i] = map[j]
            }
        }
        let mut g = self.g;
        g.nodes = nodes;
        g.adj.resize(g.nodes.len(), vec![]);
        g.edges.retain_mut(|e| {
            e.ends = e.ends.map(|v| map[v]);
            e.ends[0] != e.ends[1]
        });
        for (i, e) in g.edges.iter().enumerate() {
            let [u, v] = e.ends;
            g.adj[u].push((v, i));
            g.adj[v].push((u, i));
        }
        for v in g.devices.values_mut() {
            for i in v.iter_mut() {
                *i = map[*i]
            }
            v.sort_unstable();
            v.dedup();
        }
        g.box_drops = std::mem::take(&mut g.box_drops).into_iter().map(|(i, q)| (map[i], q)).collect();
        g.outlets = g.outlets.iter().map(|i| map[*i]).collect();
        g.sources = g.sources.iter().map(|i| map[*i]).collect();
        g
    }
}
pub fn pipe_graph(proj: &Project, class: RunClass) -> PipeGraph {
    build_graph(proj, class, false)
}

/// 07b: the graph the fitting count reads. A fixture stub (see `stub_runs`) is part of the
/// run it leaves: its nodes become one and it adds no fitting. Lengths, pressure (ESP),
/// fire and hydraulic checks keep reading `pipe_graph`, where the stub stays as drawn.
pub fn fitting_graph(proj: &Project, class: RunClass) -> PipeGraph {
    build_graph(proj, class, true)
}

/// 07b (owner decision): a fixture stub is part of its parent run for the fitting count
/// when the fixture centre is within this many mm of the parent outline (0: inside).
pub const STUB_MM: f32 = 50.0;

/// 07b: fixture stubs of one level net. A stub is a run (not a riser) with a vertical link
/// to a fixture that is not a box, whose end at the fixture is free (joins no other run)
/// and whose other end joins a parent run. It is absorbed when the fixture centre is
/// within `STUB_MM` of that parent's outline. The comparison carries half of TIE_MM, so a
/// fixture at 50.0 mm is always absorbed and one at 50.1 mm never is, whatever the move or
/// rotation of the model (f32 error at 1e5 mm coordinates is far below 0.05 mm).
fn stub_runs(n: &LevelNet, j: &Joins, links: &[VerticalLink]) -> BTreeSet<u64> {
    let mut out = BTreeSet::new();
    for l in links {
        let Some(f) = l.fixture.and_then(|id| n.fixtures.iter().find(|f| f.id == id)) else { continue };
        if f.is_box() {
            continue;
        }
        let Some(li) = n.runs.iter().position(|r| r.id == l.run) else { continue };
        // 07c: the linked run, or a run joining it that ends at the fixture (the link may
        // go to the parent when the fixture centre is inside it; the stub then ends freely
        // at the fixture since it no longer folds onto the parent).
        for i in std::iter::once(li).chain(j.adj[li].iter().copied()) {
            let r = &n.runs[i];
            if r.riser {
                continue;
            }
            let fq = f.quad();
            let at = |k: usize| !j.end_join[i][k] && (r.end(k).dist(f.p) <= 0.5 || point_gap(r.end(k), &fq) <= TIE_MM);
            let Some(k) = (0..2).find(|&k| at(k)) else { continue };
            let far = r.end(1 - k);
            let near = j.adj[i].iter().any(|&t| {
                let s = &n.runs[t];
                t != i
                    && point_gap(far, &s.quad()) <= JOIN_MM + near_quad(far, &s.quad())
                    && point_gap(f.p, &s.quad()) <= STUB_MM + TIE_MM / 2.0
            });
            if near {
                out.insert(r.id);
            }
        }
    }
    out
}

fn build_graph(proj: &Project, class: RunClass, absorb: bool) -> PipeGraph {
    let mut nets = level_nets(proj);
    let mut b = Builder::default();
    for n in &mut nets {
        n.runs.retain(|r| r.class == class);
        n.fixtures.retain(|f| serves(class, f.kind));
        if n.runs.is_empty() {
            continue;
        }
        let j = level_joins(n);
        let mut runs = BTreeMap::new();
        for r in &n.runs {
            runs.insert(r.id, r);
            for k in 0..2 {
                let i = b.end(n, r, k);
                if r.end_is_out(k) {
                    b.g.outlets.insert(i);
                    if r.riser {
                        b.g.sources.insert(i);
                    }
                }
            }
        }
        for &(i, k, t, x) in &j.on_run {
            let (r, s) = (&n.runs[i], &n.runs[t]);
            // A short stub can touch a wide run at both ends within JOIN_MM.
            // Preserve the shaft/source at OUT and its real horizontal length.
            if r.riser
                && r.end_is_out(k)
                && j.on_run
                    .iter()
                    .any(|&(a, end, target, _)| a == i && end != k && target == t)
            {
                continue;
            }
            let u = b.end(n, r, k);
            let v = b.cut(n, s, x);
            b.join(r.id, u, s.id, v)
        }
        for &(hi, hk, lo, lk, _) in &j.steps {
            let (r, s) = (&n.runs[hi], &n.runs[lo]);
            let u = b.end(n, r, hk);
            let v = b.end(n, s, lk);
            b.vertical(
                r,
                u,
                v,
                s.id,
                r.w.min(s.w),
                r.h.min(s.h),
                (r.base - s.base).abs(),
                false,
            );
        }
        let mut links = vec![];
        contacts(n, &j, &mut links, true);
        let absorbed = if absorb { stub_runs(n, &j, &links) } else { BTreeSet::new() };
        for l in links {
            let Some(id) = l.fixture else { continue };
            let r = runs[&l.run];
            let u = b.cut(n, r, crate::model::seg_closest(l.p, r.a, r.b).1 * r.len());
            let v = b.node(Node {
                p: l.p,
                z: n.elev
                    + if (r.base - l.z_top).abs() < 0.01 {
                        l.z_bot
                    } else {
                        l.z_top
                    },
            });
            if let Some(fx) = n.fixtures.iter().find(|f| f.id == id && f.is_box()) {
                b.g.box_drops.insert(u, fx.quad());
            }
            b.g.devices.entry(id).or_default().push(v);
            b.vertical(r, u, v, id, l.w, l.h, l.len_mm(), false)
        }
        for r in &n.runs {
            if absorbed.contains(&r.id) {
                let ids: Vec<usize> = b.cuts.get(&r.id).map(|v| v.iter().map(|c| c.1).collect()).unwrap_or_default();
                for &x in ids.iter().skip(1) {
                    let (u, v) = (b.find(ids[0]), b.find(x));
                    b.parent[u.max(v)] = u.min(v);
                }
                continue;
            }
            let cuts = b.cuts.get_mut(&r.id).unwrap();
            cuts.sort_by(|a, b| a.0.total_cmp(&b.0));
            let dir = (r.b - r.a).norm();
            for pair in cuts.windows(2) {
                let [(a, u), (d, v)] = [pair[0], pair[1]];
                b.g.edges.push(Edge {
                    id: r.id,
                    level: r.level,
                    class,
                    ends: [u, v],
                    len_mm: d - a,
                    w: r.w,
                    h: r.h,
                    axis: [dir.x, dir.y, 0.],
                    vertical: false,
                    riser: false,
                });
            }
        }
    }
    for (li, i, hi, k, len) in riser_edges(proj, &nets, None) {
        let (l, h) = (&nets[li], &nets[hi]);
        let (r, s) = (&l.runs[i], &h.runs[k]);
        let u = b.end(l, r, usize::from(r.end_is_out(1)));
        let v = b.end(h, s, usize::from(s.end_is_out(1)));
        b.g.sources.remove(&v);
        b.vertical(s, v, u, r.id, s.w, s.h, len, true);
    }
    let total = b.g.edges.len();
    let mut g = b.finish();
    g.discarded = total - g.edges.len();
    g
}
/// Two through pairs whose turns differ by less than this are equally straight
/// (degrees). An axis is the unit vector between two saved f32 end points. Up
/// to 2^19 mm (524 m) from the origin each point is within 1/32 mm of the drawn
/// one, so the axis of a run at least 100 mm long is within
/// 2 x 1/32 x sqrt 2 / 100 rad = 0.051 degrees of the drawn direction, and the
/// turn between two such axes within 0.10 degrees, after any rotation or move.
/// 0.25 degrees covers that with a margin and keeps any bend of 1 degree or more.
pub const TIE_DEG: f64 = 0.25;

/// 07d: a turn up to this many degrees is straight, for the flow (a branch that goes on
/// within it extends its main) and for the fittings (a main bent within it runs through).
pub const STRAIGHT_DEG: f64 = 10.0001;


/// Flow deflection between two legs leaving one node, in degrees, from f32
/// axes: atan2 of the cross and dot products in f64, which stays accurate near
/// 0 and 180 degrees where acos of a rounded dot product does not.
pub fn turn_deg(u: [f32; 3], v: [f32; 3]) -> f64 {
    let [u0, u1, u2] = u.map(f64::from);
    let [v0, v1, v2] = v.map(f64::from);
    let cross = ((u1 * v2 - u2 * v1).powi(2) + (u2 * v0 - u0 * v2).powi(2) + (u0 * v1 - u1 * v0).powi(2)).sqrt();
    cross.atan2(-(u0 * v0 + u1 * v1 + u2 * v2)).to_degrees()
}

#[derive(Default, Debug)]
pub struct Trace {
    pub downstream: Vec<f64>,
    pub reached: BTreeSet<u64>,
    pub cyclic: bool,
    pub shared_source: bool,
    pub unallocated: BTreeSet<u64>,
}
impl PipeGraph {
    pub fn device_nodes(&self, id: u64) -> impl Iterator<Item = usize> + '_ {
        self.devices.get(&id).into_iter().flatten().copied()
    }
    pub fn open_ends(&self) -> Vec<usize> {
        let devices: BTreeSet<_> = self.devices.values().flatten().copied().collect();
        let mut ends: Vec<_> = self
            .adj
            .iter()
            .enumerate()
            .filter(|(i, a)| a.len() == 1 && !devices.contains(i))
            .map(|(i, _)| i)
            .collect();
        ends.sort_by(|&i, &j| {
            self.edges[self.adj[j][0].1]
                .w
                .total_cmp(&self.edges[self.adj[i][0].1].w)
        });
        ends
    }
    /// Multi-source traversal. An equipment demand belongs to one port only.
    pub fn trace(&self, roots: &BTreeSet<usize>, loads: &BTreeMap<u64, f64>) -> Trace {
        let mut out = Trace {
            downstream: vec![0.; self.edges.len()],
            ..Default::default()
        };
        let mut parent = vec![None; self.nodes.len()];
        let mut seen = vec![false; self.nodes.len()];
        let mut order = vec![];
        let mut todo = VecDeque::new();
        for &i in roots {
            todo.push_back(i);
            seen[i] = true
        }
        while let Some(i) = todo.pop_front() {
            order.push(i);
            for &(j, e) in &self.adj[i] {
                if !seen[j] {
                    seen[j] = true;
                    parent[j] = Some((i, e));
                    todo.push_back(j)
                }
            }
        }
        // Components, not roots, determine whether a circuit contains a cycle.
        let mut visited = vec![false; self.nodes.len()];
        for i in 0..visited.len() {
            if visited[i] {
                continue;
            }
            visited[i] = true;
            todo.push_back(i);
            let mut members = Vec::new();
            let (mut n, mut degree, mut feeds) = (0, 0, 0);
            while let Some(j) = todo.pop_front() {
                n += 1;
                degree += self.adj[j].len();
                members.push(j);
                feeds += usize::from(roots.contains(&j));
                for &(k, _) in &self.adj[j] {
                    if !visited[k] {
                        visited[k] = true;
                        todo.push_back(k)
                    }
                }
            }
            out.cyclic |= degree / 2 >= n;
            out.shared_source |= feeds > 1;
            if feeds > 1 {
                for j in members {
                    out.unallocated
                        .extend(self.adj[j].iter().map(|&(_, e)| self.edges[e].id));
                }
            }
        }
        let mut totals = vec![0.; self.nodes.len()];
        for (&id, &value) in loads {
            if let Some(j) = self.device_nodes(id).find(|&j| seen[j]) {
                totals[j] += value;
                out.reached.insert(id);
            }
        }
        for &j in order.iter().rev() {
            if let Some((i, e)) = parent[j] {
                out.downstream[e] = totals[j];
                totals[i] += totals[j];
            }
        }
        out
    }
}

/// Directed view for a forest. Callers with ambiguous components must not use
/// this as a hydraulic flow allocation. Each path is stored once, by parent.
pub struct Walk {
    pub parent: Vec<Option<(usize, usize)>>,
    pub origin: Vec<Option<usize>>,
    pub order: Vec<usize>,
}
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum FireRole {
    Main,
    Extension,
    Branch,
    Arm,
}
impl PipeGraph {
    pub fn walk(&self, roots: impl IntoIterator<Item = usize>) -> Walk {
        let mut w = Walk {
            parent: vec![None; self.adj.len()],
            origin: vec![None; self.adj.len()],
            order: Vec::new(),
        };
        for i in roots {
            if w.origin[i].replace(i).is_none() {
                w.order.push(i)
            }
        }
        let mut k = 0;
        while k < w.order.len() {
            let i = w.order[k];
            k += 1;
            for &(j, e) in &self.adj[i] {
                if w.origin[j].is_none() {
                    w.parent[j] = Some((i, e));
                    w.origin[j] = w.origin[i];
                    w.order.push(j)
                }
            }
        }
        w
    }
    /// Flow deflection in degrees. Vertical links remain vertical even if a port
    /// is off the centre line within its allowed contact tolerance.
    pub fn bend(&self, i: usize, a: usize, b: usize) -> f32 {
        let dir = |e: usize| {
            let edge = &self.edges[e];
            let j = edge.ends[0] ^ edge.ends[1] ^ i;
            if edge.vertical {
                [0., 0., (self.nodes[j].z - self.nodes[i].z).signum()]
            } else {
                let d = (self.nodes[j].p - self.nodes[i].p).norm();
                [d.x, d.y, 0.]
            }
        };
        let (a, b) = (dir(a), dir(b));
        (-(a[0] * b[0] + a[1] * b[1] + a[2] * b[2]))
            .clamp(-1., 1.)
            .acos()
            .to_degrees()
    }
    /// 07a: a corner where one vertical link leaves two horizontal legs that
    /// meet at 90 degrees (within TIE_DEG). A drop from a horizontal corner
    /// needs the horizontal elbow and a separate drop fitting, so it is billed
    /// as two pieces: the elbow between the horizontal legs and a tee from the
    /// larger horizontal leg to the vertical. A duct node inside an AHU or another
    /// box fixture it drops into is the box connection (plenum, canvas) and keeps
    /// one fitting. Pipes and trays over a box are split. An absorbed fixture stub (07b)
    /// drops from its parent node as if the fixture hung directly under it, so a corner
    /// with an absorbed stub is a corner drop like a fixture directly under the corner.
    pub fn corner_drop_fittings(&self, i: usize) -> Option<[(&'static str, String); 2]> {
        let adj = &self.adj[i];
        if adj.len() != 3 {
            return None;
        }
        if matches!(self.edges[adj[0].1].class, RunClass::Duct(_))
            && self.box_drops.get(&i).is_some_and(|q| point_gap(self.nodes[i].p, q) <= TIE_MM)
        {
            return None;
        }
        let v: Vec<usize> = adj.iter().map(|x| x.1).filter(|&k| self.edges[k].vertical).collect();
        let h: Vec<usize> = adj.iter().map(|x| x.1).filter(|&k| !self.edges[k].vertical).collect();
        let (&[v], &[a, b]) = (&v[..], &h[..]) else { return None };
        if (turn_deg(self.leaving(i, a), self.leaving(i, b)) - 90.).abs() > TIE_DEG {
            return None;
        }
        let size = |j: usize| {
            let e = &self.edges[j];
            if matches!(e.class, RunClass::Pipe(_)) { format!("{}A", e.w) } else { format!("{}x{}", e.w, e.h) }
        };
        let mut main = [a, b];
        main.sort_by(|&x, &y| self.edges[y].w.total_cmp(&self.edges[x].w)
            .then_with(|| self.edges[y].h.total_cmp(&self.edges[x].h)));
        let pair = |x: usize, y: usize| if size(x) == size(y) { size(x) } else { format!("{} x {}", size(x), size(y)) };
        let elbow = if size(a) == size(b) { "엘보 90도" } else { "이경 엘보 90도" };
        Some([(elbow, pair(main[0], main[1])), ("티(T)", pair(main[0], v))])
    }
    /// Built axis of edge `e`, pointing away from node `i`.
    fn leaving(&self, i: usize, e: usize) -> [f32; 3] {
        let e = &self.edges[e];
        if e.ends[0] == i { e.axis } else { e.axis.map(|x| -x) }
    }
    pub fn fitting(&self, i: usize) -> Option<(&'static str, String, Option<String>)> {
        let adj = &self.adj[i];
        if adj.len() < 2 {
            return None;
        }
        let turn = |a: usize, b: usize| turn_deg(self.leaving(i, a), self.leaving(i, b));
        // Keep the straightest through pair. Pairs within TIE_DEG of the
        // straightest are equally straight; among them prefer the larger
        // through section (smaller end first), then the larger other end and
        // the stable member IDs, never adjacency order. 07d: at a crossing
        // (four or more legs) whose straightest pair is within STRAIGHT_DEG,
        // every pair within it is straight too, so a main bent by up to 10
        // degrees still beats an exactly straight smaller branch pair and keeps
        // its reducer. At a tee two pairs are that straight only when two legs
        // nearly overlap (a Y); the straightest pair stays the through run.
        // 07e: equal areas (400x200 against 200x400) are decided by the
        // dimensions, the wider end first, before the IDs, so renumbering the
        // model does not change the fitting.
        let rank = |a: usize, b: usize| {
            let mut areas = [a,b].map(|j| self.edges[j].w as f64 * self.edges[j].h as f64);
            areas.sort_unstable_by(f64::total_cmp);
            let mut dims = [a, b].map(|j| [self.edges[j].w as f64 * self.edges[j].h as f64, self.edges[j].w as f64, self.edges[j].h as f64]);
            dims.sort_unstable_by(|x, y| x.partial_cmp(y).unwrap_or(std::cmp::Ordering::Equal));
            let mut ids = [self.edges[a].id, self.edges[b].id];
            ids.sort_unstable();
            (areas, dims, std::cmp::Reverse(ids))
        };
        let mut pairs = Vec::new();
        for (k, &(_, a)) in adj.iter().enumerate() {
            for &(_, b) in &adj[k + 1..] {
                pairs.push((turn(a, b), a, b));
            }
        }
        let straightest = pairs.iter().map(|x| x.0).fold(f64::INFINITY, f64::min);
        let limit = if adj.len() >= 4 && straightest <= STRAIGHT_DEG { STRAIGHT_DEG.max(straightest + TIE_DEG) } else { straightest + TIE_DEG };
        let (angle, a, b) = pairs.into_iter()
            .filter(|x| x.0 <= limit)
            .max_by(|x, y| rank(x.1, x.2).partial_cmp(&rank(y.1, y.2)).unwrap_or(std::cmp::Ordering::Equal).then_with(|| y.0.total_cmp(&x.0)))
            .expect("two legs");
        let pair = (a, b);
        let (a, b) = pair;
        let size = |j: usize| {
            let e = &self.edges[j];
            if matches!(e.class, RunClass::Pipe(_)) {
                format!("{}A", e.w)
            } else {
                format!("{}x{}", e.w, e.h)
            }
        };
        let unequal = size(a) != size(b);
        let mut main = [a, b];
        main.sort_by(|&a, &b| self.edges[b].w.total_cmp(&self.edges[a].w)
            .then_with(|| self.edges[b].h.total_cmp(&self.edges[a].h)));
        let red = || format!("{} x {}", size(main[0]), size(main[1]));
        if adj.len() == 2 {
            if angle < 14.9999 {
                return unequal.then(|| ("레듀서", red(), None));
            }
            let kind = match (angle < 67.4999, unequal) {
                (true, false) => "엘보 45도",
                (true, true) => "이경 엘보 45도",
                (false, false) => "엘보 90도",
                (false, true) => "이경 엘보 90도",
            };
            return Some((kind, if unequal { red() } else { size(a) }, None));
        }
        let mut labels = vec![size(main[0])];
        for &(_, j) in adj {
            if j != a && j != b && !labels.contains(&size(j)) {
                labels.push(size(j))
            }
        }
        labels[1..].sort_unstable();
        Some((
            match adj.len() {
                3 => "티(T)",
                4 => "크로스",
                _ => "다중 분기 확인 필요",
            },
            labels.join(" x "),
            unequal.then(red),
        ))
    }
    pub fn fire_roots(&self, p: &Project) -> BTreeSet<usize> {
        let pumps: BTreeSet<_> = p
            .elements
            .iter()
            .filter(|e| {
                matches!(
                    e.kind,
                    Kind::Equip {
                        et: EquipType::Pump,
                        ..
                    }
                )
            })
            .flat_map(|e| self.device_nodes(e.id))
            .collect();
        if pumps.is_empty() {
            self.sources.clone()
        } else {
            pumps
        }
    }
    /// Count complete arms (not individual fragments) before identifying splits.
    pub fn classify(&self, w: &Walk, heads: &BTreeSet<usize>) -> (Vec<FireRole>, Vec<usize>) {
        use FireRole::*;
        let mut roles = vec![Branch; self.edges.len()];
        let mut count = vec![0; self.nodes.len()];
        let mut tail = vec![0.; self.nodes.len()];
        let mut forks = vec![false; self.nodes.len()];
        let mut attached = vec![false; self.nodes.len()];
        for &i in w.order.iter().rev() {
            count[i] += usize::from(heads.contains(&i));
            attached[i] |= heads.contains(&i);
            let mut branches = 0;
            for &(j, k) in &self.adj[i] {
                if w.parent[j] != Some((i, k)) {
                    continue;
                }
                count[i] += count[j];
                let edge = &self.edges[k];
                let length = edge.len_mm + tail[j];
                tail[i] = f32::max(tail[i], length);
                roles[k] = if forks[j] || edge.riser {
                    Main
                } else if count[j] == 1 && length <= 500. {
                    Arm
                } else {
                    Branch
                };
                if roles[k] == Arm {
                    attached[i] |= edge.vertical
                } else {
                    branches += 1;
                    forks[i] |= forks[j]
                }
            }
            forks[i] |= branches >= 2;
        }
        for &j in &w.order {
            let Some((i, b)) = w.parent[j] else { continue };
            let Some((_, a)) = w.parent[i] else { continue };
            if matches!(roles[a], Main | Extension)
                && roles[b] == Branch
                && !attached[i]
                && !attached[j]
                && self.bend(i, a, b) as f64 <= STRAIGHT_DEG
            {
                roles[b] = Extension;
            }
        }
        (roles, count)
    }
}

#[cfg(test)]
mod order_tests {
    use super::*;
    use crate::model::{p2, DuctSys, Kind, Project};

    #[test]
    fn order4b_cross_prefers_the_larger_of_two_straight_pairs() {
        let mut p = Project::blank();
        for (x,y,w,h) in [(0.,-3000.,850.,400.), (-1600.,0.,350.,200.),
                          (0.,2400.,700.,400.), (2500.,0.,350.,200.)] {
            p.add(0, Kind::Duct { a: p2(0.,0.), b: p2(x,y), w, h, z:3300., sys:DuctSys::Supply });
        }
        for i in 0..4 {
            for j in 1..4 {
                for k in 2..4 {
                    let mut m = p.clone();
                    m.elements.swap(0,i);
                    m.elements.swap(1,j);
                    m.elements.swap(2,k);
                    let g = pipe_graph(&m, RunClass::Duct(DuctSys::Supply));
                    let c = g.adj.iter().position(|v| v.len()==4).unwrap();
                    let (kind, _, red) = g.fitting(c).unwrap();
                    assert_eq!(kind, "크로스");
                    assert_eq!(red.as_deref(), Some("850x400 x 700x400"));
                }
            }
        }
    }

    #[test]
    fn order4b_elbow_uses_built_axes_on_either_side_of_contact_limit() {
        for (gap, connected) in [(149.99, true), (150.0, true), (150.02, false)] {
            let mut p = Project::blank();
            for (a,b) in [(p2(-400.,0.),p2(0.,0.)),(p2(gap,0.),p2(gap+400.,0.))] {
                p.add(0, Kind::Duct { a,b,w:200.,h:200.,z:3000.,sys:DuctSys::Supply });
            }
            for _ in 0..2 {
                let g = pipe_graph(&p, RunClass::Duct(DuctSys::Supply));
                assert_eq!(g.adj.iter().any(|v|v.len()==2), connected);
                assert!((0..g.nodes.len()).all(|i|g.fitting(i).is_none()));
                p.elements.reverse();
            }
        }
        // The 140 mm lateral offset is within contact tolerance. Neither
        // of the two parallel runs is drawn on the diagonal of the gap.
        let mut p = Project::blank();
        for (a,b) in [(p2(-1000.,0.),p2(0.,0.)),(p2(0.,140.),p2(300.,140.))] {
            p.add(0, Kind::Duct { a,b,w:200.,h:200.,z:3000.,sys:DuctSys::Supply });
        }
        for _ in 0..2 {
            let g = pipe_graph(&p, RunClass::Duct(DuctSys::Supply));
            let c = g.adj.iter().position(|v| v.len()==2).unwrap();
            assert!(g.fitting(c).is_none());
            p.elements.reverse();
        }
    }
}
