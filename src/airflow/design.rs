//! One selection policy for TAB, hydronics, design pressure and sizing.
//! All water values are LPM, air values CMH. Absence never means zero demand.
use crate::{
    mepeng::{note_val_unit, pipe_q_lpm, water_lpm},
    mepnet::{pipe_graph, RunClass},
    model::{DuctSys, EquipType, Kind, PipeSys, Project},
};
use std::collections::{BTreeMap, BTreeSet};
#[derive(Clone, Debug)]
pub struct Flow {
    pub value: f32,
    pub source: &'static str,
    pub conflict: Option<String>,
}
pub type Flows = BTreeMap<u64, Flow>;
fn select(f: &mut Flows, id: u64, choices: &[(&'static str, Option<f32>)]) {
    let mut v = choices
        .iter()
        .filter_map(|(s, q)| q.filter(|x| x.is_finite() && *x > 0.).map(|q| (*s, q)));
    let Some((source, value)) = v.next() else {
        return;
    };
    let conflict = v
        .find(|&(_, x)| (value - x).abs() > x * 0.01)
        .map(|(s, x)| format!("#{id} {source} {value:.2} / {s} {x:.2} (1% 초과)"));
    f.insert(
        id,
        Flow {
            source,
            value,
            conflict,
        },
    );
}
// Compute the design value once. Keep the original network status for
// topology and capacity checks even when a tag permits local sizing.
pub(super) fn apply_air(proj: &Project, res: &mut super::Result, lim: &super::Limits) {
    let tags: BTreeMap<_, _> = proj
        .elements
        .iter()
        .filter_map(|e| {
            if !matches!(e.kind, Kind::Duct { .. }) {
                return None;
            }
            match note_val_unit(&e.note, "Q") {
                Some((q, "CMH" | "")) if q.is_finite() && q > 0. => Some((e.id, q)),
                _ => None,
            }
        })
        .collect();
    for d in &mut res.ducts {
        d.trace_state = d.state;
        let tag = tags.get(&d.id);
        if d.measured() && d.flow > 0. {
            d.source = "모델 추적";
            if let Some(&q) = tag {
                if (d.flow as f32 - q).abs() > q * 0.01 {
                    d.conflict = Some(format!(
                        "#{} 모델 추적 {:.2} / Q 태그 {q:.2} (1% 초과)",
                        d.id, d.flow
                    ));
                }
            }
        } else if let Some(&q) = tag {
            d.set_flow(q as f64, lim);
            d.source = "Q 태그";
        }
    }
}
pub fn air(proj: &Project) -> (Flows, super::Result) {
    let res = super::compute(proj, &Default::default());
    let flows = res
        .ducts
        .iter()
        .filter(|d| !d.source.is_empty())
        .map(|d| {
            (
                d.id,
                Flow {
                    value: d.flow as f32,
                    source: d.source,
                    conflict: d.conflict.clone(),
                },
            )
        })
        .collect();
    (flows, res)
}
// Until individually connected fixtures exist, allocate explicit counts only
// where a storey has a single cold-water run. No area or length surrogate.
fn fixtures(proj: &Project) -> BTreeMap<u64, f32> {
    use crate::nfpc::{fixture_fu_dfu, SanitaryFixtureKind::*};
    let mut pipes = BTreeMap::<usize, Vec<u64>>::new();
    let mut fu = BTreeMap::<usize, (f32, bool)>::new();
    for e in &proj.elements {
        match e.kind {
            Kind::Pipe {
                sys: PipeSys::ColdWater,
                ..
            } => pipes.entry(e.level).or_default().push(e.id),
            Kind::Room { .. } if e.note.contains('=') => {
                let tag = |key| {
                    crate::engineering::tag(&e.kind, &e.note, key)
                        .and_then(|s| s.parse::<f32>().ok())
                        .unwrap_or(0.)
                };
                let valve = tag("FV") == 1.;
                let v = fu.entry(e.level).or_default();
                v.1 |= (valve && tag("WC") > 0.) || tag("UR") > 0.;
                for (key, k) in [
                    (
                        "WC",
                        if valve {
                            WaterClosetFlushValve
                        } else {
                            WaterClosetTank
                        },
                    ),
                    ("UR", UrinalFlushValve),
                    ("LAV", Lavatory),
                    ("SK", KitchenSink),
                    ("SH", Shower),
                ] {
                    v.0 += tag(key) * fixture_fu_dfu(k).0;
                }
            }
            _ => {}
        }
    }
    pipes
        .into_iter()
        .filter_map(|(l, p)| {
            let (f, v) = *fu.get(&l)?;
            if p.len()!=1 {return None}
            Some((p[0],crate::mepeng::default_sanitary_flow_from_fu(f,v)?))
        })
        .collect()
}
pub fn water(proj: &Project) -> Flows {
    let mut flows = Flows::new();
    let risers = crate::mepeng::riser_flows(proj);
    let loads: BTreeMap<_, _> = proj
        .elements
        .iter()
        .filter(|e| {
            matches!(
                e.kind,
                Kind::Equip {
                    et: EquipType::Ahu,
                    ..
                }
            )
        })
        .filter_map(|e| Some((e.id, water_lpm(&e.note, "CHW")?.0 as f64)))
        .collect();
    let mut equipment = BTreeMap::<u64, f32>::new();
    if !loads.is_empty() {
        for sys in [PipeSys::HwSupply, PipeSys::HwReturn] {
            let g = pipe_graph(proj, RunClass::Pipe(sys));
            let mut roots: BTreeSet<_> = proj
                .elements
                .iter()
                .filter(|e| {
                    matches!(
                        e.kind,
                        Kind::Equip {
                            et: EquipType::Pump | EquipType::Chiller,
                            ..
                        }
                    )
                })
                .flat_map(|e| g.device_nodes(e.id))
                .collect();
            roots.extend(&g.sources);
            if roots.is_empty() {
                roots.extend(&g.outlets);
            }
            // A drawn branch may have only an open inlet and a tagged AHU.
            let mut seen = BTreeSet::new();
            for i in roots
                .iter()
                .copied()
                .chain(g.open_ends())
                .collect::<Vec<_>>()
            {
                if !seen.insert(i) {
                    continue;
                }
                roots.insert(i);
                let mut stack = vec![i];
                while let Some(v) = stack.pop() {
                    for &(u, _) in &g.adj[v] {
                        if seen.insert(u) {
                            stack.push(u)
                        }
                    }
                }
            }
            let trace = g.trace(&roots, &loads);
            if !trace.cyclic {
                for (e, v) in g.edges.iter().zip(trace.downstream) {
                    if !e.vertical && v > 0. && !trace.unallocated.contains(&e.id) {
                        let q = equipment.entry(e.id).or_default();
                        *q = q.max(v as f32);
                    }
                }
            }
        }
    }
    let fixtures = fixtures(proj);
    for e in &proj.elements {
        if matches!(e.kind, Kind::Pipe { .. }) {
            let carried = risers.get(&e.id).copied().filter(|q| *q > 0.);
            let tag = pipe_q_lpm(&e.note).map(|v| v.0);
            select(
                &mut flows,
                e.id,
                &[
                    ("Q 태그", tag),
                    ("입상 추적", carried),
                    // A shaft carries several floors. Its lateral equipment load
                    // is a different quantity, not a second reading of that flow.
                    (
                        "연결 장비",
                        equipment.get(&e.id).copied().filter(|_| carried.is_none()),
                    ),
                    ("위생기구 가정", fixtures.get(&e.id).copied()),
                ],
            );
        }
    }
    flows
}
pub struct DesignFlows {
    pub values: Flows,
    pub holds: BTreeMap<u64, &'static str>,
}

impl std::ops::Deref for DesignFlows {
    type Target = Flows;
    fn deref(&self) -> &Flows {
        &self.values
    }
}

pub fn design_flow(proj: &Project) -> DesignFlows {
    let (mut flows, _) = air(proj);
    flows.extend(water(proj));
    // A vertical takeoff at an AHU can feed more than one horizontal run.
    // Count connected diffusers once. Keep a shared supply unallocated.
    let ahus: BTreeSet<_> = proj
        .elements
        .iter()
        .filter(|e| {
            matches!(
                e.kind,
                Kind::Equip {
                    et: EquipType::Ahu,
                    ..
                }
            )
        })
        .map(|e| e.id)
        .collect();
    if !ahus.is_empty() {
        for n in crate::mepnet::level_nets(proj) {
            if !n.fixtures.iter().any(|f| ahus.contains(&f.id)) {
                continue;
            }
            let (q, shared) = crate::mepnet::duct_loads(&n, DuctSys::Supply);
            for (id, cmh) in q {
                if ahus.contains(&id) && !shared.ambiguous.contains(&id) {
                    select(&mut flows, id, &[("연결 덕트 추적", Some(cmh as f32))]);
                }
            }
        }
    }

    let pumps: BTreeSet<_> = proj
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
        .map(|e| e.id)
        .collect();
    let mut holds = BTreeMap::new();
    for (id, duty) in pump_duties(proj, &pumps, &ahus, &flows) {
        match duty {
            Ok((q, basis)) => select(&mut flows, id, &[(basis, Some(q))]),
            Err(reason) => {
                holds.insert(id, reason);
            }
        }
    }
    DesignFlows {
        values: flows,
        holds,
    }
}
type Duty = Result<(f32, &'static str), &'static str>;
const UNKNOWN: &str = "연결 배관 유량 또는 방향 미확인";
const HEADER: &str = "공용 헤더 지관 분담 미확인 또는 부하 합계 불일치";
const MISMATCH: &str = "연결 유량 불일치 (1% 초과)";
const SERIAL: &str = "직렬 연결 유량 또는 부하 방향 미확인";
fn agrees(q: f32, design: f32) -> bool {
    (q - design).abs() <= design * 0.01
}

// A component stops at equipment ports. Inserting an ordinary two-way
// coupling changes neither its ports nor its branch points.
#[derive(Default)]
struct WaterSide {
    ports: BTreeMap<u64, BTreeSet<u64>>,
    runs: BTreeSet<u64>,
    loads: BTreeSet<u64>,
    other_device: bool,
    branched: bool,
    ends: usize,
    boundary: bool,
}

impl WaterSide {
    fn bridge(&self) -> bool {
        self.ports.len() == 2
            && self.loads.is_empty()
            && !self.other_device
            && !self.branched
            && !self.boundary
            && self.ends == 2
            && self.ports.values().all(|runs| runs.len() == 1)
    }
    fn port_flow(&self, id: u64, flows: &Flows) -> Result<f32, &'static str> {
        let runs = &self.ports[&id];
        if runs.len() != 1 {
            return Err(UNKNOWN);
        }
        let f = flows.get(runs.first().unwrap()).ok_or(UNKNOWN)?;
        if f.conflict.is_some() {
            return Err(MISMATCH);
        }
        Ok(f.value)
    }

    // On a common discharge, only local branch tags can assign individual
    // duties. Reconcile them against the distinct loads, never divide the
    // header by the pump count or give each pump the whole header flow.
    fn header(&self, flows: &Flows, loads: &BTreeMap<u64, f32>) -> Result<(), &'static str> {
        let mut supply = 0.;
        let mut seen = BTreeSet::new();
        for (&id, runs) in &self.ports {
            let q = self.port_flow(id, flows).map_err(|_| HEADER)?;
            let run = *runs.first().ok_or(HEADER)?;
            if !seen.insert(run) || flows[&run].source != "Q 태그" {
                return Err(HEADER);
            }
            supply += q;
        }
        let demand = self
            .loads
            .iter()
            .try_fold(0., |s, k| loads.get(k).map(|v| s + v))
            .ok_or(HEADER)?;
        if demand > 0. && agrees(supply, demand) {
            Ok(())
        } else {
            Err(HEADER)
        }
    }
}

fn group_duty(
    group: &BTreeSet<u64>,
    sides: &[WaterSide],
    ports: &BTreeMap<u64, Vec<usize>>,
    flows: &Flows,
    loads: &BTreeMap<u64, f32>,
) -> Duty {
    let mut inlet = 0.;
    let mut duty = 0.;
    let mut parallel = false;
    let mut linked = Vec::new();
    let mut external = 0;
    let serial = group.len() > 1;
    for &id in group {
        let mut bridges = 0;
        let mut loaded = false;
        let mut fed = false;
        for &k in &ports[&id] {
            let side = &sides[k];
            if side.bridge() {
                bridges += 1;
                if side.ports.first_key_value().unwrap().0 == &id {
                    linked.push(k);
                }
                continue;
            }
            external += 1;
            if side.ports.len() > 1 {
                side.header(flows, loads)?;
                parallel = true;
            }
            let q = side.port_flow(id, flows)?;
            if side.loads.is_empty() {
                inlet += q;
                fed = true;
            } else {
                duty += q;
                loaded = true;
            }
            if serial && !side.branched {
                for run in &side.runs {
                    if let Some(v) = flows.get(run) {
                        if !agrees(v.value, q) {
                            return Err(MISMATCH);
                        }
                    }
                }
            }
        }
        // No orientation can be inferred for a cycle, a bypass, or
        // additional loads connected between the stages.
        if serial && (bridges > 2 || (bridges == 2 && (loaded || fed)) || (loaded && fed)) {
            return Err(SERIAL);
        }
    }
    if inlet > 0. && duty > 0. && !agrees(inlet, duty) {
        return Err(MISMATCH);
    }
    if serial {
        if linked.len() + 1 != group.len() || inlet <= 0. || duty <= 0. {
            return Err(SERIAL);
        }
        for k in linked {
            for run in &sides[k].runs {
                let f = flows.get(run).ok_or(SERIAL)?;
                if f.source != "Q 태그" {
                    return Err(SERIAL);
                }
                if f.conflict.is_some() || !agrees(f.value, duty) {
                    return Err(MISMATCH);
                }
            }
        }
        Ok((duty, "직렬 펌프 동일 유량 (연결 배관 Q와 부하측 대조)"))
    } else if parallel {
        Ok((duty, "병렬 지관 Q (공용 헤더 부하 합계 대조)"))
    } else if duty > 0. {
        Ok((duty, "연결 배관 (동일 유로 한쪽만 합산)"))
    } else if external == 1 && inlet > 0. {
        Ok((inlet, "한쪽 연결 배관 설계 유량 (반대쪽 미확인)"))
    } else {
        Err(UNKNOWN)
    }
}

fn pump_duties(
    proj: &Project,
    pumps: &BTreeSet<u64>,
    ahus: &BTreeSet<u64>,
    flows: &Flows,
) -> BTreeMap<u64, Duty> {
    let mut result = BTreeMap::new();
    if pumps.is_empty() {
        return result;
    }
    let loads = proj
        .elements
        .iter()
        .filter(|e| ahus.contains(&e.id))
        .filter_map(|e| Some((e.id, water_lpm(&e.note, "CHW")?.0)))
        .collect();
    for sys in [
        PipeSys::HwSupply,
        PipeSys::HwReturn,
        PipeSys::ColdWater,
        PipeSys::HotWater,
    ] {
        let g = pipe_graph(proj, RunClass::Pipe(sys));
        if !g.devices.keys().any(|k| pumps.contains(k)) {
            continue;
        }
        let mut part = vec![usize::MAX; g.nodes.len()];
        let mut sides = Vec::new();
        for i in 0..part.len() {
            if part[i] != usize::MAX {
                continue;
            }
            let k = sides.len();
            let mut side = WaterSide::default();
            let mut stack = vec![i];
            part[i] = k;
            while let Some(u) = stack.pop() {
                side.branched |= g.adj[u].len() > 2;
                side.ends += usize::from(g.adj[u].len() == 1);
                side.boundary |= g.outlets.contains(&u) || g.sources.contains(&u);
                for &(v, edge) in &g.adj[u] {
                    if !g.edges[edge].vertical {
                        side.runs.insert(g.edges[edge].id);
                    }
                    if part[v] == usize::MAX {
                        part[v] = k;
                        stack.push(v);
                    }
                }
            }
            sides.push(side);
        }
        for (&id, nodes) in &g.devices {
            for &v in nodes {
                let side = &mut sides[part[v]];
                if ahus.contains(&id) {
                    side.loads.insert(id);
                } else if !pumps.contains(&id) {
                    side.other_device = true;
                } else if g.adj[v].len() != 1 {
                    side.branched = true;
                }
            }
        }
        let run_side: BTreeMap<_, _> = g
            .edges
            .iter()
            .filter(|e| !e.vertical)
            .map(|e| (e.id, part[e.ends[0]]))
            .collect();
        for c in &g.pairs {
            let [run, id] = c.ids;
            if pumps.contains(&id) {
                if let Some(&k) = run_side.get(&run) {
                    sides[k].ports.entry(id).or_default().insert(run);
                }
            }
        }
        let mut ports = BTreeMap::<u64, Vec<usize>>::new();
        for (k, side) in sides.iter().enumerate() {
            for &id in side.ports.keys() {
                ports.entry(id).or_default().push(k);
            }
        }
        let mut seen = BTreeSet::new();
        for &id in ports.keys() {
            if seen.contains(&id) {
                continue;
            }
            let mut group = BTreeSet::new();
            let mut stack = vec![id];
            while let Some(p) = stack.pop() {
                if !seen.insert(p) {
                    continue;
                }
                group.insert(p);
                for &k in &ports[&p] {
                    if sides[k].bridge() {
                        stack.extend(sides[k].ports.keys().copied());
                    }
                }
            }
            let duty = group_duty(&group, &sides, &ports, flows, &loads);
            for pump in group {
                result
                    .entry(pump)
                    .and_modify(|old: &mut Duty| {
                        if !matches!((*old,duty),(Ok((a,_)),Ok((b,_))) if agrees(a,b)) {
                            *old = Err("여러 계통의 펌프 유량 또는 방향 미확인");
                        }
                    })
                    .or_insert(duty);
            }
        }
    }
    result
}
