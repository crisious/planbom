//! Shared landings and independent, staggered towers. Use the real PlanScript path.
use super::{draw, floors, reopen};
use crate::mepnet::{riser_links, riser_summary};
use crate::model::Project;

const KINDS: [&str; 3] = ["PIPE sys=fire", "DUCT", "TRAY"];

fn towers() -> Project {
    floors(&[
        ("A동 1F", 0.0), ("B동 1F", 0.0), ("중층", 3900.0),
        ("A동 2F", 7800.0), ("B동 2F", 8100.0), ("A동 3F", 11700.0),
        ("B동 3F", 12000.0), ("A동 4F", 15600.0), ("B동 4F", 15900.0), ("옥상", 19800.0),
    ])
}

fn leg(p: &Project, kind: &str, from: usize, to: usize) -> Project {
    draw(p, from, &format!("RISER at=(500,500) kind={kind} to={to}"))
}

fn pairs(p: &Project) -> Vec<(usize,usize)> {
    let mut result: Vec<_> = riser_links(p).iter().map(|l| (l.lower_level,p.get(l.upper).unwrap().level)).collect();
    result.sort_unstable();
    result
}

fn crossing(kind: &str, reverse: bool, down: bool) -> Project {
    let mut p=towers();
    p.levels.truncate(5);
    let mut cmds=[(0,2),(2,4)];
    if reverse { cmds.reverse(); }
    for (a,b) in cmds {
        p=if down { leg(&p,kind,b,a) } else { leg(&p,kind,a,b) };
        p=reopen(&p);
    }
    p
}

fn gaps(p: &Project) -> Vec<(usize,String)> {
    crate::autobim::score_with_table(p,&Default::default()).defects.into_iter()
        .filter(|d| d.code=="RISER_NOT_CONTINUED").map(|d|(d.level,d.message)).collect()
}

#[test]
fn shared_directions_survive_order_reopen_and_legacy_notes() {
    for kind in KINDS {
        for reverse in [false,true] {
            for down in [false,true] {
                let mut p=crossing(kind,reverse,down);
                assert_eq!(p.elements.len(),3);
                for legacy in [false,true] {
                    if legacy {
                        // Actual old files retain only the first span on the middle stub.
                        for e in &mut p.elements { e.note=e.note.split(" END=").next().unwrap().to_owned(); }
                        p.elements.reverse();
                    }
                    let q=reopen(&p);
                    assert_eq!(pairs(&q),[(0,2),(2,4)],"{kind} {reverse} {down} {legacy}");
                    assert_eq!(riser_summary(&riser_links(&q)),"층간 입상 2개, 합계 8.1 m");
                    assert!(gaps(&q).is_empty(),"{kind} {:?}",gaps(&q));
                }
            }
        }
    }
}

#[test]
fn shared_tray_has_one_live_panel_and_the_whole_path() {
    for reverse in [false,true] {
        // W3: +0.2 m, the riser stub inside the 400 mm panel tray now keeps its length (pipe_graph)
        // 4C W6: the old TRAY_VDROP_OVER (5.12% / 5.11% by 63 A, 1.15 ohm/km) is gone; no load
        // is on the tray, so no KEC circuit passes it
        for (top,len) in [(4,155.1_f32),(3,154.8)] {
            let mut p=if top==4 { crossing("TRAY",reverse,false) } else {
                leg(&leg(&towers(),"TRAY",0,2),"TRAY",2,3)
            };
            p=draw(&p,0,"PANEL pos=(700,2200) w=400 d=300\nTRAY from=(700,500) to=(700,2100) w=400 h=100 z=1950");
            p=reopen(&draw(&p,top,"TRAY from=(700,500) to=(145700,500) w=400 h=100 z=1950"));
            let report=crate::mepeng::analyze_cable_trays(&p,&Default::default());
            let row=report.rows.iter().find(|r|r.length_m>100.0).unwrap();
            eprintln!("shared-tray {reverse} {top} {:?} {:.6}",row.panel_id,row.feeder_len_m);
            // A tray on another storey is fed through the landing stub.
            assert_eq!(row.id,6);
            assert_eq!(row.panel_id,Some(if reverse && top==4 {2} else {3}));
            assert_eq!(report.rows.iter().find(|r|r.id==5).unwrap().panel_id,Some(4));
            assert!((row.feeder_len_m-len).abs()<0.001);
            assert!(row.worst_circuit.is_none());
            let card=crate::autobim::score_with_table(&p,&Default::default());
            assert!(!card.defects.iter().any(|x|x.code=="TRAY_NO_PANEL"));
            assert!(!card.defects.iter().any(|d|d.code=="TRAY_VDROP_OVER"||d.code=="KEC_PANEL_NG"));
        }
    }
}

