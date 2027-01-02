//! Multi-storey regressions from the 2i independent checks.
use crate::model::{p2, Kind, Level, Project};
use crate::mepnet::{riser_groups, riser_links, riser_gaps};

fn floors(names: &[(&str, f32)]) -> Project {
    let mut p = Project::blank();
    p.levels = names.iter().map(|&(name, elev)| Level { name: name.into(), elev, height: 3900.0 }).collect();
    p.make_default_views();
    p
}

fn draw(p: &Project, level: usize, code: &str) -> Project {
    let r = crate::planscript::preview_script(p, level, code);
    assert_eq!(r.err_count, 0, "{code}: {:?}", r.outcomes.iter().map(|x| &x.message).collect::<Vec<_>>());
    r.proj
}

fn reopen(p: &Project) -> Project {
    serde_json::from_slice(&serde_json::to_vec(p).unwrap()).unwrap()
}

#[test]
fn asymmetric_towers_keep_their_own_storeys() {
    for dz in [0.0, 300.0, 1950.0] {
        let ls = [("A 1F", 0.0), ("A 2F", 3900.0), ("B 1F", dz), ("B 2F", 3900.0+dz), ("B 3F", 7800.0+dz)];
        for order in [[0,1,2,3,4], [4,3,2,1,0], [3,1,4,0,2]] {
            let p = floors(&order.map(|n| ls[n]));
            let index = |k| order.iter().position(|&n| n == k).unwrap();
            for (k, expected) in [(0, vec![0,1]), (2,vec![2,3,4])] {
                let q = reopen(&draw(&p,index(k),"SHAFT pos=(0,0)"));
                for n in 0..5 {
                    assert_eq!(q.elements.iter().filter(|e| e.level == index(n) && e.note.starts_with("RISER ")).count(),
                        if expected.contains(&n) { 6 } else { 0 }, "{order:?} {k} {n}");
                }
            }
            let mut q = p.clone();
            crate::autobim::prepare_levels(&mut q, index(0), 3, 3900.0, false).unwrap();
            assert_eq!(q.levels.len(),6);
            assert_eq!((q.levels[5].name.as_str(), q.levels[5].elev), ("A 3F",7800.0));
            assert_eq!(q.next_name_from(index(4)), "B 4F");
        }
    }
}

#[test]
fn extending_a_short_tower_keeps_its_prefix() {
    let p = floors(&[("A 1F",0.0),("A 2F",3900.0),("B 1F",300.0),("B 2F",4200.0)]);
    let q = draw(&p,2,"SHAFT pos=(0,0) levels=4");
    assert_eq!(q.levels[4].name,"B 3F");
    assert_eq!(q.levels[5].name,"B 4F");
    assert_eq!(q.levels[5].elev,12000.0);
    assert_eq!(q.next_name_from(5),"B 5F");
    let b = floors(&[("B 2F",-7800.0),("B 1F",-3900.0),("1F",0.0)]);
    assert_eq!(b.storey_tags(),["B2","B1","1"]);
}

#[test]
fn old_riser_tags_cannot_flip_the_outer_end() {
    use crate::model::PipeSys;
    for dx in [-200.0,-150.0,-149.0,-100.0,-51.0,-50.0,49.0,51.0] {
        let mut p = floors(&[("1F",0.0),("2F",3900.0),("3F",7800.0)]);
        for level in 0..3 {
            let x = if level==1 {300.0+dx} else {300.0};
            let id=p.add(level,Kind::Pipe{a:p2(x+200.0,0.0),b:p2(x,0.0),dia:150.0,z:2950.0,sys:PipeSys::Fire});
            p.get_mut(id).unwrap().note="RISER 1F->3F FP OUT=300.0,0.0 HEADS=426 FZ=1".into();
        }
        let q = reopen(&p);
        assert_eq!(riser_links(&q).len(), if dx.abs()<=50.0 {2} else {0}, "{dx}");
        let g = riser_groups(&q);
        assert_eq!(g.iter().flat_map(|g| &g.stubs).find(|s| s.level==1).unwrap().at.x,300.0+dx);
    }
}

