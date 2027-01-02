//! Resolve one-to-one riser connections after storey and system filtering.
use super::{P2, END_MEET_MM};
use std::cmp::Reverse;
use std::collections::{BTreeMap, BinaryHeap};

// Evaluate |a-b|² - r² even when the leading bits cancel. Products of
// the original binary32 coordinates are exact in binary64. Keep the
// discarded part of each sum (FastTwoSum) until cancellation is over.
fn square_residual(a: P2, b: P2, r: f64) -> f64 {
    let (x, y) = (f64::from(a.x), f64::from(a.y));
    let (u, v) = (f64::from(b.x), f64::from(b.y));
    let rr = r * r;
    let mut parts = [0.0_f64; 8];
    let mut len = 0;
    for mut term in [x*x, -2.0*x*u, u*u, y*y, -2.0*y*v, v*v, -rr, r.mul_add(-r, rr)] {
        let mut next = 0;
        for i in 0..len {
            let mut part = parts[i];
            if term.abs() < part.abs() {
                std::mem::swap(&mut term, &mut part);
            }
            let sum = term + part;
            let low = part - (sum - term);
            if low != 0.0 {
                parts[next] = low;
                next += 1;
            }
            term = sum;
        }
        parts[next] = term;
        len = next + 1;
    }
    parts[..len].iter().sum()
}

// The physical limit is inclusive, without an allowance for matching costs.
pub(super) fn within(a: P2, b: P2) -> bool {
    let r = f64::from(END_MEET_MM);
    (f64::from(a.x) - f64::from(b.x)).abs() <= r
        && (f64::from(a.y) - f64::from(b.y)).abs() <= r
        && square_residual(a, b, r) <= 0.0
}

#[derive(Clone, Copy)]
pub(super) struct Distance {
    high: f64,
    low: f64,
}

impl Distance {
    pub(super) fn between(a: P2, b: P2) -> Self {
        let x = f64::from(a.x) - f64::from(b.x);
        let y = f64::from(a.y) - f64::from(b.y);
        let high = (x*x + y*y).sqrt();
        // One Newton correction kept separately, including for nearly
        // collinear alternatives whose totals coincide in binary64.
        let low = if high == 0.0 { 0.0 } else { square_residual(a, b, high) / (2.0 * high) };
        Self { high, low }
    }

    fn units(self, scale: f64) -> i128 {
        let scaled = self.high * scale;
        scaled.trunc() as i128 + (scaled.fract() + self.low * scale).round() as i128
    }
}

// Network, run and direction. A shared landing has two independent sides.
type Side = (usize, usize, bool);

/// A match is usable only if every optimum contains it. First connect as
/// many ends as possible, then minimise total plan displacement. Solve
/// each group of nearby candidates independently. Isolated pairs are free.
pub(super) fn forced(pairs: &[(Side, Side, Distance)]) -> Vec<bool> {
    let mut at: BTreeMap<Side, Vec<usize>> = BTreeMap::new();
    for (i, &(lo, hi, _)) in pairs.iter().enumerate() {
        at.entry(lo).or_default().push(i);
        at.entry(hi).or_default().push(i);
    }
    let mut keep = vec![false; pairs.len()];
    let mut visited = vec![false; pairs.len()];
    for (i, &(lo, hi, _)) in pairs.iter().enumerate() {
        if visited[i] { continue; }
        if at[&lo].len() == 1 && at[&hi].len() == 1 {
            keep[i] = true;
            continue;
        }
        let mut group = vec![i];
        visited[i] = true;
        let mut k = 0;
        while k < group.len() {
            let (a, b, _) = pairs[group[k]];
            for end in [a, b] {
                for j in at.remove(&end).unwrap_or_default() {
                    if !visited[j] {
                        visited[j] = true;
                        group.push(j);
                    }
                }
            }
            k += 1;
        }
        solve(pairs, &group, &mut keep);
    }
    keep
}

// Unit capacity: an occupied arc has just the reverse direction available.
struct Arc {
    from: usize,
    to: usize,
    cost: i128,
}

