//! Airflow in the ducts (풍량·풍속 검토): each duct carries the air of the diffusers and
//! grilles beyond it, counted from the air handler or fan it starts at. From that come the
//! velocity and the friction loss per metre, and a size is suggested where they are out of
//! bounds, the way duct sizing tools do it (equal friction).

use crate::app::App;
use crate::i18n::{is_english, t};
use crate::model::*;
use crate::theme;
use eframe::egui::{self, Align2, Color32, RichText, Stroke};
use std::collections::HashMap;

mod network;
pub(crate) use network::max_flow_cut;

/// What the ducts are held to.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Limits {
    /// Highest velocity (m/s)
    pub v_max: f64,
    /// Lowest velocity worth the duct's size (m/s)
    pub v_min: f64,
    /// Highest friction loss (Pa/m)
    pub r_max: f64,
    /// Friction loss a suggested size is made for (Pa/m): about 0.1 mmAq/m
    pub r_aim: f64,
}

impl Default for Limits {
    fn default() -> Self {
        Limits { v_max: 8.0, v_min: 1.5, r_max: 1.5, r_aim: 1.0 }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Ok,
    /// Faster than the limit
    Fast,
    /// More friction than the limit
    Lossy,
    /// Slower than worth the size: it can be smaller
    Slow,
    /// No diffuser beyond it
    NoAir,
    /// Several feasible flow splits. Neither a measured zero nor a sizing target.
    Undetermined,
    /// There is demand in this network but no source is connected to it.
    Unfed,
}

impl State {
    pub fn name(self) -> &'static str {
        match self {
            State::Ok => t("적정", "OK"),
            State::Fast => t("풍속 초과", "Too fast"),
            State::Lossy => t("마찰 초과", "Too much friction"),
            State::Slow => t("크기 여유 (줄일 수 있음)", "Oversized"),
            State::NoAir => t("풍량 없음", "No airflow"),
            State::Undetermined => t("분담 미정", "Split unknown"),
            State::Unfed => t("공급원 없음", "No source"),
        }
    }

    pub fn colour(self) -> Color32 {
        match self {
            State::Ok => Color32::from_rgb(0x1E, 0x8E, 0x3E),
            State::Fast | State::Lossy => Color32::from_rgb(0xD0, 0x2A, 0x2A),
            State::Slow => Color32::from_rgb(0xC0, 0x80, 0x00),
            State::NoAir | State::Undetermined | State::Unfed => Color32::from_rgb(0x80, 0x80, 0x88),
        }
    }

    pub fn needs_change(self) -> bool {
        matches!(self, State::Fast | State::Lossy | State::Slow)
    }
}

/// The air through a duct.
#[derive(Clone, Debug)]
pub struct DuctFlow {
    pub trace_state: State,
    pub source: &'static str,
    pub conflict: Option<String>,
    pub id: u64,
    pub level: usize,
    /// Its ends, to draw it without looking it up
    pub ends: (P2, P2),
    pub sys: DuctSys,
    pub w: f32,
    pub h: f32,
    /// Design demand, not delivered flow for an unfed system. NaN if the split is unknown.
    pub flow: f64,
    /// m/s
    pub v: f64,
    /// Pa/m
    pub r: f64,
    pub state: State,
    /// Width and height that would do
    pub suggest: Option<(f32, f32)>,
}

impl DuctFlow {
    pub fn basis(&self) -> String {
        let mut line=if self.source=="Q 태그" {format!("Q 태그, 경로 미확인 ({})",self.trace_state.name())}
            else if self.source.is_empty() {"풍량 없음".into()} else {self.source.into()};
        if let Some(s)=&self.conflict {line.push_str(" / ");line.push_str(s);}
        line
    }
    pub fn measured(&self) -> bool {
        !matches!(self.state, State::Undetermined | State::Unfed)
    }

    fn unmeasured(&mut self, state: State) {
        self.flow = f64::NAN;
        self.v = f64::NAN;
        self.r = f64::NAN;
        self.suggest = None;
        self.state = state;
    }

    fn set_flow(&mut self, q: f64, lim: &Limits) {
        let (w, h) = (self.w, self.h);
        let (v, r) = (velocity(q, w as f64, h as f64), friction(q, w as f64, h as f64));
        let mut state = if q <= 0.0 {
            State::NoAir
        } else if v > lim.v_max {
            State::Fast
        } else if r > lim.r_max {
            State::Lossy
        } else if v < lim.v_min {
            State::Slow
        } else {
            State::Ok
        };
        let mut suggest = state.needs_change().then(|| suggest(q, h, lim)).filter(|s| *s != (w, h));
        if state == State::Slow && suggest.is_none_or(|(sw, sh)| sw * sh >= w * h) {
            // nothing smaller will do: it is as small as it gets
            state = State::Ok;
            suggest = None;
        }
        self.flow = q;
        self.v = v;
        self.r = r;
        self.state = state;
        self.suggest = suggest;
    }
}

/// A duct system: ducts that are joined, with what feeds them.
#[derive(Clone, Debug)]
pub struct System {
    pub level: usize,
    pub sys: DuctSys,
    /// The air handler or fan it starts at
    pub source: Option<String>,
    pub terminals: usize,
    /// m³/h
    pub flow: f64,
    pub ducts: usize,
    pub problems: usize,
    /// Network demand and sources are reported once, not by local root.
    network: bool,
}

/// What the check found.
#[derive(Clone, Debug, Default)]
pub struct Result {
    pub ducts: Vec<DuctFlow>,
    pub systems: Vec<System>,
    pub bounds: Vec<network::Bound>,
    /// Existing single-source sizing convention, not an observed operating point.
    pub parallel_design: bool,
    /// Diffusers and grilles that no duct reaches
    pub loose: Vec<u64>,
}

/// Velocity (m/s) of `q` m³/h in a duct `w` × `h` mm.
pub fn velocity(q: f64, w: f64, h: f64) -> f64 {
    if w <= 0.0 || h <= 0.0 {
        return 0.0;
    }
    q / 3600.0 / (w * h / 1.0e6)
}

/// Friction loss (Pa/m) of `q` m³/h in a duct `w` × `h` mm: Darcy–Weisbach with the
/// Altshul–Tsal friction factor, the equivalent diameter of Huebscher, galvanised steel
/// (roughness 0.09 mm) and air at 20 °C.
pub fn friction(q: f64, w: f64, h: f64) -> f64 {
    if q <= 0.0 || w <= 0.0 || h <= 0.0 {
        return 0.0;
    }
    let (a, b) = (w / 1000.0, h / 1000.0);
    let de = 1.30 * (a * b).powf(0.625) / (a + b).powf(0.25);
    let v = q / 3600.0 / (std::f64::consts::PI * de * de / 4.0);
    let re = v * de / 1.51e-5;
    let f1 = 0.11 * (0.00009 / de + 68.0 / re).powf(0.25);
    let f = if f1 >= 0.018 { f1 } else { 0.85 * f1 + 0.0028 };
    f / de * 1.204 * v * v / 2.0
}

/// The size for `q` m³/h in steps of 50 mm, never narrower than high or more than 4 times as
/// wide: within the height `h0` the duct has, the one that uses the least sheet metal (the
/// shortest perimeter); where no such size will do, as little higher as will, since the room
/// above the ceiling is what is short.
pub fn suggest(q: f64, h0: f32, lim: &Limits) -> (f32, f32) {
    let fits = |w: f64, h: f64| velocity(q, w, h) <= lim.v_max && friction(q, w, h) <= lim.r_aim;
    // the narrowest that will do at a height (wider ones only cost more)
    let at = |hi: u32| (hi..=(hi * 4).min(80)).map(|wi| wi as f64 * 50.0).find(|w| fits(*w, hi as f64 * 50.0)).map(|w| (w, hi as f64 * 50.0));
    let top = ((h0 / 50.0 + 0.01).floor() as u32).clamp(2, 40);
    let mut best: Option<(f64, f64)> = None;
    for (w, h) in (2..=top).filter_map(at) {
        if best.is_none_or(|(bw, bh)| w + h < bw + bh || (w + h == bw + bh && w * h < bw * bh)) {
            best = Some((w, h));
        }
    }
    best.or_else(|| (top + 1..=40).find_map(at)).map_or((4000.0, 2000.0), |(w, h)| (w as f32, h as f32))
}

