//! Limits for a connected air network. A cut proves a shortage even when
//! operating conditions do not determine the individual inlet flows.
use super::{friction, Limits, Result, State };
use crate::model::{DuctSys, EquipType, Project };
use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque };

const EPS: f64 = 1e-7;

#[derive(Clone, Copy)]
struct Edge {
    a: usize,
    b: usize,
    // A port leads out of the equipment, not from one duct into another.
    port: bool,
    duct: Option<usize>,
    velocity: f64,
    both: f64,
}

impl Edge {
    fn other(self, n: usize) -> usize {
        if self.a == n { self.b } else { self.a }
    }
}

#[derive(Default)]
pub(super) struct Network {
    demand: Vec<f64>,
    edges: Vec<Edge>,
    outlets: HashMap<u64, usize>,
    units: BTreeMap<(DuctSys, u64), usize>,
    supplies: HashMap<usize, (u64, f64)>,
    ports: BTreeSet<(usize, usize)>,
    rows: Vec<usize>,
    // One representative per cyclic same-storey component.
    rings: BTreeSet<usize>,
}

#[derive(Clone, Debug)]
pub struct Bound {
    pub ids: Vec<u64>,
    pub sources: Vec<u64>,
    pub level: usize,
    pub demand: f64,
    /// Deliverable demand, capped at each individual terminal's request.
    pub velocity: f64,
    pub both: f64,
}

impl Bound {
    pub fn short(&self) -> bool { self.demand - self.both > EPS }

    pub fn description(&self) -> String {
        let target = self.demand;
        let quantity = |q: f64| if q.fract().abs() < EPS { format!("{q:.0}") } else { format!("{q:.3}") };
        let amount = |q: f64| {
            if target - q <= EPS {
                "수요 전량 가능".to_string()
            } else {
                format!("공급 상한 {} CMH, 최소 {} CMH 부족", quantity(q), quantity(target - q))
            }
        };
        format!("공급원 {:?}, 연결 수요 {} CMH, 풍속 기준 {}, 풍속·마찰 기준 {}", self.sources, quantity(target), amount(self.velocity), amount(self.both))
    }
}

impl Network {
    pub(super) fn add_nodes(&mut self, count: usize) -> usize {
        let base = self.demand.len();
        self.demand.resize(base + count, 0.0);
        base
    }

    pub(super) fn terminal(&mut self, node: usize, q: f64) {
        self.demand[node] += q.max(0.0);
    }

    pub(super) fn outlet(&mut self, id: u64, node: usize) {
        self.outlets.insert(id, node);
    }

    pub(super) fn source(&mut self, sys: DuctSys, id: u64, et: &EquipType, node: usize) {
        let from = if let Some(&n) = self.units.get(&(sys, id)) { n } else {
            let n = self.add_nodes(1);
            self.units.insert((sys, id), n);
            // Same design limit as autoroute. Do not assume a fan rating.
            let cap = if sys != DuctSys::Exhaust && matches!(et, EquipType::Ahu | EquipType::Fcu) {
                crate::floorplan::ZONE_MAX_CMH as f64
            } else { f64::INFINITY };
            self.supplies.insert(n, (id, cap));
            n
        };
        if self.ports.insert((from, node)) {
            self.edges.push(Edge { a: from, b: node, port: true, duct: None, velocity: f64::INFINITY, both: f64::INFINITY });
        }
    }

    pub(super) fn section(&mut self, a: usize, b: usize, duct: Option<usize>, size: (f32, f32), lim: &Limits) {
        let (w, h) = (size.0.max(0.0) as f64, size.1.max(0.0) as f64);
        let velocity = w * h * 0.0036 * lim.v_max.max(0.0);
        let mut upper = velocity;
        if friction(upper, w, h) > lim.r_max {
            let mut lower = 0.0;
            for _ in 0..48 {
                let q = (lower + upper) * 0.5;
                if friction(q, w, h) > lim.r_max { upper = q; } else { lower = q; }
            }
        }
        self.edges.push(Edge { a, b, port: false, duct, velocity, both: upper });
    }

    pub(super) fn horizontal_cycle(&mut self, representative: usize) {
        self.rings.insert(representative);
    }

    pub(super) fn row(&mut self, system: usize) {
        self.rows.push(system);
    }

