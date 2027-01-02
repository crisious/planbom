//! Validate untrusted repair suggestions on a private model. Every iteration
//! compares quantities to the same draft, even after several accepted changes.
use super::*;
use crate::bimcheck::{CheckBasis,DefectSeverity,IssueSource};
use crate::model::{Cat,Element,Storeys};
use crate::mepnet::{self,RunClass};
use std::collections::{BTreeMap,BTreeSet};
use serde_json::Value;

const REPAIRABLE:&[&str]=&[
    "CLASH_HARD_3D","REF_CLASH","DUCT_OVER_LIMIT","PIPE_HYDRONIC_OVER",
    "TRAY_OVERFILL","MEP_UNSERVED","TRAY_NO_PANEL","MEP_OPEN_END",
    "MEP_ISOLATED_RUN","SPRINKLER_COVERAGE_GAP","BWO_MISSING_SLEEVE"
];

#[derive(Debug,Clone,Serialize,Deserialize)]
pub struct Refused {pub line:usize,pub text:String,pub why:String}

fn movable(e:&Element)->bool {
    matches!(e.cat(),Cat::Duct|Cat::Pipe|Cat::Tray|Cat::Light|Cat::Sprinkler)
        && !["RISER ","TIE_IN","BWO-SLAB"].iter().any(|s|e.note.starts_with(s))
}

fn check_line(p:&Project,level:usize,made:&BTreeSet<u64>,text:&str)->Result<Project,String>{
    if text.contains(['\r','\n',';']) {return Err("한 줄에 한 명령만 허용됩니다.".into());}
    let parsed=planscript::parse_line(text)?;
    let cmd=parsed.spec.name;
    let keys=match cmd {
        "MOVE"|"RESIZE"|"DELETE"=>{
            let id=parsed.kv["id"].parse::<u64>().map_err(|_|"잘못된 ID")?;
            let e=p.get(id).ok_or("대상 요소가 없습니다.")?;
            if e.level!=level||!made.contains(&id)||!movable(e){return Err("기존 요소 또는 고정 요소입니다.".into());}
            match (cmd,e.cat()){
                ("MOVE",_)=>"id dx dy",
                ("RESIZE",Cat::Duct|Cat::Tray)=>"id w h z",
                ("RESIZE",Cat::Pipe)=>"id dn z",
                ("DELETE",Cat::Duct|Cat::Pipe|Cat::Tray)=>"id",
                _=>return Err("이 요소는 이동만 가능합니다.".into())
            }
        }
        "DUCT"|"TRAY"=>"from to w h z sys",
        "PIPE"=>"from to dn z sys",
        "ROUTE" if parsed.pos.len()==1=>"from to z w h dn sys",
        "CROSSING" if parsed.pos.is_empty()=>"clearance",
        "AUTO_SLEEVES" if parsed.kv.get("level").and_then(|s|s.parse().ok())==Some(level)=>"level margin",
        "SPRINKLER"=>"pos z",
        _=>return Err("허용하지 않는 명령 또는 층입니다.".into())
    };
    if parsed.kv.keys().any(|k|!keys.split_whitespace().any(|x|x==k)){return Err("허용하지 않는 인수입니다.".into());}
    let v=planscript::preview_script(p,level,text);
    if v.outcomes.len()!=1||v.err_count!=0||v.outcomes[0].warn {return Err("명령 오류 또는 경고가 있습니다.".into());}
    if v.delta.is_empty(){return Err("바뀐 것이 없습니다.".into());}
    for id in v.delta.modified.iter().chain(&v.delta.deleted){
        let e=p.get(*id).ok_or("알 수 없는 요소")?;
        if e.level!=level||(!(made.contains(id)&&movable(e))&&!(cmd=="AUTO_SLEEVES"&&mepeng::managed_bwo(e))){
            return Err("고정 요소를 바꾸는 명령입니다.".into());
        }
    }
    if v.delta.added.iter().any(|id|v.proj.get(*id).is_none_or(|e|e.level!=level)){
        return Err("다른 층에 요소를 만들 수 없습니다.".into());
    }
    Ok(v.proj)
}

fn check_ai_script(p:&Project,level:usize,range:&Storeys,made:&BTreeSet<u64>,commands:&[String])->Result<Project,Vec<Refused>>{
    if commands.is_empty()||commands.len()>100||!range.contains(&level)||level>=p.levels.len(){
        return Err(vec![Refused{line:0,text:String::new(),why:"실행 대상 층과 명령 1~100개가 필요합니다.".into()}]);
    }
    let mut trial=p.clone();
    let mut refused=Vec::new();
    for (n,line) in commands.iter().enumerate(){
        match check_line(&trial,level,made,line){
            Ok(next)=>trial=next,
            Err(why)=>refused.push(Refused{line:n+1,text:line.clone(),why})
        }
    }
    if refused.is_empty(){Ok(trial)}else{Err(refused)}
}

