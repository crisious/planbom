//! 07g: fire seismic braces are counted per connected straight run, whatever the number
//! of pieces it was drawn in, the end it was drawn from, the storage order or the IDs.
use super::tests07b::variants;
use crate::fabspool::{analyze_fab_spools, brace_counts};
use crate::model::{p2, Kind, PipeSys, Project, P2};

/// The 300-sweep case 185 main: a 100A fire main along x = 1285.7142 from y = 1290 to
/// y = 31710 (30,420 mm) at 3550, drawn in 13 pieces, with 25A branches from x = 1125 to
/// the main at every joint. A branch end computed as 1125 + 160.7142 lands 1e-4 mm off the
/// main in f32, so the joint nodes differ in x by that noise depending on which run
/// reached them first. `branches_first` stores the branches before the main. `gap`: the
/// branches stop that many mm short of the main axis and join it within JOIN_MM (the
/// 300-sweep case 72 joint, 152.8 mm), so a joint can take the branch end's position.
fn main(branches_first: bool, gap: f32) -> Project {
    let x = 1285.7142;
    let ys = [1290., 3870., 4560., 6360., 8850., 11430., 14010., 16590., 19080., 21570., 24150., 26640., 29130., 31710.];
    let mut p = Project::blank();
    let add = |p: &mut Project, mains: bool| {
        for w in ys.windows(2) {
            if mains {
                p.add(0, Kind::Pipe { a: p2(x, w[0]), b: p2(x, w[1]), dia: 100., z: 3550., sys: PipeSys::Fire });
            }
        }
        if !mains {
            for &y in &ys[1..ys.len() - 1] {
                p.add(0, Kind::Pipe { a: p2(1125. - gap, y), b: p2(x - gap, y), dia: 25., z: 3550., sys: PipeSys::Fire });
            }
        }
    };
    add(&mut p, !branches_first);
    add(&mut p, branches_first);
    p
}

/// By hand from the code's spacing rule for one 30,420 mm main (not a branch, not off a
/// riser): transverse 1 + ceil((30,420 - 3,600) / 12,000) = 1 + 3 = 4, longitudinal
/// ceil(30,420 / 24,000) = 2. The 25A branches get none. Before 07g the copies whose
/// joints came from the branches split the main into a +y and a -y line and braced the
/// pieces on their own; a joint at a branch end 100 mm off the axis tilted the two main
/// pieces next to it out of the line.
#[test]
fn brace07g_one_straight_main_whatever_the_drawing() {
    assert_eq!(brace_counts(30420., false, false, false), (4, 2, 0));
    let mut bad = vec![];
    for gap in [0., 100.] {
        for first in [false, true] {
            for (name, m) in variants(&main(first, gap)) {
                let r = analyze_fab_spools(&m);
                let got = (r.seismic_braces_transverse, r.seismic_braces_longitudinal, r.four_way);
                if got != (4, 2, 0) {
                    bad.push(format!("gap {gap} branches first {first} {name}: {got:?}"));
                }
            }
        }
    }
    assert!(bad.is_empty(), "{bad:#?}");
}

/// A main of exactly two longitudinal spacings (48,000 mm, drawn in 16 pieces) keeps 2
/// longitudinal and 1 + ceil(44,400 / 12,000) = 5 transverse braces in every placement.
#[test]
fn brace07g_whole_spacings_keep_their_count() {
    assert_eq!(brace_counts(48000., false, false, false), (5, 2, 0));
    let mut p = Project::blank();
    for k in 0..16 {
        p.add(0, Kind::Pipe { a: p2(500. + 3000. * k as f32, 700.), b: p2(3500. + 3000. * k as f32, 700.), dia: 100., z: 3550., sys: PipeSys::Fire });
    }
    for k in 1..16 {
        p.add(0, Kind::Pipe { a: p2(500. + 3000. * k as f32, 700.), b: p2(500. + 3000. * k as f32, 2700.), dia: 25., z: 3550., sys: PipeSys::Fire });
    }
    let bad: Vec<String> = variants(&p).into_iter().filter_map(|(name, m)| {
        let r = analyze_fab_spools(&m);
        let got = (r.seismic_braces_transverse, r.seismic_braces_longitudinal);
        (got != (5, 2)).then(|| format!("{name}: {got:?}"))
    }).collect();
    assert!(bad.is_empty(), "{bad:#?}");
}