#[test]
fn unused_branch_cannot_take_a_deleted_leg() {
    for kind in KINDS {
        for reverse in [false,true] {
            let mut p=crossing(kind,reverse,false);
            p.levels.extend_from_slice(&towers().levels[5..7]);
            let p=leg(&leg(&p,kind,3,5),kind,1,1);
            assert_eq!(pairs(&p),[(0,2),(2,4),(3,5)]);
            // Old saves have only the first span on the shared stub.
            // The other tower's independent stubs do not reach that landing.
            let mut legacy=p.clone();
            for e in &mut legacy.elements {
                e.note=e.note.split(" END=").next().unwrap().to_owned();
            }
            assert_eq!(pairs(&reopen(&legacy)),[(0,2),(2,4),(3,5)]);
            for gone in [0,4] {
                let mut q=p.clone();
                q.elements.retain(|e| e.level!=gone);
                let want=if gone==0 {[(2,4),(3,5)]} else {[(0,2),(3,5)]};
                assert_eq!(pairs(&reopen(&q)),want,"{kind} {reverse} {gone}");
                // Recreating just the endpoint must still use the stored
                // direction. The new stub has no multi-storey span of its own.
                let lone=leg(&q,kind,gone,gone);
                assert_eq!(pairs(&reopen(&lone)),[(0,2),(2,4),(3,5)]);
                q=leg(&q,kind,2,gone);
                assert_eq!(pairs(&reopen(&q)),[(0,2),(2,4),(3,5)]);
            }
        }
    }
    let q=leg(&leg(&towers(),"PIPE sys=fire",0,2),"PIPE sys=hws",2,4);
    assert_eq!(q.elements.len(),4);
    assert_eq!(pairs(&q),[(0,2),(2,4)]);
    let q=leg(&leg(&towers(),"TRAY",0,2),"TRAY",4,6);
    assert_eq!(pairs(&q),[(0,2),(4,6)]);
}

#[test]
fn roof_gap_has_only_one_action_and_the_action_repairs_it() {
    for (kind,main) in [
        ("PIPE sys=fire","PIPE from=(200,0) to=(200,3000) z=1950 dn=100 sys=fire"),
        ("DUCT","DUCT from=(200,0) to=(200,3000) z=2600 w=400 h=300"),
        ("TRAY","TRAY from=(200,0) to=(200,3000) z=2600 w=400 h=100")
    ] {
        for reverse in [false,true] {
            let mut p=towers();
            let mut cmds=[(0,2,0),(2,8,3000),(8,9,3000)];
            if reverse {cmds.reverse();}
            for (a,b,y) in cmds {
                p=draw(&p,if reverse {b}else{a},&format!("RISER at=(0,{y}) kind={kind} to={}",if reverse {a}else{b}));
            }
            p=draw(&p,2,main);
            assert!(gaps(&p).is_empty());
            assert_eq!(riser_summary(&riser_links(&p)),"층간 입상 5개, 합계 19.8 m");
            for level in [8,4,6] {
                let mut q=p.clone();
                q.elements.retain(|e|e.level!=level);
                q.elements.reverse();
                if level==8 {assert_eq!(riser_summary(&riser_links(&q)),"층간 입상 3개, 합계 12.0 m");}
                let actions=gaps(&reopen(&q));
                assert_eq!(actions.len(),1,"{kind} {level} {actions:?}");
                assert_eq!(actions[0].0,level);
                let cmd=actions[0].1.split_once(": ").unwrap().1;
                assert_eq!(cmd.matches("RISER at=(0,3000)").count(),1);
                let fixed=reopen(&draw(&q,level,cmd));
                assert_eq!(fixed.elements.len(),p.elements.len());
                assert_eq!(riser_summary(&riser_links(&fixed)),"층간 입상 5개, 합계 19.8 m");
                assert!(gaps(&fixed).is_empty());
            }
        }
    }
}