fn crit(c:&BimScorecard)->BTreeMap<String,usize>{
    let mut counts=c.hidden_by_code.clone();
    for d in c.defects.iter().filter(|d|d.severity==DefectSeverity::Critical){
        *counts.entry(d.code.clone()).or_default()+=1;
    }
    counts
}
fn pipeline(i:&[PipelineIssue])->BTreeMap<(&str,Option<usize>),usize>{
    let mut counts=BTreeMap::new();
    for x in i.iter().filter(|x|x.critical){*counts.entry((x.stage.as_str(),x.level)).or_default()+=1;}
    counts
}
fn outside(p:&Project)->Value{
    let mut v=serde_json::to_value(p).expect("project");
    for key in ["elements","next_id"] {v.as_object_mut().unwrap().remove(key);}
    v
}
fn lengths(p:&Project)->BTreeMap<(usize,RunClass),f64>{
    let mut sums=BTreeMap::new();
    for r in p.elements.iter().filter_map(mepnet::run_of){
        *sums.entry((r.level,r.class)).or_default()+=r.a.dist(r.b) as f64;
    }
    sums
}
fn rooms(p:&Project,e:&Element)->BTreeSet<u64>{
    let (Kind::Sprinkler{p:at,..}|Kind::Light{p:at,..})=&e.kind else{return BTreeSet::new()};
    p.elements.iter().filter_map(|r|{
        let Kind::Room{a,b,..}=r.kind else{return None};
        (r.level==e.level&&(a.x.min(b.x)..=a.x.max(b.x)).contains(&at.x)&&(a.y.min(b.y)..=a.y.max(b.y)).contains(&at.y)).then_some(r.id)
    }).collect()
}