/// 07g: one straight run of `mm` along x from (500.3, 700) at 3550, drawn in one piece or
/// split at 37 % and 71 % of its length into three. The run's counts are read from the
/// brace rule after the pieces are laid on lines (`Straight`), with the role and riser
/// flag given, in all eight placements.
fn run(mm: f32, pieces: bool, sys: PipeSys) -> Project {
    let mut p = Project::blank();
    let x0 = 500.3f32;
    let cuts: &[f32] = if pieces { &[0., 0.37, 0.71, 1.] } else { &[0., 1.] };
    for w in cuts.windows(2) {
        let (a, b) = (if w[0] == 0. { x0 } else { x0 + mm * w[0] }, if w[1] == 1. { x0 + mm } else { x0 + mm * w[1] });
        p.add(0, Kind::Pipe { a: p2(a, 700.), b: p2(b, 700.), dia: 100., z: 3550., sys });
    }
    p
}

fn laid(m: &Project, role: u8, riser: bool) -> (usize, usize, usize) {
    let mut s = crate::fabspool::Straight::default();
    let mut class = None;
    for x in m.elements.iter().filter_map(crate::mepnet::run_of) {
        class = Some(x.class);
        s.add(x.level, x.a, x.b, x.z, role, riser);
    }
    let mut r = crate::fabspool::FabSpoolReport::default();
    s.collect(m, &m.run_table, class.unwrap(), &mut r);
    r.brace_runs.iter().fold((0, 0, 0), |t, b| (t.0 + b.transverse, t.1 + b.longitudinal, t.2 + b.four_way))
}

/// Boundary lengths on the 0.1 mm drawing grid, counted by hand from the rule:
/// main (not a branch): transverse 1 under 6,000 mm, else 1 + ceil((mm - 3,600) / 12,000)
/// and at least 2; longitudinal ceil(mm / 24,000). 6,000: 1 + ceil(2,400 / 12,000) = 2,
/// 1. 15,600: 1 + 1 = 2, 1. 15,600.1: 1 + ceil(12,000.1 / 12,000) = 3, 1. 24,000: 1 +
/// ceil(20,400 / 12,000) = 3, 1. 24,000.1 and 24,000.2: 3, 2. A branch of 65A and over
/// has none under 3,700 mm and no longitudinal: 3,699.9 none, 3,700 and 3,700.1 one
/// transverse. Off a riser up to 1,200 mm none: 1,200 none, 1,200.1: 1, 1. Non-fire,
/// selected: ceil(mm / 12,000), ceil(mm / 24,000): 12,000: 1, 1; 12,000.1: 2, 1.
#[test]
fn brace07g_boundary_lengths_count_alike_in_every_placement() {
    let fire = PipeSys::Fire;
    let cases: &[(&str, f32, u8, bool, PipeSys, (usize, usize, usize))] = &[
        ("main", 6000., 1, false, fire, (2, 1, 0)),
        ("main", 15600., 1, false, fire, (2, 1, 0)),
        ("main", 15600.1, 1, false, fire, (3, 1, 0)),
        ("main", 24000., 1, false, fire, (3, 1, 0)),
        ("main", 24000.1, 1, false, fire, (3, 2, 0)),
        ("main", 24000.2, 1, false, fire, (3, 2, 0)),
        ("branch", 3699.9, 2, false, fire, (0, 0, 0)),
        ("branch", 3700., 2, false, fire, (1, 0, 0)),
        ("branch", 3700.1, 2, false, fire, (1, 0, 0)),
        ("from riser", 1200., 1, true, fire, (0, 0, 0)),
        ("from riser", 1200.1, 1, true, fire, (1, 1, 0)),
        ("nonfire", 12000., 0, false, PipeSys::ColdWater, (1, 1, 0)),
        ("nonfire", 12000.1, 0, false, PipeSys::ColdWater, (2, 1, 0)),
    ];
    let mut bad = vec![];
    for &(what, mm, role, riser, sys, want) in cases {
        for pieces in [false, true] {
            let mut p = run(mm, pieces, sys);
            if sys != fire {
                let mut row: crate::runtable::Row = serde_json::from_str("{}").unwrap();
                row.engineering.0.insert("seismic_nonfire".into(), true.into());
                p.run_table.rows.push(row);
            }
            for (name, m) in variants(&p) {
                let got = laid(&m, role, riser);
                if got != want {
                    bad.push(format!("{what} {mm} pieces {pieces} {name}: {got:?}, want {want:?}"));
                }
            }
        }
    }
    assert!(bad.is_empty(), "{bad:#?}");
}