/// Points that are the same within 5 mm.
#[derive(Default)]
struct Nodes {
    pts: Vec<P2>,
    cells: HashMap<(i64, i64), Vec<u32>>,
}

impl Nodes {
    fn at(&mut self, p: P2) -> u32 {
        let key = |v: f32| (v / 10.0).floor() as i64;
        let (cx, cy) = (key(p.x), key(p.y));
        let mut best: Option<(u32, f32)> = None;
        for dy in -1..=1 {
            for dx in -1..=1 {
                for &k in self.cells.get(&(cx.saturating_add(dx), cy.saturating_add(dy))).map_or(&[][..], |v| v.as_slice()) {
                    let d = self.pts[k as usize].dist(p);
                    if d <= 5.0 && best.is_none_or(|(_, bd)| d < bd) {
                        best = Some((k, d));
                    }
                }
            }
        }
        if let Some((k, _)) = best {
            return k;
        }
        let k = self.pts.len() as u32;
        self.pts.push(p);
        self.cells.entry((cx, cy)).or_default().push(k);
        k
    }
}

/// Work out the air in every duct of the project.
pub fn compute(proj: &Project, lim: &Limits) -> Result {
    let mut out = Result::default();
    let mut network = network::Network::default();
    // ducts, diffusers and equipment by level and system
    let mut groups: std::collections::BTreeMap<(usize, DuctSys), (Vec<usize>, Vec<usize>)> = Default::default();
    let mut equip: HashMap<usize, Vec<usize>> = HashMap::new();
    for (i, e) in proj.elements.iter().enumerate() {
        match &e.kind {
            Kind::Duct { a, b, sys, .. } if a.dist(*b) >= 1.0 => groups.entry((e.level, *sys)).or_default().0.push(i),
            Kind::Terminal { sys, .. } => groups.entry((e.level, *sys)).or_default().1.push(i),
            // what moves air: air handlers, fan coils, fans, and parts drawn by the user
            Kind::Equip { et: EquipType::Ahu | EquipType::Fcu | EquipType::Fan | EquipType::Custom(_), .. } => equip.entry(e.level).or_default().push(i),
            _ => {}
        }
    }
    // duct risers (2e 2): the air the source storey sends through its stub to the
    // other storeys, and the stubs that feed the other storeys
    let mut riser_air: HashMap<(usize, DuctSys), Vec<(P2, f64)>> = HashMap::new();
    let mut riser_feed: HashMap<(usize, DuctSys), Vec<(P2, String)>> = HashMap::new();
    // 2g 3.5: the air that passes through each stub of a riser fed from a known storey
    let mut riser_pass: HashMap<u64, f64> = HashMap::new();
    if proj.elements.iter().any(|e| matches!(e.kind, Kind::Duct { .. }) && e.note.starts_with("RISER ")) {
        for g in crate::mepnet::riser_groups(proj) {
            let (crate::mepnet::RunClass::Duct(sys), crate::mepnet::Flow::From(src)) = (g.class, g.flow) else { continue };
            out.parallel_design |= g.stubs.iter().filter(|s| s.level == src).count() > 1;
            for s in &g.stubs {
                riser_pass.insert(s.id, s.carried as f64);
                if s.level == src {
                    riser_air.entry((s.level, sys)).or_default().push((s.at, s.carried as f64));
                } else {
                    riser_feed.entry((s.level, sys)).or_default().push((s.at, format!("입상 #{}", s.id)));
                }
            }
        }
    }
    // the equipment of each level, with a grid to find it by
    let mut feet_of: HashMap<usize, (Vec<usize>, Vec<[P2; 4]>, BoxGrid)> = HashMap::new();
    for ((level, sys), (ducts, terms)) in groups {
        let el = |i: usize| &proj.elements[i];
        let size = |i: usize| match &el(i).kind {
            Kind::Duct { a, b, w, h, .. } => (*a, *b, *w, *h),
            _ => unreachable!(),
        };
        let mut nodes = Nodes::default();
        // where each duct is cut: (part of its length, node)
        let mut cuts: Vec<Vec<(f32, u32)>> = ducts
            .iter()
            .map(|&i| {
                let (a, b, ..) = size(i);
                vec![(0.0, nodes.at(a)), (1.0, nodes.at(b))]
            })
            .collect();
        let grid = BoxGrid::new(
            &ducts
                .iter()
                .map(|&i| {
                    let (a, b, w, _) = size(i);
                    let r = w * 0.5 + 1500.0;
                    (p2(a.x.min(b.x) - r, a.y.min(b.y) - r), p2(a.x.max(b.x) + r, a.y.max(b.y) + r))
                })
                .collect::<Vec<_>>(),
        );
        let mut near = vec![];
        // a duct's end on the middle of another: a branch
        for (gi, &i) in ducts.iter().enumerate() {
            let (a, b, ..) = size(i);
            for (p, node) in [(a, cuts[gi][0].1), (b, cuts[gi][1].1)] {
                grid.near_box(p, p, &mut near);
                near.sort_unstable();
                near.dedup();
                for &gj in &near {
                    let gj = gj as usize;
                    if gj == gi {
                        continue;
                    }
                    let (oa, ob, ow, _) = size(ducts[gj]);
                    let (q, k) = seg_closest(p, oa, ob);
                    if k > 0.001 && k < 0.999 && p.dist(q) <= ow * 0.5 + 5.0 && oa.dist(p) > 5.0 && ob.dist(p) > 5.0 {
                        cuts[gj].push((k, node));
                    }
                }
            }
        }
        // diffusers on the nearest duct end, or under a duct
        let mut air: HashMap<u32, f64> = HashMap::new();
        let mut at_node: Vec<(u32, u64)> = vec![];
        for &ti in &terms {
            let Kind::Terminal { p, size: ts, flow, .. } = &el(ti).kind else { continue };
            let reach = ts * 0.75;
            grid.near_box(*p, *p, &mut near);
            near.sort_unstable();
            near.dedup();
            // (distance, node or (duct, part of its length))
            let mut best: Option<(f32, Spot)> = None;
            for &gj in &near {
                let gj = gj as usize;
                let (oa, ob, ow, _) = size(ducts[gj]);
                for (end, node) in [(oa, cuts[gj][0].1), (ob, cuts[gj][1].1)] {
                    let d = end.dist(*p);
                    if d <= reach + ow && best.as_ref().is_none_or(|b| d < b.0) {
                        best = Some((d, Spot::Node(node)));
                    }
                }
                let (q, k) = seg_closest(*p, oa, ob);
                let d = p.dist(q) + 1.0;
                if k > 0.001 && k < 0.999 && d <= ow * 0.5 + reach && best.as_ref().is_none_or(|b| d < b.0) {
                    best = Some((d, Spot::On(gj, k, q)));
                }
            }
            let node = match best {
                Some((_, Spot::Node(n))) => n,
                Some((_, Spot::On(gj, k, q))) => {
                    let n = nodes.at(q);
                    cuts[gj].push((k, n));
                    n
                }
                None => {
                    out.loose.push(el(ti).id);
                    continue;
                }
            };
            *air.entry(node).or_default() += *flow as f64;
            at_node.push((node, el(ti).id));
        }
        // Record actual demands before adding the single-source tree's virtual loads.
        let base = network.add_nodes(nodes.pts.len());
        for (&node, &q) in &air {
            network.terminal(base + node as usize, q);
        }
        for (gi, &i) in ducts.iter().enumerate() {
            let (a, b,..) = size(i);
            if el(i).note.starts_with("RISER ") {
                if let Some(p) = crate::mepnet::outer_end(el(i), a, b) {
                    network.outlet(el(i).id, base + cuts[gi][usize::from(p == b)].1 as usize);
                }
            }
        }
        // what the riser carries to the other storeys leaves at the source storey's stub
        for (p, q) in riser_air.get(&(level, sys)).into_iter().flatten() {
            let node = nodes.at(*p);
            if cuts.iter().any(|c| c.first().map(|x| x.1) == Some(node) || c.last().map(|x| x.1) == Some(node)) {
                *air.entry(node).or_default() += *q;
            }
        }
        // the pieces between the cuts
        let mut edges: Vec<(u32, u32, usize)> = vec![];
        for (gi, c) in cuts.iter_mut().enumerate() {
            c.sort_by(|x, y| x.0.total_cmp(&y.0));
            for w in c.windows(2) {
                if w[0].1 != w[1].1 {
                    edges.push((w[0].1, w[1].1, gi));
                }
            }
        }
        let n = nodes.pts.len();
        let mut adj: Vec<Vec<usize>> = vec![vec![]; n];
        for (k, e) in edges.iter().enumerate() {
            let (_, _, w, h) = size(ducts[e.2]);
            network.section(base + e.0 as usize, base + e.1 as usize, Some(out.ducts.len() + e.2), (w, h), lim);
            adj[e.0 as usize].push(k);
            adj[e.1 as usize].push(k);
        }
        let widest = |node: usize| adj[node].iter().map(|k| size(ducts[edges[*k].2]).2).fold(0.0f32, f32::max);
        // where the air comes from: a duct end at an air handler or fan (200 mm off it at most)
        let mut source: HashMap<u32, String> = HashMap::new();
        let (list, feet, eg) = &*feet_of.entry(level).or_insert_with(|| {
            let list: Vec<usize> = equip.get(&level).cloned().unwrap_or_default();
            let feet: Vec<[P2; 4]> = list
                .iter()
                .map(|&qi| match &el(qi).kind {
                    Kind::Equip { p, w, d, rot, .. } => rect_corners(*p, w + 400.0, d + 400.0, *rot),
                    _ => unreachable!(),
                })
                .collect();
            let boxes: Vec<(P2, P2)> = feet.iter().map(|f| f.iter().fold((f[0], f[0]), |(lo, hi), p| (p2(lo.x.min(p.x), lo.y.min(p.y)), p2(hi.x.max(p.x), hi.y.max(p.y))))).collect();
            let grid = BoxGrid::new(&boxes);
            (list, feet, grid)
        });
        for c in &cuts {
            for (_, node) in [c.first(), c.last()].into_iter().flatten() {
                let p = nodes.pts[*node as usize];
                eg.near_box(p, p, &mut near);
                near.sort_unstable();
                near.dedup();
                for &k in &near {
                    if crate::clash::overlap(&feet[k as usize], &rect_corners(p, 1.0, 1.0, 0.0)).is_some() {
                        let e = el(list[k as usize]);
                        let label = match &e.kind {
                            Kind::Equip { name, .. } if !name.is_empty() => name.clone(),
                            _ => e.describe(),
                        };
                        if let Kind::Equip { et, .. } = &e.kind {
                            network.source(sys, e.id, et, base + *node as usize);
                        }
                        source.entry(*node).or_insert(label);
                    }
                }
            }
        }
        // a storey fed through a riser: its stub is where the air comes from
        for (p, label) in riser_feed.get(&(level, sys)).into_iter().flatten() {
            let node = nodes.at(*p);
            if node < n as u32 && !adj[node as usize].is_empty() {
                source.entry(node).or_insert_with(|| label.clone());
            }
        }
        // each joined part from its start
        let mut part = vec![usize::MAX; n];
        let mut flow_of = vec![0.0f64; edges.len()];
        let mut parts = 0;
        for s in 0..n {
            if part[s] != usize::MAX || adj[s].is_empty() {
                continue;
            }
            // the nodes of this part
            let mut members = vec![s];
            part[s] = parts;
            let mut k = 0;
            while k < members.len() {
                let u = members[k];
                k += 1;
                for &e in &adj[u] {
                    let v = if edges[e].0 as usize == u { edges[e].1 } else { edges[e].0 } as usize;
                    if part[v] == usize::MAX {
                        part[v] = parts;
                        members.push(v);
                    }
                }
            }
            // Count actual horizontal pieces before including AHU ports and
            // vertical connections. A connected component is cyclic iff
            // it has at least as many edges as vertices.
            if members.iter().map(|&u| adj[u].len()).sum::<usize>() >= 2 * members.len() {
                network.horizontal_cycle(base + s);
            }
            // its start: at a source; else an open end (no diffuser), the widest; else the widest
            let pick = |cands: Vec<usize>| cands.into_iter().max_by(|x, y| widest(*x).total_cmp(&widest(*y)));
            let root = pick(members.iter().copied().filter(|m| source.contains_key(&(*m as u32))).collect())
                .or_else(|| pick(members.iter().copied().filter(|m| adj[*m].len() == 1 && !air.contains_key(&(*m as u32))).collect()))
                .or_else(|| pick(members.clone()))
                .unwrap_or(s);
            // the air beyond each node, counted from the start
            let mut order = vec![root];
            let mut up_edge = vec![usize::MAX; n];
            let mut seen = std::collections::HashSet::from([root]);
            let mut k = 0;
            while k < order.len() {
                let u = order[k];
                k += 1;
                for &e in &adj[u] {
                    let v = if edges[e].0 as usize == u { edges[e].1 } else { edges[e].0 } as usize;
                    if seen.insert(v) {
                        up_edge[v] = e;
                        order.push(v);
                    }
                }
            }
            let mut beyond: HashMap<usize, f64> = HashMap::new();
            for &u in order.iter().rev() {
                let here = air.get(&(u as u32)).copied().unwrap_or(0.0) + beyond.get(&u).copied().unwrap_or(0.0);
                beyond.insert(u, here);
                let e = up_edge[u];
                if e != usize::MAX {
                    flow_of[e] = here;
                    let p = if edges[e].0 as usize == u { edges[e].1 } else { edges[e].0 } as usize;
                    *beyond.entry(p).or_default() += here;
                }
            }
            let terminals = at_node.iter().filter(|(nd, _)| part[*nd as usize] == parts).count();
            let mut in_part: Vec<usize> = edges.iter().filter(|e| part[e.0 as usize] == parts).map(|e| e.2).collect();
            in_part.sort_unstable();
            in_part.dedup();
            out.systems.push(System { level, sys, source: source.get(&(root as u32)).cloned(), terminals, flow: beyond.get(&root).copied().unwrap_or(0.0), ducts: in_part.len(), problems: 0, network: false });
            parts += 1;
        }
        // each duct: the most air along it
        let mut most = vec![0.0f64; ducts.len()];
        let mut its_part = vec![usize::MAX; ducts.len()];
        for (k, e) in edges.iter().enumerate() {
            most[e.2] = most[e.2].max(flow_of[k]);
            its_part[e.2] = part[e.0 as usize];
        }
        let first_system = out.systems.len() - parts;
        for (gi, &i) in ducts.iter().enumerate() {
            let (a, b, w, h) = size(i);
            // 2g 3.5: a riser stub carries the air passing through it to other storeys
            let q = riser_pass.get(&el(i).id).copied().unwrap_or(most[gi]);
            let mut d = DuctFlow { trace_state: State::NoAir, source:"", conflict:None, id: el(i).id, level, ends: (a, b), sys, w, h, flow: q, v: 0.0, r: 0.0, state: State::NoAir, suggest: None };
            d.set_flow(q, lim);
            network.row(first_system.saturating_add(its_part[gi]));
            if d.state.needs_change() && its_part[gi] != usize::MAX {
                out.systems[first_system + its_part[gi]].problems += 1;
            }
            out.ducts.push(d);
        }
    }
    network.assess(proj, lim, &mut out);
    design::apply_air(proj, &mut out, lim);
    out
}