    pub(super) fn assess(mut self, proj: &Project, lim: &Limits, out: &mut Result) {
        if !self.outlets.is_empty() {
            for link in crate::mepnet::riser_links(proj) {
                if let (Some(&a), Some(&b)) = (self.outlets.get(&link.lower), self.outlets.get(&link.upper)) {
                    self.section(a, b, None, (link.w, link.h), lim);
                }
            }
        }
        let n = self.demand.len();
        let mut adj = vec![Vec::new(); n];
        for (i, e) in self.edges.iter().enumerate() {
            adj[e.a].push(i);
            adj[e.b].push(i);
        }
        let mut local = vec![usize::MAX; n];
        for start in 0..n {
            if local[start] != usize::MAX || adj[start].is_empty() { continue; }
            let mut nodes = vec![start];
            local[start] = 0;
            let mut indices = Vec::new();
            let mut sources = Vec::new();
            let mut vertical = false;
            let mut k = 0;
            while k < nodes.len() {
                let u = nodes[k];
                if let Some(&(id, cap)) = self.supplies.get(&u) { sources.push((k, id, cap)); }
                for &ei in &adj[u] {
                    let e = self.edges[ei];
                    let v = e.other(u);
                    if e.a == u {
                        indices.push(ei);
                        vertical |= !e.port && e.duct.is_none();
                    }
                    if local[v] == usize::MAX {
                        local[v] = nodes.len();
                        nodes.push(v);
                    }
                }
                k += 1;
            }
            let demand: Vec<f64> = nodes.iter().map(|&u| self.demand[u]).collect();
            let total: f64 = demand.iter().sum();
            if total <= EPS { continue; }
            if sources.is_empty() {
                if vertical {
                    for i in indices {
                        if let Some(row) = self.edges[i].duct {
                            let d = &mut out.ducts[row];
                            if d.state.needs_change() { out.systems[self.rows[row]].problems -= 1; }
                            // Keep the local demand available for offline sizing. It is not delivered air.
                            d.state = State::Unfed;
                            d.suggest = None;
                            out.systems[self.rows[row]].network = true;
                        }
                    }
                }
                continue;
            }
            // A single supply still needs a network assessment when a
            // horizontal ring feeds (or follows) a riser. Keep the existing
            // tree and parallel-riser assumption only when no such ring exists.
            let single = sources.len() == 1;
            if single && !nodes.iter().any(|u| self.rings.contains(u)) { continue; }
            let root = nodes.len();
            let mut edges: Vec<Edge> = indices.iter().map(|&i| {
                let e = self.edges[i];
                Edge { a: local[e.a], b: local[e.b],..e }
            }).collect();
            let mut units = Vec::new();
            for (b, id, cap) in sources {
                units.push(id);
                edges.push(Edge { a: root, b, port: true, duct: None, velocity: cap, both: cap });
            }
            units.sort_unstable();
            let flows = fixed_flows(&edges, &demand);
            // A through-only stub can have zero *local* demand while the
            // vertical segment at its outlet has an unknown split.
            let mut through = BTreeMap::<usize, Option<f64>>::new();
            let mut peaks = BTreeMap::new();
            for (edge, q) in edges.iter().zip(flows) {
                if let Some(row) = edge.duct {
                    let peak = peaks.entry(row).or_insert(Some(0.0_f64));
                    *peak = peak.zip(q).map(|(a, b)|a.max(b));
                } else if !edge.port {
                    for end in [edge.a, edge.b] {
                        let peak = through.entry(nodes[end]).or_insert(Some(0.0));
                        *peak = peak.zip(q).map(|(a, b)| a.max(b));
                    }
                }
            }
            let mut ids = Vec::new();
            let mut level = usize::MAX;
            for (row, q) in peaks {
                let d = &mut out.ducts[row];
                let s = &mut out.systems[self.rows[row]];
                if d.state.needs_change() { s.problems -= 1; }
                s.network = true;
                level = level.min(d.level);
                ids.push(d.id);
                // A middle stub may carry a floor's local branch AND
                // continue to another storey. The incident vertical flow
                // already includes downstream demand, so take a peak, not a sum.
                let vertical = self.outlets.get(&d.id).and_then(|n| through.get(n));
                let q = match (q, vertical) {
                    (Some(local), Some(Some(pass))) if single => Some(local.max(*pass)),
                    (Some(0.0), Some(None)) => None,
                    _ => q,
                };
                if let Some(q) = q {
                    d.set_flow(q, lim);
                    if d.state.needs_change() { s.problems += 1; }
                } else {
                    d.unmeasured(State::Undetermined);
                }
            }
            if ids.is_empty() { continue; }
            ids.sort_unstable();
            let velocity = deliverable(&edges, &demand, false);
            let both = deliverable(&edges, &demand, true);
            out.bounds.push(Bound { sources: units, ids, level, demand: total, velocity, both });
        }
        out.bounds.sort_by_key(|b|b.ids[0]);
    }
}

