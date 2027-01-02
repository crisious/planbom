//! Independent geometry and load checks for the 2i regression inputs.
use crate::model::{p2, DuctSys, Kind, Level, Project};
use crate::mepnet::{riser_groups, riser_links};
use crate::bimcheck::{BimCheckConfig, BimScorecard};

fn floors(spec: &[(&str, f32)]) -> Project {
    let mut p = Project::blank();
    p.levels = spec.iter().map(|&(name, elev)| Level { name: name.into(), elev, height: 3900.0 }).collect();
    p.make_default_views();
    p
}

fn draw(p: &Project, l: usize, text: &str) -> Project {
    let v = crate::planscript::preview_script(p, l, text);
    assert!(v.proj.elements.len() >= p.elements.len());
    v.proj
}

fn score(p: &Project) -> BimScorecard {
    crate::autobim::score_with_table(p, &BimCheckConfig::default())
}

fn levels(p: &Project) -> Vec<usize> {
    p.elements.iter().filter(|e| e.note.starts_with("RISER ")).map(|e| e.level).collect()
}

fn blocked(p: &Project, l: usize) -> usize {
    score(p).defects.iter().filter(|d| d.code == "RISER_BLOCKED" && d.level == l &&
        d.severity == crate::bimcheck::DefectSeverity::Warning).count()
}

#[test]
fn n1_building_and_floor_markers() {
    for (a,b,c) in [("Tower B 1F","Tower B 2F","Tower B 3F"),("Tower A Level 1","Tower A Level 2","Tower A Level 3")] {
        let p = floors(&[(a,0.0),(b,3900.0)]);
        assert_eq!(p.next_name_from(1),c);
        assert_eq!(p.storey_tags(),["1","2"]);
        assert_eq!(p.storey_head(0).as_deref(),Some(&a[..7]));
    }
    let b = floors(&[("B 1F",-3900.0),("1F",0.0)]);
    assert_eq!(b.storey_tags(),["B1","1"]);
    for offset in [0.0,300.0] {
        let p = floors(&[("A 1F",0.0),("A 2F",3900.0),("B 1F",offset),("B 2F",3900.0+offset)]);
        for i in [0,2] {
            assert_eq!(levels(&draw(&p,i,"RISER at=(0,0) kind=PIPE sys=fire")),[i,i+1]);
        }
        assert_eq!(p.next_name_from(3),"B 3F");
    }
}

#[test]
fn n2_mezzanine_riser() {
    let mut p = floors(&[("본관 1층",0.0),("본관 중2층",2400.0),("본관 2층",3900.0),("본관 3층",7800.0)]);
    p.levels[1].height=1500.0;
    let p = draw(&p,0,"RISER at=(0,0) kind=PIPE sys=fire to=2");
    assert_eq!(levels(&p),[0,1,2]);
    let q = draw(&p,1,"PIPE from=(0,-1000) to=(0,1000) z=300 dn=100 sys=cw");
    assert_eq!(score(&q).defects.iter().filter(|d|d.code=="RISER_BLOCKED" && d.level==1 && d.severity==crate::bimcheck::DefectSeverity::Critical).count(),1);
}

#[test]
fn n3_shaft_defaults_to_one_building() {
    let p = floors(&[("A동 1F",0.0),("A동 2F",3900.0),("B동 1F",0.0),("B동 2F",3900.0)]);
    for i in [0,2] {
        let q = draw(&p,i,"SHAFT pos=(0,0)");
        assert_eq!(q.levels.len(),4);
        for k in 0..4 {
            assert_eq!(levels(&q).iter().filter(|&&l| l==k).count(), if (i..=i+1).contains(&k) {6} else {0});
        }
    }
    let p = floors(&[("지하1층",-3900.0),("A동 1F",0.0),("A동 2F",3900.0),("B동 1F",0.0),("B동 2F",3900.0),("옥상",7800.0)]);
    for (from,to) in [(0,5),(1,4)] {
        assert!(levels(&draw(&p,from,&format!("RISER at=(0,0) kind=PIPE sys=fire to={to}"))).is_empty());
    }
    assert_eq!(levels(&draw(&p,0,"RISER at=(0,0) kind=PIPE sys=fire to=4")),[0,3,4]);
}