enum Spot {
    Node(u32),
    On(usize, f32, P2),
}

/// The most rows the window lists (a big model can have tens of thousands of ducts).
const ROWS: usize = 400;

/// The window's settings and the last result.
pub struct AirUi {
    pub open: bool,
    pub lim: Limits,
    pub only_problems: bool,
    /// (what it was worked out for, result)
    pub cache: Option<(u64, std::sync::Arc<Result>)>,
    pub picked: Option<u64>,
}

impl Default for AirUi {
    fn default() -> Self {
        AirUi { open: false, lim: Limits::default(), only_problems: true, cache: None, picked: None }
    }
}

impl App {
    pub fn open_airflow(&mut self) {
        self.air.open = true;
    }

    /// The airflow of the model as it is now.
    pub fn airflow(&mut self) -> std::sync::Arc<Result> {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        (self.rev, self.proj.elements.len()).hash(&mut h);
        let l = self.air.lim;
        [l.v_max, l.v_min, l.r_max, l.r_aim].map(f64::to_bits).hash(&mut h);
        let key = h.finish();
        if let Some((k, r)) = &self.air.cache {
            if *k == key {
                return r.clone();
            }
        }
        let r = std::sync::Arc::new(compute(&self.proj, &self.air.lim));
        self.air.cache = Some((key, r.clone()));
        r
    }