#[test]
fn offset_floor_series_are_independent_across_half_height() {
    for dz in [1949.0,1950.0,1951.0,2000.0,3000.0] {
        let ls=[("A 1F",0.0),("A 2F",3900.0),("B 1F",dz),("B 2F",3900.0+dz),("B 3F",7800.0+dz)];
        for order in [[0,1,2,3,4],[3,2,1,4,0]] {
            let p=floors(&order.map(|n|ls[n]));
            let at=|k|order.iter().position(|&x|x==k).unwrap();
            assert_eq!(p.storeys_up(at(0),3).0,[at(0),at(1)],"{dz}");
            assert_eq!(p.storeys_up(at(2),3).0,[at(2),at(3),at(4)]);
            for (k,n) in [(0,2),(2,3)] {
                let q=reopen(&draw(&p,at(k),"SHAFT pos=(0,0)"));
                assert_eq!(riser_links(&q).len(),6*(n-1));
                assert!(q.elements.iter().all(|e|(order[e.level]<2)==(k==0)));
            }
        }
    }
    let basement=floors(&[("B 2F",-7800.0),("B 1F",-3900.0),("A 1F",0.0),("A 2F",3900.0)]);
    assert_eq!(basement.storey_columns().len(),1);
    assert_eq!(basement.storey_tags()[..2],["B2","B1"]);
}

#[test]
fn roof_aliases_leave_room_for_the_short_tower() {
    for roof in ["공용 옥상","옥상층","Shared Roof","옥상","RF","Roof"] {
        let mut p=floors(&[("A동 1F",0.0),("A동 2F",3900.0),("B동 1F",0.0),("B동 2F",3900.0),("B동 3F",7800.0),(roof,11700.0)]);
        crate::autobim::prepare_levels(&mut p,0,3,3900.0,false).unwrap();
        assert_eq!(p.levels.len(),7,"{roof}");
        assert_eq!((p.levels[6].name.as_str(),p.levels[6].elev),("A동 3F",7800.0));
        assert_eq!(p.levels[5].name,roof);
    }
}

#[test]
fn reassign_a_vacant_leg_only_after_an_explicit_new_span() {
    for kind in KINDS {
        for reverse in [false, true] {
            for (gone, target, want) in [(4,3,[(0,2),(2,3)]), (0,1,[(1,2),(2,4)])] {
                let p = crossing(kind, reverse, false);
                // A new request may not steal a still live branch.
                let other = crate::planscript::preview_script(&p, 2, &format!("RISER at=(500,500) kind={kind} to={target}"));
                assert_eq!(other.err_count, 1);
                assert!(other.outcomes[0].message.contains("이미"));
                assert_eq!(serde_json::to_vec(&other.proj).unwrap(), serde_json::to_vec(&p).unwrap());
                let mut q = p.clone();
                q.elements.retain(|e| e.level != gone);
                let unclaimed = leg(&q, kind, target, target);
                assert_eq!(pairs(&unclaimed).len(), 1);
                for start in [&q, &unclaimed] {
                    for (a,b) in [(2,target), (target,2)] {
                        let r = reopen(&leg(start, kind, a, b));
                        assert_eq!(pairs(&r), want, "{kind} {reverse} {gone} {a}");
                        let note = &r.elements.iter().find(|e| e.level == 2).unwrap().note;
                        for key in ["DOWN=", "UP="] {
                            assert!(note.split_whitespace().filter(|w| w.starts_with(key)).count() <= 1);
                        }
                        assert_eq!(pairs(&leg(&r,kind,gone,gone)), want);
                        assert_eq!(serde_json::to_vec(&leg(&r,kind,a,b)).unwrap(), serde_json::to_vec(&r).unwrap());
                    }
                }
            }
        }
    }
}

