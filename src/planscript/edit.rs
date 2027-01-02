use super::*;

pub(super) fn level_of(p:&Project,s:&str)->Result<usize,String>{
    let mut named=p.levels.iter().enumerate().filter(|(_,l)|l.name.eq_ignore_ascii_case(s)).map(|(i,_)|i);
    let found=if let Ok(i)=s.parse::<usize>(){Some(i).filter(|&i|i<p.levels.len())}else{named.next().filter(|_|named.next().is_none())};
    found.ok_or_else(||format!("층 {s}을 고를 수 없습니다. 번호(0부터) 또는 층 이름: {}",p.levels.iter().map(|l|l.name.as_str()).collect::<Vec<_>>().join(", ")))
}

fn check(p:&Project,e:&Element)->Result<(),String>{
    if let Kind::Door{host,d,w,..}|Kind::Window{host,d,w,..}=e.kind{
        p.check_opening(host,d,w)?;
        if p.get(host).unwrap().level!=e.level{return Err("벽과 문 또는 창의 층이 다릅니다.".into());}
    }
    Ok(())
}
pub(super) fn moved(p:&Project,mut e:Element,v:P2)->Result<Element,String>{
    if let Kind::Door{host,d,..}|Kind::Window{host,d,..}=&mut e.kind{
        let (_,dir,_,_)=p.host_frame(*host,*d).ok_or("벽을 찾지 못했습니다.")?;
        let along=v.dot(dir);
        if along.abs()<0.0001{return Err("벽 방향으로 이동하세요.".into());}
        *d+=along;
    }else{e.translate(v);}
    check(p,&e)?;
    Ok(e)
}
fn set_field(p:&Project,e:&mut Element,key:&str,v:&str)->Result<(),String>{
    use Kind::*;
    let n=|min:f32|parse_f32(v).filter(|x|*x>=min).ok_or_else(||format!("{key}: {min} 이상이어야 합니다."));
    match (&mut e.kind,key){
        (_,"id")=>{},
        (_,"mark")=>e.mark=v.into(),(_,"note")=>e.note=v.into(),
        (_,"level")=>e.level=level_of(p,v)?,
        (Room{name,..}|Panel{name,..}|Equip{name,..},"name")=>*name=v.into(),
        (Room{num,..},"num")=>*num=v.into(),
        (Duct{sys,..}|Terminal{sys,..},"sys")=>*sys=parse_duct_sys(v)?,
        (Pipe{sys,..},"sys")=>*sys=parse_pipe_sys(v)?,
        // 4C W2b: as TRAY sys=
        (Tray{sys,..},"sys")=>*sys=crate::model::TraySys::from_key(v).ok_or_else(||format!("TRAY sys must be power or comm, got {v}"))?,
        (Duct{z,..}|Pipe{z,..}|Tray{z,..}|Terminal{z,..}|Light{z,..}|Sprinkler{z,..},"z")=>*z=n(-1e7)?,
        (Door{w,..}|Window{w,..},"w")=>*w=n(300.)?,
        (Column{w,..}|Equip{w,..}|Panel{w,..}|Light{w,..},"w")=>*w=n(100.)?,
        (Tray{w,..}|Duct{w,..},"w")=>*w=n(50.)?,
        (Door{h,..}|Column{h,..},"h")=>*h=n(500.)?,
        (Panel{h,..},"h")=>*h=n(200.)?,
        (Window{h,..},"h")=>*h=n(300.)?,
        (Wall{h,..}|Equip{h,..},"h")=>*h=n(100.)?,
        (Duct{h,..},"h")=>*h=n(50.)?,(Tray{h,..},"h")=>*h=n(20.)?,
        (Door{d,..}|Window{d,..},"d")=>*d=n(0.)?,
        (Panel{d,..}|Column{d,..}|Equip{d,..},"d")=>*d=n(100.)?,
        (Light{d,..},"d")=>*d=n(50.)?,
        (Door{host,..}|Window{host,..},"host")=>*host=parse_u64(v).ok_or("벽 번호가 필요합니다.")?,
        (Wall{t,..},"t")=>*t=n(50.)?,(Wall{wt,..},"wt")=>*wt=parse_wall_type(v)?,
        (Terminal{size,..},"size")=>*size=n(100.)?,(Text{size,..},"size")=>*size=n(1.)?,
        (Terminal{flow,..},"flow")=>*flow=n(0.)?,(Pipe{dia,..},"dn")=>*dia=n(10.)?,
        (Panel{rot,..}|Light{rot,..}|Equip{rot,..},"rot")=>*rot=n(-1e7)?.to_radians(),
        (Window{sill,..},"sill")=>*sill=n(0.)?,(Door{flip,..},"flip")=>*flip=parse_bool_opt(v).ok_or("flip: true/false")?,
        (Text{s,..},"s")=>*s=v.into(),(Grid{label,..},"label")=>*label=v.into(),
        _=>return Err(format!("#{} {:?}: {key} 속성이 없습니다.",e.id,e.cat()))
    }
    Ok(())
}
pub(super) fn set(p:&mut Project,kv:&BTreeMap<String,String>)->Result<String,String>{
    let id=parse_u64(&kv["id"]).unwrap();
    let mut e=p.get(id).cloned().ok_or_else(||format!("element #{id} not found"))?;
    if kv.len()==1{return Err("바꿀 속성을 적으세요.".into());}
    for(k,v)in kv{set_field(p,&mut e,k,v)?;}
    check(p,&e)?;
    if elem_fingerprint(&e)==elem_fingerprint(p.get(id).unwrap()){return Ok(format!("#{id}: 바뀐 것 없음"));}
    if matches!(e.kind,Kind::Wall{..}){
        for child in &mut p.elements{
            if matches!(child.kind,Kind::Door{host,..}|Kind::Window{host,..} if host==id){child.level=e.level;}
        }
    }
    *p.get_mut(id).unwrap()=e;
    Ok(format!("SET #{id}"))
}

