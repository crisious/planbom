//! Reproduce the independent 2l review through the same drawing and scoring paths.
use super::{crossing, draw, gaps, leg, pairs, reopen, towers, KINDS};
use crate::mepnet::riser_links;
use crate::model::Project;

fn edges(p: &Project) -> Vec<(u64, u64, i32)> {
    let mut ids: Vec<_> = riser_links(p).into_iter().map(|e| (e.lower, e.upper, e.len_mm as i32)).collect();
    ids.sort_unstable();
    ids
}

fn legacy(kind: &str, end: bool, lower_last: bool) -> Project {
    let mut p = crossing(kind, lower_last, false);
    for e in &mut p.elements {
        e.note = e.note.split_whitespace().filter(|s| !s.starts_with("DOWN=") && !s.starts_with("UP=")
            && (end || !s.starts_with("END="))).collect::<Vec<_>>().join(" ");
    }
    reopen(&p)
}

#[test]
fn deleting_a_proven_legacy_peer_remembers_only_that_side() {
    for kind in KINDS {
        for end in [false, true] {
            for lower_last in [false, true] {
                let mut p = legacy(kind, end, lower_last);
                let (lost, retained, side) = if lower_last { (0, (2,4), "DOWN=A동_1F") } else { (4, (0,2), "UP=B동_2F") };
                assert_eq!(p.get(3).unwrap().level, lost);
                for _ in 0..2 {
                    p.elements.reverse();
                    let q = reopen(&draw(&p, 2, "DELETE id=3"));
                    let mut gui = p.clone();
                    gui.remove(&[3].into_iter().collect());
                    assert_eq!(serde_json::to_vec(&q.elements).unwrap(), serde_json::to_vec(&gui.elements).unwrap());
                    assert_eq!(pairs(&q), [retained]);
                    let mid = q.elements.iter().find(|e| e.level == 2).unwrap();
                    assert!(mid.note.split_whitespace().any(|s| s == side), "{}", mid.note);
                    if lower_last && kind == KINDS[0] {
                        let suggestions = gaps(&q);
                        assert_eq!(suggestions.len(), 1);
                        assert_eq!(suggestions[0].0, 0);
                        let cmd = suggestions[0].1.split_once(": ").unwrap().1;
                        assert_eq!(pairs(&reopen(&draw(&q, 0, cmd))), [(0,2),(2,4)]);
                    }
                    assert_eq!(pairs(&reopen(&leg(&q, kind, lost, lost))), [(0,2),(2,4)]);
                    let changed = if lower_last { leg(&q, kind, 1, 2) } else { leg(&q, kind, 2, 3) };
                    assert_eq!(pairs(&changed), if lower_last { [(1,2),(2,4)] } else { [(0,2),(2,3)] });
                }
            }
        }
    }
}

#[test]
fn already_missing_lower_side_does_not_inherit_the_upper_tower() {
    for end in [false, true] {
        let mut p = legacy(KINDS[0], end, true);
        p.elements.retain(|e| e.level != 0);
        let q = reopen(&p);
        assert_eq!(pairs(&q), [(2,4)]);
        assert!(gaps(&q).is_empty(), "{:?}", gaps(&q));
        for lo in [0, 1] {
            let fixed = leg(&q, KINDS[0], lo, 2);
            assert_eq!(pairs(&fixed), [(lo,2),(2,4)]);
            let missing = draw(&fixed, 2, "DELETE id=4");
            assert_eq!(gaps(&missing).iter().map(|x| x.0).collect::<Vec<_>>(), [lo]);
        }
    }
}

#[test]
fn one_missing_shared_landing_has_one_repair() {
    for end in [false, true] {
        for lower_last in [false, true] {
            let p = legacy(KINDS[0], end, lower_last);
            let mid = p.elements.iter().find(|e| e.level == 2).unwrap().id;
            let q = reopen(&draw(&p, 2, &format!("DELETE id={mid}")));
            assert!(edges(&q).is_empty());
            let hints = gaps(&q);
            assert_eq!(hints.iter().map(|x| x.0).collect::<Vec<_>>(), [2]);
            let r = reopen(&draw(&q, 2, hints[0].1.split_once(": ").unwrap().1));
            assert_eq!(pairs(&r), [(0,2),(2,4)]);
            assert!(gaps(&r).is_empty());
        }
    }
}

fn stub(p: &Project, kind: &str, level: usize, y: i32, to: usize) -> Project {
    draw(p, level, &format!("RISER at=(500,{y}) kind={kind} to={to}"))
}