    /// Give the ducts the suggested sizes (`only`: just this one).
    fn apply_sizes(&mut self, only: Option<u64>) {
        let res = self.airflow();
        let todo: Vec<(u64, (f32, f32))> = res.ducts.iter().filter(|d| only.is_none_or(|o| o == d.id)).filter_map(|d| d.suggest.map(|s| (d.id, s))).collect();
        if todo.is_empty() {
            return;
        }
        self.snapshot();
        let at: HashMap<u64, usize> = self.proj.elements.iter().enumerate().map(|(i, e)| (e.id, i)).collect();
        for (id, (nw, nh)) in &todo {
            if let Some(&i) = at.get(id) {
                if let Kind::Duct { w, h, .. } = &mut self.proj.elements[i].kind {
                    *w = *nw;
                    *h = *nh;
                }
            }
        }
        self.changed();
        self.dirty = true;
        self.status = if is_english() { format!("Resized {} ducts. Ctrl+Z undoes it.", todo.len()) } else { format!("덕트 {}개의 크기를 바꿨습니다. Ctrl+Z로 되돌립니다.", todo.len()) };
    }

    fn airflow_csv(&mut self) -> String {
        let res = self.airflow();
        let esc = |s: String| if s.contains(',') || s.contains('"') { format!("\"{}\"", s.replace('"', "\"\"")) } else { s };
        let mut out = String::from("\u{FEFF}");
        out += &[t("레벨", "Level"), t("시스템", "System"), t("크기", "Size"), t("풍량 (m³/h)", "Airflow (m³/h)"), t("풍속 (m/s)", "Velocity (m/s)"), t("마찰 손실 (Pa/m)", "Friction (Pa/m)"), t("판정", "Result"), t("추천 크기", "Suggested size"), t("설계 근거", "Design basis")].join(",");
        out.push('\n');
        for d in &res.ducts {
            let level = self.proj.levels.get(d.level).map(|l| l.name.clone()).unwrap_or_default();
            let sug = d.suggest.map(|(w, h)| format!("{w:.0}x{h:.0}")).unwrap_or_default();
            out += &[esc(level), d.sys.name().to_string(), format!("{:.0}x{:.0}", d.w, d.h), if !d.source.is_empty() { format!("{:.0}", d.flow) } else { String::new() }, if !d.source.is_empty() { format!("{:.2}", d.v) } else { String::new() }, if !d.source.is_empty() { format!("{:.2}", d.r) } else { String::new() }, d.state.name().to_string(), sug, esc(d.basis())].join(",");
            out.push('\n');
        }
        out
    }

    fn go_to_duct(&mut self, id: u64) {
        let Some(e) = self.proj.get(id) else { return };
        let Some((a, b)) = e.ends() else { return };
        let level = e.level;
        if self.level() != level {
            let disc = self.view().disc;
            let views = &self.proj.views;
            if let Some(v) = views.iter().position(|v| v.level == level && !v.ceiling && v.disc == disc).or_else(|| views.iter().position(|v| v.level == level && !v.ceiling)) {
                self.cur_view = v;
            }
        }
        self.sel.clear();
        self.nwv.sel.clear();
        self.sel.insert(id);
        self.air.picked = Some(id);
        let mid = (a + b) * 0.5;
        let size = a.dist(b).max(4000.0);
        let r = self.plan_rect;
        let px = if r.is_positive() { r.width().min(r.height()) } else { 500.0 };
        self.plan_cam = crate::plan::PlanCam { center: mid, scale: (px * 0.6 / size).clamp(0.0005, 5.0) };
        self.plan_cam_init = true;
    }