impl Arc {
    fn reverse(&mut self) {
        std::mem::swap(&mut self.from, &mut self.to);
        self.cost = -self.cost;
    }
}

// Negative back-edges can replace an earlier choice. With no start, a
// virtual root reaches every vertex at zero cost, giving feasible prices.
fn shortest(arcs: &[Arc], n: usize, start: Option<usize>) -> (Vec<i128>, Vec<Option<usize>>) {
    let mut dist = vec![0_i128; n];
    if let Some(s) = start {
        dist.fill(i128::MAX);
        dist[s] = 0;
    }
    let mut parent = vec![None; n];
    for _ in 1..n {
        let mut changed = false;
        for (i, e) in arcs.iter().enumerate() {
            if dist[e.from] == i128::MAX { continue; }
            let candidate = dist[e.from] + e.cost;
            if candidate < dist[e.to] {
                dist[e.to] = candidate;
                parent[e.to] = Some(i);
                changed = true;
            }
        }
        if !changed { break; }
    }
    (dist, parent)
}

// Test the total slack of the replacement cycle, not the slack of
// each arc separately. Reduced costs are non-negative by construction.
fn reaches(adj: &[Vec<(usize, i128)>], from: usize, to: usize, budget: i128) -> bool {
    let mut dist = vec![i128::MAX; adj.len()];
    dist[from] = 0;
    let mut queue = BinaryHeap::from([Reverse((0_i128, from))]);
    while let Some(Reverse((cost, u))) = queue.pop() {
        if cost > dist[u] { continue; }
        if u == to { return true; }
        for &(v, slack) in &adj[u] {
            let next = cost + slack;
            if next <= budget && next < dist[v] {
                dist[v] = next;
                queue.push(Reverse((next, v)));
            }
        }
    }
    false
}