#[test]
fn changing_the_served_tower_preserves_feeder_and_warning() {
    // W3: +0.2 m, the riser stub inside the 400 mm panel tray now keeps its length (pipe_graph)
    // 4C W6: the old TRAY_VDROP_OVER warnings (5.11% / 5.12% by 63 A, 1.15 ohm/km) are gone; the feeder is kept
    for (gone, low, high, len) in [(4, 0, 3, 154.8_f32), (0, 1, 4, 155.1)] {
        let mut p = crossing("TRAY", gone == 0, false);
        assert_eq!(p.get(3).unwrap().level, gone);
        p = draw(&p, 2, "DELETE id=3");
        p = if gone == 4 { leg(&p, "TRAY", 2, high) } else { leg(&p, "TRAY", low, 2) };
        p = draw(&p, low, "PANEL pos=(700,2200) w=400 d=300\nTRAY from=(700,500) to=(700,2100) w=400 h=100 z=1950");
        p = reopen(&draw(&p, high, "TRAY from=(700,500) to=(145700,500) w=400 h=100 z=1950"));
        let links = riser_links(&p);
        assert_eq!(links.len(), 2);
        assert_eq!(pairs(&p), [(low,2),(2,high)]);
        let main = links.iter().find(|l| l.lower_level == low).unwrap();
        let top = links.iter().find(|l| l.lower_level == 2).unwrap();
        assert_eq!(main.upper, top.lower);
        assert_eq!((main.lower, top.upper), if gone == 4 { (1,4) } else { (4,2) });
        let report = crate::mepeng::analyze_cable_trays(&p, &Default::default());
        let row = |id| report.rows.iter().find(|r| r.id == id).unwrap();
        assert_eq!(row(6).panel_id, Some(5));
        assert_eq!(row(7).panel_id, Some(top.upper));
        assert!((row(7).feeder_len_m - len).abs() < 0.001);
        // 4C W6: was sqrt3 x 63 A x 1.15 ohm/km x len / 380 V; no load, no circuit
        assert!(row(7).worst_circuit.is_none());
        let card = crate::autobim::score_with_table(&p, &Default::default());
        assert!(!card.defects.iter().any(|d| matches!(d.code.as_str(), "TRAY_NO_PANEL" | "MEP_NO_SOURCE" | "RISER_NOT_CONTINUED")));
        assert!(!card.defects.iter().any(|d| d.code == "TRAY_VDROP_OVER" || d.code == "KEC_PANEL_NG"));
    }
}

#[path = "props2n_tests.rs"]
mod props2n_tests;