    pub fn airflow_window(&mut self, ctx: &egui::Context) {
        if !self.air.open {
            return;
        }
        let res = self.airflow();
        let mut open = true;
        let mut apply: Option<Option<u64>> = None;
        let mut goto = None;
        let mut save = false;
        egui::Window::new(t("덕트 풍량·풍속 검토", "Duct Airflow Check")).id(egui::Id::new("air_win")).open(&mut open).default_pos([240.0, 180.0]).default_width(560.0).resizable(true).show(ctx, |ui| {
            ui.label(RichText::new(t("디퓨저·그릴의 풍량을 공조기·팬 쪽으로 더해 덕트마다 풍량, 풍속, 마찰 손실을 구합니다 (등마찰법). 크기를 바꾸면 물량표도 따라 바뀝니다.", "Adds up the airflow of the diffusers and grilles towards the air handler or fan, and works out each duct's airflow, velocity and friction loss (equal friction). New sizes go into the BOM as well.")).color(theme::TEXT_DIM));
            ui.add_space(4.0);
            ui.horizontal_wrapped(|ui| {
                let l = &mut self.air.lim;
                ui.label(t("풍속 한도", "Velocity limit"));
                ui.add(egui::DragValue::new(&mut l.v_max).range(2.0..=30.0).speed(0.1).max_decimals(1).suffix(" m/s"));
                ui.label(t("마찰 한도", "Friction limit"));
                ui.add(egui::DragValue::new(&mut l.r_max).range(0.2..=10.0).speed(0.05).max_decimals(2).suffix(" Pa/m"));
                ui.label(t("추천 크기의 마찰", "Size for"));
                ui.add(egui::DragValue::new(&mut l.r_aim).range(0.2..=5.0).speed(0.05).max_decimals(2).suffix(" Pa/m"));
                ui.label(t("이보다 느리면 줄이기", "Smaller below"));
                ui.add(egui::DragValue::new(&mut l.v_min).range(0.0..=10.0).speed(0.1).max_decimals(1).suffix(" m/s"));
            });
            ui.separator();
            if res.ducts.is_empty() {
                ui.label(t("덕트가 없습니다. 시스템 탭에서 덕트와 공기 터미널(디퓨저)을 그리면 풍량을 계산합니다.", "There are no ducts. Draw ducts and air terminals (diffusers) on the Systems tab to get their airflow."));
                return;
            }
            // the systems that carry air; those without diffusers are only counted
            if res.parallel_design {
                ui.label(t("단일 공급원의 병렬 입상은 설계용 분담 가정값입니다.", "Parallel risers on one source use an assumed design split."));
            }
            let with_air: Vec<&System> = res.systems.iter().filter(|s| !s.network && (s.terminals > 0 || s.flow > 0.0)).collect();
            let dry = res.systems.iter().filter(|s| !s.network && s.terminals == 0 && s.flow == 0.0).count();
            egui::ScrollArea::vertical().id_salt("air_systems").max_height(130.0).auto_shrink([false, true]).show(ui, |ui| {
                for bound in &res.bounds {
                    ui.label(RichText::new(bound.description()).color(if bound.short() { State::Fast.colour() } else { theme::TEXT_DIM }));
                }
                for s in &with_air {
                    let level = self.proj.levels.get(s.level).map(|l| l.name.as_str()).unwrap_or("");
                    let from = s.source.clone().unwrap_or_else(|| t("공조기·팬에 이어지지 않음", "no air handler or fan").into());
                    let text = if is_english() {
                        format!("{level} · {} · {from}: {} terminals, {} m³/h, {} ducts", s.sys.name(), s.terminals, crate::schedule::won(s.flow), s.ducts)
                    } else {
                        format!("{level} · {} · {from}: 터미널 {}개, {} m³/h, 덕트 {}개", s.sys.name(), s.terminals, crate::schedule::won(s.flow), s.ducts)
                    };
                    ui.horizontal(|ui| {
                        ui.label(text);
                        if s.problems > 0 {
                            ui.label(RichText::new(if is_english() { format!("{} to resize", s.problems) } else { format!("크기 검토 {}개", s.problems) }).color(State::Fast.colour()));
                        }
                    });
                }
                if dry > 0 {
                    ui.label(RichText::new(if is_english() { format!("{dry} runs of ducts have no diffuser or grille, so no airflow.") } else { format!("디퓨저·그릴이 없어 풍량이 없는 덕트 묶음이 {dry}개 있습니다.") }).color(theme::TEXT_DIM));
                }
            });
            if !res.loose.is_empty() {
                ui.label(RichText::new(if is_english() { format!("{} air terminals are on no duct.", res.loose.len()) } else { format!("덕트에 이어지지 않은 공기 터미널이 {}개 있습니다.", res.loose.len()) }).color(State::Slow.colour()));
            }
            ui.add_space(2.0);
            let to_fix = res.ducts.iter().filter(|d| d.suggest.is_some()).count();
            ui.horizontal(|ui| {
                ui.checkbox(&mut self.air.only_problems, t("검토할 덕트만 보기", "Only ducts to look at"));
                let r = ui.add_enabled(to_fix > 0, egui::Button::new(RichText::new(if is_english() { format!("Use all suggested sizes ({to_fix})") } else { format!("추천 크기로 모두 바꾸기 ({to_fix}개)") }).strong()));
                self.marks.insert("air_apply_all", r.rect);
                if r.clicked() {
                    apply = Some(None);
                }
                if ui.button(t("CSV로 저장", "Save CSV")).clicked() {
                    save = true;
                }
            });
            let all_rows = res.ducts.iter().filter(|d| !self.air.only_problems || d.state.needs_change() || d.state == State::NoAir || !d.measured()).count();
            let rows: Vec<&DuctFlow> = res.ducts.iter().filter(|d| !self.air.only_problems || d.state.needs_change() || d.state == State::NoAir || !d.measured()).take(ROWS).collect();
            if all_rows > ROWS {
                ui.label(RichText::new(if is_english() { format!("The list shows the first {ROWS} of {all_rows}; the CSV has them all.") } else { format!("목록에는 {all_rows}개 중 앞의 {ROWS}개만 보입니다. CSV에는 모두 들어갑니다.") }).color(theme::TEXT_DIM));
            }
            egui::ScrollArea::vertical().max_height(280.0).auto_shrink([false, true]).show(ui, |ui| {
                egui::Grid::new("air_grid").striped(true).spacing([10.0, 3.0]).show(ui, |ui| {
                    for h in [t("레벨", "Level"), t("시스템", "System"), t("크기", "Size"), "m³/h", "m/s", "Pa/m", t("판정", "Result"), t("추천", "Suggested"), ""] {
                        ui.label(RichText::new(h).strong());
                    }
                    ui.end_row();
                    for (k, d) in rows.iter().enumerate() {
                        let level = self.proj.levels.get(d.level).map(|l| l.name.as_str()).unwrap_or("");
                        let r = ui.add(egui::SelectableLabel::new(self.air.picked == Some(d.id), level));
                        if k == 0 {
                            self.marks.insert("air_row0", r.rect);
                        }
                        if r.clicked() {
                            goto = Some(d.id);
                        }
                        ui.label(d.sys.name());
                        ui.label(format!("{:.0}×{:.0}", d.w, d.h));
                        if !d.source.is_empty() {
                            ui.label(crate::schedule::won(d.flow));
                            ui.label(format!("{:.1}", d.v));
                            ui.label(format!("{:.2}", d.r));
                        } else {
                            for _ in 0..3 { ui.label("—"); }
                        }
                        ui.label(RichText::new(d.state.name()).color(d.state.colour())).on_hover_text(d.basis());
                        match d.suggest {
                            Some((w, h)) => {
                                ui.label(format!("{w:.0}×{h:.0}"));
                                if ui.small_button(t("바꾸기", "Use")).clicked() {
                                    apply = Some(Some(d.id));
                                }
                            }
                            None => {
                                ui.label("");
                                ui.label("");
                            }
                        }
                        ui.end_row();
                    }
                });
            });
            ui.label(RichText::new(t("평면에서 빨간 덕트는 풍속·마찰 초과, 주황색은 크기 여유, 회색 글씨는 풍량 없음입니다. 아연도 강판 덕트, 20 °C 공기 기준입니다.", "In the plan red ducts are too fast or lose too much, orange ones are oversized, grey labels carry no air. Galvanised steel ducts, air at 20 °C.")).small().color(theme::TEXT_DIM));
        });
        if let Some(only) = apply {
            self.apply_sizes(only);
        }
        if let Some(id) = goto {
            self.go_to_duct(id);
        }
        if save {
            let csv = self.airflow_csv();
            self.save_file(t("풍량 검토 저장", "Save the airflow check"), &format!("{}.csv", t("덕트 풍량 검토", "Duct airflow check")), ("CSV", &["csv"]), csv.as_bytes());
        }
        if !open {
            self.air.open = false;
            self.air.picked = None;
        }
    }