#[test]
fn shared_landing_does_not_extend_a_terminated_branch() {
    for (class,main) in [("PIPE sys=fire","PIPE from=(200,0) to=(200,3000) z=1950 dn=100 sys=fire"),
                         ("DUCT","DUCT from=(200,0) to=(200,3000) z=2600 w=400 h=300"),
                         ("TRAY","TRAY from=(200,0) to=(200,3000) z=2600 w=400 h=100")] {
        let p = floors(&[("A동 1F",0.0),("B동 1F",0.0),("중층",3900.0),("A동 2F",7800.0),
            ("B동 2F",8100.0),("A동 3F",11700.0),("B동 3F",12000.0),("A동 4F",15600.0),
            ("B동 4F",15900.0),("옥상",19800.0)]);
        let p=draw(&p,0,&format!("RISER at=(0,0) kind={class} to=2"));
        let p=draw(&p,2,&format!("{main}\nRISER at=(0,3000) kind={class} to=8"));
        let mut q=draw(&p,8,&format!("RISER at=(0,3000) kind={class} to=9"));
        for _ in 0..2 {
            q.elements.reverse();
            let groups=riser_groups(&q);
            assert_eq!(groups.len(),1,"{class}");
            assert_eq!(riser_links(&q).len(),5);
            let gaps=riser_gaps(&q,&groups,5.0,&[]);
            assert!(gaps.is_empty(),"{class} {gaps:?}");
            let card=crate::autobim::score_with_table(&q,&Default::default());
            assert!(!card.defects.iter().any(|d|d.code=="RISER_NOT_CONTINUED" || d.message.contains("RISER at=")));
        }
        q.elements.retain(|e| e.level!=6);
        let gaps=riser_gaps(&q,&riser_groups(&q),5.0,&[]);
        assert!(gaps.iter().any(|g|g.level==6 && g.at==p2(0.0,3000.0)), "{class} {gaps:?}");
        assert!(!gaps.iter().any(|g| [3,5,7].contains(&g.level)), "{class} {gaps:?}");
    }
}

#[test]
fn offsets_in_a_tray_feeder_are_not_free() {
    for (moves, end) in [(0,130), (0,145),(1,130),(1,145),(2,130)] {
        let mut p=floors(&[("1F",0.0),("2F",3900.0),("3F",7800.0),("4F",11700.0)]);
        let last=if moves==2 {3}else{2};
        p=draw(&p,0,"PANEL pos=(200,1700) w=400 d=300\nTRAY from=(200,0) to=(200,1600) w=400 h=100 z=2600");
        let mut x=0;
        for j in 0..last {
            if j>0 && moves>0 {
                p=draw(&p,j,&format!("TRAY from=({},0) to=({},0) w=400 h=100 z=2600",x+200,x+20000));
                x+=20000;
            }
            p=draw(&p,j,&format!("RISER at=({x},0) kind=TRAY to={}",j+1));
        }
        p=draw(&p,last,&format!("TRAY from=({},0) to=({},0) w=400 h=100 z=2600",x+200,x+200+1000*end));
        for e in &mut p.elements { if let Kind::Tray{z,..}=&mut e.kind {*z=2600.0;} }
        for reverse in [false,true] {
            if reverse {
                p.elements.reverse();
                for e in &mut p.elements { if let Kind::Tray {a,b,..}=&mut e.kind {
                    if !e.note.starts_with("RISER ") {std::mem::swap(a,b);}
                }}
            }
            let report=crate::mepeng::analyze_cable_trays(&reopen(&p),&Default::default());
            let row=report.rows.iter().find(|r|r.length_m>100.0).unwrap();
            // W3: both riser stubs count 0.2 m; the one inside the 400 mm panel tray was free in the
            // old tray graph and keeps its real length in pipe_graph (one graph for trays and loads)
            let path=1.6 + 3.9*last as f32 + moves as f32*20.0 + 0.4 + end as f32;
            assert!((row.feeder_len_m-path).abs()<0.001, "{moves} {end} {} vs {path}",row.feeder_len_m);
            // 4C W6: no drop of its own (was sqrt3 x 63 A x 1.15 ohm/km x path / 380 V); no load, no circuit
            assert!(row.worst_circuit.is_none());
        }
    }
}