#[test]
fn a_restored_landing_explains_an_unresolved_tower_without_selecting_it() {
    let reason = |p: &Project| crate::autobim::score_with_table(p,&Default::default()).checks
        .into_iter().find(|g| g.code=="CONN").unwrap().reason;
    let choice = "연결할 동을 선택하세요";
    for offset in [49,50,51] {
        let kind = "PIPE sys=fire dn=15";
        let p = crossing(kind,false,false);
        let p = draw(&p,1,&format!("RISER at=(500,{}) kind={kind} to=2",500+offset));
        let cut = draw(&p,2,"DELETE id=5\nDELETE id=2");
        let hints = gaps(&cut);
        assert_eq!(hints.iter().map(|x|x.0).collect::<Vec<_>>(),[2]);
        let mut repaired = reopen(&draw(&cut,2,hints[0].1.split_once(": ").unwrap().1));
        for _ in 0..2 {
            let message = reason(&repaired);
            if offset <= 50 {
                assert_eq!(pairs(&repaired),[(2,4)]);
                for text in [choice,"#6 아래쪽","A동 1F","B동 1F"] {
                    assert!(message.contains(text),"{message}");
                }
                assert!(gaps(&repaired).is_empty());
                let selected = reopen(&leg(&repaired,kind,2,0));
                assert_eq!(pairs(&selected),[(0,2),(2,4)]);
                assert!(!reason(&selected).contains(choice));
            } else {
                assert_eq!(pairs(&repaired),[(0,2),(2,4)]);
                assert!(!message.contains(choice));
            }
            repaired.elements.reverse();
        }
    }
    for kind in KINDS {
        let p = leg(&leg(&leg(&towers(),kind,2,2),kind,3,3),kind,4,4);
        let message = reason(&p);
        assert!(message.contains("#1 위쪽") && message.contains("A동 2F") && message.contains("B동 2F"));
        assert!(pairs(&p).is_empty());
        let selected = leg(&p,kind,2,4);
        assert_eq!(pairs(&selected),[(2,4)]);
        assert!(!reason(&selected).contains(choice));

        // A different system on the nearer storey is not a second choice.
        let other = if kind == "TRAY" { "DUCT" } else { "TRAY" };
        let mid = leg(&towers(),kind,2,2);
        let near = leg(&mid,other,3,3);
        let far = draw(&near,4,&format!("RISER at=(500,549) kind={kind} to=4"));
        assert_eq!(pairs(&far),[(2,4)]);
        assert!(!reason(&far).contains(choice));
        let mut competing = draw(&leg(&mid,kind,3,3),4,&format!("RISER at=(500,549) kind={kind} to=4"));
        assert!(pairs(&competing).is_empty());
        competing.get_mut(1).unwrap().note.push_str(" UP=B동_2F");
        for e in &mut competing.elements { e.id = 500 - e.id; }
        competing.next_id = 501;
        competing.elements.reverse();
        let named = reopen(&competing);
        assert_eq!(pairs(&named),[(2,4)]);
        assert!(!reason(&named).contains(choice));
    }
}

/// A missing link on any system invalidates the entire SHAFT command,
/// including storeys and notes added earlier in that command.
#[test]
fn shaft_verifies_the_actual_outs_before_commit() {
    let mut p = towers();
    p.levels = vec![p.levels[0].clone(),p.levels[2].clone(),p.levels[3].clone()];
    let cmd = "SHAFT pos=(500,500) levels=3";
    for l in 0..3 {
        for (sys, y) in [("DUCT",200),("TRAY",-100)] {
            let mut failed = draw(&p,l,&format!("RISER at=(400,{y}) kind={sys} to={l}"));
            let before = serde_json::to_vec(&failed).unwrap();
            let err = crate::autobim::macro_multi_story_shaft_in(&mut failed,Some(0),4,500.,500.).unwrap_err();
            assert!(err.contains("SHAFT") && err.contains(&p.level_name(l)), "{err}");
            let rejected = crate::planscript::preview_script(&failed,0,cmd);
            assert_eq!(rejected.err_count,1);
            assert!(rejected.delta.is_empty());
            assert_eq!(serde_json::to_vec(&failed).unwrap(),before);
            assert_eq!(serde_json::to_vec(&rejected.proj).unwrap(),before);
        }
    }
    for base in [p.clone(), draw(&p,0,"RISER at=(600,200) kind=DUCT to=0")] {
        let q = reopen(&draw(&base,0,cmd));
        assert_eq!(q.elements.len(),21);
        let links = riser_links(&q);
        assert_eq!(links.len(),12);
        assert_eq!(links.iter().filter(|k| k.lower_level==0).count(),6);
        assert!(links.iter().any(|k| k.lower==1));
        assert_eq!(serde_json::to_vec(&q).unwrap(),serde_json::to_vec(&draw(&q,0,cmd)).unwrap());
    }
    // Correct XY and OUT alone are insufficient if the actual vertical rise is negative.
    let mut high = draw(&p,0,"RISER at=(600,200) kind=DUCT to=0");
    if let crate::model::Kind::Duct {z,..} = &mut high.get_mut(1).unwrap().kind { *z=8000.; }
    let rejected = crate::planscript::preview_script(&high,0,cmd);
    assert_eq!(rejected.err_count,1);
    assert!(rejected.delta.is_empty());
}