pub(super) fn execute(proj:&mut Project,level:&mut usize,parsed:ParsedCmd,aliases:&mut BTreeMap<String,u64>,run:Option<&crate::autobim::RunRecord>)->Result<CmdOutput,String>{
    let ParsedCmd{spec,pos,mut kv}=parsed;
    let cmd=spec.name;
    if let Some(id)=kv.get("eid").and_then(|v|parse_u64(v)){
        if id>=u64::MAX-1||proj.get(id).is_some(){return Err(format!("eid={id}: 사용 중이거나 범위를 벗어난 번호"));}
    }
    if let Some(host)=kv.get_mut("host").filter(|s|s.starts_with('$')){
        *host=aliases.get(host).ok_or_else(||format!("정의되지 않은 별칭 {host}"))?.to_string();
    }
    if kv.get("as").is_some_and(|a|aliases.contains_key(a)){return Err("별칭을 두 번 정의했습니다.".into());}
    let scoped=spec.fields().any(|a|a.name=="level")&&!matches!(cmd,"SET"|"RESIZE");
    let all=kv.get("level").is_some_and(|s|s.eq_ignore_ascii_case("all")) || pos.first().is_some_and(|s|s.eq_ignore_ascii_case("all"));
    let mut current=*level;
    let mut result=CmdOutput::default();
    let mut messages=vec![];
    let levels=if scoped&&all&&!matches!(cmd,"CLEAR"|"CROSSING"|"EXPORT"|"AUTOSIZE"|"HYDRONICS"|"TRAYCHECK"|"BWO"){(0..proj.levels.len()).collect()}else{
        vec![if scoped&&!all {kv.get("level").map(|s|level_of(proj,s)).transpose()?.unwrap_or(*level)}else{*level}]
    };
    let mut work=(scoped&&all||matches!(cmd,"SHAFT"|"TIE_IN"|"RISER"|"ZONE_FLOOR"|"AUTO_TERMINALS"|"AUTO_MEP_SYSTEM"|"AUTO_SLEEVES")).then(||proj.clone());
    let p=work.as_mut().unwrap_or(proj);
    for mut lv in levels{
        // 4C W6b: TRAYCHECK reads the whole model and lists the trays of `level` (a tray fed
        // over a riser from another level's panel is not unconnected); `all` stays all
        if scoped&&!(all&&cmd=="TRAYCHECK"){kv.insert("level".into(),lv.to_string());}
        let mut warn=false;
        let mut subset=(!all&&matches!(cmd,"HYDRONICS"|"BWO"|"AUTOSIZE")).then(||{
            let mut copy=p.clone();if cmd=="BWO"{copy.elements.retain(|e|e.level==lv);}copy
        });
        let scope=if scoped&&all&&matches!(cmd,"CLEAR"|"CROSSING"|"EXPORT"){vec!["all".to_string()]}else{pos.clone()};
        let mut message=exec_one(subset.as_mut().unwrap_or(p),&mut lv,cmd,&scope,&kv,&mut warn,run,&mut result.artifact)?;
        if let Some(copy)=subset{
            if spec.mutates {for edited in copy.elements{if edited.level==lv{if let Some(el)=p.get_mut(edited.id){*el=edited;}}}}
        }
        if scoped{message.push_str(&format!(" [{}]",if all&&matches!(cmd,"CLEAR"|"CROSSING"|"EXPORT"|"AUTOSIZE"|"HYDRONICS"|"TRAYCHECK"|"BWO"){"전체".into()}else{p.level_name(lv)}));}
        if cmd=="LEVEL"{current=lv;}
        if let Some(alias)=kv.get("as"){aliases.insert(alias.clone(),p.elements.last().unwrap().id);}
        result.warn|=warn;
        messages.push(message);
    }
    if let Some(work)=work{*proj=work;}
    *level=current;
    result.message=messages.join("\n");
    Ok(result)
}