pub(super) struct GuardBase{
    before:Project,
    pub(super) draft:Project,
    draft_card:BimScorecard,
    range:Storeys,
    made:BTreeSet<u64>
}
impl GuardBase{
    pub(super) fn new(before:&Project,draft:&Project,card:&BimScorecard,range:Storeys)->Self{
        let old:BTreeSet<_>=before.elements.iter().map(|e|e.id).collect();
        let made=draft.elements.iter().map(|e|e.id).filter(|id|!old.contains(id)).collect();
        Self{before:before.clone(),draft:draft.clone(),draft_card:card.clone(),range,made}
    }
    pub(super) fn preview(&self,p:&Project,level:usize,commands:&[String])->Result<Project,Vec<Refused>>{
        check_ai_script(p,level,&self.range,&self.made,commands)
    }
    fn fixed(&self,e:&Element)->bool{
        !self.range.contains(&e.level)||!self.made.contains(&e.id)||!movable(e)
    }
    fn targets(&self,p:&Project,c:&BimScorecard,issues:&[PipelineIssue])->BTreeMap<usize,BTreeSet<u64>>{
        let mut targets=BTreeMap::<usize,BTreeSet<u64>>::new();
        if c.verdict!=Verdict::Fail{return targets;}
        let defects=c.defects.iter().filter(|d|REPAIRABLE.contains(&d.code.as_str())&&d.severity!=DefectSeverity::Info).map(|d|(&d.element_ids,Some(d.level)));
        let model=issues.iter().filter(|i|i.source==IssueSource::Model&&i.critical).map(|i|(&i.ids,i.level));
        for (ids,level) in defects.chain(model){
            if ids.is_empty(){if let Some(l)=level.filter(|l|self.range.contains(l)){targets.entry(l).or_default();}}
            for e in ids.iter().filter_map(|id|p.get(*id)).filter(|e|!self.fixed(e)){
                targets.entry(e.level).or_default().insert(e.id);
            }
        }
        targets
    }
    fn quantities(&self,next:&Project,out:&mut Vec<String>){
        let base=&self.draft;
        for level in self.range.iter(){
            for (cat,name) in [(Cat::Terminal,"디퓨저"),(Cat::Sprinkler,"헤드"),(Cat::Light,"조명"),(Cat::Equip,"장비"),(Cat::Panel,"패널")]{
                let count=|p:&Project|p.elements.iter().filter(|e|e.level==level&&e.cat()==cat).count();
                let (old,new)=(count(base),count(next));
                if old>new{out.push(format!("층 {level} {name} {old} -> {new}"));}
            }
        }
        for e in base.elements.iter().filter(|e|matches!(e.cat(),Cat::Light|Cat::Sprinkler)){
            if next.get(e.id).is_none_or(|n|n.level!=e.level||n.cat()!=e.cat()||rooms(base,e)!=rooms(next,n)){
                out.push(format!("실 또는 기구 변경 #{}",e.id));
            }
        }
        let new=lengths(next);
        for ((l,cls),len) in lengths(base){
            if !self.range.contains(&l){continue;}
            if new.get(&(l,cls)).copied().unwrap_or_default()<len*0.95{out.push(format!("층 {l} {cls:?} 길이 95% 미만"));}
            if !mepnet::served(base,l,cls).is_subset(&mepnet::served(next,l,cls)){out.push(format!("층 {l} {cls:?} 공급 연결 감소"));}
        }
    }
    fn guard(&self,cur:&Project,c:&BimScorecard,issues:&[PipelineIssue],next:&Project,n:&BimScorecard,future:&[PipelineIssue],last:bool)->Result<(),Vec<String>>{
        let mut bad=Vec::new();
        let prior:BTreeSet<_>=self.before.elements.iter().map(|e|e.id).collect();
        let all:BTreeMap<_,_>=next.elements.iter().map(|e|(e.id,e)).collect();
        if all.len()!=next.elements.len(){bad.push("중복 ID".into());}
        for e in &cur.elements{
            if self.range.contains(&e.level)&&mepeng::managed_bwo(e){continue;}
            if (prior.contains(&e.id)||self.fixed(e))&&all.get(&e.id).is_none_or(|changed|serde_json::to_value(changed).ok()!=serde_json::to_value(e).ok()){
                bad.push(format!("고정 요소 변경 #{}",e.id));
            }
        }
        for e in &next.elements{
            if cur.get(e.id).is_none()&&(!self.range.contains(&e.level)||!(movable(e)||mepeng::managed_bwo(e))){bad.push(format!("고정 요소 추가 #{}",e.id));}
        }
        if outside(cur)!=outside(next){bad.push("요소 이외의 설정 변경".into());}
        self.quantities(next,&mut bad);
        let mut improved=false;
        for old in &c.checks{
            let Some(new)=n.checks.iter().find(|k|k.code==old.code)else{bad.push(format!("평가 누락 {}",old.code));continue};
            use CheckBasis::*;
            if matches!((old.basis,new.basis),(Model,Assumed)|(Model|Assumed,NotEvaluated|NotApplicable)){bad.push(format!("{} 평가 근거 약화",old.code));}
            if old.code!="IFC_RT"{
                if !new.ratio.is_finite()||new.ratio+0.001<old.ratio{bad.push(format!("{} 비율 하락",old.code));}
                improved|=new.ratio>old.ratio+0.001;
            }
        }
        let (old,new)=(crit(c),crit(n));
        for (code,count) in &new{
            let was=old.get(code).copied().unwrap_or_default();
            if *count>was{bad.push(format!("{code} {was} -> {count}"));}
        }
        let (prev,after)=(pipeline(issues),pipeline(future));
        for (key,count) in &after{
            if *count>prev.get(key).copied().unwrap_or_default(){bad.push(format!("실행 문제 증가 {key:?}"));}
        }
        improved|=new.values().sum::<usize>()+after.values().sum::<usize>()<old.values().sum::<usize>()+prev.values().sum::<usize>();
        if !last&&!improved{bad.push("개선된 항목이 없습니다.".into());}
        if bad.is_empty(){Ok(())}else{Err(bad)}
    }
}