#[test]
fn explicit_tower_selection_reuses_the_actual_endpoint_in_both_directions() {
    for kind in KINDS {
        for d in [49,50,51] {
            let y = 500+d;
            for (side,a,b) in [("DOWN=",0,1),("UP=",3,4)] {
                let mid = leg(&towers(),kind,2,2);
                let near = leg(&mid,kind,a,a);
                let input = draw(&near,b,&format!("RISER at=(500,{y}) kind={kind} to={b}"));
                for (rev,renumber) in [(false,false),(false,true),(true,false),(true,true)] {
                    let mut p = input.clone();
                    if rev { p.elements.reverse(); }
                    let id = |i:u64| if renumber {100-i} else {i};
                    for e in &mut p.elements { e.id=id(e.id); }
                    p.next_id=101;
                    let before = serde_json::to_vec(&p).unwrap();
                    let cmd = format!("RISER at=(500,500) kind={kind} to={b}");
                    let preview = crate::planscript::preview_script(&p,2,&cmd);
                    assert_eq!(serde_json::to_vec(&p).unwrap(),before);
                    if d>50 {
                        assert_eq!(preview.err_count,1);
                        assert!(preview.delta.is_empty());
                        assert_eq!(pairs(&p),[if a==0 {(0,2)} else {(2,3)}]);
                        continue;
                    }
                    assert!(pairs(&p).is_empty());
                    assert_eq!(preview.err_count,0);
                    assert!(!preview.outcomes[0].warn);
                    for i in [1,3] {
                        assert!(preview.outcomes[0].message.contains(&format!("#{}",id(i))));
                    }
                    let reverse = format!("RISER at=(500,{y}) kind={kind} to=2");
                    for (level,script) in [(b,&reverse),(2,&cmd)] {
                        let q = reopen(&draw(&p,level,script));
                        assert_eq!(q.elements.len(),p.elements.len());
                        let l = riser_links(&q);
                        assert_eq!(l.len(),1);
                        let want = if b==1 {(id(3),id(1),3900.)} else {(id(1),id(3),4200.)};
                        assert_eq!((l[0].lower,l[0].upper,l[0].len_mm),want);
                        assert!(q.get(id(1)).unwrap().note.contains(&format!("{side}B동_")));
                        assert_eq!(serde_json::to_vec(&draw(&q,level,script)).unwrap(),serde_json::to_vec(&q).unwrap());
                    }
                }
            }
        }
    }
}

#[test]
fn the_actual_repair_does_not_replace_or_delete_the_chosen_b_landing() {
    let kind="PIPE sys=fire dn=15";
    let card = |p:&Project| crate::autobim::score_with_table(p,&Default::default());
    for y in [549,550] {
        let p=draw(&crossing(kind,false,false),1,&format!("RISER at=(500,{y}) kind={kind} to=2"));
        let cut=draw(&p,2,"DELETE id=5\nDELETE id=2");
        let hints=card(&cut).repair_planscript_hints;
        let script=hints.iter().find(|h| h.contains("RISER at=")).unwrap();
        assert!(script.contains("중층") && script.contains("to=4"));
        let repaired=reopen(&draw(&cut,0,script));
        assert_eq!(pairs(&repaired),[(2,4)]);
        for mut q in [leg(&repaired,kind,2,1),draw(&repaired,1,&format!("RISER at=(500,{y}) kind={kind} to=2"))] {
            for _ in 0..2 {
                q.elements.reverse();
                q=reopen(&q);
                assert_eq!(q.elements.len(),4);
                assert!(!card(&q).repair_planscript_hints.iter().any(|s|s.contains("DELETE")));
                let mut ids=riser_links(&q).iter().map(|l|(l.lower,l.upper,l.len_mm as i32)).collect::<Vec<_>>();
                ids.sort_unstable();
                assert_eq!(ids,[(4,6,3900),(6,3,4200)]);
                assert_eq!(q.get(4).unwrap().level,1);
                assert!(gaps(&q).is_empty());
                let lost=draw(&q,2,"DELETE id=4");
                let fixes=card(&lost).repair_planscript_hints;
                let cmd=fixes.iter().find(|s|s.contains("RISER at=")).unwrap();
                assert!(cmd.contains("B동 1F") && cmd.contains("to=2"),"{cmd}");
                assert_eq!(pairs(&reopen(&draw(&lost,0,cmd))),[(1,2),(2,4)]);
                // Legacy duplicates have no proof of which ID to discard.
                let old=leg(&q,kind,1,1);
                assert!(card(&old).defects.iter().any(|d|d.code=="ARCH_DUPLICATE" && d.suggested_planscript.is_none()));
            }
        }
    }
}