/// Attach all supplies to one root. Only a bridge carries a unique net
/// amount, namely all demand on the side away from the root. Skip the exact
/// parent edge, not its endpoints (two parallel ducts form a cycle).
fn fixed_flows(edges: &[Edge], demand: &[f64]) -> Vec<Option<f64>> {
    let root = demand.len();
    let mut adj = vec![vec![]; root + 1];
    for (i, e) in edges.iter().enumerate() { adj[e.a].push(i); adj[e.b].push(i); }
    let mut result = vec![None; edges.len()];
    let mut seen = vec![0usize; root + 1];
    let mut low = seen.clone();
    let mut next = seen.clone();
    let mut parent = vec![usize::MAX; root + 1];
    let mut loads = demand.to_vec();
    loads.push(0.0);
    let mut order = 1;
    let mut stack = vec![root];
    seen[root] = order;
    low[root] = order;
    while let Some(&u) = stack.last() {
        if let Some(&i) = adj[u].get(next[u]) {
            next[u] += 1;
            if i == parent[u] { continue; }
            let v = edges[i].other(u);
            if seen[v] == 0 {
                order += 1;
                seen[v] = order;
                low[v] = order;
                parent[v] = i;
                stack.push(v);
            } else { low[u] = low[u].min(seen[v]); }
        } else {
            stack.pop();
            if u == root { break; }
            let i = parent[u];
            let v = edges[i].other(u);
            if low[u]>seen[v] { result[i] = Some(loads[u]); }
            low[v] = low[v].min(low[u]);
            loads[v] += loads[u];
        }
    }
    result
}

/// Max flow on the cut graph. A physical duct is undirected, with one
/// signed flow. Ports and individual terminal demands are one-way. Keep
/// only the bound, never expose a particular feasible split as a reading.
fn deliverable(edges: &[Edge], demand: &[f64], friction_limit: bool) -> f64 {
    let arcs = edges.iter().map(|e| {
        let cap = if friction_limit { e.both } else { e.velocity };
        (e.a, e.b, cap, if e.port { 0.0 } else { cap })
    });
    max_flow_cut(demand, arcs).0
}

/// Edmonds–Karp. The source follows the ordinary vertices. Each arc gives
/// (from, to, forward capacity, reverse capacity). Return the flow value and
/// the ordinary vertices reachable from the source in the final residual graph.
pub(crate) fn max_flow_cut(
    sink_caps: &[f64],
    arcs: impl IntoIterator<Item = (usize, usize, f64, f64)>,
) -> (f64, Vec<bool>) {
    let src = sink_caps.len();
    let sink = src + 1;
    let mut adj = vec![Vec::new(); sink + 1];
    let mut residual = Vec::new();
    let mut add = |a: usize, b: usize, cap: f64, back: f64| {
        let i = residual.len();
        adj[a].push((b, i));
        adj[b].push((a, i + 1));
        residual.extend([cap, back]);
    };
    for (a, b, cap, back) in arcs {
        add(a, b, cap, back);
    }
    for (n, &q) in sink_caps.iter().enumerate() {
        if q>0.0 { add(n, sink, q, 0.0); }
    }
    let mut sent = 0.0;
    let mut parent = vec![None; adj.len()];
    let mut queue = VecDeque::new();
    loop {
        parent.fill(None);
        queue.clear();
        queue.push_back(src);
        while let Some(a) = queue.pop_front() {
            if a == sink { break; }
            for &(b, i) in &adj[a] {
                if b != src && parent[b].is_none() && residual[i]>EPS {
                    parent[b] = Some((a, i));
                    queue.push_back(b);
                }
            }
        }
        if parent[sink].is_none() { break; }
        let mut q = f64::INFINITY;
        let mut v = sink;
        while let Some((u, i)) = parent[v] { q = q.min(residual[i]); v = u; }
        v = sink;
        while let Some((u, i)) = parent[v] {
            residual[i] -= q;
            residual[i ^ 1] += q;
            v = u;
        }
        sent += q;
    }
    (sent, parent[..src].iter().map(Option::is_some).collect())
}
