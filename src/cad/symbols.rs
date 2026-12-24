//! What a symbol looks like: a small picture for lists, and whether two blocks that have no
//! name of their own (AutoCAD numbers every variant of a dynamic block "*U123") are the same thing.

use super::{CadDrawing, Shape};

type V = [f64; 2];

/// Bounds of some lines, without the one at `skip`.
fn bounds(d: &CadDrawing, prims: &[u32], skip: usize) -> (V, V) {
    let (mut lo, mut hi) = ([f64::MAX; 2], [f64::MIN; 2]);
    for q in prims.iter().enumerate().filter(|(i, _)| *i != skip).flat_map(|(_, k)| d.prims[*k as usize].pts.iter()) {
        for i in 0..2 {
            lo[i] = lo[i].min(q[i]);
            hi[i] = hi[i].max(q[i]);
        }
    }
    (lo, hi)
}

fn side(b: (V, V)) -> f64 {
    (b.1[0] - b.0[0]).max(b.1[1] - b.0[1])
}

/// The symbol itself, without long leaders: straight lines that alone make it much larger.
pub fn body(d: &CadDrawing, prims: &[u32]) -> Vec<u32> {
    let mut v = prims.to_vec();
    for _ in 0..3 {
        if v.len() < 3 {
            break;
        }
        let whole = side(bounds(d, &v, usize::MAX));
        let mut long: Vec<usize> = (0..v.len())
            .filter(|i| {
                let p = &d.prims[v[*i] as usize];
                matches!(p.shape, Shape::Line | Shape::Poly | Shape::Aux) && !p.closed && p.len > whole * 0.4
            })
            .collect();
        long.sort_by(|a, b| d.prims[v[*b] as usize].len.total_cmp(&d.prims[v[*a] as usize].len));
        long.truncate(8);
        match long.into_iter().find(|i| side(bounds(d, &v, *i)) < whole * 0.5) {
            Some(i) => {
                v.remove(i);
            }
            None => break,
        }
    }
    v
}

/// Strokes by kind, length and distance from the middle, in small steps of the whole length:
/// the same however the symbol is placed, turned or flipped.
#[derive(Clone, Debug)]
pub struct Look {
    total: f64,
    strokes: Vec<(u8, i64, i64)>,
    words: Vec<String>,
}

impl Look {
    /// `prims`: the symbol without leaders ([`body`]). `words`: what is written in the block.
    pub fn new(d: &CadDrawing, prims: &[u32], mut words: Vec<String>) -> Look {
        let mid = |k: u32| {
            let p = &d.prims[k as usize];
            p.center.filter(|_| p.shape == Shape::Circle).unwrap_or_else(|| {
                let n = p.pts.len().max(1) as f64;
                let s = p.pts.iter().fold([0.0; 2], |a, q| [a[0] + q[0], a[1] + q[1]]);
                [s[0] / n, s[1] / n]
            })
        };
        let total: f64 = prims.iter().map(|k| d.prims[*k as usize].len).sum::<f64>().max(1e-12);
        let c = prims.iter().fold([0.0; 2], |a, k| {
            let (m, l) = (mid(*k), d.prims[*k as usize].len / total);
            [a[0] + m[0] * l, a[1] + m[1] * l]
        });
        let step = total / 2000.0;
        let mut strokes: Vec<(u8, i64, i64)> = prims
            .iter()
            .map(|k| {
                let p = &d.prims[*k as usize];
                let m = mid(*k);
                (p.shape as u8, (p.len / step).round() as i64, ((m[0] - c[0]).hypot(m[1] - c[1]) / step).round() as i64)
            })
            .collect();
        strokes.sort();
        words.sort();
        Look { total, strokes, words }
    }

    pub fn strokes(&self) -> usize {
        self.strokes.len()
    }

    pub fn same(&self, o: &Look) -> bool {
        self.strokes.len() == o.strokes.len()
            && (self.total - o.total).abs() <= self.total * 0.005
            && self.words == o.words
            && self.strokes.iter().zip(&o.strokes).all(|(a, b)| a.0 == b.0 && (a.1 - b.1).abs() <= 2 && (a.2 - b.2).abs() <= 4)
    }
}

/// A small picture: lines in 0..1 of its longer side, y down, the longest first.
#[derive(Clone, Debug, Default)]
pub struct Pic {
    pub lines: Vec<[[f32; 2]; 2]>,
    /// size, the longer side being 1
    pub size: [f32; 2],
}