#[test]
fn a_direct_riser_needs_one_column_and_an_unambiguous_landing() {
    use crate::mepeng::{RiserKind,create_vertical_riser};
    for swap in [false,true] {
        for (from,to) in [(2,9),(9,2),(2,99),(0,4),(4,0)] {
            let mut p=towers();
            if swap {p.levels.swap(0,1);}
            if swap && (to==0 || from==0) {continue;}
            let before=serde_json::to_vec(&p).unwrap();
            let r=create_vertical_riser(&mut p,RiserKind::DuctSupply,500.,500.,from,to);
            assert!(r.conflict.is_some() && r.ids.is_empty());
            assert_eq!(serde_json::to_vec(&p).unwrap(),before);
            assert_eq!(crate::planscript::preview_script(&p,from,&format!("RISER at=(500,500) kind=DUCT to={to}")).err_count,1);
        }
    }
    let p=leg(&leg(&towers(),"DUCT",2,2),"DUCT",3,3);
    let p=draw(&p,4,"RISER at=(500,549) kind=DUCT to=4\nRISER at=(500,451) kind=DUCT to=4");
    let bad=crate::planscript::preview_script(&p,2,"RISER at=(500,500) kind=DUCT to=4");
    assert_eq!(bad.err_count,1);
    assert!(bad.delta.is_empty());
    assert!(bad.outcomes[0].message.contains("후보"));
    let mut unique=draw(&p,4,"DELETE id=4\nRISER at=(500,450) kind=DUCT to=4");
    for _ in 0..2 {
        unique.elements.reverse();
        let q = leg(&unique,"DUCT",2,4);
        assert_eq!(q.elements.len(),4);
        assert_eq!(riser_links(&q).iter().map(|l| (l.lower,l.upper)).collect::<Vec<_>>(),[(1,3)]);
    }
}

