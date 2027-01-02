use super::*;

/// Field syntax: key|alias:kind[:min[:max]][=default]. A trailing ! is required.
/// The same short form is printed in HELP and sent to the copilot.
pub struct CmdSpec {
    pub name:&'static str,pub aliases:&'static str,pub pos:&'static str,
    pub args:&'static str,pub mutates:bool,pub ko:&'static str,pub en:&'static str
}
macro_rules! commands {
    ($($name:literal $alias:literal $pos:literal $args:literal $edit:literal $ko:literal $en:literal;)*)=>{
        pub static COMMANDS:&[CmdSpec]=&[$(CmdSpec{name:$name,aliases:$alias,pos:$pos,args:$args,mutates:$edit,ko:$ko,en:$en}),*];
    }
}
commands!{
"UNDO" "" "" "" true "되돌리기" "Undo";
"REDO" "" "" "" true "다시 실행" "Redo";
"HELP" "" "command" "" false "명령 도움말" "List or describe commands";
"LEVEL" "" "name" "name:text index:int:0:10000 at:num elev:num h|height:num:1000:100000=4000" true "층 이름으로 선택 또는 추가" "Select or add a level";
"WALL" "" "" "p1|from|a:xy! p2|to|b:xy! wt:wall=int t:num:50 h:num:100=4000 as:alias" true "벽" "Wall";
"DOOR" "" "" "host:host! d:num:0=1000 w:num:300=900 h:num:500=2100 flip:bool=false" true "문, 벽 필요" "Door on wall";
"WINDOW" "WIN" "" "host:host! d:num:0=1000 w:num:300=1800 h:num:300=1500 sill:num:0=900" true "창, 벽 필요" "Window on wall";
"COLUMN" "COL" "" "p|pos:xy! w:num:100=500 d:num:100 h:num:500=4000" true "기둥" "Column";
"ROOM" "" "" "a|p1:xy! b|p2:xy! name:text=Room num:text" true "실" "Room";
"GRID" "" "" "a|p1:xy! b|p2:xy! label:text=1" true "축선" "Grid";
"DUCT" "" "" "from|a|p1:pt! to|b|p2:pt! w:num:50=400 h:num:50=300 z:num sys:duct=sa" true "덕트" "Duct";
"PIPE" "" "" "from|a|p1:pt! to|b|p2:pt! dn|dia:num:10=50 z:num sys:pipe=hws" true "배관" "Pipe";
"TRAY" "" "" "from|a|p1:pt! to|b|p2:pt! w:num:50=300 h:num:20=100 z:num sys:power|comm" true "트레이" "Tray";
"EQUIP" "" "" "pos|p:xy! type:equip=fcu w:num:100 d:num:100 h:num:100 rot:num=0 radians:num name:text part:id" true "장비" "Equipment";
"TERMINAL" "AT" "" "pos|p:pt! size:num:100=600 flow|flow_cmh:num:0=450 z:num=2700 sys:duct=sa" true "디퓨저" "Terminal";
"SPRINKLER" "SP" "" "pos|p:pt! z:num=2700" true "스프링클러" "Sprinkler";
"LIGHT" "" "" "pos|p:pt! w:num:100=1200 d:num:50=300 z:num=2700 rot:num=0 radians:num" true "조명" "Light";
"PANEL" "" "" "pos|p:xy! w:num:100=800 d:num:100=300 h:num:200=1800 rot:num=0 radians:num name:text" true "분전반" "Panel";
"DIM" "" "" "a|p1:xy! b|p2:xy! off:num=800" true "치수" "Dimension";
"TEXT" "" "" "p|pos:xy! s|text:text! size:num:1=3" true "문자" "Text";
"MOVE" "" "" "id:id! dx:num=0 dy:num=0" true "요소 이동" "Move element";
"RESIZE" "" "" "id:id!" true "요소 크기" "Resize element";
"SET" "" "" "id:id!" true "요소 속성" "Set fields";
"ARRAY" "" "" "id:id! count:int:1:100=2 dx:num=1000 dy:num=0" true "요소 배열" "Array";
"DELETE" "DEL" "" "id:id!" true "요소와 종속 문, 창 삭제" "Delete with openings";
"AUTOROUTE" "" "DUCT|PIPE|TRAY" "z:num level:level" true "DUCT 필요: TERMINAL과 EQUIP type=ahu|fcu, PIPE 필요: SPRINKLER와 RISER kind=pipe sys=fire, 소화배관만 만듦. TRAY 필요: PANEL과 LIGHT 또는 AHU" "Route services";
"AUTOSIZE" "" "DUCT" "level:level" true "풍량으로 덕트 치수 조정" "Size ducts";
"SHAFT" "MULTI_STORY_SHAFT" "" "pos|p:xy levels:int:1:100" true "간선" "Shaft";
"TIE_IN" "" "pipe|duct|tray|hvac|elec" "kind:pipe|duct|tray|hvac|elec pos|p:pt! z|elev:num=2800 size|dn:num:1=150 clear|clearance:num:0=100 name:text" true "접속" "Tie in";
"SPOOL" "" "" "" false "스풀표" "Spool schedule";
"PDFPLOT" "" "" "title:text sections:bool mech_detail:bool spool_iso:bool sld:bool spools:int:0:100 text_mode:outline|ascii|base14" false "도면 PDF" "Plot PDF";
"HVACLOAD" "" "" "" false "공조 부하" "Loads";
"CARBON" "" "" "" false "탄소 추정" "Carbon";
"TABCSV" "" "" "" false "TAB 표" "TAB sheet";
"KECPANEL" "" "" "supply:lv|hv" false "분전반 검토" "Panel checks";
"NFPC" "" "" "source_mpa:num:-100:2" false "소화 검토" "Fire checks";
"HUNTER" "" "" "" false "급수 검토" "Water demand";
"COBIE" "" "" "title:text" false "COBie 자료" "COBie";
"EXPORT" "" "all|level" "level:level" false "명령 내보내기" "Export";
"ROUTE" "" "DUCT|PIPE" "from|a:pt! to|b:pt! z:num dn|dia:num:10 w:num:50 h:num:50 sys:text" true "직교 배치" "Orthogonal route";
"CLEAR" "" "all|level" "level:level" true "현재 층 비우기, all은 전체" "Clear level";
"CROSSING" "" "all|level" "level:level clearance:num:0=150" true "교차 조정" "Resolve crossings";
"RISER" "" "pipe|duct|tray" "at:xy! kind:pipe|duct|tray=pipe to:int:0:100000 sys:pipe dn:num:1" true "입상, to는 0부터 세는 층 번호" "Riser to zero-based storey";
"BWO" "" "" "level:level margin:num:0=50" false "관통구" "Openings";
"HYDRONICS" "" "apply" "level:level index_run:bool" true "배관 검토" "Hydronics";
"AIRFLOW" "" "" "esp:bool" false "풍량" "Airflow";
"TRAYCHECK" "" "" "level:level" false "트레이 검토" "Tray checks";
"ZONE_FLOOR" "" "" "level:level w|width:num:1=24000 d|depth:num:1=16000 rooms_x|rx:int:1:100=3 rooms_y|ry:int:1:100=2 corridor:num:0:6000=2400" true "실 배치" "Zone floor";
"AUTO_TERMINALS" "" "" "level:level spacing:num:1=3600 cmh:num:0 cfm:num:0" true "필요: ROOM" "Place terminals";
"AUTO_MEP_SYSTEM" "" "" "level:level duct:bool=true pipe:bool=true tray:bool=true" true "필요: ROOM" "Generate services";
"AUTO_SLEEVES" "" "" "level:level margin:num:0=50" true "슬리브 배치" "Place sleeves";
"BIMCHECK" "" "" "" false "모델 점검" "Check model";
}
const COMMON:&str="mark|tag:text note:text eid:id";
const FIELDS:&str="name:text num:text sys:text z:num w:num:1 h:num:1 d:num:0 t:num:50 wt:wall size:num:1 flow|flow_cmh:num:0 dn|dia:num:1 rot:num sill:num:0 flip:bool s:text label:text level:level host:host mark|tag:text note:text";
impl CmdSpec{
    fn extra(&self)->&'static str{
        match self.name{
            "SET"|"RESIZE"=>FIELDS,
            "WALL"|"DOOR"|"WINDOW"|"COLUMN"|"ROOM"|"GRID"|"DUCT"|"PIPE"|"TRAY"|"EQUIP"|"TERMINAL"|"SPRINKLER"|"LIGHT"|"PANEL"|"DIM"|"TEXT"=>COMMON,
            _=>""
        }
    }
    pub fn fields(&self)->impl Iterator<Item=ArgSpec>{
        self.args.split_whitespace().chain(self.extra().split_whitespace()).map(ArgSpec::read)
    }
    pub fn help(&self)->String{
        format!("{}{} {} {} {} - {} / {}",self.name,if self.aliases.is_empty(){String::new()}else{format!("|{}",self.aliases)},self.pos,self.args,self.extra(),self.ko,self.en)
    }
}
pub fn help_text()->&'static str{
    static HELP:std::sync::OnceLock<String>=std::sync::OnceLock::new();
    HELP.get_or_init(||format!("! 필수, 숫자만(mm), level 생략은 현재 층, all은 전체, 번호는 0부터. xy=(x,y), pt=(x,y[,z]).\n{}",COMMANDS.iter().map(CmdSpec::help).collect::<Vec<_>>().join("\n")))
}
pub fn spec(s:&str)->Result<&'static CmdSpec,String>{
    COMMANDS.iter().find(|c|c.name.eq_ignore_ascii_case(s)||(!c.aliases.is_empty()&&c.aliases.eq_ignore_ascii_case(s))).ok_or_else(||format!("알 수 없는 명령 {s}. HELP를 확인하세요."))
}
pub struct ArgSpec{
    pub name:&'static str,pub aliases:&'static str,pub kind:&'static str,pub min:f32,pub max:f32,pub required:bool,pub default:Option<&'static str>
}
impl ArgSpec{
    fn read(a:&'static str)->Self{
        let required=a.ends_with('!');
        let mut pair=a.trim_end_matches('!').split('=');
        let mut parts=pair.next().unwrap().split(':');
        let aliases=parts.next().unwrap();let name=aliases.split('|').next().unwrap();
        let kind=parts.next().unwrap();
        let mut bound=|d:f32|parts.next().map(|n|n.parse().unwrap()).unwrap_or(d);
        Self{name,aliases,kind,min:bound(-10_000_000.),max:bound(10_000_000.),required,default:pair.next()}
    }
    pub(super) fn check(&self,value:&str)->Result<(),String>{
        let valid=match self.kind{
            "num"|"int"=>{
                let x=parse_f32(value).ok_or("숫자만 쓰세요. 길이 단위는 mm입니다.")?;
                if x<self.min||x>self.max||(self.kind=="int"&&parse_u64(value).is_none()){return Err(format!("{}~{} 범위의 {} 값이 필요합니다.",self.min,self.max,self.kind));} true
            }
            "id"=>parse_u64(value).is_some_and(|x|x>0),
            "alias"=>alias(value),
            "host"=>alias(value)||parse_u64(value).is_some_and(|x|x>0),
            "bool"=>parse_bool_opt(value).is_some(),
            "xy"|"pt"=>parse_pt(value).is_some_and(|(p,z)|p.x.abs()<=self.max&&p.y.abs()<=self.max&&(self.kind=="pt"||z.is_none())&&z.is_none_or(|v|v.abs()<=self.max)),
            "text"|"level"=>!value.trim().is_empty()||matches!(self.name,"mark"|"note"|"num"),
            "pipe"=>parse_pipe_sys(value).is_ok(),"duct"=>parse_duct_sys(value).is_ok(),"wall"=>parse_wall_type(value).is_ok(),"equip"=>parse_equip_type(value).is_ok(),
            choices=>choices.split('|').any(|v|v.eq_ignore_ascii_case(value)),
        };
        if valid{return Ok(());}
        let want=match self.kind{"pipe"=>"hws|hwr|cw|hw|san|fire","duct"=>"sa|ra|ea","wall"=>"ext|int|part|parapet","equip"=>"ahu|fcu|fan|pump|chiller",k=>k};
        Err(format!("허용 값: {want}"))
    }
}
/// 4C W6: `ROUTE TRAY` (and any other kind) makes nothing; trays are drawn with TRAY or AUTOROUTE TRAY.
pub fn route_kind_error(kind:&str)->String{format!("ROUTE {kind}: ROUTE는 DUCT와 PIPE만 만듦, 아무것도 만들지 않음. 트레이는 TRAY from=.. to=.. 또는 AUTOROUTE TRAY를 쓰세요.")}
fn alias(s:&str)->bool{s.starts_with('$')&&s.len()>1&&s[1..].chars().all(|c|c.is_ascii_alphanumeric()||c=='_')}
pub struct ParsedCmd {pub spec:&'static CmdSpec,pub pos:Vec<String>,pub kv:BTreeMap<String,String>}
fn unquote(s:&str)->Result<String,String>{
    if !s.contains('"'){return Ok(s.to_owned());}
    let body=s.strip_prefix('"').and_then(|s|s.strip_suffix('"')).ok_or("따옴표를 확인하세요.")?;
    let mut chars=body.chars().peekable();let mut text=String::new();
    while let Some(c)=chars.next(){
        match c{
            '"' if chars.next()!=Some('"')=>return Err("따옴표는 두 번 적으세요.".into()),
            '\\' if chars.peek()==Some(&'n')=>{chars.next();text.push('\n');}
            '\\' if chars.peek()==Some(&'\\')=>{chars.next();text.push('\\');}
            _=>text.push(c)
        }
    }
    Ok(text)
}
pub fn parse_line(line:&str)->Result<ParsedCmd,String>{
    let words=split_tokens(line);
    let spec=spec(words.first().ok_or("빈 명령")?)?;
    let mut kv=BTreeMap::new();let mut pos=vec![];
    for word in &words[1..]{
        let (key,value)=match word.split_once('=').filter(|_|!word.starts_with('"')){
            Some((k,v))=>(k,unquote(v)?),
            None if spec.name=="LEVEL"=>("name",unquote(word)?),
            None if spec.name=="RISER"&&word.starts_with('(')=>("at",unquote(word)?),
            None if matches!(spec.name,"RISER"|"TIE_IN")=>("kind",unquote(word)?),
            None=>{
                let v=unquote(word)?;
                if spec.name=="ROUTE"&&pos.is_empty()&&!spec.pos.split('|').any(|p|p.eq_ignore_ascii_case(&v)){return Err(route_kind_error(&v));}
                if !pos.is_empty()||spec.pos.is_empty()|| (spec.name!="HELP"&&!spec.pos.split('|').any(|p|p.eq_ignore_ascii_case(&v))){return Err(format!("{} {v}: 허용 위치 인수 {}",spec.name,spec.pos));}
                if spec.name=="HELP"{self::spec(&v)?;}
                pos.push(v);continue
            }
        };
        let arg=spec.fields().find(|a|a.aliases.split('|').any(|x|x.eq_ignore_ascii_case(key))).ok_or_else(||format!("{}: 모르는 키 {key}",spec.name))?;
        arg.check(&value).map_err(|e|format!("{} {key}={value}: {e}",spec.name))?;
        if kv.insert(arg.name.to_string(),value).is_some(){return Err(format!("{key} 중복 인수"));}
    }
    for arg in spec.fields(){if arg.required&&!kv.contains_key(arg.name){return Err(format!("{}: {} 필수",spec.name,arg.name));}}
    for (a,b) in [("rot","radians"),("type","part")] {if kv.contains_key(a)&&kv.contains_key(b){return Err(format!("{a} 또는 {b} 중 하나만 적으세요."));}}
    if matches!(spec.name,"CLEAR"|"CROSSING"|"EXPORT")&&!pos.is_empty()&&kv.contains_key("level"){return Err("층 중복 인수".into());}
    if spec.name=="ROUTE"{
        let pipe=pos.first().is_some_and(|s|s.eq_ignore_ascii_case("pipe"));
        if (pipe&&(kv.contains_key("w")||kv.contains_key("h")))||(!pipe&&kv.contains_key("dn")){return Err("PIPE는 dn, DUCT는 w와 h를 사용하세요.".into());}
        if let Some(sys)=kv.get("sys"){if pipe{parse_pipe_sys(sys)?;}else{parse_duct_sys(sys)?;}}
    }
    if spec.name=="RISER" && kv.get("kind").is_some_and(|k|!k.eq_ignore_ascii_case("pipe")) && (kv.contains_key("dn")||kv.contains_key("sys")){return Err("RISER dn과 sys는 배관에만 씁니다.".into());}
    let points=match spec.name{"WALL"=>Some(("p1","p2")),"DUCT"|"PIPE"|"TRAY"|"ROUTE"=>Some(("from","to")),"DIM"|"GRID"=>Some(("a","b")),_=>None};
    if let Some((a,b))=points{
        let (a,z)=parse_pt(&kv[a]).unwrap();let (b,z2)=parse_pt(&kv[b]).unwrap();
        if a==b{return Err("두 점 사이 길이가 0입니다.".into());}
        if z.zip(z2).is_some_and(|(x,y)|x!=y){return Err("한 구간의 두 z가 다릅니다.".into());}
    }
    Ok(ParsedCmd{spec,pos,kv})
}
pub(super) fn lines(script:&str)->Vec<(usize,&str)>{
    let mut out=Vec::new();
    for(i,raw) in script.lines().enumerate(){
        let mut quoted=false;
        for part in raw.split(|c|{if c=='"'{quoted=!quoted;}c==';'&&!quoted}){
            let part=part.trim();if part.starts_with('#')||part.starts_with("//"){break;}
            if !part.is_empty(){out.push((i+1,part));}
        }
    }
    out
}