#[cfg(test)]
mod tests{
    use super::*;
    use crate::bimcheck::{current_issues,evaluate_bim_gates,IssueKind};
    fn make(src:&str)->Project{
        let v=planscript::preview_script(&Project::blank(),0,src);
        for o in &v.outcomes{assert!(o.ok,"{} {}",o.raw,o.message);}
        v.proj
    }
    fn card(p:&Project)->BimScorecard{evaluate_bim_gates(p,&Default::default())}
    fn base(p:&Project)->GuardBase{GuardBase::new(&Project::blank(),p,&card(p),(0..1).into())}
    #[test]
    fn refuses_incomplete_or_administrative_scripts(){
        let mut p=make("DUCT a=(0,0) b=(2500,0); LIGHT pos=(50,2000)");
        let original=serde_json::to_value(&p).unwrap();
        let g=base(&p);
        for (src,n) in [
            ("DELETE id=1\nFOO BAR\nCOLUMN 1 2 3\nPIPE xx",3),
            ("SET id=1 note=TIE_IN\nLEVEL h=6000\nCLEAR all\nUNDO\nDUCT a=(2,2) b=(13,2) note=x",5),
            ("RESIZE id=2 w=600\nDELETE id=2\nMOVE id=1 dx=0\nMOVE id=1 dy=50 mark=U",4),
            ("CROSSING all\nAUTO_SLEEVES level=1\nDELETE id=1;CLEAR all\nREDO\nTERMINAL p=(1,2)",5)
        ]{
            assert_eq!(g.preview(&p,0,&src.lines().map(str::to_string).collect::<Vec<_>>()).unwrap_err().len(),n);
        }
        assert!(g.preview(&p,0,&["MOVE id=2 dx=1\nCLEAR".into()]).is_err());
        assert!(g.preview(&p,0,&vec!["MOVE id=2 dx=1".into();101]).is_err());
        assert_eq!(serde_json::to_value(&p).unwrap(),original);
        assert!(g.preview(&p,0,&["MOVE id=2 dx=10".into()]).is_ok());
        p.get_mut(1).unwrap().note="RISER DUCT".into();
        assert!(g.preview(&p,0,&["MOVE id=1 dx=10".into()]).is_err());
    }
    #[test]
    fn draft_quantities_and_existing_floors(){
        let mut p=Project::blank();
        for i in 0..194{p.add(0,Kind::Light{p:p2(i as f32*500.,0.),w:600.,d:600.,z:2800.,rot:0.});}
        let mut g=base(&p);g.draft_card.total_score=92.05;
        let mut higher=g.draft_card.clone();higher.total_score=97.85;
        let err=g.guard(&p,&g.draft_card,&[],&Project::blank(),&higher,&[],false).unwrap_err();
        assert!(err.iter().any(|s|s.contains("조명 194 -> 0")));
        for (cmd,span,good,bad) in [("DUCT",100000.,96000.,92200.),("TRAY",10000.,9000.,0.)]{
            let n=if cmd=="TRAY"{3}else{1};
            let p=make(&(0..n).map(|i|format!("{cmd} a=(0,{}) b=({span},{})",i*1000,i*1000)).collect::<Vec<_>>().join("\n"));
            let g=base(&p);let mut q=p.clone();
            for x in [good,bad]{
                if x==0.{q.elements.pop();}else{
                    match &mut q.elements[0].kind{Kind::Duct{b,..}|Kind::Tray{b,..}=>b.x=x,_=>unreachable!()}
                }
                let mut why=vec![];g.quantities(&q,&mut why);assert_eq!(why.is_empty(),x==good,"{why:?}");
            }
        }
        let p=make(&(0..12).map(|i|format!("DUCT a=(0,{}) b=(1000,{})",i*500,i*500)).collect::<Vec<_>>().join("\n"));
        let mut before=p.clone();before.elements.truncate(5);
        let g=GuardBase::new(&before,&p,&card(&p),(0..1).into());
        assert_eq!(g.made.len(),7);assert!(g.preview(&p,0,&["MOVE id=2 dx=2".into()]).is_err());
        let mut other=p.clone();other.elements[7].level=1;
        assert!(g.preview(&other,0,&["DELETE id=8".into()]).is_err());
        assert!(g.guard(&other,&g.draft_card,&[],&p,&g.draft_card,&[],true).is_err());
        let mut meta=p.clone();meta.levels[0].height+=400.;
        assert!(g.guard(&p,&g.draft_card,&[],&meta,&g.draft_card,&[],true).is_err());
    }
    const CLASH:&str="DUCT a=(0,0) b=(4000,0) z=2800; DUCT a=(2000,-2000) b=(2000,2000) z=2900";
    #[test]
    fn check_by_check_and_critical_code(){
        let p=make(CLASH);let g=base(&p);let mut c=g.draft_card.clone();
        assert!(c.defects.iter().any(|d|d.code=="CLASH_HARD_3D"));
        c.checks[0].code="COVERAGE".into();c.checks[0].ratio=1.;
        let mut n=c.clone();n.checks[0].ratio=0.5;
        n.defects.iter_mut().find(|d|d.code=="CLASH_HARD_3D").unwrap().code="REF_CLASH".into();
        n.hidden_by_code.insert("hidden".into(),1);
        let fail=g.guard(&p,&c,&[],&p,&n,&[],false).unwrap_err();
        for key in ["REF_CLASH","COVERAGE","hidden"]{assert!(fail.iter().any(|s|s.contains(key)),"{fail:?}");}
        c.total_score=93.4;c.verdict=Verdict::Fail;
        assert!(!g.targets(&p,&c,&[]).is_empty());
        c.defects.retain(|d|d.code=="CLASH_HARD_3D");c.defects[0].code="BUDGET_EXCEEDED".into();
        assert!(g.targets(&p,&c,&[]).is_empty());
    }
    #[test]
    fn verdict_drives_a_real_rescore(){
        let p=make(CLASH);let g=base(&p);let mut c=g.draft_card.clone();
        c.total_score=93.4;c.verdict=Verdict::Fail;
        let mut tries=0;
        let mut repaired=None;
        for (level,_) in g.targets(&p,&c,&[]){
            tries+=1;
            let q=g.preview(&p,level,&["MOVE id=2 dx=5000".into()]).unwrap();
            let n=card(&q);
            assert!(n.critical_defects()<c.critical_defects());
            assert!(!n.defects.iter().any(|d|d.code=="CLASH_HARD_3D"));
            g.guard(&p,&c,&[],&q,&n,&[],false).unwrap();
            g.guard(&p,&g.draft_card,&[],&q,&n,&[],true).unwrap();
            repaired=Some(q);
        }
        assert_eq!(tries,1);assert!(repaired.is_some());
    }
    #[test]
    fn local_loop_counts_feedback_privacy_and_rescore(){
        for (replies,expected,reason) in [
            (vec!["MOVE id=2 dx=5000"],1,""),
            (vec!["BUDGET"],0,"문제가 없음"),
            (vec!["CLEAR","UNDO"],2,"연속 거부"),
            (vec!["CLEAR","CLEAR"],2,"같은 스크립트"),
            (vec!["LEVEL h=6000","MOVE id=2 dx=5000"],2,""),
            (vec!["CANCEL"],1,"취소됨"),
            (vec!["FAIL","FAIL"],2,"프로그램 실패")
        ]{
            let mut p=make(CLASH);
            p.name="HiddenProject".into();p.levels[0].name="HiddenFloor".into();
            p.elements[0].mark="HiddenMark".into();p.elements[0].note="HiddenNote".into();
            let draft=serde_json::to_value(&p).unwrap();
            let mut c=card(&p);c.total_score=93.4;c.verdict=Verdict::Fail;
            for d in &mut c.defects{d.message="HiddenRoom HiddenPrice HiddenEquipment".into();}
            if replies[0]=="BUDGET"{
                c.defects.retain(|d|d.code=="CLASH_HARD_3D");c.defects[0].code="BUDGET_EXCEEDED".into();
            }
            let (mut notes,mut history,mut trace,mut asks)=(vec![],vec![],vec![],vec![]);
            let cli=ReadyCli{kind:CliKind::Codex,path:"HiddenProfile/Fake.exe".into(),version:"0.180.0".into()};
            let token=CliCancelHandle::new();
            let r=Repair{before:&Project::blank(),range:(0..1).into(),obstacles:&[],cfg:&BimCheckConfig::default(),cli:&cli,max:5,cancel:&token};
            r.run(&mut p,&mut c,&mut vec![],&mut notes,&mut history,&mut trace,&|p,_|{
                // The isolated clash fixture has open ends. T11 specifies a conditional
                // verdict after repair, so inject just that verdict and rescore all ratios.
                let mut next=card(p);
                if !next.defects.iter().any(|d|d.code=="CLASH_HARD_3D"){next.verdict=Verdict::Conditional;}
                next
            },&mut|req,_|{
                assert!(!req.content().contains("Hidden"));
                let v:Value=serde_json::from_str(&req.prompt).unwrap();
                assert!(v["elements"].as_array().unwrap().iter().any(|e|e["id"]==1&&!e["a"].is_null()),"{v}");
                let line=*replies.get(asks.len()).unwrap_or_else(||panic!("extra request for {replies:?}: {v}"));asks.push(v);
                CliRun::empty(req,match line{
                    "CANCEL"=>CliOutcome::Cancelled,"FAIL"=>CliOutcome::Failed("fake".into()),
                    _=>CliOutcome::Reply(json!({"commands":[line],"reason":"test","unfixable":[]}))
                })
            });
            assert_eq!((asks.len(),trace.len(),history.len()),(expected,expected,expected));
            assert!(notes.last().unwrap().contains(reason),"{notes:?}");
            assert!(!serde_json::to_string(&trace).unwrap().contains("HiddenProfile"));
            if expected==2&&replies[0]!="FAIL"{assert!(!asks[1]["previous_rejection"].as_array().unwrap().is_empty());}
            if reason.is_empty(){
                assert_eq!(trace.last().unwrap().ai.as_ref().unwrap().changed,[2]);
                assert_eq!(c.total_score,card(&p).total_score);
                assert!(!c.defects.iter().any(|d|d.code=="CLASH_HARD_3D"));
                if expected==2{assert!(usage(&trace).contains("호출 2회, 적용 1회, 거부 1회"));}
            }else{
                assert_eq!(draft,serde_json::to_value(&p).unwrap());
                assert_eq!(token.is_cancelled(),replies[0]=="CANCEL");
                if expected==0{assert!(usage(&trace).contains("AI 프로그램을 쓰지 않음"));}
            }
        }
    }
    #[test]
    fn issue_source_and_recheck(){
        let p=make("RISER at=(0,0) kind=pipe sys=fire to=1;SPRINKLER pos=(5400,0)");
        let id=p.elements.last().unwrap().id;
        let input=PipelineIssue::new("plan_level",Some(0),"입력".into(),false);
        let missing=PipelineIssue::new("fire",Some(0),"미도달".into(),true).kind(IssueKind::Unreached).ids(vec![id]);
        let both=[input.clone(),missing];
        assert_eq!(current_issues(&p,&[],&both).len(),2);
        let q=planscript::preview_script(&p,0,"PIPE a=(0,0) b=(5400,0) sys=fire dn=50").proj;
        assert_eq!(current_issues(&q,&[],&both),[input]);
    }
}