#[test]
fn stacked_risers_keep_the_warning_and_the_original_paths() {
    let kind = "PIPE sys=fire";
    let p = floors(&[("A동 1F",0.),("중층",3900.),("A동 2F",7800.)]);
    let upper = leg(&p,kind,2,2);
    let one = draw(&upper,1,"RISER at=(499,500) kind=PIPE sys=fire to=2");
    let two = draw(&towers(),0,"RISER at=(500,500) kind=PIPE sys=fire dn=15 to=2\n\
        RISER at=(513,513) kind=PIPE sys=fire dn=15 to=2\n\
        MOVE id=2 dx=20 dy=20\nMOVE id=4 dx=22 dy=22");
    let links = |p:&Project| riser_links(p).into_iter().map(|l|(l.lower,l.upper,l.len_mm as i32)).collect::<Vec<_>>();
    let mm = |p:&Project| p.elements.iter().filter_map(|e|e.ends()).map(|(a,b)|a.dist(b) as i32).sum::<i32>();
    for (mut p, overlap) in [(one,199),(two,187)] {
        for reversed in [false,true] {
            if reversed { p.elements.reverse(); }
            let card = crate::autobim::score_with_table(&p,&Default::default());
            let d = card.defects.iter().find(|d| d.code=="MEP_STACKED_RUN").unwrap();
            assert!(d.message.contains(&format!("{overlap} mm")));
            assert!(d.suggested_planscript.is_none());
            assert!(!card.repair_planscript_hints.iter().any(|s|s.contains("DELETE")));
            // Apply the old order-dependent advice as a negative control.
            let lost = draw(&p,0,if reversed {"DELETE id=1"} else {"DELETE id=3"});
            assert_eq!(mm(&p)-mm(&lost),200);
            if overlap==199 {
                assert_eq!(links(&p),[(2,3,3900)]);
                assert_eq!(links(&lost),[(2,if reversed {3} else {1},3900)]);
            } else {
                assert!(links(&p).is_empty());
                assert_eq!(links(&lost),[(if reversed {3} else {1},2,3900)]);
            }
        }
    }
    let mut parallel = draw(&towers(),0,"RISER at=(500,500) kind=PIPE sys=fire dn=15 to=2\n\
        RISER at=(500,560) kind=PIPE sys=fire dn=15 to=2\n\
        MOVE id=2 dy=35\nMOVE id=4 dy=35");
    for _ in 0..2 {
        let card = crate::autobim::score_with_table(&parallel,&Default::default());
        assert!(!card.repair_planscript_hints.iter().any(|s|s.contains("DELETE")));
        let mut edges = links(&parallel);
        edges.sort_unstable();
        assert_eq!(edges,[(1,2,3900),(3,4,3900)]);
        parallel.elements.reverse();
    }
}

#[test]
fn stacked_runs_can_only_offer_to_remove_an_interchangeable_copy() {
    let base = draw(&towers(),0,"PIPE from=(0,0) to=(2000,0) z=1950 dn=100 sys=fire");
    for (other,copy) in [
        ("PIPE from=(0,0) to=(2000,0) z=1950 dn=100 sys=fire",true),
        ("PIPE from=(2000,0) to=(0,0) z=1950 dn=100 sys=fire",true),
        ("PIPE from=(0,49) to=(2000,49) z=1950 dn=100 sys=fire",false),
        ("PIPE from=(500,0) to=(2500,0) z=1950 dn=100 sys=fire",false),
        ("PIPE from=(0,0) to=(2000,0) z=1950 dn=80 sys=fire",false),
        ("PIPE from=(0,0) to=(2000,0) z=1960 dn=100 sys=fire",false),
        ("PIPE from=(0,0) to=(2000,0) z=1950 dn=100 sys=fire mark=branch",false),
    ] {
        let mut p = draw(&base,0,other);
        for _ in 0..2 {
            let card = crate::autobim::score_with_table(&p,&Default::default());
            assert!(card.defects.iter().any(|d|d.code=="MEP_STACKED_RUN"));
            let hints: Vec<_> = card.repair_planscript_hints.iter().filter(|s|s.contains("DELETE")).collect();
            if copy {
                assert_eq!(hints.len(),1);
                assert_eq!(hints[0],"DELETE id=2");
                let fixed = draw(&p,0,hints[0]);
                assert_eq!(serde_json::to_vec(&fixed.elements).unwrap(),serde_json::to_vec(&base.elements).unwrap());
            } else {
                assert!(hints.is_empty(),"{other} {hints:?}");
            }
            p.elements.reverse();
        }
    }
    let p = draw(&base,0,"PIPE from=(0,0) to=(2000,0) z=1950 dn=100 sys=fire");
    let mut pinned = p.clone();
    let marker = pinned.add(0,crate::model::Kind::Text {p:crate::model::p2(0.,0.),s:"BWO".into(),size:2.5});
    for (note,want) in [("BWO wall=#9 svc=#2",Some("DELETE id=1")),("BWO wall=#9 svc=#1,#2",None)] {
        pinned.get_mut(marker).unwrap().note=note.into();
        let card=crate::autobim::score_with_table(&pinned,&Default::default());
        let stacked=card.defects.iter().find(|d| d.code=="MEP_STACKED_RUN").unwrap();
        assert_eq!(stacked.suggested_planscript.as_deref(),want);
    }
}