fn three() -> Project { floors(&[("1F",0.0),("2F",3900.0),("3F",7800.0)]) }

#[test]
fn g2_parallel_intakes() {
    for order in [[0,3000],[3000,0]] {
        let mut p=three();
        for l in 0..2 {
            p=draw(&p,l,"PIPE from=(200,0) to=(200,3000) z=1950 dn=100 sys=fire");
        }
        for y in order {
            p=draw(&p,0,&format!("RISER at=(0,{y}) kind=PIPE sys=fire to=1"));
        }
        assert_eq!(riser_groups(&p).len(),1);
        assert_eq!(blocked(&p,0),0);
        let q=draw(&p,0,"COLUMN p=(0,3000) w=250 d=250 h=1200");
        assert_eq!(blocked(&q,0),1);
        assert_eq!(blocked(&draw(&q,0,"COLUMN p=(0,0) w=250 d=250 h=1200"),0),2);
    }
}

#[test]
fn g3_moved_stubs_use_real_endpoints() {
    let p=draw(&three(),0,"RISER at=(0,0) kind=PIPE sys=fire to=2");
    let id=p.elements.iter().find(|e|e.level==1).unwrap().id;
    for dx in [49i32,50,51,60,-500] {
        let mut q=draw(&p,1,&format!("MOVE id={id} dx={dx}"));
        let n=if dx.abs()<=50 {2} else {0};
        let links=riser_links(&q);
        assert_eq!(links.len(),n);
        assert_eq!(links.iter().map(|l|l.len_mm).sum::<f32>(),n as f32*3900.0);
        assert_eq!(crate::mepnet::tie_in_out(&q.get(id).unwrap().note),Some(p2(dx as f32,0.0)));
        q.get_mut(id).unwrap().note=p.get(id).unwrap().note.clone();
        assert_eq!(riser_links(&q).len(),n);
    }
}

#[test]
fn g4_only_joined_equipment_is_exempt() {
    for sys in ["cw","fire"] {
        let p=draw(&three(),0,&format!("RISER at=(0,0) kind=PIPE sys={sys} dn=100 to=2"));
        let fan=draw(&p,1,"EQUIP type=fan pos=(-185,0) w=300 d=300 h=1200");
        assert_eq!(blocked(&fan,1),1);
        let fan=draw(&p,1,"EQUIP type=fan pos=(0,0) w=300 d=300 h=1200");
        assert_eq!(blocked(&fan,1),1,"{sys} unrelated fan over the inlet");
        let outside=draw(&p,1,"EQUIP type=pump pos=(-185,0) w=300 d=300 h=1200");
        assert_eq!(blocked(&outside,1),1,"{sys} pump near the outdoor end only");
        let pump=draw(&p,1,"EQUIP type=pump pos=(200,0) w=600 d=600 h=1200");
        assert_eq!(blocked(&pump,1),0);
    }
}