#[test]
fn fire_branch_sizes_for_the_more_loaded_side() {
    let p=floors(&[("1F",0.0),("2F",3900.0)]);
    let p=draw(&p,0,"PIPE from=(200,0) to=(20200,0) z=1950 dn=150 sys=fire\nRISER at=(0,0) kind=PIPE sys=fire to=0");
    let mut p=draw(&p,1,"PIPE from=(20200,0) to=(30200,0) z=1950 dn=100 sys=fire");
    for k in 0..34 {p.add(1,Kind::Sprinkler{p:p2(20700.0+250.0*k as f32,0.0),z:2150.0});}
    let p=draw(&p,0,"RISER at=(20000,0) kind=PIPE sys=fire to=1 dn=25");
    let g=riser_groups(&p);
    assert_eq!(g.len(),1);
    assert_eq!(g[0].stubs.iter().map(|s|s.carried).collect::<Vec<_>>(),[17.0,34.0,34.0]);
    let c=crate::autobim::score_with_table(&p,&Default::default());
    for id in [38,39] {
        let d=c.defects.iter().find(|d|d.code=="RISER_UNDERSIZED" && d.element_ids==[id]).unwrap();
        assert_eq!(d.position_mm,Some([20000.0,0.0]));
        assert!(d.message.contains("필요 DN80")&&d.message.contains("헤드 34개"));
    }
}

#[test]
fn independent_same_system_pipe_can_block_a_riser() {
    let p=floors(&[("1F",0.0),("2F",3900.0),("3F",7800.0)]);
    let p=draw(&p,0,"RISER at=(0,0) kind=PIPE sys=fire to=2 dn=100");
    for sys in ["fire","cw"] {
        let q=draw(&p,1,&format!("PIPE from=(30,-800) to=(30,800) z=600 dn=50 sys={sys}"));
        assert_eq!(riser_gaps(&q,&riser_groups(&q),5.0,&[]).len(),1,"{sys}");
    }
    let q=draw(&p,1,"PIPE from=(200,0) to=(-800,0) z=1950 dn=50 sys=fire");
    assert!(riser_gaps(&q,&riser_groups(&q),5.0,&[]).is_empty());
}

#[test]
fn duplicate_storey_names_do_not_alias_schedule_tasks() {
    let mut p=floors(&[("1F",0.0),("2F",3900.0),("1F",12000.0),("2F",15900.0)]);
    for l in 0..4 {
        p=draw(&p,l,"DUCT from=(0,0) to=(4000,0) w=400 h=300 z=2600\nTRAY from=(0,1000) to=(4000,1000) w=400 h=100 z=2600");
    }
    let q=crate::kestimate::build_project_4d_schedule(&p);
    let mut keys=std::collections::BTreeMap::new();
    for task in &q.tasks {
        if let Some(id)=&task.predecessor {assert_eq!(keys.get(id),Some(&task.level));}
        assert!(keys.insert(task.task_id.clone(),task.level).is_none());
    }
    assert!(keys.len()>=8);
}

#[test]
fn shared_roof_is_not_an_empty_storey_in_a_short_tower() {
    let mut p=floors(&[("A동 1F",0.0),("A동 2F",3900.0),("B동 1F",0.0),("B동 2F",3900.0),("B동 3F",7800.0),("옥상",11700.0)]);
    crate::autobim::prepare_levels(&mut p,0,3,3900.0,false).unwrap();
    assert_eq!(p.levels.len(),7);
    assert_eq!((p.levels[6].name.as_str(),p.levels[6].elev),("A동 3F",7800.0));
    assert_eq!(p.storeys_up(0,4).0,[0,1,6,5]);
}