/// The same branch boundary through the whole analysis: a lone 100A fire pipe with no
/// heads is a branch of 65A and over (`classify`), in one piece or three.
#[test]
fn brace07g_lone_branch_boundary_through_the_analysis() {
    let mut bad = vec![];
    for (mm, want) in [(3699.9f32, 0usize), (3700., 1), (3700.1, 1)] {
        for pieces in [false, true] {
            for (name, m) in variants(&run(mm, pieces, PipeSys::Fire)) {
                let r = analyze_fab_spools(&m);
                let got = (r.seismic_braces_transverse, r.seismic_braces_longitudinal);
                if got != (want, 0) {
                    bad.push(format!("{mm} pieces {pieces} {name}: {got:?}"));
                }
            }
        }
    }
    assert!(bad.is_empty(), "{bad:#?}");
}

/// 07g review condition: the boundary run of `brace07g_boundary_lengths…`, turned 33° and
/// moved to `(ox, oy)`, drawn in 40 pieces of at least 1 mm stored in a shuffled order,
/// every third drawn from its far end. Every other piece is 1 to 1.5 mm long; the cuts and
/// the order come from `seed`. Positions are taken in f64 along the line and stored as
/// f32, so the piece ends carry the f32 noise of those coordinates (0.016 to 0.03 mm): a
/// 1 mm piece points up to a few hundredths of a radian off the line, and the run's
/// longest piece sets a direction that leaves the far end some tenths of a millimetre off
/// its axis. The grouping allowances (1 mm off the axis, 0.2 / length in angle) take both;
/// tighter ones split pieces off and change the counts.
///
/// Placements: the review's (250,000, 180,000), and (400,000, 290,000). Positions along a
/// line are measured from the line's own start in f64. An f32 dot product of the raw
/// coordinates is off by up to about 0.06 mm at the second placement and moves a length
/// across a 0.1 mm rounding edge; at the first it stays under 0.05 mm and does not.
fn far_run(mm: f32, sys: PipeSys, seed: u64, (ox, oy): (f64, f64)) -> Project {
    let (n, mut seed) = (40usize, 0x9e37_79b9_7f4a_7c15u64 ^ seed.wrapping_mul(0xd1b5_4a32_d192_ed03));
    let mut rnd = || {
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (seed >> 11) as f64 / (1u64 << 53) as f64
    };
    let short: Vec<f64> = (0..n / 2).map(|_| 1. + 0.5 * rnd()).collect();
    let w: Vec<f64> = (0..n / 2).map(|_| 0.2 + rnd()).collect();
    let (sum, spare) = (w.iter().sum::<f64>(), mm as f64 - short.iter().sum::<f64>());
    let mut at = vec![0f64];
    for k in 0..n {
        let len = if k % 2 == 1 { short[k / 2] } else { spare * w[k / 2] / sum };
        at.push(at.last().unwrap() + len);
    }
    at[n] = mm as f64;
    let (c, s) = (33f64.to_radians().cos(), 33f64.to_radians().sin());
    let pt = |t: f64| p2((ox + 0.3 + t * c) as f32, (oy + t * s) as f32);
    let mut order: Vec<usize> = (0..n).collect();
    for i in (1..n).rev() {
        order.swap(i, (rnd() * (i + 1) as f64) as usize);
    }
    let mut p = Project::blank();
    for k in order {
        let (a, b) = if k % 3 == 0 { (pt(at[k + 1]), pt(at[k])) } else { (pt(at[k]), pt(at[k + 1])) };
        p.add(0, Kind::Pipe { a, b, dia: 100., z: 3550., sys });
    }
    p
}

const FAR_SEEDS: u64 = 32;

