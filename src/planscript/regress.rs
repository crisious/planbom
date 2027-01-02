use super::*;
fn ok(p:&Project,script:&str)->Project{
    let prev=preview_script(p,0,script);
    let errors:Vec<_>=prev.outcomes.iter().filter(|o|!o.ok).map(|o|(&o.raw,&o.message)).take(5).collect();
    assert!(errors.is_empty(),"{errors:?} ({} errors)",prev.err_count);
    prev.proj
}
#[test]
fn argument_table(){
    assert_eq!(COMMANDS.len(),52);
    assert_eq!(COMMANDS.iter().filter(|c|!c.aliases.is_empty()).count(),6);
    for c in COMMANDS {
        assert!(help_text().contains(&c.help()));
        let label=if c.aliases.is_empty(){c.name.to_owned()}else{format!("{}|{}",c.name,c.aliases)};
        for text in [include_str!("../../README.md"),include_str!("../../README.en.md"),include_str!("../../README.ja.md"),include_str!("../../README.zh-CN.md")]{
            assert!(text.lines().any(|line|line.split_whitespace().next()==Some(label.as_str())),"{label}");
        }
        assert!(parse_line(&format!("{} unknown=0",c.name)).is_err());
        for f in c.fields(){
            let bad=match f.kind{"text" if matches!(f.name,"mark"|"num"|"note")=>continue,"text"|"level"=>"","alias"=>"abc",_=>"NaN"};
            assert!(f.check(bad).is_err(),"{} {}",c.name,f.name);
            if matches!(f.kind,"int"|"num"){
                for x in [f.min-1.,f.max+1.,f32::INFINITY]{assert!(f.check(&x.to_string()).is_err());}
                if let Some(default)=f.default{assert!(f.check(default).is_ok());}
            }
        }
    }
    for cmd in ["WALL p1=(0,0) p2=(1,2) h=3.6m","WALL p1=(0,0) p2=(1,2) t=-5","WALL p1=(0,0) p2=(1,2) hight=3000","DUCT a=(1,1) b=(1,0) w=600mm","DUCT a=(1,1) b=(1,0) sys=supplyair","PIPE a=(1,1) b=(1,0) dn=DN80","EQUIP type=boiler pos=(0,0)","TERMINAL pos=(0,0) flow=600CMH","AUTOROUTE CABLE","SHAFT pos=abc","KECPANEL supply_mode=hv","NFPC source=0.7","CLEAR foo","ROUTE TRAY a=(1,2) b=(3,4)","ARRAY id=1 count=101","LIGHT pos=(2,3) w=100 w=600","HYDRONICS pipe","TEXT p=(0,0) s=\"\"","WALL a=(0,0) b=(0,0)","COLUMN p=(1,1,1)"]{
        assert!(parse_line(cmd).is_err(),"{cmd}");
    }
}
#[test]
fn openings_apply_only_legal_edits(){
    let p=ok(&Project::blank(),"WALL a=(0,0) b=(6000,0)");
    for d in [400,450,5550,5600,99999]{
        let t=preview_script(&p,0,&format!("DOOR host=1 d={d}"));
        assert_eq!(t.ok_count==1,matches!(d,450|5550));
        if t.err_count>0{assert!(t.outcomes[0].message.contains("450~5550"));}
    }
    let p=ok(&p,"DOOR host=1; MOVE id=2 dx=500; ARRAY id=2 count=3 dx=1500");
    let ds=p.elements.iter().filter_map(|e|if let Kind::Door{d,..}=e.kind{Some(d)}else{None}).collect::<Vec<_>>();
    assert_eq!(ds,[1500.,3000.,4500.]);
    for s in ["WINDOW host=2","SET id=2 d=1","SET id=1 flow=5","MOVE id=2 dy=300","ARRAY id=2 count=7 dx=1500","RESIZE id=2 w=5000","CLEAR foo"]{
        let x=preview_script(&p,0,s);assert_eq!(x.err_count,1,"{s}");assert!(crate::app::same_as_file(&p,&x.proj));
    }
    assert!(ok(&p,"DELETE id=1").elements.is_empty());
    let p=ok(&p,"ROOM a=(0,0) b=(1,1) name=A num=1; SET id=5 name=B num=101; LIGHT pos=(1,1); SET id=6 z=2600");
    assert!(matches!(&p.get(5).unwrap().kind,Kind::Room{name,num,..} if name=="B"&&num=="101"));
    assert!(matches!(p.get(6).unwrap().kind,Kind::Light{z:2600.,..}));
    let r=preview_script(&p,0,"COLUMN pos=(500,500);ROUTE DUCT a=(500,500) b=(2000,500) z=2700");
    assert!(r.outcomes[1].warn);
}
fn roundtrip(p:&Project){
    let text=export_planscript(p,None);
    let q=ok(&Project::blank(),&text);
    assert_eq!(q.elements.len(),p.elements.len());
    for (a,b) in p.elements.iter().zip(&q.elements){assert_eq!(serde_json::json!(a),serde_json::json!(b));}
    assert_eq!(serde_json::json!(q.levels),serde_json::json!(p.levels));
}
#[test]
fn roundtrip_examples(){
    let p=ok(&Project::blank(),r#"WALL a=(100,0) b=(200,0);DELETE id=1;WALL a=(0,0) b=(6000,0) as=$wall;DOOR host=$wall d=1100;WINDOW host=$wall d=3000;ROOM a=(0,0) b=(3,4) name="A;""Q""\nB" num=101;DUCT from=(0,0) to=(3,4) w=412.5;PIPE from=(0,0) to=(1,1) note="Q=1650CMH";LIGHT p=(1,2) rot=37"#);
    roundtrip(&p);
    roundtrip(&crate::sample::sample_project());
    roundtrip(&crate::examples::office_project());
    for name in ["office-plan.dxf","parking-sprinkler.dxf"]{
        let d=crate::cad::load_bytes(&crate::examples::builtin(name).unwrap()).unwrap();
        roundtrip(&crate::examples::build_all(&d,name));
    }
}
#[test]
fn roundtrip_generated(){
    for raw in [r#"{"preset":"office","levels":1}"#,r#"{"preset":"office","levels":3}"#,r#"{"preset":"datacenter"}"#]{
        let rb=crate::brief::parse_brief_text(raw).unwrap();
        let run=crate::autobim::run_autonomous_bim_loop(&Project::blank(),&rb,&crate::autobim::AutoBimConfig{offline_mode:true,..Default::default()},None);
        assert!(run.built,"{raw}");
        roundtrip(&run.project);
    }
}
#[test]
fn all_results_and_files(){
    let preview=preview_script(&Project::blank(),0,"HVACLOAD;CARBON;TABCSV;KECPANEL;NFPC;HUNTER;COBIE;BIMCHECK;EXPORT;PDFPLOT;SPOOL");
    assert_eq!(preview.ok_count,11);
    assert!(preview.outcomes.iter().all(|o|!o.message.is_empty()));
    assert_eq!(preview.outcomes.iter().filter(|o|o.artifact.as_ref().is_some_and(|a|!a.bytes.is_empty())).count(),6);
    for c in crate::hvacload::evaluate_mech_law_checks(&preview.proj){assert!(preview.outcomes[2].message.contains(&c.item));}
    for s in ["ROOM a=(0,0) b=(10000,10000) name=\"회의실\";HVACLOAD","DUCT from=(0,0,2800) to=(10000,0,2800) w=400 h=300;CARBON"]{
        let p=preview_script(&Project::blank(),0,s);let text=&p.outcomes.last().unwrap().message;
        for expected in if s.ends_with("CARBON"){&["174.7","0.17","제품 EPD 아님"][..]}else{&["19.9","5.8","3481.1","57.2"]}{assert!(text.contains(expected),"{text}");}
    }
}