#[test]
fn g6_parallel_duct_loads() {
    for n in [2,1] {
        let mut p=floors(&[("B1",-3900.0),("1F",0.0),("2F",3900.0),("3F",7800.0),("RF",11700.0)]);
        for y in [0,3000].into_iter().take(n) {
            p=draw(&p,0,&format!("RISER at=(0,{y}) kind=DUCT to=4"));
        }
        for l in 0..=4 {
            if n==2 {p=draw(&p,l,"DUCT from=(200,3000) to=(200,0) z=1950 w=1000 h=500");}
            if (1..=3).contains(&l) {
                p=draw(&p,l,"DUCT from=(200,0) to=(6000,0) z=1950 w=1000 h=500\nTERMINAL pos=(6000,0,1700) size=450 flow=3000 sys=sa");
            }
        }
        p=draw(&p,4,"DUCT from=(200,0) to=(200,-6000) z=1950 w=1000 h=500\nEQUIP pos=(200,-6600) type=ahu w=1200 d=1200 h=1500");
        let roof:Vec<_>=p.elements.iter().filter(|e|e.level==4&&e.note.starts_with("RISER ")).map(|e|e.id).collect();
        assert_eq!(roof.len(),n);
        let af=crate::airflow::compute(&p,&Default::default());
        let q=draw(&p,1,"AUTOSIZE level=all");
        let again=draw(&q,1,"AUTOSIZE level=all");
        for id in roof {
            let a=af.ducts.iter().find(|r|r.id==id).unwrap();
            let flow=9000.0/n as f64;
            assert_eq!(a.flow,flow);
            assert!((a.v-flow/3600.0/0.12).abs()<0.01);
            assert!((a.r-if n==2 {3.30} else {12.44}).abs()<0.01);
            for m in [&q,&again] {
                let Kind::Duct{w,h,..}=m.get(id).unwrap().kind else {panic!()};
                assert_eq!((w,h),if n==2 {(700.0,300.0)} else {(1000.0,350.0)});
            }
        }
    }
}