/// Parts of a long thin symbol that lie far apart (a filter, and the list its leader goes to),
/// from the left or the top. Lines that only connect them are left out.
fn apart(d: &CadDrawing, prims: &[u32]) -> Vec<Vec<u32>> {
    let (lo, hi) = bounds(d, prims, usize::MAX);
    let z = [hi[0] - lo[0], hi[1] - lo[1]];
    let k = if z[0] > z[1] { 0 } else { 1 };
    if z[1 - k] > z[k] * 0.2 {
        return vec![prims.to_vec()];
    }
    let mut v: Vec<(f64, f64, u32)> = prims
        .iter()
        .map(|i| {
            let q = &d.prims[*i as usize].pts;
            (q.iter().map(|q| q[k]).fold(f64::MAX, f64::min), q.iter().map(|q| q[k]).fold(f64::MIN, f64::max), *i)
        })
        .filter(|q| q.1 - q.0 < z[k] * 0.35)
        .collect();
    v.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut out: Vec<(f64, Vec<u32>)> = vec![];
    for (a, b, i) in v {
        match out.last_mut() {
            Some(o) if a <= o.0 + z[k] * 0.06 => {
                o.0 = o.0.max(b);
                o.1.push(i);
            }
            _ => out.push((b, vec![i])),
        }
    }
    let mut parts: Vec<Vec<u32>> = out.into_iter().map(|o| o.1).filter(|p| p.len() >= 2).collect();
    if k == 1 {
        parts.reverse();
    }
    if parts.is_empty() {
        parts.push(prims.to_vec());
    }
    parts.truncate(3);
    parts
}

/// The picture of a symbol. Parts that lie far apart stand side by side, each as large as it can be.
pub fn picture(d: &CadDrawing, prims: &[u32]) -> Pic {
    let mut parts: Vec<Pic> = apart(d, prims).iter().map(|p| one_picture(d, p)).filter(|p| !p.lines.is_empty()).collect();
    if parts.len() < 2 {
        return parts.pop().unwrap_or_default();
    }
    let gap = 0.18;
    let wide = parts.iter().map(|p| p.size[0]).sum::<f32>() + gap * (parts.len() - 1) as f32;
    let high = parts.iter().map(|p| p.size[1]).fold(0.0, f32::max);
    let k = 1.0 / wide.max(high).max(1e-6);
    let mut out = Pic { lines: vec![], size: [wide * k, high * k] };
    let mut x = 0.0;
    for p in &parts {
        let at = |q: [f32; 2]| [(x + q[0]) * k, (q[1] + (high - p.size[1]) * 0.5) * k];
        out.lines.extend(p.lines.iter().take(160 / parts.len()).map(|l| [at(l[0]), at(l[1])]));
        x += p.size[0] + gap;
    }
    out
}