#[test]
fn branches_at_a_shared_storey_need_a_destination() {
    let p = floors(&[("지하1층",-3900.0),("A동 1F",0.0),("A동 2F",3900.0),
        ("B동 1F",300.0),("B동 2F",4200.0),("옥상",8100.0)]);
    let b = draw(&p,3,"RISER at=(500,500) kind=PIPE sys=fire to=4");
    let card = crate::autobim::score_with_table(&b, &Default::default());
    let d = card.defects.iter().find(|d| d.code=="RISER_NOT_CONTINUED").unwrap();
    let cmd = d.message.split_once(": ").unwrap().1;
    assert!(cmd.contains("to=3"),"{cmd}");
    let q = draw(&b,0,cmd);
    assert_eq!(riser_links(&q).len(),2);
    assert!(riser_gaps(&q,&riser_groups(&q),5.0,&[]).is_empty());
    let q=draw(&q,1,"RISER at=(500,500) kind=PIPE sys=fire to=2");
    assert_eq!(riser_links(&q).len(),3);
    let shared=q.elements.iter().find(|e|e.level==0).unwrap().id;
    let mut q=reopen(&q);
    for _ in 0..2 {
        q.elements.reverse();
        let links=riser_links(&q);
        let lk=links.iter().find(|l| l.lower==shared).unwrap();
        assert_eq!(q.get(lk.upper).unwrap().level,3);
    }
    // Without provenance neither tower may silently become the destination.
    q.get_mut(shared).unwrap().note="RISER unknown OUT=500,500 END=A".into();
    assert_eq!(riser_links(&q).len(),2);
    assert!(!riser_links(&q).iter().any(|l| l.lower==shared));
}

#[test]
fn old_interactive_and_unknown_stubs_do_not_guess_by_distance() {
    let a=p2(100.0,0.0);
    let b=p2(300.0,0.0);
    for name in ["소화","급기 덕트 입상","Fire Protection","Cable Tray Riser"] {
        let note=format!("RISER 1F->2F {name} OUT=300,0");
        assert_eq!(crate::mepnet::riser_end(&note,a,b),Some(a));
    }
    let mut p=floors(&[("1F",0.0)]);
    let id=p.add(0,Kind::Tray{a:b,b:a,w:300.0,h:100.0,z:2600.0,sys:crate::model::TraySys::Power});
    let e=p.get_mut(id).unwrap();
    e.note="RISER 1F->3F TRAY OUT=300.0,0.0".into();
    e.mark=format!("R-{id}");
    assert_eq!(crate::mepnet::outer_end(e,b,a),Some(a));
    assert_eq!(crate::mepnet::riser_start(e,b,a),Some(b));
    e.note="RISER ? OUT=285,0".into();
    assert_eq!(crate::mepnet::riser_start(e,b,a),None);
    assert_eq!(crate::mepnet::riser_end("RISER ? OUT=285,0",a,b),None);
    assert_eq!(crate::mepnet::riser_end("RISER ? OUT=100,0 END=B",a,b),Some(b));
}

#[test]
fn fractional_fire_heads_are_not_rounded_down() {
    for count in [1,5] {
        let p=floors(&[("1F",0.0)]);
        let mut q=draw(&p,0,"PIPE from=(200,0) to=(20000,0) z=1950 dn=150 sys=fire\nRISER at=(0,0) kind=PIPE sys=fire to=0 dn=10\nRISER at=(20000,0) kind=PIPE sys=fire to=0 dn=10");
        for k in 0..count { q.add(0,Kind::Sprinkler{p:p2(700.0+250.0*k as f32,0.0),z:2150.0}); }
        let card=crate::autobim::score_with_table(&q,&Default::default());
        let msgs:Vec<_>=card.defects.iter().filter(|d|d.code=="RISER_UNDERSIZED").collect();
        assert_eq!(msgs.len(),2,"{:?}",card.defects);
        assert!(msgs.iter().all(|d|d.message.contains(&format!("헤드 {}개",count as f32*0.5))));
    }
}