#[test]
fn brace07g_boundary_lengths_far_away_in_forty_shuffled_pieces() {
    let fire = PipeSys::Fire;
    let cases: &[(&str, f32, u8, bool, PipeSys, (usize, usize, usize))] = &[
        ("main", 6000., 1, false, fire, (2, 1, 0)),
        ("main", 15600., 1, false, fire, (2, 1, 0)),
        ("main", 15600.1, 1, false, fire, (3, 1, 0)),
        ("main", 24000., 1, false, fire, (3, 1, 0)),
        ("main", 24000.1, 1, false, fire, (3, 2, 0)),
        ("main", 24000.2, 1, false, fire, (3, 2, 0)),
        ("branch", 3699.9, 2, false, fire, (0, 0, 0)),
        ("branch", 3700., 2, false, fire, (1, 0, 0)),
        ("branch", 3700.1, 2, false, fire, (1, 0, 0)),
        ("from riser", 1200., 1, true, fire, (0, 0, 0)),
        ("from riser", 1200.1, 1, true, fire, (1, 1, 0)),
        ("nonfire", 12000., 0, false, PipeSys::ColdWater, (1, 1, 0)),
        ("nonfire", 12000.1, 0, false, PipeSys::ColdWater, (2, 1, 0)),
    ];
    let mut bad = vec![];
    for &(what, mm, role, riser, sys, want) in cases {
        for (seed, at) in (0..FAR_SEEDS).flat_map(|k| [(k, (250_000., 180_000.)), (k, (400_000., 290_000.))]) {
            let mut p = far_run(mm, sys, seed, at);
            if sys != fire {
                let mut row: crate::runtable::Row = serde_json::from_str("{}").unwrap();
                row.engineering.0.insert("seismic_nonfire".into(), true.into());
                p.run_table.rows.push(row);
            }
            let got = laid(&p, role, riser);
            if got != want {
                bad.push(format!("{what} {mm} at {at:?} seed {seed}: {got:?}, want {want:?}"));
            }
        }
    }
    assert!(bad.is_empty(), "{bad:#?}");
}

/// Near the origin, where f32 noise is far below the allowances: a 3,000 mm fire main from
/// (500.3, 700) along x and a second piece from its end. Offset sideways by 0.9 mm (both
/// ends) it is on the same line: one 6,000 mm run, (2, 1). Offset by 1.1 mm it is a line of
/// its own: two 3,000 mm runs, (1, 1) each. A 1,000 mm piece turned 0.05° (8.7e-4 rad, its
/// far end 0.87 mm off the axis) is past 0.2 / 1,000 = 2e-4 rad and is its own run:
/// (1, 1) + (1, 1); straight, the two make one 4,000 mm run, (1, 1).
#[test]
fn brace07g_grouping_allowances_near_the_origin() {
    let two = |second: (P2, P2)| {
        let mut p = Project::blank();
        p.add(0, Kind::Pipe { a: p2(500.3, 700.), b: p2(3500.3, 700.), dia: 100., z: 3550., sys: PipeSys::Fire });
        p.add(0, Kind::Pipe { a: second.0, b: second.1, dia: 100., z: 3550., sys: PipeSys::Fire });
        p
    };
    let turned = |deg: f32| {
        let r = deg.to_radians();
        (p2(3500.3, 700.), p2(3500.3 + 1000. * r.cos(), 700. + 1000. * r.sin()))
    };
    let cases = [
        ("0.9 mm off", two((p2(3500.3, 700.9), p2(6500.3, 700.9))), (2, 1, 0), 1),
        ("1.1 mm off", two((p2(3500.3, 701.1), p2(6500.3, 701.1))), (2, 2, 0), 2),
        ("straight", two(turned(0.)), (1, 1, 0), 1),
        ("0.05 deg", two(turned(0.05)), (2, 2, 0), 2),
    ];
    let mut bad = vec![];
    for (what, p, want, runs) in cases {
        let (got, n) = (laid(&p, 1, false), laid_runs(&p));
        if (got, n) != (want, runs) {
            bad.push(format!("{what}: {got:?} in {n} runs, want {want:?} in {runs}"));
        }
    }
    assert!(bad.is_empty(), "{bad:#?}");
}

fn laid_runs(m: &Project) -> usize {
    let mut s = crate::fabspool::Straight::default();
    let mut class = None;
    for x in m.elements.iter().filter_map(crate::mepnet::run_of) {
        class = Some(x.class);
        s.add(x.level, x.a, x.b, x.z, 1, false);
    }
    let mut r = crate::fabspool::FabSpoolReport::default();
    s.collect(m, &m.run_table, class.unwrap(), &mut r);
    r.brace_runs.len()
}