use crate::aicli::{CliOutcome,CliRequest,CliRun,ReadyCli,COMMAND_SCHEMA,CLI_TIMEOUT,AI_PHASE};
use serde_json::json;
type Box3=([f32;3],[f32;3]);

/// Only fields explicitly listed below cross the boundary. No brief, labels,
/// free-form diagnostics, notes, unit prices or model/file identifiers.
fn geometry(e:&Element,fixed:bool)->Value{
    let mut v=json!({"id":e.id,"level":e.level,"kind":e.cat(),"fixed":fixed});
    let mut data=serde_json::to_value(&e.kind).unwrap_or_default();
    if let Some(attrs)=data.as_object_mut().and_then(|o|o.values_mut().next()).and_then(Value::as_object_mut){
        for k in ["a","b","p","z","w","h","d","t","dia","size","sys","rot","host","sill"]{
            if let Some(x)=attrs.remove(k){v[k]=x;}
        }
    }
    v
}
fn repair_request(cli:&ReadyCli,g:&GuardBase,p:&Project,c:&BimScorecard,level:usize,ids:&BTreeSet<u64>,cfg:&BimCheckConfig,boxes:&[Box3],why:&[String])->CliRequest{
    let mut anchors=Vec::new();
    let mut wanted=ids.clone();
    let mut problems=Vec::new();
    for d in c.defects.iter().filter(|d|d.level==level&&REPAIRABLE.contains(&d.code.as_str())&&d.severity!=DefectSeverity::Info){
        if !d.element_ids.is_empty()&&!d.element_ids.iter().any(|id|ids.contains(id)){continue;}
        wanted.extend(&d.element_ids);
        if let Some([x,y])=d.position_mm{anchors.push(p2(x,y));}
        let numeric=|s:&str|s.split(|x:char|!(x.is_ascii_digit()||x=='.'||x=='-')).filter_map(|v|v.parse::<f64>().ok()).filter(|x|x.is_finite()).collect::<Vec<_>>();
        problems.push(json!({"code":d.code,"ids":d.element_ids,"measured":numeric(&d.measured),"limit":numeric(&d.threshold),"at":d.position_mm}));
    }
    for id in &wanted{if let Some(e)=p.get(*id){anchors.extend(p.elem_points(e));}}
    let close=|a:P2,b:P2|anchors.iter().any(|x|{
        let y=p2(x.x.clamp(a.x.min(b.x),a.x.max(b.x)),x.y.clamp(a.y.min(b.y),a.y.max(b.y)));x.dist(y)<=3000.
    });
    let mut selected:Vec<_>=p.elements.iter().filter(|e|e.level==level&&(wanted.contains(&e.id)||{
        let pts=p.elem_points(e);pts.iter().any(|x|close(*x,*x))||pts.windows(2).any(|v|close(v[0],v[1]))
    })).collect();
    selected.sort_by_key(|e|(!ids.contains(&e.id),!wanted.contains(&e.id),e.id));
    let elements=selected.into_iter().take(200).map(|e|geometry(e,g.fixed(e))).collect::<Vec<_>>();
    let obstacles=boxes.iter().filter(|(a,b)|close(p2(a[0],a[1]),p2(b[0],b[1]))).collect::<Vec<_>>();
    let limits=json!({"duct_velocity":cfg.duct_max_velocity_ms,"duct_friction":cfg.duct_max_friction_pa_m,"pipe_velocity":cfg.pipe_max_velocity_ms,"pipe_friction":cfg.pipe_max_friction_pa_m,"tray_fill":cfg.tray_max_fill_pct,"clash":cfg.clash_tolerance_mm,"clearance":cfg.min_clearance_mm,"sleeve_margin":cfg.bwo_margin_mm});
    let prompt=json!({"units":"mm","level":level,"limits":limits,"defects":problems,"ids":ids,"elements":elements,"obstacles":obstacles,"previous_rejection":why}).to_string();
    CliRequest{cli:cli.clone(),schema:COMMAND_SCHEMA,prompt,timeout:CLI_TIMEOUT,system:"Repair only this floor in PlanScript (mm). One command per string. Never touch fixed items. Allowed: MOVE id=N dx=X dy=Y, RESIZE id=N w=W h=H z=Z (pipe dn=D z=Z), DUCT|PIPE|TRAY from=(x,y) to=(x,y) w=W h=H z=Z (pipe dn=D, duct/pipe sys=S), ROUTE DUCT|PIPE from=(x,y) to=(x,y) z=Z, CROSSING clearance=N, AUTO_SLEEVES level=N margin=N, SPRINKLER pos=(x,y) z=Z, DELETE id=N (runs only). Preserve quantities and connections.".into()}
}
#[derive(Debug,Clone,Serialize,Deserialize,PartialEq)]
pub enum ResultKind{Applied,Rejected,Failed,Cancelled,NoReply}
#[derive(Debug,Clone,Serialize,Deserialize)]
pub struct AiCallRecord{
    pub program:String,pub version:String,pub path:String,pub purpose:String,pub exit_code:Option<i32>,
    pub elapsed_ms:u64,pub sent_bytes:usize,pub result:ResultKind,pub reasons:Vec<String>,pub refused_lines:Vec<usize>,
    pub added:Vec<u64>,pub changed:Vec<u64>,pub deleted:Vec<u64>
}
impl AiCallRecord{
    fn of(r:&CliRun)->Self{
        Self{program:r.kind.id().into(),version:r.version.clone(),path:r.path.file_name().unwrap_or_default().to_string_lossy().into_owned(),purpose:"AI 수정".into(),exit_code:r.exit_code,elapsed_ms:r.elapsed_ms,sent_bytes:r.sent_bytes,result:ResultKind::Rejected,reasons:vec![],refused_lines:vec![],added:vec![],changed:vec![],deleted:vec![]}
    }
    fn log(self,before:f32,card:&BimScorecard,steps:&mut Vec<AutoBimIteration>,events:&mut Vec<AgentTraceEvent>){
        let applied=self.result==ResultKind::Applied;
        let summary=if applied{format!("{} AI 수정 적용함 +{} / ~{} / -{}",self.program,self.added.len(),self.changed.len(),self.deleted.len())}else{format!("{} AI 제안을 적용하지 않음: {}",self.program,self.reasons.join(", "))};
        let mut e=AgentTraceEvent::step("AiRepair","repair",&self.program,Some(before),Some(card),summary.clone());
        e.elapsed_ms=self.elapsed_ms;
        steps.push(AutoBimIteration{index:steps.len()+1,stage:AutoBimStage::AiRepair,cli_used:Some(self.program.clone()),score_before:before,score_after:card.total_score,accepted:applied,rollback_reason:(!applied).then(||self.reasons.join(", ")),summary,elapsed_ms:self.elapsed_ms,rolled_back:false});
        e.ai=Some(self);
        events.push(e);
    }
}
pub(super) fn usage(trace:&[AgentTraceEvent])->String{
    let calls=trace.iter().filter_map(|e|e.ai.as_ref()).collect::<Vec<_>>();
    let mut text=String::from("\n## AI 사용\n\n");
    if calls.is_empty(){text.push_str("AI 프로그램을 쓰지 않음\n");return text}
    text.push_str(&format!("호출 {}회, 적용 {}회, 거부 {}회, 전송 {} bytes\n\n",calls.len(),calls.iter().filter(|r|r.result==ResultKind::Applied).count(),calls.iter().filter(|r|r.result==ResultKind::Rejected).count(),calls.iter().map(|r|r.sent_bytes).sum::<usize>()));
    for r in calls{text.push_str(&format!("- {} {} · {:?} · 추가 {:?}, 변경 {:?}, 삭제 {:?}\n",r.program,r.version,r.result,r.added,r.changed,r.deleted));}
    text
}