fn solve(pairs: &[(Side, Side, Distance)], group: &[usize], keep: &mut [bool]) {
    // Use a common power of two for this component only. Keep 86
    // significant bits, with headroom for adding a whole augmenting path
    // and guard bits below the precision of the corrected square root.
    let longest = group.iter().map(|&i| pairs[i].2.high).fold(0.0_f64, f64::max);
    let bits = (2 * f64::MANTISSA_DIGITS as i32 - 20).min(122 - group.len().ilog2() as i32);
    let scale = if longest == 0.0 { 1.0 } else {
        // All nonzero f32 displacements are normal in binary64.
        let exponent = (longest.to_bits() >> 52) as i32 - 1023;
        2.0_f64.powi(bits - 1 - exponent)
    };
    let (source, sink) = (0, 1);
    let mut index = BTreeMap::new();
    let mut arcs = Vec::new();
    for &i in group {
        let (a, b, d) = pairs[i];
        let next = index.len() + 2;
        let from = *index.entry(a).or_insert(next);
        let next = index.len() + 2;
        let to = *index.entry(b).or_insert(next);
        arcs.push(Arc { from, to, cost: d.units(scale) });
    }
    for (&(_, _, up), &u) in &index {
        let (from, to) = if up { (source, u) } else { (u, sink) };
        arcs.push(Arc { from, to, cost: 0 });
    }
    let n = index.len() + 2;
    let mut matched = 0_i128;
    loop {
        let (_, parent) = shortest(&arcs, n, Some(source));
        if parent[sink].is_none() { break; }
        matched += 1;
        let mut v = sink;
        while v != source {
            let e = &mut arcs[parent[v].unwrap()];
            v = e.from;
            e.reverse();
        }
    }
    // An alternative optimum differs by residual cycles, also through
    // the source/sink when the set of unused ends changes. Path sums are
    // exact integers. Each of the two matchings has at most one unit of
    // conversion error per pair (half a unit plus the root error).
    let budget = 2 * matched;
    let (price, _) = shortest(&arcs, n, None);
    let slack = |e: &Arc| price[e.from] + e.cost - price[e.to];
    let mut adj = vec![vec![]; n];
    for e in &arcs {
        let cost = slack(e);
        debug_assert!(cost >= 0);
        if cost <= budget { adj[e.from].push((e.to, cost)); }
    }
    for (&i, e) in group.iter().zip(&arcs) {
        let used = e.to == index[&pairs[i].0];
        let remaining = budget - slack(e);
        keep[i] = used && (remaining < 0 || !reaches(&adj, e.to, e.from, remaining));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Independently enumerate every partial matching. Each of nine pairs
    // is absent, exactly coincident, or at the 50 mm boundary.
    #[test]
    fn all_three_by_three_candidate_graphs() {
        for mut code in 0..3usize.pow(9) {
            let mut pairs = Vec::new();
            for row in 0..3 {
                for col in 0..3 {
                    let digit = code % 3;
                    code /= 3;
                    if digit > 0 {
                        pairs.push(((0,row,true),(1,col,false),50.0 * (digit - 1) as f32));
                    }
                }
            }
            let mut best = (0,0);
            let mut common = 0;
            for mask in 0..1usize << pairs.len() {
                let mut occupied = 0;
                let mut score = (0,0);
                let mut valid = true;
                for (i, &((_, row, _), (_, col, _), cost)) in pairs.iter().enumerate() {
                    if mask & (1 << i) == 0 { continue; }
                    let ends = (1 << row) | (1 << (3 + col));
                    if occupied & ends != 0 { valid = false; break; }
                    occupied |= ends;
                    score.0 += 1;
                    score.1 -= cost as i32;
                }
                if valid && score > best {
                    best = score;
                    common = mask;
                } else if valid && score == best {
                    common &= mask;
                }
            }
            let distances: Vec<_> = pairs.iter().map(|&(a,b,d)| (a,b,Distance { high: f64::from(d), low: 0.0 })).collect();
            let got = forced(&distances).iter().enumerate().fold(0, |s,(i,&b)| s | (usize::from(b) << i));
            assert_eq!(got, common, "{pairs:?}");
        }
    }

    // Positions on one line admit an exact integer oracle: every cost
    // has the same radical factor, so only integer offsets matter.
    #[test]
    fn exhaustive_three_by_three_on_rotated_lines() {
        let at = [0_i32, 3, 16, 19, 35, 36];
        for (dx,dy) in [(1,1),(-1,2)] {
            let point = |i: i32| P2 { x: (500 + i*dx) as f32, y: (500 + i*dy) as f32 };
            for mut code in 0..at.len().pow(6) {
                let pos: [i32;6] = std::array::from_fn(|_| {
                    let index = code % at.len();
                    code /= at.len();
                    at[index]
                });
                let mut candidates = Vec::new();
                let mut offsets = Vec::new();
                for row in 0..3 {
                    for col in 0..3 {
                        let (a,b) = (pos[row],pos[3+col]);
                        let delta = (a-b).abs();
                        let inside = delta*delta*(dx*dx+dy*dy) <= 50*50;
                        assert_eq!(within(point(a),point(b)),inside);
                        if inside {
                            candidates.push(((0,row,true),(1,col,false),Distance::between(point(a),point(b))));
                            offsets.push(delta);
                        }
                    }
                }
                // Each lower end can remain unused or select one of three upper ends.
                let mut best = (0,0);
                let mut common = 0_usize;
                for assignment in 0..64_usize {
                    let mut occupied = 0;
                    let mut mask = 0;
                    let mut score = (0,0);
                    let mut valid = true;
                    for row in 0..3 {
                        let col = (assignment >> (2*row)) & 3;
                        if col == 3 { continue; }
                        let Some(i) = candidates.iter().position(|&(a,b,_)| a.1==row && b.1==col)
                            else { valid = false; break };
                        if occupied & (1 << col) != 0 { valid = false; break; }
                        occupied |= 1 << col;
                        score.0 += 1;
                        score.1 -= offsets[i];
                        mask |= 1 << i;
                    }
                    if !valid { continue; }
                    if score > best { best = score; common = mask; }
                    else if score == best { common &= mask; }
                }
                let result = forced(&candidates).iter().enumerate()
                    .fold(0_usize, |m,(i,&yes)| m | (usize::from(yes) << i));
                assert_eq!(result, common, "{pos:?} ({dx},{dy})");
            }
        }
    }
}