fn one_picture(d: &CadDrawing, prims: &[u32]) -> Pic {
    let (lo, hi) = bounds(d, prims, usize::MAX);
    if lo[0] > hi[0] {
        return Pic::default();
    }
    let s = side((lo, hi)).max(1e-9);
    let at = |q: V| [((q[0] - lo[0]) / s) as f32, ((hi[1] - q[1]) / s) as f32];
    let mut v: Vec<(f64, [[f32; 2]; 2])> = vec![];
    for k in prims {
        let p = &d.prims[*k as usize];
        let n = p.pts.len();
        // curves in a few pieces are enough at this size; corners of outlines are kept
        let step = if p.corners.is_some() { (n / 12).max(1) } else { 1 };
        let mut add = |a: V, b: V| {
            let l = (a[0] - b[0]).hypot(a[1] - b[1]) / s;
            if l > 0.015 {
                v.push((l, [at(a), at(b)]));
            }
        };
        let mut i = 0;
        while i + 1 < n {
            let e = (i + step).min(n - 1);
            add(p.pts[i], p.pts[e]);
            i = e;
        }
        if p.closed && n > 2 {
            add(p.pts[n - 1], p.pts[0]);
        }
        if v.len() > 4000 {
            break;
        }
    }
    v.sort_by(|a, b| b.0.total_cmp(&a.0));
    v.truncate(160);
    Pic { lines: v.into_iter().map(|l| l.1).collect(), size: [((hi[0] - lo[0]) / s) as f32, ((hi[1] - lo[1]) / s) as f32] }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(a: V, b: V) -> String {
        format!("0\nLINE\n8\n0\n10\n{}\n20\n{}\n11\n{}\n21\n{}\n", a[0], a[1], b[0], b[1])
    }

    /// A filter: a box with a zigzag, and a leader of some length.
    fn filter(leader: f64) -> String {
        line([0.0, 0.0], [12.0, 0.0]) + &line([12.0, 0.0], [12.0, 20.0]) + &line([12.0, 20.0], [0.0, 20.0]) + &line([0.0, 20.0], [0.0, 0.0]) + &line([0.0, 0.0], [12.0, 7.0]) + &line([12.0, 7.0], [0.0, 14.0]) + &line([6.0, 20.0], [6.0, 20.0 + leader])
    }

    fn drawing(blocks: &[(&str, String)], places: &[(&str, V, f64, f64)]) -> CadDrawing {
        let mut s = "0\nSECTION\n2\nHEADER\n9\n$INSUNITS\n70\n4\n0\nENDSEC\n0\nSECTION\n2\nBLOCKS\n".to_string();
        for (n, e) in blocks {
            s += &format!("0\nBLOCK\n8\n0\n2\n{n}\n70\n0\n10\n0\n20\n0\n{e}0\nENDBLK\n8\n0\n");
        }
        s += "0\nENDSEC\n0\nSECTION\n2\nENTITIES\n";
        for (n, p, rot, sx) in places {
            s += &format!("0\nINSERT\n8\n0\n2\n{n}\n10\n{}\n20\n{}\n41\n{sx}\n42\n1\n50\n{rot}\n", p[0], p[1]);
        }
        super::super::load_bytes((s + "0\nENDSEC\n0\nEOF\n").as_bytes()).unwrap()
    }

    fn of(d: &CadDrawing, i: u32) -> Vec<u32> {
        (0..d.prims.len() as u32).filter(|k| d.prims[*k as usize].ins == i).collect()
    }

    #[test]
    fn a_symbol_is_the_same_turned_flipped_or_with_another_leader() {
        let text = |s: &str| format!("0\nTEXT\n8\n0\n10\n3\n20\n8\n40\n4\n1\n{s}\n");
        let d = drawing(
            &[("*U1", filter(300.0)), ("*U2", filter(140.0)), ("*U3", filter(300.0) + &line([0.0, 14.0], [12.0, 20.0])), ("*U4", filter(300.0) + &text("T"))],
            &[("*U1", [0.0, 0.0], 0.0, 1.0), ("*U1", [500.0, 80.0], 37.0, 1.0), ("*U2", [900.0, 0.0], 90.0, -1.0), ("*U3", [1200.0, 0.0], 0.0, 1.0), ("*U4", [1500.0, 0.0], 0.0, 1.0)],
        );
        let look = |i: u32| {
            let b = body(&d, &of(&d, i));
            let words = d.texts.iter().filter(|t| t.ins == i).map(|t| t.s.clone()).collect();
            (b.len(), Look::new(&d, &b, words))
        };
        let (n, a) = look(0);
        assert_eq!(n, 6, "the leader is not part of the symbol");
        assert!(a.same(&look(1).1), "turned");
        assert!(a.same(&look(2).1), "flipped, with a shorter leader");
        assert!(!a.same(&look(3).1), "one more line");
        assert!(!a.same(&look(4).1), "a letter in it");
    }

    #[test]
    fn a_picture_fits_its_frame() {
        let d = drawing(&[("F", filter(0.5))], &[("F", [0.0, 0.0], 0.0, 1.0)]);
        let p = picture(&d, &of(&d, 0));
        assert_eq!(p.lines.len(), 7);
        assert!((p.size[1] - 1.0).abs() < 1e-6 && (p.size[0] - 12.0 / 20.5).abs() < 1e-3, "{:?}", p.size);
        assert!(p.lines.iter().flatten().all(|q| q[0] >= -1e-6 && q[0] <= p.size[0] + 1e-6 && q[1] >= -1e-6 && q[1] <= 1.0 + 1e-6));
    }

    #[test]
    fn parts_far_apart_stand_side_by_side() {
        // a filter, a leader in two pieces, and a small table at its other end
        let table: String = (0..4).map(|i| line([0.0, 300.0 + 4.0 * i as f64], [12.0, 300.0 + 4.0 * i as f64])).collect();
        let d = drawing(&[("F", filter(140.0) + &line([6.0, 160.0], [6.0, 300.0]) + &table)], &[("F", [0.0, 0.0], 0.0, 1.0)]);
        let v = of(&d, 0);
        assert_eq!(apart(&d, &v).iter().map(|p| p.len()).collect::<Vec<_>>(), [4, 6]);
        let p = picture(&d, &body(&d, &v));
        assert!(p.size[0] > 0.8 && p.size[1] > 0.3, "{:?}", p.size);
        assert!(p.lines.iter().flatten().all(|q| q[0] >= -1e-6 && q[0] <= p.size[0] + 1e-6 && q[1] >= -1e-6 && q[1] <= p.size[1] + 1e-6));
    }
}