#[test]
fn a_new_exact_peer_beats_the_nearby_stub_on_either_side() {
    for kind in KINDS {
        for (down, level) in [(false, 3), (true, 1)] {
            let cut = draw(&crossing(kind, down, false), 2, "DELETE id=3");
            for offset in [49, 50, 51] {
                let mut q = stub(&cut, kind, level, 500 + offset, level);
                for _ in 0..2 {
                    q.elements.reverse();
                    for (from, to) in [(2, level), (level, 2)] {
                        let mut linked = reopen(&leg(&q, kind, from, to));
                        let want = if down { [(1,2,4200),(5,1,3900)] } else { [(1,2,3900),(2,5,3900)] };
                        for _ in 0..2 {
                            linked.elements.reverse();
                            assert_eq!(edges(&linked), want, "{kind} {offset} {from} {to}");
                            assert_eq!(edges(&draw(&linked, 2, "DELETE id=4")), want);
                            let lonely = draw(&linked, 2, "DELETE id=5");
                            assert_eq!(edges(&lonely).len(), if offset <= 50 { 2 } else { 1 });
                        }
                    }
                }
            }
        }
    }
}

#[test]
fn the_same_level_must_choose_one_peer_in_both_directions() {
    for kind in KINDS {
        let mut p = towers();
        p.levels = vec![p.levels[0].clone(), p.levels[2].clone()];
        for (a,b) in [(0,1), (1,0)] {
            let start = stub(&p, kind, a, 500, a);
            for (y,z,chosen) in [(451,549,None), (450,550,None), (451,550,Some(2)), (450,549,Some(3)), (450,551,Some(2))] {
                let mut q = reopen(&stub(&stub(&start, kind, b, y, b), kind, b, z, b));
                for _ in 0..2 {
                    q.elements.reverse();
                    let selected: Vec<_> = edges(&q).iter().map(|e| if a == 0 { e.1 } else { e.0 }).collect();
                    assert_eq!(selected, chosen.into_iter().collect::<Vec<_>>(), "{kind} {a} {y} {z}");
                }
            }
        }
        // Two close parallel columns have separate, reciprocal outer endpoints.
        let mut q = stub(&stub(&p, kind, 0, 500, 1), kind, 1, 549, 0);
        for _ in 0..2 {
            q.elements.reverse();
            assert_eq!(edges(&q), [(1,2,3900),(3,4,3900)]);
        }
    }
}

#[test]
fn a_tower_selection_outranks_distance_and_a_tie_does_not_pick_a_tower() {
    for kind in KINDS {
        let p = stub(&towers(), kind, 2, 500, 2);
        let mut q = stub(&stub(&p, kind, 3, 500, 3), kind, 4, 549, 4);
        for _ in 0..2 {
            q.elements.reverse();
            assert!(edges(&q).is_empty());
            let mut chosen = q.clone();
            chosen.get_mut(1).unwrap().note.push_str(" UP=B동_2F");
            assert_eq!(edges(&reopen(&chosen)), [(1,3,4200)]);
        }
    }
}

#[test]
fn inner_end_contact_cannot_silently_commit_a_landing_change() {
    for kind in KINDS {
        for (down, level) in [(false, 3), (true, 1)] {
            let cut = draw(&crossing(kind, down, false), 2, "DELETE id=3");
            let q = draw(&cut, level, &format!("RISER at=(300,500) kind={kind} to={level}"));
            for (from, to) in [(2,level), (level,2)] {
                let r = crate::planscript::preview_script(&q, from, &format!("RISER at=(500,500) kind={kind} to={to}"));
                assert_eq!(r.err_count, 1);
                assert!(r.outcomes[0].message.contains("바깥 끝"));
                assert_eq!(serde_json::to_vec(&r.proj).unwrap(), serde_json::to_vec(&q).unwrap());
            }
        }
    }
}

#[test]
fn a_private_stack_must_also_meet_the_outside_end() {
    for kind in KINDS {
        let mut p = towers();
        p.levels = vec![p.levels[0].clone(), p.levels[2].clone(), p.levels[3].clone()];
        p.make_default_views();
        for (src, dst) in [(1,2),(2,1),(0,2),(2,0)] {
            let wrong = draw(&p, dst, &format!("RISER at=(300,500) kind={kind} to={dst}"));
            let ready = leg(&p, kind, dst, dst);
            for (from,to) in [(src,dst),(dst,src)] {
                for prior in [false,true] {
                    let old = if prior { leg(&wrong, kind, src, src) } else { wrong.clone() };
                    let command = format!("RISER at=(500,500) kind={kind} to={to}");
                    let result = crate::planscript::preview_script(&old,from,&command);
                    assert_eq!(result.err_count,1);
                    assert!(result.outcomes[0].message.contains("바깥 끝"));
                    assert_eq!(serde_json::to_vec(&result.proj).unwrap(),serde_json::to_vec(&old).unwrap());
                }
                let connected = reopen(&leg(&ready, kind, from, to));
                assert_eq!(edges(&connected).len(), src.abs_diff(dst));
                let again = leg(&connected, kind, from, to);
                assert_eq!(edges(&again),edges(&connected));
                assert_eq!(again.elements.len(),connected.elements.len());
            }
        }
    }
}