#[test]
fn r1_diffuser_used_once() {
    let p=floors(&[("1F",0.0),("B1",-3900.0),("2F",3900.0),("3F",7800.0)]);
    let mut b=crate::brief::parse_brief_bytes(br#"{"preset":"office","level":0,"levels":1,"corridor_mm":1200,"floor_height_mm":3900}"#).unwrap();
    b.base=Some(crate::brief::BriefBase::Current);
    let p=crate::autobim::run_autonomous_bim_loop(&p,&b,&crate::autobim::AutoBimConfig{offline_mode:true,..Default::default()},None).project;
    let missing=|p:&Project|score(p).defects.iter().filter(|d|d.code=="FIXTURE_NO_ROOM").map(|d|d.measured.clone()).collect::<Vec<_>>();
    assert_eq!(missing(&p),["5개"]);
    let mut p=p;
    let slots=p.run_table.row(0).unwrap().empty_cells.clone();
    for cell in slots.iter().filter(|c| ![6000.,10000.].contains(&c.at[0])) {
        p.add(0,Kind::Terminal{p:p2(cell.at[0],cell.at[1]),size:450.,z:2700.,flow:330.,sys:DuctSys::Supply});
    }
    assert_eq!(missing(&p),["2개"]);
    for x in [7999,8000,8001] {
        let q=draw(&p,0,&format!("TERMINAL pos=({x},8000,2700) size=450 flow=330 sys=sa"));
        assert_eq!(missing(&q),["1개"]);
        let mut r:Project=serde_json::from_slice(&serde_json::to_vec(&q).unwrap()).unwrap();
        assert_eq!(missing(&r),["1개"]);
        r.add(0,Kind::Terminal{p:p2(if x<8000 {10000.0} else {6000.0},8000.0),size:450.0,z:2700.0,flow:330.0,sys:DuctSys::Supply});
        assert!(missing(&r).is_empty());
    }
}

#[test]
fn r2_actual_target_intervals() {
    let mut p=floors(&[("A동 1F",0.0),("A동 2F",3900.0),("B동 1F",0.0),("B동 2F",3900.0),("B동 3F",7800.0),("B동 4F",11700.0)]);
    let allowed=|p:&Project,n,z| {
        let mut b=crate::brief::parse_brief_bytes(format!(r#"{{"level":0,"levels":{n},"floor_height_mm":3900,"ref_obstacles":[[[5000,3000,{z}],[5600,3400,{}]]]}}"#,z+100).as_bytes()).unwrap();
        b.base=Some(crate::brief::BriefBase::Current);
        crate::brief::finish_references(&mut b,None,Some(p)).is_ok()
    };
    for _ in 0..2 {
        for z in [8300,13200,16000] {assert_eq!(allowed(&p,3,z),z==8300);}
        p.push_level_at("B1".into(),-3900.0,3900.0);
    }
    let q=floors(&[("1F",0.0),("2F",7800.0)]);
    assert!(!allowed(&q,2,4200));
    assert!(allowed(&q,2,8200));
}

#[test]
fn storey_identifiers_and_round_trips() {
    let p=floors(&[("5F",0.0),("5F",12000.0)]);
    let q=draw(&p,0,"LEVEL \"5F\" elev=12000\nCOLUMN p=(400,0) w=250 d=250 h=2200");
    assert_eq!(q.elements[0].level,1);
    for name in ["5F",""] {
        let mut q=floors(&[(name,0.0),(name,12000.0)]);
        let n=if name.is_empty(){1}else{3};
        for l in 0..=1 {for i in 0..n {q.add(l,Kind::Column{p:p2(i as f32*3000.0,0.0),w:250.0,d:250.0,h:2500.0});}}
        assert_eq!(crate::openbim::roundtrip_compare(&q).unwrap().matched,2*n);
    }
    let p=floors(&[("1층",0.0),("2층",3900.0),("지하1층",-3900.0)]);
    let q=draw(&p,0,"SHAFT pos=(0,0) levels=2");
    assert_eq!(riser_links(&q).len(),6);
    assert_eq!(levels(&q).into_iter().collect::<std::collections::BTreeSet<_>>(),[0,2].into());
    let p=floors(&[("4F",15600.0),("1F",0.0)]);
    assert_eq!(draw(&p,0,"LEVEL \"5F\"").levels[2].elev,19500.0);
    let p=floors(&[("1F",0.0),("2F",3900.0)]);
    let q=draw(&p,1,"COLUMN p=(400,0) w=250 d=250 h=2200");
    let exported=crate::planscript::export_planscript(&q,None);
    let back=draw(&floors(&[("1F",0.0)]),0,&exported);
    assert_eq!(back.levels.len(),2,"{exported}");
    assert_eq!(back.levels[1].elev,3900.0);
    assert_eq!(floors(&[("1F",0.0),("B",0.0),("C",0.0)]).levels_by_height(),[0,1,2]);
    assert_eq!(floors(&[("기계실",-3900.0),("로비",0.0)]).next_level_name(),"2F");
    assert_eq!(floors(&[("B2",-7800.0),("지하 1층",-3900.0),("1F",0.0),("2층",3900.0)]).storey_tags(),["B2","B1","1","2"]);
    let p=floors(&[("2F",3900.0),("1F",0.0)]);
    let invalid=crate::planscript::preview_script(&p,1,"RISER at=(0,0) kind=PIPE sys=fire to=99 dn=65");
    assert_eq!((invalid.err_count,invalid.proj.elements.len()),(1,0));
    let p=draw(&p,1,"RISER at=(0,0) kind=PIPE sys=fire to=0 dn=65");
    assert_eq!(levels(&p),[1,0]);
    assert!(p.elements.iter().all(|e| matches!(e.kind,Kind::Pipe{dia:65.0,..})));
}

#[test]
fn ahu_room_and_terminal_loads_count_once() {
    // Two AHUs share one room. Compare disjoint and common supply ducts.
    let base=draw(&three(),0,"ROOM a=(0,0) b=(12000,8000) name=Office\nRISER at=(0,1000) kind=PIPE sys=hws to=0\nPIPE from=(200,1000) to=(9500,1000) z=1950 dn=100 sys=hws\nEQUIP type=ahu pos=(500,1000) w=1000 d=1000 h=1200");
    let load=|p:&Project|riser_groups(p).into_iter().find(|g|g.class==crate::mepnet::RunClass::Pipe(crate::model::PipeSys::HwSupply)).unwrap();
    assert!(load(&base).uncounted.as_deref().is_some_and(|x|x.contains("디퓨저 없음")));
    let supply="DUCT from=(500,1000) to=(500,6000) z=3000 w=400 h=300\nTERMINAL pos=(500,6000,2500) flow=600 sys=sa";
    let first=draw(&base,0,supply);
    let expected=crate::hvacload::compute_room_loads(&first)[0].chilled_water_lpm;
    assert!(expected>0.0);
    let two=draw(&first,0,"EQUIP type=ahu pos=(9500,1000) w=1000 d=1000 h=1200\nDUCT from=(9500,1000) to=(9500,6000) z=3000 w=400 h=300\nTERMINAL pos=(9500,6000,2500) flow=600 sys=sa");
    let joined=draw(&two,0,"DUCT from=(500,5000) to=(9500,5000) z=3000 w=400 h=300");
    for p in [&first,&two,&joined] {
        let g=load(p);
        assert!(g.uncounted.is_none(),"{:?}",g.uncounted);
        assert!((g.stubs[0].own-expected).abs()<0.01,"{} != {expected}",g.stubs[0].own);
    }
}

#[test]
fn gaps_use_coordinates_and_real_elevation() {
    let p=floors(&[("101동 1F",0.0),("102동 1F",0.0),("101동 2F",3900.0),("102동 2F",3900.0)]);
    let q=draw(&p,0,"RISER at=(0,0) kind=PIPE sys=fire to=2");
    assert_eq!(levels(&q),[0,2]);
    assert!(crate::mepnet::riser_gaps(&q,&riser_groups(&q),5.0,&[]).is_empty());
    let q=draw(&three(),0,"RISER at=(0,0) kind=PIPE sys=fire to=2");
    let mut p=draw(&q,1,"PIPE from=(0,-1000) to=(0,1000) z=1200 dn=50 sys=fire");
    p.elements.retain(|e|e.level!=1||!e.note.starts_with("RISER "));
    let groups=riser_groups(&p);
    for z in [1000.0,5000.0] {
        let b=([-200.0,-200.0,z],[200.0,200.0,z+1000.0]);
        let gaps=crate::mepnet::riser_gaps(&p,&groups,5.0,&[b]);
        let missing:Vec<_>=gaps.iter().filter(|g|g.level==1).collect();
        assert_eq!(missing.len(),1);
        assert_eq!(missing[0].by.is_some(),z==5000.0);
    }
    let mut p=three();
    let id=p.add(0,Kind::Column{p:p2(1000.0,1000.0),w:500.0,d:500.0,h:10000.0});
    let reach=crate::autobim::reaching_elements(&p,&(1..2).into());
    assert_eq!(reach.len(),1);
    assert_eq!((reach[0].id,reach[0].below,reach[0].depth),(id,true,6100.0));
}

#[test]
fn truncated_lists_and_buried_obstacles() {
    let mut p=three();
    for _ in 0..20 {
        p.add(0,Kind::Duct{a:p2(0.0,0.0),b:p2(3000.0,0.0),w:400.0,h:300.0,z:3000.0,sys:DuctSys::Supply});
    }
    let c=score(&p);
    assert!(c.defect_total>=20*19/2);
    assert_eq!(c.defects.iter().filter(|d|d.code=="MEP_STACKED_RUN").count(),50);
    let mut q=three();
    let mut ids=Vec::new();
    for i in 0..30 {
        let y=1000.0+i as f32*600.0;
        ids.push(q.add(0,Kind::Duct{a:p2(0.0,y),b:p2(2000.0,y),w:400.0,h:300.0,z:3000.0,sys:DuctSys::Supply}));
        q.add(0,Kind::Duct{a:p2(1000.0,y-250.0),b:p2(1000.0,y+250.0),w:400.0,h:300.0,z:3000.0,sys:DuctSys::Return});
    }
    use crate::bimcheck::{PipelineIssue,IssueKind,GateInput,evaluate_gates};
    let cfg=BimCheckConfig::default();
    let issues=[PipelineIssue::new("run",Some(0),"blocked".into(),false).kind(IssueKind::Blocked).ids(ids)];
    let c=evaluate_gates(&GateInput{issues:&issues,..GateInput::plain(&q,&cfg)});
    assert_eq!(c.critical_defects(),30);
    assert!(!c.defects.iter().any(|d|d.code=="ROUTE_CLEARANCE"));
    let mut q=three();
    for y in [0.0,400.0] {
        q.add(0,Kind::Duct{a:p2(0.0,y),b:p2(2000.0,y),w:400.0,h:300.0,z:3000.0,sys:DuctSys::Supply});
    }
    let issues=[PipelineIssue::new("run",Some(0),"blocked".into(),false).kind(IssueKind::Blocked).ids(vec![q.elements[0].id])];
    let c=evaluate_gates(&GateInput{issues:&issues,..GateInput::plain(&q,&cfg)});
    assert!(c.defects.iter().any(|d|d.code=="ROUTE_CLEARANCE" && d.message.contains("닿")),"{:?}",c.defects);
}

#[test]
fn outside_limit_counts_every_reference_hit() {
    use crate::bimcheck::{GateInput,evaluate_gates};
    for panel in [false,true] {
        let mut p=three();
        for i in 0..30 {
            let x=1000.0+i as f32*1000.0;
            p.add(1,if panel {
                Kind::Panel { p:p2(x,1000.0),w:600.0,d:300.0,h:1800.0,rot:0.0,name:format!("EP-{i}") }
            } else {
                Kind::Pipe{a:p2(x,0.0),b:p2(x,2000.0),dia:50.0,z:1000.0,sys:crate::model::PipeSys::ColdWater}
            });
        }
        let cfg=BimCheckConfig::default();
        let c=evaluate_gates(&GateInput{obstacles:&[([0.0,0.0,3901.0],[31000.0,3000.0,7700.0])],levels:Some((0..1).into()),..GateInput::plain(&p,&cfg)});
        assert_eq!(c.critical_defects(),30,"{:?}",c.verdict_reasons);
        assert!(c.verdict_reasons.iter().any(|s|s.contains("대상 밖 2F: 심각 30건")),"{:?}",c.verdict_reasons);
    }
}

#[test]
fn crossing_angle_and_drop_height() {
    for (deg,n) in [(10.0f32,1),(20.0,0)] {
        let mut q=three();
        q.add(0,Kind::Wall{a:p2(-3000.0,0.0),b:p2(3000.0,0.0),t:600.0,h:3900.0,wt:crate::model::WallType::Int200});
        let (s,c)=deg.to_radians().sin_cos();
        q.add(0,Kind::Pipe{a:p2(-2000.0*c,-2000.0*s),b:p2(2000.0*c,2000.0*s),dia:50.0,z:1500.0,sys:crate::model::PipeSys::ColdWater});
        assert_eq!(crate::bimcheck::runs_in_walls(&q,5.0).len(),n,"{deg}");
    }
    for (level,z,n) in [(0,6900.0,1),(2,-900.0,1),(2,900.0,0)] {
        let mut q=three();
        q.add(1,Kind::Duct{a:p2(-1000.0,0.0),b:p2(1000.0,0.0),w:400.0,h:300.0,z:3400.0,sys:DuctSys::Supply});
        q.add(1,Kind::Terminal{p:p2(0.0,0.0),size:450.0,z:2700.0,flow:300.0,sys:DuctSys::Supply});
        q.add(level,Kind::Pipe{a:p2(0.0,-500.0),b:p2(0.0,500.0),dia:100.0,z,sys:crate::model::PipeSys::ColdWater});
        let links=crate::mepnet::vertical_links(&q);
        assert_eq!(links.len(),1);
        assert_eq!(crate::mepnet::blocked_links(&q,&links,5.0,&[]).len(),n,"{level} {z}");
    }
}