    /// While the window is open: the ducts of this level coloured by their state, with their
    /// airflow and velocity.
    pub fn paint_airflow_plan(&self, painter: &egui::Painter, rect: egui::Rect) {
        if !self.air.open {
            return;
        }
        let Some((_, res)) = &self.air.cache else { return };
        let lvl = self.level();
        let cam = self.plan_cam;
        // labels already placed: one that would cover another is left out
        let mut placed: Vec<egui::Rect> = vec![];
        // the mains first, so theirs are the labels that show
        let mut list: Vec<&DuctFlow> = res.ducts.iter().filter(|d| d.level == lvl).collect();
        list.sort_by(|p, q| q.flow.total_cmp(&p.flow));
        for d in list {
            let (sa, sb) = (cam.w2s(rect, d.ends.0), cam.w2s(rect, d.ends.1));
            if !rect.expand(40.0).intersects(egui::Rect::from_two_pos(sa, sb)) {
                continue;
            }
            if d.state != State::Ok && d.state != State::NoAir {
                let px = (d.w * cam.scale).clamp(3.0, 18.0);
                painter.line_segment([sa, sb], Stroke::new(px, d.state.colour().gamma_multiply(0.45)));
            }
            // the label, where the duct is long enough on the screen
            if sa.distance(sb) < 90.0 {
                continue;
            }
            let text = if !d.measured() { d.state.name().to_string() } else if d.flow > 0.0 { format!("{} m³/h · {:.1} m/s", crate::schedule::won(d.flow), d.v) } else { t("풍량 없음", "no air").to_string() };
            let mid = sa + (sb - sa) * 0.5;
            let c = if d.state == State::Ok { Color32::from_rgb(0x20, 0x40, 0x90) } else { d.state.colour() };
            let g = painter.layout_no_wrap(text, theme::font(10.5), c);
            let r = Align2::CENTER_CENTER.anchor_size(mid + egui::vec2(0.0, -10.0), g.size()).expand(2.0);
            if placed.iter().any(|p| p.intersects(r)) {
                continue;
            }
            placed.push(r);
            painter.rect_filled(r, 2.0, Color32::from_rgba_unmultiplied(255, 255, 255, 220));
            painter.galley(r.min + egui::vec2(2.0, 2.0), g, c);
        }
    }
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct DuctAcousticRow {
    pub element_id: u64,
    pub level: usize,
    pub width_mm: f32,
    pub height_mm: f32,
    pub velocity_mps: f32,
    pub estimated_nc: f32,
    pub target_nc: f32,
    pub over_nc_limit: bool,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct DuctEspReport {
    #[serde(default)] pub paths:Vec<EspPath>,
    #[serde(default)]
    pub basis:Vec<String>,
    pub critical_path_ids: Vec<u64>,
    pub total_length_m: f32,
    pub straight_friction_pa: f32,
    pub fitting_dynamic_pa: f32,
    pub terminal_filter_pa: f32,
    pub safety_factor: f32,
    pub required_esp_pa: Option<f32>,
    pub peak_nc: f32,
    pub nc_warning_count: usize,
    pub acoustics: Vec<DuctAcousticRow>,
    #[serde(default)]
    pub unassessed: usize,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, Default)]
pub struct EspPath {
    pub system: String,
    pub terminal: u64,
    pub ids: Vec<u64>,
    pub length_m: f32,
    pub straight_pa: f32,
    pub fittings: usize,
    pub fitting_pa: f32,
}
/// Fixed terminal and filter loss added to the critical path (Pa). Assumed, not from the model.
pub const ESP_TERMINAL_FILTER_PA: f32 = 70.0;
/// Local loss coefficient applied per fitting on the critical path. Assumed.
pub const ESP_FITTING_ZETA: f32 = 0.35;
/// Safety factor applied to the ESP sum. Assumed.
pub const ESP_SAFETY_FACTOR: f32 = 1.10;

/// Evaluate critical duct path external static pressure (ESP) and airflow noise (NC).
pub fn analyze_duct_esp_and_nc(proj: &Project) -> DuctEspReport {
    esp_for(proj,&compute(proj, &Limits::default()))
}

pub fn esp_for(proj: &Project, res: &Result) -> DuctEspReport {
    use std::collections::{BTreeMap, BTreeSet};

    let target_nc = 42.0f32;
    let safety_factor = ESP_SAFETY_FACTOR;
    let air_density = 1.204f32;
    let fitting_zeta = ESP_FITTING_ZETA;

    let mut acoustics = Vec::with_capacity(res.ducts.len());
    let mut peak_nc = 0.0f32;
    let mut nc_warning_count = 0usize;

    for d in &res.ducts {
        if !d.measured() || d.flow <= 0.0 {
            continue;
        }
        let v = d.v as f32;
        let a = (d.w * 0.001).max(0.05);
        let b = (d.h * 0.001).max(0.05);
        let d_eq = 1.30 * (a * b).powf(0.625) / (a + b).powf(0.25);
        let estimated_nc = if v <= 0.05 {
            0.0
        } else {
            (15.0 + 2.75 * v + 2.5 * d_eq.max(0.1).sqrt()).clamp(15.0, 70.0)
        };
        let over_nc_limit = estimated_nc > target_nc;
        if over_nc_limit {
            nc_warning_count += 1;
        }
        peak_nc = peak_nc.max(estimated_nc);

        acoustics.push(DuctAcousticRow {
            element_id: d.id,
            level: d.level,
            width_mm: d.w,
            height_mm: d.h,
            velocity_mps: v,
            estimated_nc,
            target_nc,
            over_nc_limit,
        });
    }
    let mut paths = vec![];
    let mut basis=vec![format!("말단/필터 {ESP_TERMINAL_FILTER_PA} Pa 고정, 이음쇠 국부손실계수 {fitting_zeta}, 여유율 {safety_factor:.2} 가정. NC 간이식, 기준 NC {target_nc}"),lim_basis(&Limits::default())];
    let mut incomplete = false;
    let mut disconnected_tag = false;
    let by_id: BTreeMap<_, _> = res.ducts.iter().map(|d| (d.id, d)).collect();
    for sys in DuctSys::ALL {
        if !res.ducts.iter().any(|d| d.sys == sys) {
            continue;
        }
        let g = crate::mepnet::pipe_graph(proj, crate::mepnet::RunClass::Duct(sys));
        let mut roots: BTreeSet<_> = proj
            .elements
            .iter()
            .filter(|e| {
                matches!(
                    e.kind,
                    Kind::Equip {
                        et: EquipType::Ahu | EquipType::Fcu | EquipType::Fan,
                        ..
                    }
                )
            })
            .flat_map(|e| g.device_nodes(e.id))
            .collect();
        let mut ends: BTreeMap<u64, f64> = proj
            .elements
            .iter()
            .filter_map(|e| match e.kind {
                Kind::Terminal { sys: s, flow, .. } if s == sys && flow > 0. => Some((e.id, flow as f64)),
                _ => None,
            })
            .collect();
        let single = roots.is_empty()
            && ends.is_empty()
            && g.edges.len() == 1
            && by_id.get(&g.edges[0].id).is_some_and(|d| d.source == "Q 태그");
        if single {
            disconnected_tag = true;
            roots.insert(g.edges[0].ends[0]);
            ends.insert(g.edges[0].id, by_id[&g.edges[0].id].flow);
            basis.push("단일 Q 태그 직관 가정, AHU와 말단 경로 미확인, 계통 정압 아님".into());
        }
        if roots.is_empty() {
            roots.extend(&g.sources);
            roots.extend(&g.outlets)
        }
        let trace = g.trace(&roots, &ends);
        if trace.cyclic || trace.shared_source || ends.is_empty() || !single && trace.reached.len() != ends.len() {
            basis.push(format!("{} 말단 미연결 또는 분담 미확인", sys.name()));
            incomplete = true;
            continue;
        }
        let walk = g.walk(roots);
        let mut best: Option<EspPath> = None;
        for (id, q) in ends {
            let Some(mut i) = (if single {
                Some(g.edges[0].ends[1])
            } else {
                g.device_nodes(id).find(|&i| walk.origin[i].is_some())
            }) else {
                incomplete = true;
                continue;
            };
            let mut path = EspPath {
                system: sys.name().into(),
                terminal: id,
                ..Default::default()
            };
            while let Some((j, k)) = walk.parent[i] {
                let e = &g.edges[k];
                let flow = if single { q } else { trace.downstream[k] };
                if flow <= 0. || !by_id.get(&e.id).is_some_and(|d| d.measured() && d.flow > 0.) {
                    incomplete = true;
                    break;
                }
                let m = e.len_mm / 1000.;
                path.length_m += m;
                path.straight_pa += friction(flow, e.w as f64, e.h as f64) as f32 * m;
                if let Some((_, _, red)) = g.fitting(j) {
                    let v = velocity(flow, e.w as f64, e.h as f64) as f32;
                    // 07h: a corner drop is billed as elbow + tee (07a). A path that runs on along
                    // the other horizontal leg passes both (2); a path that goes down the drop
                    // only takes the tee branch (1), and no through-run reducer.
                    // 07i: the same at a tee or cross that is not a corner drop: a path that
                    // goes down its drop takes the branch (1), not the reducer of the through
                    // run. A path along the through run counts as before.
                    let n = match g.corner_drop_fittings(j) {
                        Some(_) if !e.vertical => 2,
                        Some(_) => 1,
                        None if e.vertical && g.adj[j].len() >= 3 => 1,
                        None => 1 + usize::from(red.is_some()),
                    };
                    path.fittings += n;
                    path.fitting_pa += n as f32 * fitting_zeta * air_density * 0.5 * v * v;
                }
                if path.ids.last() != Some(&e.id) {
                    path.ids.push(e.id)
                }
                i = j
            }
            path.ids.reverse();
            if !path.ids.is_empty()
                && best
                    .as_ref()
                    .is_none_or(|x| x.straight_pa + x.fitting_pa < path.straight_pa + path.fitting_pa)
            {
                best = Some(path)
            }
        }
        if let Some(path) = best {
            basis.push(format!(
                "{} {:.3} m, 이음쇠 {}개, {:.2} Pa",
                path.system,
                path.length_m,
                path.fittings,
                path.straight_pa + path.fitting_pa
            ));
            paths.push(path)
        } else {
            incomplete = true
        }
    }
    // Exhaust is a separate fan. Never add it to an AHU supply/return pair.
    let air_pair = paths.iter().any(|p| p.system != DuctSys::Exhaust.name());
    let selected = paths
        .iter()
        .filter(|p| !air_pair || p.system != DuctSys::Exhaust.name());
    let best_path_ids: Vec<_> = selected.clone().flat_map(|p| p.ids.iter().copied()).collect();
    let best_straight_pa: f32 = selected.clone().map(|p| p.straight_pa).sum();
    let best_dyn_pa: f32 = selected.clone().map(|p| p.fitting_pa).sum();
    let best_len_m = selected.map(|p| p.length_m).sum();
    let terminal_filter_pa = if best_path_ids.is_empty() || disconnected_tag {
        0.
    } else {
        ESP_TERMINAL_FILTER_PA
    };
    let required_esp_pa = (!incomplete && !best_path_ids.is_empty() && res.ducts.len() == acoustics.len())
        .then_some((best_straight_pa + best_dyn_pa + terminal_filter_pa) * safety_factor);
    if required_esp_pa.is_none() {
        basis.push("풍량 없음 또는 경로 미확인, ESP 미산정".into())
    }
    DuctEspReport {
        paths,
        basis,
        critical_path_ids: best_path_ids,
        total_length_m: best_len_m,
        straight_friction_pa: best_straight_pa,
        fitting_dynamic_pa: best_dyn_pa,
        terminal_filter_pa,
        safety_factor,
        required_esp_pa,
        peak_nc,
        nc_warning_count,
        unassessed: res.ducts.len() - acoustics.len(),
        acoustics,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn friction_is_that_of_the_duct_friction_chart() {
        // a round duct of 300 mm at 0.5 m³/s: about 1.8 Pa/m on the chart; the square
        // duct of the same friction (Huebscher: 1.30 (ab)^0.625/(a+b)^0.25 = 300 mm) is 274 mm
        let r = friction(1800.0, 274.0, 274.0);
        assert!((r - 1.85).abs() < 0.15, "{r}");
        // 600×400 at 5000 m³/h: about 0.72 Pa/m and 5.8 m/s
        assert!((friction(5000.0, 600.0, 400.0) - 0.72).abs() < 0.06);
        assert!((velocity(5000.0, 600.0, 400.0) - 5.79).abs() < 0.01);
        // more air, more friction; a larger duct, less
        assert!(friction(6000.0, 600.0, 400.0) > friction(5000.0, 600.0, 400.0));
        assert!(friction(5000.0, 800.0, 400.0) < friction(5000.0, 600.0, 400.0));
    }

    #[test]
    fn a_suggested_size_keeps_to_the_limits_and_the_height() {
        let lim = Limits::default();
        for q in [300.0, 1800.0, 5000.0, 18_000.0] {
            let (w, h) = suggest(q, 400.0, &lim);
            assert!(velocity(q, w as f64, h as f64) <= lim.v_max + 1e-9, "{q}: {w}x{h}");
            assert!(friction(q, w as f64, h as f64) <= lim.r_aim + 1e-9, "{q}: {w}x{h}");
            assert!(w >= h && w <= h * 4.0, "{q}: {w}x{h}");
            assert!(h <= 400.0, "{q}: {w}x{h}");
        }
        // where the height it has will not do (1200×300 is too fast for 15,000 m³/h, so is
        // 1400×350), it grows as little as it must
        let (w, h) = suggest(15_000.0, 300.0, &lim);
        assert_eq!(h, 400.0, "{w}x{h}");
        assert!(velocity(15_000.0, w as f64, h as f64) <= lim.v_max && w <= 1600.0, "{w}x{h}");
    }

    #[test]
    fn the_sample_supply_carries_the_air_of_its_diffusers() {
        let p = crate::sample::sample_project();
        let res = compute(&p, &Limits::default());
        // level 1: 40 supply diffusers of 450 m³/h from AHU-1
        let sup = res.systems.iter().find(|s| s.level == 0 && s.sys == DuctSys::Supply).unwrap();
        assert_eq!(sup.terminals, 40);
        assert!((sup.flow - 18_000.0).abs() < 1.0, "{}", sup.flow);
        assert_eq!(sup.source.as_deref(), Some("AHU-1"));
        // the first piece of the main carries all of it: far too fast for 800×400
        let main = p.elements.iter().find(|e| matches!(e.kind, Kind::Duct { a, b, .. } if a == p2(43000.0, 4000.0) && b == p2(43000.0, 9300.0)) && e.level == 0).unwrap();
        let d = res.ducts.iter().find(|d| d.id == main.id).unwrap();
        assert!((d.flow - 18_000.0).abs() < 1.0, "{}", d.flow);
        assert_eq!(d.state, State::Fast);
        let (w, h) = d.suggest.unwrap();
        assert!(velocity(d.flow, w as f64, h as f64) <= 8.0 && h <= 400.0, "{w}x{h}");
        // the main past the last branch carries what that branch takes
        let end = p.elements.iter().find(|e| e.level == 0 && matches!(e.kind, Kind::Duct { a, b, .. } if a == p2(16000.0, 9300.0) && b == p2(4000.0, 9300.0))).unwrap();
        let d = res.ducts.iter().find(|d| d.id == end.id).unwrap();
        assert!((d.flow - 7200.0).abs() < 1.0, "{}", d.flow);
        // a drop to one diffuser carries 450
        let drop = p.elements.iter().find(|e| e.level == 0 && matches!(e.kind, Kind::Duct { b, w, .. } if b == p2(2000.0, 2000.0) && w == 250.0)).unwrap();
        let d = res.ducts.iter().find(|d| d.id == drop.id).unwrap();
        assert!((d.flow - 450.0).abs() < 1.0, "{}", d.flow);
        // every diffuser and grille is on a duct
        assert!(res.loose.is_empty(), "{:?}", res.loose);
        // the exhaust starts at its fan
        let ex = res.systems.iter().find(|s| s.level == 0 && s.sys == DuctSys::Exhaust).unwrap();
        assert!(ex.source.as_deref().is_some_and(|s| s.starts_with("EF")), "{:?}", ex.source);
        assert!((ex.flow - 600.0).abs() < 1.0);
    }

    #[test]
    fn a_branch_in_the_middle_of_a_main_splits_its_air() {
        let mut p = Project::blank();
        let sup = DuctSys::Supply;
        // a main from an air handler, a branch in its middle and a diffuser at each end
        p.add(0, Kind::Equip { p: p2(-1000.0, 0.0), w: 2000.0, d: 1000.0, h: 1500.0, rot: 0.0, et: EquipType::Ahu, name: "AHU-9".into() });
        let main = p.add(0, Kind::Duct { a: p2(0.0, 0.0), b: p2(10_000.0, 0.0), w: 500.0, h: 300.0, z: 2800.0, sys: sup });
        let branch = p.add(0, Kind::Duct { a: p2(4000.0, 0.0), b: p2(4000.0, 3000.0), w: 300.0, h: 250.0, z: 2800.0, sys: sup });
        p.add(0, Kind::Terminal { p: p2(10_000.0, 0.0), size: 600.0, flow: 1000.0, z: 2700.0, sys: sup });
        p.add(0, Kind::Terminal { p: p2(4000.0, 3000.0), size: 600.0, flow: 600.0, z: 2700.0, sys: sup });
        // and one under the main, past the branch
        p.add(0, Kind::Terminal { p: p2(7000.0, 0.0), size: 600.0, flow: 400.0, z: 2700.0, sys: sup });
        let res = compute(&p, &Limits::default());
        let of = |id: u64| res.ducts.iter().find(|d| d.id == id).unwrap().flow;
        assert!((of(main) - 2000.0).abs() < 0.5, "{}", of(main));
        assert!((of(branch) - 600.0).abs() < 0.5, "{}", of(branch));
        assert_eq!(res.systems.len(), 1);
        assert_eq!(res.systems[0].terminals, 3);
        assert_eq!(res.systems[0].source.as_deref(), Some("AHU-9"));
    }

    /// 2e 2 (gates-0 case 6): a 1F air handler feeds ten 2F diffusers of 1000 CMH
    /// through a duct riser: the 1F main carries 10,500 CMH (too fast for 400 x 300), the
    /// 2F ducts are fed by the riser, and no stub is without air.
    #[test]
    fn a_duct_riser_carries_the_air_of_the_storey_it_feeds() {
        let mut p = Project::blank();
        let sup = DuctSys::Supply;
        p.add(0, Kind::Equip { p: p2(-1000.0, 0.0), w: 2000.0, d: 1000.0, h: 1500.0, rot: 0.0, et: EquipType::Ahu, name: "AHU-1".into() });
        let main = p.add(0, Kind::Duct { a: p2(0.0, 0.0), b: p2(20_000.0, 0.0), w: 400.0, h: 300.0, z: 2800.0, sys: sup });
        p.add(0, Kind::Terminal { p: p2(10_000.0, 0.0), size: 600.0, flow: 500.0, z: 2700.0, sys: sup });
        let mut stubs = vec![];
        for l in 0..2 {
            let id = p.add(l, Kind::Duct { a: p2(20_200.0, 0.0), b: p2(20_000.0, 0.0), w: 400.0, h: 300.0, z: 2800.0, sys: sup });
            p.get_mut(id).unwrap().note = "RISER 1층->2층 SA OUT=20200.0,0.0".into();
            stubs.push(id);
        }
        let up = p.add(1, Kind::Duct { a: p2(20_000.0, 0.0), b: p2(0.0, 0.0), w: 400.0, h: 300.0, z: 2800.0, sys: sup });
        for k in 0..10 {
            p.add(1, Kind::Terminal { p: p2(1000.0 + 2000.0 * k as f32, 0.0), size: 600.0, flow: 1000.0, z: 2700.0, sys: sup });
        }
        let res = compute(&p, &Limits::default());
        let of = |id: u64| res.ducts.iter().find(|d| d.id == id).unwrap();
        assert!((of(main).flow - 10_500.0).abs() < 0.5, "{}", of(main).flow);
        assert_eq!(of(main).state, State::Fast, "{:?}", of(main));
        assert!((of(stubs[0]).flow - 10_000.0).abs() < 0.5, "{}", of(stubs[0]).flow);
        assert!((of(stubs[1]).flow - 10_000.0).abs() < 0.5, "{}", of(stubs[1]).flow);
        assert!((of(up).flow - 10_000.0).abs() < 0.5, "{}", of(up).flow);
        assert!(res.ducts.iter().all(|d| d.state != State::NoAir), "{:?}", res.ducts);
        let two: Vec<&System> = res.systems.iter().filter(|s| s.level == 1).collect();
        assert_eq!(two.len(), 1);
        assert_eq!(two[0].source.clone(), Some(format!("입상 #{}", stubs[1])));
        assert!((two[0].flow - 10_000.0).abs() < 0.5);
        // without the 1F air handler nothing feeds the riser: no air is made up
        let ahu = p.elements.iter().find(|e| matches!(e.kind, Kind::Equip { .. })).unwrap().id;
        p.remove(&[ahu].into());
        let res = compute(&p, &Limits::default());
        assert!((res.ducts.iter().find(|d| d.id == main).unwrap().flow - 500.0).abs() < 0.5);
        assert!(res.systems.iter().all(|s| s.source.is_none()), "{:?}", res.systems);
    }

    #[test]
    fn a_large_model_is_worked_out_quickly() {
        let mut p = Project::blank();
        let sup = DuctSys::Supply;
        // 100,000 small pumps, as a big plant model gives, under 200 mains of 100 branches each
        for i in 0..100_000u32 {
            let at = p2((i % 400) as f32 * 120.0, (i / 400) as f32 * 120.0);
            p.add(0, Kind::Equip { p: at, w: 80.0, d: 80.0, h: 80.0, rot: 0.0, et: EquipType::Pump, name: String::new() });
        }
        for m in 0..200 {
            let y = m as f32 * 3000.0;
            p.add(0, Kind::Equip { p: p2(-1000.0, y), w: 2000.0, d: 1000.0, h: 1500.0, rot: 0.0, et: EquipType::Ahu, name: format!("AHU-{m}") });
            p.add(0, Kind::Duct { a: p2(0.0, y), b: p2(40_000.0, y), w: 800.0, h: 400.0, z: 2800.0, sys: sup });
            for k in 0..100 {
                let x = k as f32 * 400.0 + 200.0;
                p.add(0, Kind::Duct { a: p2(x, y), b: p2(x, y + 1000.0), w: 200.0, h: 150.0, z: 2800.0, sys: sup });
                p.add(0, Kind::Terminal { p: p2(x, y + 1000.0), size: 300.0, flow: 100.0, z: 2700.0, sys: sup });
            }
        }
        let t = std::time::Instant::now();
        let res = compute(&p, &Limits::default());
        let took = t.elapsed().as_secs_f32();
        assert_eq!(res.systems.len(), 200);
        // the pumps the ducts run past are not where the air comes from
        assert!(res.systems.iter().all(|s| s.terminals == 100 && (s.flow - 10_000.0).abs() < 0.5 && s.source.as_deref().is_some_and(|n| n.starts_with("AHU-"))));
        assert_eq!(res.ducts.len(), 200 * 101);
        assert!(took < 5.0, "{took} s");
    }

    #[test]
    fn duct_esp_and_nc_detects_normal_and_overspeed() {
        let mut p = Project::blank();
        let sup = DuctSys::Supply;
        p.add(0, Kind::Equip { p: p2(-1000.0, 0.0), w: 2000.0, d: 1000.0, h: 1500.0, rot: 0.0, et: EquipType::Ahu, name: "AHU-1".into() });
        // Overspeed duct: 500x300 (0.15 m2) carrying 6000 m3/h (1.667 m3/s) -> ~11.1 m/s (> 9.5)
        let fast_duct = p.add(0, Kind::Duct { a: p2(0.0, 0.0), b: p2(10_000.0, 0.0), w: 500.0, h: 300.0, z: 2800.0, sys: sup });
        // Normal branch duct: 400x300 (0.12 m2) carrying 1800 m3/h (0.5 m3/s) -> ~4.17 m/s
        let ok_duct = p.add(0, Kind::Duct { a: p2(10_000.0, 0.0), b: p2(15_000.0, 0.0), w: 400.0, h: 300.0, z: 2800.0, sys: sup });
        p.add(0, Kind::Terminal { p: p2(10_000.0, 0.0), size: 600.0, flow: 4200.0, z: 2700.0, sys: sup });
        p.add(0, Kind::Terminal { p: p2(15_000.0, 0.0), size: 600.0, flow: 1800.0, z: 2700.0, sys: sup });

        let rep = analyze_duct_esp_and_nc(&p);
        assert!(rep.required_esp_pa.is_some_and(|v|v>0.), "expected positive ESP");
        assert!(!rep.critical_path_ids.is_empty());

        let fast_row = rep.acoustics.iter().find(|r| r.element_id == fast_duct).unwrap();
        assert!(fast_row.over_nc_limit, "expected overspeed duct NC warning, got {}", fast_row.estimated_nc);

        let ok_row = rep.acoustics.iter().find(|r| r.element_id == ok_duct).unwrap();
        assert!(!ok_row.over_nc_limit, "expected normal duct NC ok, got {}", ok_row.estimated_nc);
    }
}

pub mod design;
pub use design::design_flow;

pub fn lim_basis(l:&Limits)->String {
    format!("기준 풍속 {} m/s, 최소 {} m/s, 마찰 {} Pa/m",l.v_max,l.v_min,l.r_max)
}