pub(super) struct Repair<'a>{
    pub before:&'a Project,pub range:Storeys,pub obstacles:&'a [Box3],pub cfg:&'a BimCheckConfig,
    pub cli:&'a ReadyCli,pub max:usize,pub cancel:&'a CliCancelHandle
}
impl Repair<'_>{
    pub(super) fn run(&self,p:&mut Project,card:&mut BimScorecard,issues:&mut Vec<PipelineIssue>,notes:&mut Vec<String>,steps:&mut Vec<AutoBimIteration>,events:&mut Vec<AgentTraceEvent>,
        score:&dyn Fn(&Project,&[PipelineIssue])->BimScorecard,
        ask:&mut dyn FnMut(&CliRequest,&CliCancelHandle)->CliRun){
        if !self.cli.can_edit(){notes.push("도구 차단 확인 전".into());return;}
        let end=std::time::Instant::now()+AI_PHASE;
        let original=issues.clone();
        *issues=crate::bimcheck::current_issues(p,self.obstacles,&original);
        let start_issues=issues.clone();
        let mut guard=GuardBase::new(self.before,p,card,self.range.clone());
        let(mut failed,mut rejected,mut count)=(0,0,0);
        let mut prev=None;
        let mut feedback=vec![];
        let mut solved=Vec::new();
        let stop=loop{
            if self.cancel.is_cancelled(){break "취소됨";}
            if card.verdict!=Verdict::Fail{break "미달 상태가 아님";}
            let targets=guard.targets(p,card,issues);
            if targets.is_empty(){break "AI로 고칠 수 있는 문제가 없음";}
            if count>=self.max.min(5){break "호출 횟수 한도";}
            let (&level,ids)=targets.iter().nth(count%targets.len()).unwrap();
            let mut req=repair_request(self.cli,&guard,p,card,level,ids,self.cfg,self.obstacles,&feedback);
            req.timeout=req.timeout.min(end.saturating_duration_since(std::time::Instant::now()));
            if req.timeout.is_zero(){break "AI 시간 한도";}
            let before=card.total_score;
            let reply=ask(&req,self.cancel);
            count+=1;
            let mut record=AiCallRecord::of(&reply);
            let mut same=false;
            feedback.clear();
            if self.cancel.is_cancelled()||matches!(reply.outcome,CliOutcome::Cancelled){
                self.cancel.cancel();record.result=ResultKind::Cancelled;record.reasons.push("사용자 취소".into());
            }else if let CliOutcome::Reply(v)=reply.outcome{
                let commands:Vec<String>=serde_json::from_value(v["commands"].clone()).unwrap_or_default();
                same=prev.as_ref()==Some(&(level,commands.clone()));
                prev=Some((level,commands.clone()));
                if same{record.reasons.push("같은 스크립트".into());}
                else{match guard.preview(p,level,&commands){
                    Err(rows)=>{
                        for r in rows{record.refused_lines.push(r.line);record.reasons.push(format!("{}행 {}",r.line,r.why));}
                    }
                    Ok(next)=>{
                        let fresh=crate::bimcheck::current_issues(&next,self.obstacles,&original);
                        let new=score(&next,&fresh);
                        let decision=guard.guard(p,card,issues,&next,&new,&fresh,false)
                            .and_then(|_|guard.guard(&guard.draft,&guard.draft_card,&start_issues,&next,&new,&fresh,true));
                        if self.cancel.is_cancelled(){record.result=ResultKind::Cancelled;record.reasons.push("채점 중 취소".into());}
                        else if let Err(why)=decision{record.reasons=why;}
                        else{
                            let delta=planscript::compute_delta(p,&next);
                            guard.made.extend(delta.added.iter().copied());
                            record.added=delta.added;record.deleted=delta.deleted;record.changed=delta.modified;
                            record.result=ResultKind::Applied;
                            for issue in issues.iter().filter(|i|i.source==IssueSource::Model&&!fresh.iter().any(|n|n.stage==i.stage&&n.level==i.level&&n.kind==i.kind)){
                                solved.push(format!("AI 수정으로 해결 · {}",issue.line(p)));
                            }
                            *p=next;*card=new;*issues=fresh;
                        }
                    }
                }}
            }else{
                failed+=1;
                record.result=if matches!(reply.outcome,CliOutcome::TimedOut){ResultKind::NoReply}else{ResultKind::Failed};
                record.reasons.push(if record.result==ResultKind::NoReply{"응답 시간 초과"}else{"프로그램 실행 또는 응답 형식 실패"}.into());
            }
            if record.result==ResultKind::Rejected{rejected+=1;feedback=record.reasons.clone();}else{rejected=0;}
            record.log(before,card,steps,events);
            if same{break "같은 스크립트";}
            if failed>=2{break "프로그램 실패 2회";}
            if rejected>=2{break "연속 거부 2회";}
        };
        if guard.guard(&guard.draft,&guard.draft_card,&start_issues,p,card,issues,true).is_err(){
            *p=guard.draft;*card=guard.draft_card;*issues=start_issues;notes.push("최종 검증 실패로 규칙 초안 복원".into());
        }else{notes.extend(solved);}
        notes.push(format!("AI 수정 종료 · {stop}"));
    }
}