#[test]
fn tray_rises_count_in_both_directions_and_require_a_panel() {
    for descending in [true,false] {
        let mut p=floors(&[("1F",0.0),("2F",3900.0),("3F",8100.0)]);
        let (first,last)=if descending {(2,0)}else{(0,2)};
        p=draw(&p,first,"PANEL pos=(200,1700) w=400 d=300\nTRAY from=(200,0) to=(200,1600) w=400 h=100 z=2600\nRISER at=(0,0) kind=TRAY to=1");
        p=draw(&p,1,&format!("TRAY from=(200,0) to=(20000,0) w=400 h=100 z=2600\nRISER at=(20000,0) kind=TRAY to={last}"));
        p=draw(&p,last,"TRAY from=(20200,0) to=(150200,0) w=400 h=100 z=2600");
        for e in &mut p.elements { if let Kind::Tray{z,..}=&mut e.kind {*z=2600.0;} }
        for panel in [true,false] {
            if !panel {p.elements.retain(|e| !matches!(e.kind,Kind::Panel{..}));}
            let report=crate::mepeng::analyze_cable_trays(&p,&Default::default());
            let row=report.rows.iter().find(|r|r.length_m>100.0).unwrap();
            let feeder=p.elements.iter().find(|e|e.level==last && e.note.starts_with("RISER ")).unwrap().id;
            assert_eq!(row.panel_id,panel.then_some(feeder));
            // W3: both riser stubs count 0.2 m; the one inside the 400 mm panel tray was free in the
            // old tray graph and keeps its real length in pipe_graph (one graph for trays and loads)
            let length=1.6+8.1+20.0+0.4+130.0;
            assert!((row.feeder_len_m-length).abs()<0.001,"{:?} {length}",row);
            // 4C W6: was sqrt3 x 63 A x 1.15 ohm/km x length / 380 V; no load, no circuit
            assert!(row.worst_circuit.is_none());
        }
    }
}

#[test]
fn fix_an_isolated_gap_uses_both_matching_neighbours() {
    use crate::model::PipeSys;
    let mut p=floors(&[("1F",0.0),("2F",3900.0),("3F",7800.0)]);
    for level in [0,2] {
        let id=p.add(level,Kind::Pipe{a:p2(900.0,6200.0),b:p2(900.0,6400.0),dia:80.0,z:2600.0,sys:PipeSys::HwSupply});
        p.get_mut(id).unwrap().note="RISER 1F->3F HW-S OUT=900.0,6400.0 Q=395.7LPM ZONE=1".into();
    }
    let card=crate::autobim::score_with_table(&p,&Default::default());
    let d=card.defects.iter().find(|d|d.code=="RISER_NOT_CONTINUED" && d.level==1).unwrap();
    let cmd=d.message.split_once(": ").unwrap().1;
    let q=reopen(&draw(&p,1,cmd));
    let e=q.elements.iter().find(|e|e.level==1).unwrap();
    assert!(matches!(e.kind, Kind::Pipe {a,b,z:2600.0,..} if a==p2(900.0,6400.0)&&b==p2(900.0,6200.0)));
    assert_eq!(riser_links(&q).len(),2);
    assert!(riser_gaps(&q,&riser_groups(&q),5.0,&[]).is_empty());
    if let Kind::Pipe{z,..}=&mut p.elements[1].kind {*z=2700.0;}
    let q=draw(&p,1,cmd);
    assert!(matches!(q.elements.last().unwrap().kind,Kind::Pipe{z:1950.0,..}));
}

#[test]
fn storey_labels_and_ceiling_defects_use_real_names() {
    let p=floors(&[("1F\n주차",0.0),("2F",3900.0),("B1",-3900.0)]);
    assert_eq!(crate::bimcheck::storeys_label(&p,&(0..1).into()),"1F 주차");
    assert_eq!(reopen(&p).levels[0].name,"1F\n주차");
    let q=draw(&p,2,"LIGHT pos=(0,0,2000)");
    let c=crate::autobim::score_with_table(&q,&Default::default());
    assert!(c.defects.iter().any(|d|d.level==2 && d.code=="CEILING_LOW" && d.message.starts_with("B1 ")), "{:?}",c.defects);
}

#[test]
fn three_towers_keep_the_start_across_a_common_landing() {
    let p=floors(&[("A동 1F",0.0),("B동 1F",300.0),("C동 1F",500.0),("중층",4400.0),
        ("C동 2F",8900.0),("A동 2F",8300.0),("B동 2F",8600.0)]);
    for (start,top) in [(0,5),(1,6),(2,4)] {
        assert_eq!(p.storeys_up(start,3).0,[start,3,top]);
        let q=draw(&p,start,&format!("RISER at=(0,0) to={top} sys=fire"));
        assert_eq!(riser_links(&q).len(),2);
        assert!(riser_gaps(&q,&riser_groups(&q),5.0,&[]).is_empty());
    }
    assert_eq!(p.storeys_up(3,2).0,[3]);
    assert!(crate::autobim::prepare_levels(&mut p.clone(),3,2,3900.0,false).is_err());
}

#[path = "props2k_tests.rs"]
mod props2k_tests;
