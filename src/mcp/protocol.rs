use super::*;
use std::{fs,path::PathBuf};

type Failure=(i32,String);
fn bad(msg:impl ToString)->Failure{(-32602,msg.to_string())}

/// Why an argument was refused, in words: unknown, empty, or what it takes (its
/// description, type, range or choices) rather than the schema's JSON (5B-2 fix3).
fn arg_hint(k:&str,v:&Value,prop:&Value)->String{
    if prop.is_null(){return format!("모르는 인수 {k}입니다.");}
    let mut want=Vec::new();
    if let Some(d)=prop["description"].as_str(){want.push(d.to_string());}
    // 5B-2 fix4: an array by the kind of its items ('형식 integer의 배열')
    match (prop["type"].as_str(),prop["items"]["type"].as_str()){
        (Some("array"),Some(i))=>want.push(format!("형식 {i}의 배열")),
        (Some(t),_)=>want.push(format!("형식 {t}")),
        _=>{}
    }
    match (prop["minimum"].as_f64(),prop["maximum"].as_f64()){
        (Some(a),Some(b))=>want.push(format!("범위 {a}~{b}")),
        (Some(a),None)=>want.push(format!("{a} 이상")),
        (None,Some(b))=>want.push(format!("{b} 이하")),
        _=>{}
    }
    if let Some(e)=prop["enum"].as_array(){want.push(format!("값 {}",e.iter().map(|x|x.as_str().map_or(x.to_string(),str::to_string)).collect::<Vec<_>>().join(", ")));}
    if !prop["default"].is_null(){want.push(format!("기본 {}",prop["default"].as_str().map_or(prop["default"].to_string(),str::to_string)));}
    // 5B-2 fix4: an empty text says so, and what it takes as well
    if prop["type"]=="string"&&v.as_str().is_some_and(|s|s.trim().is_empty()){return format!("{k} 값이 비었습니다({}).",want.join("; "));}
    format!("{k} 값과 범위를 확인하세요({}).",want.join("; "))
}

#[derive(PartialEq,Clone,Copy,Debug)]
pub(crate) enum Effect {Read,Edit,Project}
pub(super) struct ToolDef {
    name:String, meta:Value, effect:Effect,
    artifact:Option<(&'static str,&'static str)>,
}
pub(crate) fn effect(tool:&str)->Option<Effect>{definition(tool).map(|d|d.effect)}
pub(super) fn definition(tool:&str)->Option<&'static ToolDef>{registry().iter().find(|d|d.name==tool)}
/// The arguments this layer adds to a tool that returns a file and reads itself (emit_artifact).
pub(super) const FILE_ARGS:[&str;3]=["path","inline","overwrite"];
pub(super) fn returns_file(tool:&str)->bool{definition(tool).is_some_and(|d|d.artifact.is_some())}
fn registry()->&'static [ToolDef]{
    static TABLE:std::sync::OnceLock<Vec<ToolDef>>=std::sync::OnceLock::new();
    TABLE.get_or_init(|| {
        let mut raw=raw_tools();
        let rows=raw["tools"].as_array_mut().unwrap();
        rows.push(json!({"name":"export_delivery_zip_info","description":"Inspect package entries and verdict without writing files.","inputSchema":{"type":"object","properties":{"project_name":{"type":"string"}}}}));
        rows.drain(..).map(|mut meta|{
            let name=meta["name"].as_str().unwrap().to_string();
            let effect=match name.as_str(){
                "load_project"|"save_project"|"import_ifc"=>Effect::Project,
                "select_elements"|"undo"|"redo"|"run_planscript"|"run_auto_bim_macro"|"run_autonomous_bim"|"route_tie_in"|"create_multi_story_shaft"=>Effect::Edit,
                _=>Effect::Read
            };
            meta["annotations"]=json!({"readOnlyHint":effect==Effect::Read,"destructiveHint":effect==Effect::Project||name=="run_autonomous_bim"});
            if name=="run_planscript"{meta["description"]=json!(format!("Atomic unless partial:true. {}",planscript::help_text()));}
            let schema=&mut meta["inputSchema"];
            schema["additionalProperties"]=json!(false);
            if matches!(name.as_str(),"save_project"|"export_dxf"|"diff_revisions"|"import_bcf_zip"){schema.as_object_mut().unwrap().remove("required");}
            let props=&mut schema["properties"];
            match name.as_str(){
                "list_elements"=>{
                    props["offset"]=json!({"type":"integer","minimum":0});
                    props["limit"]=json!({"type":"integer","minimum":1,"maximum":1000,"default":200});
                    props["category"]=json!({"type":"string","enum":Cat::ALL.iter().map(|c|format!("{c:?}")).collect::<Vec<_>>()});
                },
                "render_viewport_png"=>{props["width"]=json!({"type":"integer","minimum":64,"maximum":1920});props["height"]=json!({"type":"integer","minimum":64,"maximum":1080});},
                "run_planscript"=>{props["partial"]=json!({"type":"boolean"});props["inline"]=json!({"type":"boolean"});},
                "load_project"=>props["discard_changes"]=json!({"type":"boolean"}),
                "save_project"=>props["overwrite"]=json!({"type":"boolean"}),
                "export_dxf"=>props["level"]=json!({"type":"integer","minimum":0}),
                "diff_revisions"=>props["old_path"]=json!({"type":"string"}),
                "import_bcf_zip"=>props["path"]=json!({"type":"string"}),
                "verify_nfpc103"=>props["source_mpa"]=json!({"type":"number","maximum":2.0}),
                "evaluate_kec_panel"=>props["supply_mode"]=json!({"type":"string","enum":["lv","hv"]}),
                _=>{}
            }
            let artifact=match name.as_str(){
                "export_dxf"=>Some(("dxf","plan.dxf")),
                "export_step"=>Some(("step","model.step")),
                "export_planscript"=>Some(("script","export.planscript.txt")),
                "export_pdf_plot"=>Some(("pdf_base64","drawings.pdf")),
                "export_openbim_ifc4"=>Some(("ifc4","model.ifc")),
                "export_openbim_bcf"=>Some(("bcfzip_base64","issues.bcfzip")),
                "build_delivery_zip"=>Some(("zip_base64","delivery.zip")),
                "export_cobie24"=>Some(("cobie_json","cobie-2.4.json")),
                "export_kestimate_c3r"=>Some(("c3r_xml","estimate.xml")),
                "export_tab_report"=>Some(("tab_csv","tab-balancing-sheet.csv")),
                "evaluate_kec_panel"=>Some(("panel_schedule_csv","panel-schedule.csv")),
                "analyze_fab_spools"=>Some(("csv","spool-schedule.csv")),
                "render_viewport_png"=>Some(("image","viewport.png")),
                _=>None
            };
            if artifact.is_some(){
                for k in FILE_ARGS{props[k]=json!({"type":if k=="path"{"string"}else{"boolean"}});}
            }
            ToolDef{name,effect,meta,artifact}
        }).collect()
    })
}
pub(super) fn tools_list()->Value{json!({"tools":registry().iter().map(|d|&d.meta).collect::<Vec<_>>()})}

fn timestamp(s:&str)->bool{
    let b=s.as_bytes();
    if !s.is_ascii() || !matches!(b.len(),19|20|25){return false;}
    let n=|i:usize,j:usize|if b[i..j].iter().all(u8::is_ascii_digit){s[i..j].parse::<u32>().unwrap_or(99999)}else{99999};
    let y=n(0,4);
    let max=match n(5,7){2=>28+u32::from(y%4==0&&(y%100!=0||y%400==0)),4|6|9|11=>30,1..=12=>31,_=>0};
    [b[4],b[7],b[10],b[13],b[16]]==*b"--T::"&&y<=9999&&(1..=max).contains(&n(8,10))&&n(11,13)<24&&n(14,16)<60&&n(17,19)<60
        &&match b.len(){19=>true,20=>b[19]==b'Z',_=>matches!(b[19],b'+'|b'-')&&b[22]==b':'&&n(20,22)<24&&n(23,25)<60}
}

impl McpServer{
    pub fn is_tool_allowed(&self,name:&str)->bool{
        effect(name).is_some_and(|e|!self.sandbox_mode || e==Effect::Read || (self.sandbox_allow_write && e==Effect::Edit))
    }
    pub(super) fn validate(&self,def:&ToolDef,args:&Value)->Result<(),Failure>{
        let name=def.name.as_str();
        if !self.is_tool_allowed(name){return Err(bad(format!("샌드박스에서 허용하지 않는 도구입니다. {name}")));}
        if self.running && def.effect!=Effect::Read {return Err(bad("자동 설계가 끝나거나 취소한 뒤 다시 부르세요."));}
        let obj=args.as_object().ok_or_else(||bad("arguments 객체가 필요합니다."))?;
        // Keep the specialist validators: they report all invalid brief/macro fields together.
        if matches!(name,"run_auto_bim_macro"|"run_autonomous_bim"|"route_tie_in"|"create_multi_story_shaft"){return Ok(());}
        let schema=&def.meta["inputSchema"];
        if let Some(keys)=schema["required"].as_array(){
            for k in keys.iter().filter_map(Value::as_str){if !obj.contains_key(k){return Err(bad(format!("{k} 값을 주세요.")));}}
        }
        for (k,v) in obj{
            let prop=&schema["properties"][k];
            let valid=match prop["type"].as_str(){
                Some("integer")=>int_of(v).is_some(),Some("number")=>v.is_number(),Some("string")=>v.as_str().is_some_and(|s|!s.trim().is_empty()),
                Some("boolean")=>v.is_boolean(),Some("array")=>v.is_array(),_=>false
            };
            // 5B-2 fix3: what the argument takes, in words (the caller names the tool)
            let fail=||bad(arg_hint(k,v,prop));
            if !valid{return Err(fail());}
            if matches!(k.as_str(),"path"|"old_path"|"save_path"){
                if self.sandbox_mode{return Err(bad("샌드박스에서는 파일 경로를 빼세요."));}
                if self.live_editor&&!Path::new(v.as_str().unwrap()).is_absolute(){return Err(bad("창에서는 절대 경로를 주세요."));}
            }
            if k=="source_mpa"&&v.as_f64().unwrap()>2.{return Err(bad("MPa 단위인지 확인하세요. 상한은 2.0 MPa입니다."));}
            if let Some(x)=v.as_f64(){
                if prop["minimum"].as_f64().is_some_and(|m|x<m)||prop["maximum"].as_f64().is_some_and(|m|x>m){return Err(fail());}
            }
            if prop["enum"].as_array().is_some_and(|a|!a.iter().any(|x|x==v || (k=="category" && x.as_str().unwrap().eq_ignore_ascii_case(v.as_str().unwrap())))){return Err(fail());}
            if (k=="level"&&int_of(v).unwrap()>=self.proj.levels.len() as u64)||(k=="created_on"&&!timestamp(v.as_str().unwrap())){return Err(fail());}
            if k=="ids"{
                let mut missing=vec![];
                for id in v.as_array().unwrap(){let id=int_of(id).ok_or_else(fail)?;if !self.proj.elements.iter().any(|e|e.id==id){missing.push(id);}}
                if !missing.is_empty(){return Err(bad(format!("not_found: {missing:?}. 요소 번호를 확인하세요.")));}
            }
        }
        if args.get("save_path").is_some()&&args.get("path").is_some(){return Err(bad("path 하나만 주세요."));}
        Ok(())
    }
    pub(super) fn load_file(&mut self,args:&Value)->Result<Value,Failure>{
        let path=PathBuf::from(args["path"].as_str().unwrap());
        let (p,lost)=crate::model::read_project_report(&read_capped(&path,crate::p21::MAX_BYTES).map_err(bad)?).map_err(bad)?;
        if self.file.as_ref()!=Some(&path)||!crate::app::same_as_file(&self.proj,&p){
            if self.live_editor && self.dirty && args["discard_changes"]!=true{return Err(bad("저장하지 않은 변경이 있습니다. 먼저 저장하거나 discard_changes:true를 주세요."));}
            self.snapshot_whole();
            self.proj=p;self.run=None;self.file=Some(path);self.selected.clear();
            self.cur_view=0;self.cur_level=self.proj.views[0].level;self.dirty=false;
        }
        if lost {self.file=None;self.dirty=true;}
        Ok(json!({"ok":true,"warning":lost.then_some(crate::model::RUN_WARNING),"path": self.file,"element_count":self.proj.elements.len()}))
    }
    pub(super) fn save_file(&mut self,args:&Value)->Result<Value,Failure>{
        let path=args["path"].as_str().map(Path::new).or(self.file.as_deref()).ok_or_else(||bad("저장할 path를 주세요."))?;
        let current=Some(path)==self.file.as_deref();
        // 5A-1 review A1: a saved model carries the GUID its exports were made with
        self.proj.ensure_guid();
        let data=self.proj.as_saved(serde_json::to_vec_pretty).map_err(bad)?;
        let dst=write_one(path,&data,current||args["overwrite"]==true).map_err(bad)?;
        if current{self.dirty=false;}
        Ok(json!({"ok":true,"path":dst,"bytes":data.len(),"copy":!current}))
    }
}

pub(super) fn input_file(args:&Value,path:&str,key:&str,binary:bool)->Result<Vec<u8>,Failure>{
    match (args[path].as_str(),args[key].as_str()){
        (Some(p),None)=>read_capped(Path::new(p),crate::p21::MAX_BYTES).map_err(bad),
        (None,Some(s))=>if binary{base64_decode(s)}else{Ok(s.as_bytes().to_vec())},
        _=>Err(bad(format!("{path} 또는 {key} 중 하나를 주세요.")))
    }
}

/// A file of at most `max` bytes. The size is looked at before anything is read
/// (5A-1 review B11), and the read stops after `max + 1` bytes in case it grew.
pub(super) fn read_capped(path:&Path,max:usize)->Result<Vec<u8>,String>{
    use std::io::Read;
    let too_big=|n:u64|format!("파일이 너무 큽니다 ({} MB, 한도 {} MB).",n>>20,max>>20);
    let file=fs::File::open(path).map_err(|e|e.to_string())?;
    let len=file.metadata().map_err(|e|e.to_string())?.len();
    if len>max as u64 {return Err(too_big(len));}
    let mut out=Vec::with_capacity(len as usize);
    file.take(max as u64+1).read_to_end(&mut out).map_err(|e|e.to_string())?;
    if out.len()>max {return Err(too_big(out.len() as u64));}
    Ok(out)
}

/// Publish a completed sibling. The no-overwrite case must not race a second writer.
pub(super) fn write_one(path:&Path,bytes:&[u8],overwrite:bool)->io::Result<PathBuf>{
    static SEQ:std::sync::atomic::AtomicU64=std::sync::atomic::AtomicU64::new(0);
    let path=std::path::absolute(path)?;
    let tmp=path.with_file_name(format!(".planbom-{}-{}.tmp",std::process::id(),SEQ.fetch_add(1,std::sync::atomic::Ordering::Relaxed)));
    let mut file=fs::File::create_new(&tmp)?;
    let result=(||{
        file.write_all(bytes)?;file.sync_all()?;drop(file);
        if overwrite {fs::rename(&tmp,&path)}else{fs::hard_link(&tmp,&path)}
    })();
    if result.is_err()||!overwrite{let _=fs::remove_file(&tmp);}
    result.map(|_|path)
}
fn emit_artifact(id:&Value,def:&ToolDef,args:&Value,mut data:Value)->Result<Value,Failure>{
    let Some((mut key,mut name))=def.artifact else{return Ok(data)};
    if key=="cobie_json"&&args["include_zip"]==true {key="zip_base64";name="cobie.zip";}
    let raw=data.as_object_mut().unwrap().remove(key).ok_or_else(||bad("결과 파일이 없습니다."))?;
    let text=raw.as_str().ok_or_else(||bad("결과 형식 오류"))?;
    let mut bytes=if key.ends_with("_base64")||key=="image"{base64_decode(text)?}else{text.as_bytes().to_vec()};
    // 5A-3 (review, later 9): a CSV text of the answer has no U+FEFF; the file a person opens does (O12)
    if name.ends_with(".csv")&&!bytes.starts_with("\u{FEFF}".as_bytes()){bytes.splice(0..0,"\u{FEFF}".bytes());}
    data["bytes"]=json!(bytes.len());data["file_name"]=json!(name);
    if let Some(p)=args["path"].as_str().or_else(||args["save_path"].as_str()){
        data["path"]=json!(write_one(Path::new(p),&bytes,args["overwrite"]==true).map_err(|e|bad(format!("{e}. 파일 경로와 overwrite:true를 확인하세요.")))?);
    }else{
        data[key]=raw;
        if key!="image"&&args["inline"]!=true&&over_limit(id,&data){
            data.as_object_mut().unwrap().remove(key);
            data["omitted"]=json!(true);data["hint"]=json!("path나 inline:true를 주세요.");
            // A long schedule can exceed the wire budget a second time even
            // without its CSV. Keep counts and the normal explicit full export.
            if name == "spool-schedule.csv" && over_limit(id, &data) {
                let map = data.as_object_mut().unwrap();
                let runs = map.remove("brace_runs").and_then(|v| v.as_array().map(Vec::len));
                map.remove("coverage");
                data["brace_run_count"] = json!(runs);
                data["details_omitted"] = json!(true);
                data["hint"] = json!("구간별 버팀대, 구획별 살수와 전체 CSV는 inline:true 또는 path를 주세요.");
            }
        }
    }
    Ok(data)
}
const TEXT_LIMIT:usize=50_000;

// Measure the response the caller will see, including the request id, indentation
// and JSON escaping inside content.text. Counting the raw file alone undercounts it.
fn over_limit(id:&Value,data:&Value)->bool{
    too_long(id,&envelope(data,data["ok"]==false))
}
fn too_long(id:&Value,result:&Value)->bool{
    json!({"jsonrpc":"2.0","id":id,"result":result})
        .to_string().chars().nth(TEXT_LIMIT).is_some()
}

fn limit_script(id:&Value,data:&mut Value){
    if !over_limit(id,data){return;}
    // Remove the bodies as a group. The order of the commands must not decide
    // which files get a budget. Keep all file names, byte counts and diagnostics.
    if let Some(rows)=data["results"].as_array_mut(){
        for row in rows {
            let tool=match row["command"].as_str(){
                Some("TABCSV")=>"export_tab_report",
                Some("COBIE")=>"export_cobie24",
                Some("EXPORT")=>"export_planscript",
                Some("PDFPLOT")=>"export_pdf_plot",
                Some("SPOOL")=>"analyze_fab_spools",
                Some("KECPANEL")=>"evaluate_kec_panel",
                _=>"export"
            };
            if let Some(file)=row.get_mut("artifact").and_then(Value::as_object_mut){
                file.remove("text");file.remove("base64");
                file.insert("omitted".into(),json!(true));
                file.insert("hint".into(),json!(format!("{tool} 또는 inline:true를 사용하세요.")));
            }
        }
    }
    if !over_limit(id,data){return;}
    // Prefer failed commands, including an error after a run of long HELP
    // messages. The ordinal disambiguates commands on the same source line.
    let Some(mut rows)=data.as_object_mut().and_then(|v|v.remove("results")) else{return};
    let Some(rows)=rows.as_array_mut() else{return};
    for (i,row) in rows.iter_mut().enumerate(){row["ordinal"]=json!(i+1);}
    let errors=rows.iter().filter(|v|v["ok"]==false).collect::<Vec<_>>();
    let good=rows.iter().filter(|v|v["ok"]!=false).collect::<Vec<_>>();
    let mut summary=json!({
        "ok":data["ok"],"error":data["error"],"applied":data["applied"],"dry_run":data["dry_run"],
        "ok_count":data["ok_count"],"err_count":data["err_count"],"summary":data["summary"],
        "total":rows.len(),"shown":0,"omitted":true,"results":[],
        "hint":"표시 한도를 넘었습니다. 적용 여부를 확인하세요. 전체 응답은 실행 전에 inline:true를 지정하세요."
    });
    for (name,count) in [("added","added_count"),("deleted","deleted_count"),("modified","modified_count")]{
        summary[count]=json!(data[name].as_array().map_or(0,Vec::len));
    }
    let bytes=rows.iter().filter_map(|r|r["artifact"]["bytes"].as_u64()).sum::<u64>();
    if bytes>0{summary["bytes"]=json!(bytes);}
    let show=|v:&mut Value,n:usize|{
        let mut kept=errors.iter().chain(&good).take(n).collect::<Vec<_>>();
        kept.sort_unstable_by_key(|row|row["ordinal"].as_u64());
        v["errors"]=Value::Array(errors.iter().take(n).map(|r|json!({
            "line":r["line"],"ordinal":r["ordinal"],"error":r["message"]
        })).collect());
        v["results"]=json!(kept);
        v["shown"]=json!(n);
        v["omitted_errors"]=json!(errors.len().saturating_sub(n));
    };
    let mut lo=usize::from(!errors.is_empty());
    let mut hi=rows.len().min(TEXT_LIMIT/16)+1;
    while lo+1<hi{
        let mid=lo+(hi-lo)/2;
        show(&mut summary,mid);
        if over_limit(id,&summary){hi=mid;}else{lo=mid;}
    }
    show(&mut summary,lo);
    if over_limit(id,&summary){
        // Leave room for a long id without sacrificing the first diagnosis.
        for key in ["errors","added_count","deleted_count","modified_count","summary","error"]{
            summary.as_object_mut().unwrap().remove(key);
        }
        summary["hint"]=json!("실행 전에 inline:true를 지정하세요.");
        if let Some(first)=errors.first(){
            let fields=summary.as_object_mut().unwrap();
            fields.remove("hint");
            fields.remove("ok_count");
            summary["errors"]=json!([{"line":first["line"],"ordinal":first["ordinal"]}]);
            let mut message=first["message"].as_str().unwrap_or_default().to_owned();
            if message.chars().count()>1024{
                let end=message.chars().rev().take(256).collect::<Vec<_>>();
                message=message.chars().take(740).chain(" ... ".chars()).chain(end.into_iter().rev()).collect();
            }
            summary["results"][0]=json!({"ordinal":first["ordinal"],"line":first["line"],
                "command":first["command"].as_str().unwrap_or_default().chars().take(48).collect::<String>(),
                "ok":false,"message":message});
        }
    }
    *data=summary;
}

const SHORT_ID:&str="실행하지 않았습니다. 요청 id를 줄이세요.";

// Check the exact final wire form, including the omission notice. Try compact
// JSON before rejecting a result whose mandatory fields cannot fit.
fn bounded_result(id:&Value,data:&Value)->Result<Value,Failure>{
    let mut result=envelope(data,data["ok"]==false);
    if too_long(id,&result){
        result["content"][0]["text"]=Value::String(data.to_string());
        if too_long(id,&result){return Err(bad(SHORT_ID));}
    }
    Ok(result)
}

fn envelope(data:&Value,failed:bool)->Value{
    let mut content=vec![json!({"type":"text","text":serde_json::to_string_pretty(data).unwrap_or_default()})];
    if let Some(image)=data.get("image"){content.push(json!({"type":"image","data":image,"mimeType":"image/png"}));}
    json!({"content":content,"isError":failed})
}
// Keep the usual error object whenever it fits. M2 also allows a JSON
// string in content.text. Only use it if the object would cost the hint.
fn fit_id_refusal(id: &Value, result: &mut Value) {
    const MIN_HINT: &str = "id단축";
    const HINTS: [&str; 5] = ["id를 줄이세요.", "id를 줄이세요", "id 줄이세요", "id 단축", MIN_HINT];
    for as_object in [true, false] {
        for hint in HINTS {
            let detail = if as_object { json!({"error": hint}) } else { json!(hint) };
            result["content"][0]["text"] = Value::String(detail.to_string());
            if !too_long(id, result) {
                return;
            }
        }
    }
    // Even a JSON string with the target and action cannot fit. Keep the
    // original id, valid MCP error and machine-readable correction.
    result["content"][0]["text"] = Value::String(json!({"error": MIN_HINT}).to_string());
}
pub(crate) fn tool_error(id:Value,msg:&str)->Value{
    let msg=msg.chars().take(9800).collect::<String>();
    let mut result=envelope(&json!({"ok":false,"error":msg}),true);
    if too_long(&id,&result){
        if msg == SHORT_ID {
            fit_id_refusal(&id, &mut result);
        } else {
            // A transport failure may have occurred after an edit. Never claim it
            // was not applied or recommend retrying it.
            let hint = "적용 여부와 입력을 확인하고 id를 줄이세요.";
            result["content"][0]["text"] = Value::String(json!({"error":hint}).to_string());
        }
    }
    json!({"jsonrpc":"2.0","id":id,"result":result})
}
pub(super) fn error(id:Value,code:i32,msg:&str)->Value{
    json!({"jsonrpc":"2.0","id":id,"error":{"code":code,"message":msg.chars().take(9800).collect::<String>()}})
}
pub(super) fn line(reader:&mut impl BufRead,first:&mut bool)->io::Result<Option<String>>{
    let mut buf=vec![];
    loop{
        buf.clear();
        if reader.read_until(b'\n',&mut buf)?==0{return Ok(None)}
        let bytes=if std::mem::take(first){buf.strip_prefix(&[239,187,191]).unwrap_or(&buf)}else{&buf};
        let s=std::str::from_utf8(bytes).unwrap_or("{").trim();
        if !s.is_empty(){return Ok(Some(s.into()));}
    }
}
impl McpServer{
    pub fn run_stdio(&mut self)->io::Result<()>{
        let mut input=io::stdin().lock();let mut out=io::stdout().lock();let mut first=true;
        let persist=|s:&Self|->io::Result<()>{if let Some(dst)=&s.out{write_one(dst,&serde_json::to_vec_pretty(&s.proj)?,true)?;}Ok(())};
        while let Some(raw)=line(&mut input,&mut first)?{
            if let Some(reply)=self.handle_json_str(&raw){
                if self.dirty{persist(self)?;}
                writeln!(out,"{reply}")?;out.flush()?;
            }
        }
        persist(self)
    }
    pub fn handle_json_str(&mut self,raw:&str)->Option<Value>{
        let req:Value=match serde_json::from_str(raw){Ok(v)=>v,Err(_)=>return Some(error(Value::Null,-32700,"JSON 또는 UTF-8 오류"))};
        let id=req["id"].clone();
        if req.get("method").is_none()&&req.is_object()&&(req.get("result").is_some()||req.get("error").is_some()){return None;}
        let Some(method)=req["method"].as_str() else{return Some(error(id,-32600,"method가 필요합니다."))};
        if !req.is_object()||req.get("jsonrpc").is_some_and(|v|v!="2.0")||method.is_empty(){return Some(error(id,-32600,"잘못된 요청입니다."));}
        req.get("id")?;
        if !id.is_number()&&!id.is_string(){return Some(error(Value::Null,-32600,"id를 확인하세요."));}
        let params=&req["params"];
        if req.get("params").is_some()&&!params.is_object(){return Some(error(id,-32602,"params 객체가 필요합니다."));}
        let result=match method{
            "initialize"=>{
                let asked=params["protocolVersion"].as_str().unwrap_or("2024-11-05");
                let version=["2025-11-25","2025-06-18"].into_iter().find(|v|*v<=asked).unwrap_or("2024-11-05");
                let mut res=json!({"protocolVersion":version,"capabilities":{"tools":{}},"serverInfo":{"name":"planbom-mcp","version":env!("CARGO_PKG_VERSION")}});
                if !self.live_editor&&self.file.is_none(){res["instructions"]=json!(NO_WINDOW);}res
            },
            "ping"=>json!({}),
            "tools/list"=>json!({"tools":registry().iter().filter(|d|self.is_tool_allowed(&d.name)).map(|d|&d.meta).collect::<Vec<_>>()}),
            "tools/call"=>{
                let name=params["name"].as_str().unwrap_or_default();
                let Some(def)=definition(name) else{return Some(error(id,-32602,"tools/list에서 도구 이름을 확인하세요."))};
                let empty=json!({});let args=params.get("arguments").unwrap_or(&empty);
                if !args.is_object(){return Some(error(id,-32602,"arguments 객체가 필요합니다."));}
                // Refuse unrepresentable ids before any work. A control character
                // needs at most six serialized characters (plus the envelope).
                // A long id is never rewritten, including when it alone exhausts M6.
                if id.as_str().is_some_and(|s|s.len().saturating_mul(6)+256>TEXT_LIMIT)
                    && too_long(&id,&envelope(&json!({"ok":false,"error":SHORT_ID}),true)){
                    return Some(tool_error(id,SHORT_ID));
                }
                let dup=crate::brief::duplicate_keys(raw);
                if !dup.is_empty(){return Some(tool_error(id,&format!("두 번 나온 인수입니다. 하나만 적어 주세요. {}",dup.iter().map(|k|format!("`{}`이 두 번 나옴",k.trim_start_matches("params.arguments."))).collect::<Vec<_>>().join(", "))));}
                let result=std::panic::catch_unwind(std::panic::AssertUnwindSafe(||{
                    crate::parts::sync(&self.proj.parts);
                    if def.effect==Effect::Read{
                        let data=self.call_tool(name,args)?;
                        let mut data=emit_artifact(&id,def,args,data)?;
                        if def.artifact.is_some() && args["inline"]!=true && args.get("path").is_none() && args.get("save_path").is_none(){
                            let image=data.as_object_mut().and_then(|v|v.remove("image"));
                            let mut result=bounded_result(&id,&data)?;
                            if let Some(img)=image{result["content"].as_array_mut().unwrap().push(json!({"type":"image","data":img,"mimeType":"image/png"}));}
                            return Ok(result);
                        }
                        return Ok(envelope(&data,data["ok"]==false));
                    }
                    // Only validated, successful transactions may publish their new stacks.
                    let mut next=self.clone();
                    #[cfg(test)] if name=="run_planscript"&&args["script"]=="__TEST_PANIC__"{next.proj.elements.clear();panic!("test fault");}
                    let mut data=next.call_tool(name,args)?;
                    let response=if name=="run_planscript"&&args["inline"]!=true{
                        limit_script(&id,&mut data);
                        // Validate before publishing the cloned model and both stacks.
                        bounded_result(&id,&data)?
                    }else{envelope(&data,data["ok"]==false)};
                    if data["ok"]!=false {
                        if !matches!(name,"load_project"|"save_project") &&
                            (next.replaced||next.moved.is_some()||next.dropped_history||self.undo_stack.len()!=next.undo_stack.len()||!crate::app::same_content(&next.proj,&self.proj)){next.dirty=true;}
                        crate::parts::sync(&next.proj.parts);
                        *self=next;
                    }
                    Ok(response)
                }));
                match result{
                    Ok(Ok(response))=>response,
                    Ok(Err((_,msg))) if msg==SHORT_ID=>return Some(tool_error(id,SHORT_ID)),
                    Ok(Err((_,msg)))=>return Some(tool_error(id,&format!("{name}: {msg} 인수와 실행 조건을 확인하세요."))),
                    Err(_)=>return Some(tool_error(id,&format!("내부 오류: {name}. 입력을 확인하세요."))),
                }
            }
            _=>return Some(error(id,-32601,"Method not found"))
        };
        Some(json!({"jsonrpc":"2.0","id":id,"result":result}))
    }
}

#[cfg(test)]
mod tests{
    use super::*;
    /// The whole tools/call answer, error or not.
    fn answer(s:&mut McpServer,n:&str,a:Value)->Value{
        s.handle_json_str(&json!({"id":9,"jsonrpc":"2.0","method":"tools/call","params":{"name":n,"arguments":a}}).to_string()).unwrap()
    }
    /// 5B-2 fix (m14 refused them): through tools/call, `path` saves the drawing set, a
    /// second save to it is refused until `overwrite:true`, `inline:true` gives it all; an
    /// argument the tool list does not show (`include_sdl`) is refused as before.
    #[test]
    fn pdf_plot_takes_its_listed_file_arguments(){
        let dir=std::env::temp_dir().join(format!("planbom-pdfargs-{}",std::process::id()));
        let _=fs::remove_dir_all(&dir);fs::create_dir_all(&dir).unwrap();
        let path=dir.join("d.pdf");let p=path.to_str().unwrap();
        let mut s=McpServer::new(Project::blank());
        let a=request(&mut s,"export_pdf_plot",json!({"path":p,"text_mode":"ascii"}),true);
        assert_eq!(a["path"].as_str().map(PathBuf::from),Some(std::path::absolute(&path).unwrap()),"{a}");
        let first=fs::read(&path).unwrap();assert!(first.starts_with(b"%PDF"));
        let again=answer(&mut s,"export_pdf_plot",json!({"path":p}));
        assert_eq!(again["result"]["isError"],true,"{again}");assert!(!again.to_string().contains("모르는 인수"),"{again}");
        assert_eq!(fs::read(&path).unwrap(),first,"not written over");
        let b=request(&mut s,"export_pdf_plot",json!({"path":p,"overwrite":true}),true);
        assert!(b["path"].is_string());assert_ne!(fs::read(&path).unwrap(),first,"outline text, not ascii");
        let c=request(&mut s,"export_pdf_plot",json!({"inline":true}),true);
        assert!(base64_decode(c["pdf_base64"].as_str().unwrap()).unwrap().starts_with(b"%PDF"));
        let bad=answer(&mut s,"export_pdf_plot",json!({"include_sdl":true})).to_string();
        assert!(bad.contains("include_sdl"),"{bad}");
        // 5B-2 fix3: the tool's name once, and the argument's fault in words, not JSON
        assert_eq!(bad.matches("export_pdf_plot:").count(),1,"{bad}");assert!(bad.contains("모르는 인수 include_sdl"),"{bad}");
        let empty=answer(&mut s,"export_pdf_plot",json!({"path":""})).to_string();
        assert!(empty.contains("path 값이 비었습니다"),"{empty}");
        // 5B-2 fix4: an empty value says what it takes too; an array the kind of its items
        let mode=answer(&mut s,"export_pdf_plot",json!({"text_mode":""})).to_string();
        assert!(mode.contains("text_mode 값이 비었습니다(")&&mode.contains("outline")&&mode.contains("ascii")&&mode.contains("형식 string"),"{mode}");
        let ids=answer(&mut s,"select_elements",json!({"ids":"x"})).to_string();
        assert!(ids.contains("형식 integer의 배열"),"{ids}");
        let limit=answer(&mut s,"list_elements",json!({"limit":0})).to_string();
        assert!(limit.contains("기본 200")&&limit.contains("범위 1~1000"),"{limit}");assert!(!empty.contains("\\\"type\\\""),"{empty}");
        let range=answer(&mut s,"export_pdf_plot",json!({"text_mode":"wide"})).to_string();
        assert!(range.contains("text_mode 값과 범위를 확인하세요(")&&range.contains("값 "),"{range}");assert!(!range.contains("\\\"enum\\\""),"{range}");
        fs::remove_dir_all(&dir).unwrap();
    }
    /// Every argument the tool list shows is known to the tool's own checker (the names
    /// only: any value is given, so a wrong value may still be refused), and every tool
    /// that returns a file takes `inline:true` through tools/call.
    #[test]
    fn listed_arguments_are_known(){
        for d in registry(){
            let Some(spec)=super::super::arg_spec(&d.name) else{continue};
            for k in d.meta["inputSchema"]["properties"].as_object().unwrap().keys(){
                if let Err((_,m))=super::super::check_args(&d.name,&json!({k:true}),spec){
                    assert!(!m.contains("모르는 인수")&&!m.contains("브리프 키"),"{}: {k}: {m}",d.name);
                }
            }
        }
        let mut s=McpServer::new(Project::blank());
        for d in registry().iter().filter(|d|d.artifact.is_some()&&d.effect==Effect::Read){
            let v=answer(&mut s,&d.name,json!({"inline":true})).to_string();
            assert!(!v.contains("모르는 인수")&&!v.contains("inline 값"),"{}: {v}",d.name);
        }
    }
    fn request(s:&mut McpServer,n:&str,a:Value,ok:bool)->Value{
        let v=s.handle_json_str(&json!({"id":9,"jsonrpc":"2.0","method":"tools/call","params":{"name":n,"arguments":a}}).to_string()).unwrap();
        assert_eq!(v["result"]["isError"],!ok,"{v}");
        serde_json::from_str(v["result"]["content"][0]["text"].as_str().unwrap()).unwrap()
    }
    #[test]
    fn late_failure_keeps_ordinal_advice_and_application_state(){
        let script=format!("WALL a=(0,0) b=(3500,0);{}WALL a=(0,0) b=(3000,0) t=bad\nBAD", "HELP;".repeat(10));
        for partial in [false,true]{
            let mut s=McpServer::new(Project::blank());
            let out=request(&mut s,"run_planscript",json!({"script":script,"partial":partial}),partial);
            assert_eq!(out["err_count"],2);
            assert_eq!(out["omitted_errors"],0);
            assert_eq!(out["applied"],partial);
            let failed=out["results"].as_array().unwrap().iter().find(|r|r["ok"]==false).unwrap();
            assert_eq!(failed["ordinal"],12);
            assert_eq!(failed["line"],1);
            assert_eq!(failed["command"],"WALL");
            assert!(failed["message"].as_str().is_some_and(|m|m.contains("t=bad")&&m.contains("숫자만")));
            assert_eq!(out["errors"][0]["ordinal"],12);
            assert_eq!(s.proj.elements.len(),usize::from(partial));
            assert_eq!(s.undo_stack.len(),usize::from(partial));
            if partial{request(&mut s,"undo",json!({}),true);assert!(s.proj.elements.is_empty());}
        }
    }
    #[test]
    fn long_ids_fit_after_omission_or_refuse_before_publish(){
        let mut s=McpServer::new(Project::blank());
        let send=|s:&mut McpServer,id:String,name:&str,args:Value,fail:bool|{
            let raw=json!({"id":id,"jsonrpc":"2.0","method":"tools/call","params":{"name":name,"arguments":args}});
            let out=s.handle_json_str(&raw.to_string()).unwrap();
            assert_eq!(out["id"],id);
            assert_eq!(out["result"]["isError"],fail);
            if id.len()<=50_000{assert!(out.to_string().chars().count()<=50_000);}
            serde_json::from_str::<Value>(out["result"]["content"][0]["text"].as_str().unwrap()).unwrap()
        };
        for tool in ["run_planscript","export_planscript"]{
            let args=if tool=="run_planscript"{json!({"script":"EXPORT all"})}else{json!({})};
            let out=send(&mut s,"i".repeat(49_600),tool,args,false);
            assert_eq!(out["omitted"],true);
            assert!(out["bytes"].as_u64().unwrap()>0);
            assert!(out["hint"].as_str().unwrap().contains("inline:true"));
        }
        let bad=format!("{}WALL a=(0,0) b=(3000,0) t=bad","HELP;".repeat(10));
        let out=send(&mut s,"i".repeat(49_600),"run_planscript",json!({"script":bad}),true);
        assert_eq!(out["results"][0]["ordinal"],11);
        assert!(out["results"][0]["message"].as_str().unwrap().contains("t=bad"));
        let wall=json!({"script":"WALL a=(0,0) b=(3000,0)"});
        for _ in 0..2{request(&mut s,"run_planscript",wall.clone(),true);}
        request(&mut s,"undo",json!({}),true);
        request(&mut s,"select_elements",json!({"ids":[1]}),true);
        let before=json!(s.proj);
        for id in ["i".repeat(49_800),"\"".repeat(24_900),"가".repeat(50_001)]{
            let err=send(&mut s,id,"run_planscript",wall.clone(),true);
            assert!(err["error"].as_str().unwrap().contains("id"));
            assert_eq!(json!(s.proj),before);
            assert_eq!(s.selected,[1]);
            assert_eq!((s.undo_stack.len(),s.redo_stack.len()),(1,1));
        }
        request(&mut s,"redo",json!({}),true);
        assert_eq!(s.proj.elements.len(),2);
    }
    #[test]
    fn id_refusal_uses_the_available_wire_budget_without_committing() {
        let mut s = McpServer::new(Project::blank());
        let wall = json!({"script":"WALL a=(0,0) b=(3000,0)"});
        for _ in 0..2 { request(&mut s, "run_planscript", wall.clone(), true); }
        request(&mut s, "undo", json!({}), true);
        request(&mut s, "select_elements", json!({"ids":[1]}), true);
        let before = json!(s.proj);

        // The MCP text contains JSON. Escaping both levels costs 105 characters
        // with {"error":"..."}, or 93 with a JSON string, before id and hint.
        for n in [49_887, 49_885, 49_886, 49_888, 49_889, 49_890, 49_891, 49_892,
                  49_900, 49_902, 49_903, 49_904, 49_911, 50_001] {
            for unit in ["a", "한", "\"\\\n\u{1}"] {
                let width = json!(unit).to_string().chars().count() - 2;
                let id = unit.repeat(n / width) + &"x".repeat(n % width);
                for (name, args) in [("export_planscript", json!({})), ("run_planscript", wall.clone())] {
                    let raw = json!({"jsonrpc":"2.0","id":id,"method":"tools/call",
                        "params":{"name":name,"arguments":args}});
                    let reply = s.handle_json_str(&raw.to_string()).unwrap();
                    let wire = reply.to_string();
                    let r: Value = serde_json::from_str(&wire).unwrap();
                    assert_eq!(r["id"], id);
                    assert_eq!(r["jsonrpc"], "2.0");
                    assert_eq!(r["result"]["isError"], true);
                    let text = &r["result"]["content"][0];
                    assert_eq!(text["type"], "text");
                    let detail: Value = serde_json::from_str(text["text"].as_str().unwrap()).unwrap();
                    let hint = detail["error"].as_str().or_else(|| detail.as_str()).unwrap();
                    assert!(hint.contains("id") && (hint.contains("줄이") || hint.contains("단축")));
                    let len = wire.chars().count();
                    assert_eq!(len <= 50_000, n + 93 + "id단축".chars().count() <= 50_000,
                        "encoded id {n}, wire {len}");
                    if n + 105 + "id단축".chars().count() <= 50_000 {
                        assert_eq!(detail["error"], hint);
                    }
                    assert_eq!(json!(s.proj), before);
                    assert_eq!(s.selected, [1]);
                    assert_eq!((s.undo_stack.len(), s.redo_stack.len()), (1, 1));
                }
            }
        }
        request(&mut s, "redo", json!({}), true);
        request(&mut s, "redo", json!({}), false);
        assert_eq!(s.proj.elements.len(), 2);
        request(&mut s, "undo", json!({}), true);
        assert_eq!(json!(s.proj), before);
        request(&mut s, "undo", json!({}), true);
        request(&mut s, "undo", json!({}), false);
        assert!(s.proj.elements.is_empty());
    }
    #[test]
    fn autonomous_offline_refusal_is_a_tool_error(){
        let mut s=McpServer::new(Project::blank());
        let args=json!({"brief":{"preset":"office"},"base":"new","offline_mode":false});
        let tool="run_autonomous_bim";
        assert_eq!(s.call_tool(tool,&args).unwrap_err().0,-32602);
        let e=request(&mut s,tool,args,false);
        assert!(e["error"].as_str().is_some_and(|m|m.contains("offline_mode")&&m.contains("true")));
        for args in [json!({"offline_mode":false,"unknown":true}),json!({"offline_mode":"false"}),json!({"offline_mode":null})]{
            request(&mut s,tool,args,false);
        }
        assert!(s.proj.elements.is_empty()&&s.undo_stack.is_empty()&&s.redo_stack.is_empty());
    }

    #[test]
    fn protocol_and_transaction(){
        // (5A-1 review A1: a server holds a project with a GUID; given here so the model
        // compared is the one the server holds)
        let mut p=Project::blank();p.ensure_guid();
        let mut s=McpServer::new(p.clone());
        let cnt=|x:&McpServer|registry().iter().filter(|d|x.is_tool_allowed(&d.name)).count();
        assert_eq!((cnt(&s),cnt(&McpServer::new_sandbox(p.clone(),false)),cnt(&McpServer::new_sandbox(p.clone(),true))),(35,24,32));
        for (want,answer) in [("2025-11-25","2025-11-25"),("2025-06-18","2025-06-18"),("2024-11-05","2024-11-05"),("2025-03-26","2024-11-05"),("1999-01-01","2024-11-05"),("2026-07-28","2025-11-25")]{
            let v=s.handle_json_str(&json!({"id":"A","method":"initialize","params":{"protocolVersion":want}}).to_string()).unwrap();
            assert_eq!(v["result"]["protocolVersion"],answer);
        }
        let script="WALL a=(0,0) b=(6000,0); WALL a=abc b=(1,1); WALL a=(0,0) b=(0,4000)";
        let run="run_planscript";
        request(&mut s,run,json!({"script":script}),false);
        assert_eq!((s.proj.elements.len(),s.undo_stack.len()),(0,0));
        request(&mut s,run,json!({"script":script,"partial":true}),true);
        assert_eq!((s.proj.elements.len(),s.undo_stack.len()),(2,1));
        request(&mut s,"select_elements",json!({"ids":[1]}),true);
        let before=json!(s.proj);
        for (n,args) in [
            (run,json!({"script":"MOVE id=1 dx=500","dry_run":"true"})),
            (run,json!({"script":"UNDO;CLEAR foo"})),
            (run,json!({"script":"__TEST_PANIC__"})),
            ("select_elements",json!({"ids":[2,3]})),
            ("verify_nfpc103",json!({"source_mpa":450})),
            ("evaluate_kec_panel",json!({"supply_mode":"22.9kV"})),
            ("export_cobie24",json!({"created_on":"yesterday"})),
            ("import_bcf_zip",json!({"bcfzip_base64":"AQ="})),
            ("render_viewport_png",json!({"width":63})),
            ("list_elements",json!({"category":"uct"})),
        ]{
            request(&mut s,n,args,false);
            assert_eq!(json!(s.proj),before);assert_eq!(s.selected,[1]);assert_eq!((s.undo_stack.len(),s.redo_stack.len()),(1,0));
        }
        assert!(s.handle_json_str(r#"{"id":5,"method":"ping"}"#).unwrap()["result"].is_object());
        request(&mut s,run,json!({"script":"UNDO;COLUMN p=(10,20)"}),true);
        assert_eq!(s.proj.elements.len(),1);
        request(&mut s,"undo",json!({}),true);
        assert_eq!(json!(s.proj),json!(p));
        request(&mut s,run,json!({"script":"REDO","dry_run":true}),true);assert_eq!(json!(s.proj),json!(p));
        request(&mut s,"redo",json!({}),true);assert_eq!(s.proj.elements.len(),1);
    }
    #[test]
    fn artifacts_and_offsets(){
        let mut s=McpServer::new(Project::blank());
        for i in 0..329{s.proj.add(0,Kind::Text{p:p2(i as f32,0.),s:"q".into(),size:3.});}
        for (offset,count,next) in [(0,200,json!(200)),(200,129,Value::Null)]{
            let v=request(&mut s,"list_elements",json!({"offset":offset}),true);
            assert_eq!(v["total"],329);assert_eq!(v["count"],count);assert_eq!(v["next_offset"],next);
        }
        for size in [30000,40000]{
            for inline in [false,true]{
                let data=json!({"pdf_base64":base64_encode(&vec![7;size])});
                let out=emit_artifact(&json!(0),definition("export_pdf_plot").unwrap(),&json!({"inline":inline}),data).unwrap();
                assert_eq!(out["bytes"],size);assert_eq!(out["pdf_base64"].is_string(),inline||size==30000);
            }
        }
    }
    /// 5A-3 (review, later 9): the three CSV texts of MCP answers have no U+FEFF
    /// (a program reads them; `csv_bytes` is the text's length), and the file
    /// written from one with `path` starts with it once (stage 5 O12).
    #[test]
    fn f5a3_mcp_csv_text_has_no_mark_and_its_file_has_one(){
        let mut s=McpServer::new(crate::sample::sample_project());
        let dir=std::env::temp_dir().join(format!("pb-f5a3-csv-{}",std::process::id()));
        let _=fs::remove_dir_all(&dir);fs::create_dir_all(&dir).unwrap();
        for (tool,key) in [("analyze_fab_spools","csv"),("export_tab_report","tab_csv"),("evaluate_kec_panel","panel_schedule_csv")]{
            let v=request(&mut s,tool,json!({"inline":true}),true);
            let text=v[key].as_str().unwrap_or_else(||panic!("{tool}: {v}")).to_string();
            assert!(!text.is_empty()&&!text.starts_with('\u{FEFF}'),"{tool}");
            assert_eq!(v["csv_bytes"].as_u64(),Some(text.len() as u64),"{tool}");
            let p=dir.join(format!("{tool}.csv"));
            let w=request(&mut s,tool,json!({"path":p.to_string_lossy()}),true);
            let bytes=fs::read(&p).unwrap();
            assert_eq!(&bytes[..3],&[0xEF,0xBB,0xBF],"{tool}");
            assert_eq!(&bytes[3..],text.as_bytes(),"{tool}");
            assert_eq!(w["bytes"].as_u64(),Some(bytes.len() as u64),"{tool}");
        }
        let _=fs::remove_dir_all(&dir);
    }
    #[test]
    fn measured_checks(){
        let mut s=McpServer::new(Project::blank());
        let checks="run_engineering_checks";
        assert_eq!(request(&mut s,checks,json!({}),true)["airflow"]["status"],"not_evaluated");
        for (w,h) in [(300,200),(400,300)]{
            let t=format!("CLEAR all;EQUIP type=ahu pos=(0,0);DUCT a=(0,0) b=(6000,0) z=2800 w={w} h={h}; TERMINAL pos=(6000,0) flow=1800 z=2800");
            request(&mut s,"run_planscript",json!({"script":t}),true);
            let a=request(&mut s,checks,json!({}),true)["airflow"].clone();
            let row=&a["ducts"][0];eprintln!("air {row}");
            assert!((row["v_ms"].as_f64().unwrap()-500000./(w*h) as f64).abs()<0.01);
            assert_eq!(a["over"],usize::from(w==300));
        }
        request(&mut s,"run_planscript",json!({"script":"CLEAR all;DUCT from=(0,0) to=(4000,0) z=2800;DUCT from=(2000,-2000) to=(2000,2000) z=2900"}),true);
        let v=request(&mut s,checks,json!({}),true);
        let c=&v["clash"];assert_eq!(c["total"],1,"{v}");assert_eq!(c["items"][0]["point_mm"],json!([2000.0,0.0,2850.0]));
        assert_eq!(c["items"][0]["depth_mm"].as_f64(),Some(200.));
        let b=request(&mut s,"export_openbim_bcf",json!({"inline":true}),true);
        let topics=crate::openbim::import_bcf(&base64_decode(b["bcfzip_base64"].as_str().unwrap()).unwrap()).unwrap().topics;
        let mut card=crate::autobim::score_current(&s.proj,None);
        assert_eq!(topics.len(),card.defects.len());assert_eq!(b["issue_count"],topics.len());
        // stage 5 O9: no element and no place is no viewpoint; 60 are cut to 50
        let mut defect=card.defects[0].clone();defect.code="NO_POSITION".into();defect.position_mm=None;defect.element_ids.clear();defect.z_mm=None;card.defects=vec![defect;60];
        let items=crate::openbim::issues_from_defects(&s.proj,&card.defects,"T.ifc");
        assert_eq!(items.len(),50);assert!(items.iter().all(|i|i.point_mm.is_none()&&i.camera.is_none()));
        assert_eq!(items.iter().map(|i|&i.topic_guid).collect::<std::collections::HashSet<_>>().len(),50);
        let zip=crate::openbim::export_bcf_zip(&items).unwrap();let xml=String::from_utf8_lossy(&zip);
        assert!(!xml.contains("Coord:")&&!xml.contains("snapshot.png")&&!xml.contains("viewpoint.bcfv"));
        request(&mut s,"run_planscript",json!({"script":"CLEAR all;WALL a=(0,-2000) b=(0,2000); PIPE from=(-1000,0) to=(1000,0); AUTO_SLEEVES"}),true);
        let v=request(&mut s,checks,json!({}),true);
        assert_eq!(v["clash"]["total"],0);assert_eq!(v["wall_penetrations"]["with_sleeve"],1,"{v}");
    }
}

#[cfg(test)]
#[test]
fn script_wire_limit_includes_messages_id_and_escaping(){
    let id=json!("한글-\"\\-001");
    let response=|v:&Value|json!({"id":id,"jsonrpc":"2.0","result":envelope(v,false)});
    for ch in ["A","가"]{
        for expected in [49_999,50_000,50_001]{
            let mut v=json!({"ok":true,"results":[{"line":1,"command":"EXPORT","artifact":{
                "file_name":"export.planscript.txt","text":"","bytes":99999,"mime":"text/plain"},"message":"한글 \"메시지\" \\ \n"}]});
            let size=response(&v).to_string().chars().count();
            v["results"][0]["artifact"]["text"]=json!(ch.repeat(expected-size));
            let original=response(&v);assert_eq!(original.to_string().chars().count(),expected);
            limit_script(&id,&mut v);
            let wire=response(&v);
            if expected<=50_000{assert_eq!(wire,original);}else{
                assert_eq!(v["results"][0]["artifact"]["omitted"],true);
                assert_eq!(v["results"][0]["artifact"]["bytes"],99999);
                assert!(v["results"][0]["artifact"].get("text").is_none());
            }
            assert!(wire.to_string().chars().count()<=50_000);
        }
    }
    let mut s=McpServer::new(Project::blank());
    let raw=|script:String,inline:bool|json!({"id":id,"jsonrpc":"2.0","method":"tools/call",
        "params":{"name":"run_planscript","arguments":{"script":script,"inline":inline}}}).to_string();
    let rows=(0..565).map(|i|format!("TEXT p=({i},0) s=\"audit-{i}-ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghi\"")).collect::<Vec<_>>();
    let first=s.handle_json_str(&raw(rows.join(";"),false)).unwrap();
    assert_eq!(first["result"]["isError"],false);
    assert_eq!(s.proj.elements.len(),565);
    for script in ["EXPORT all".to_string(),"EXPORT all;EXPORT all".into(),format!("{}EXPORT all","HELP;".repeat(30))]{
        for inline in [false,true]{
            let out=s.handle_json_str(&raw(script.clone(),inline)).unwrap();
            assert_eq!(out["id"],id);assert_eq!(out["result"]["isError"],false);
            assert_eq!(out.to_string().chars().count()>50_000,inline);
            let data:Value=serde_json::from_str(out["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
            if !inline&&data["omitted"]==true{assert!(data["shown"].as_u64()<data["total"].as_u64());}
            else{let a=&data["results"].as_array().unwrap().last().unwrap()["artifact"];
                assert_eq!(a.get("text").is_some(),inline);assert!(a["bytes"].as_u64().unwrap()>40_000);}
        }
    }
}

#[cfg(test)]
mod b11_tests {
    use super::*;

    /// 5A-1 review B11: a file over the limit is refused by its size, with the size said.
    #[test]
    fn b11_a_file_over_the_limit_is_refused_by_its_size() {
        let dir = std::env::temp_dir().join(format!("planbom-b11-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let f = dir.join("a.ifc");
        fs::write(&f, vec![b'x'; 3 << 20]).unwrap();
        assert_eq!(read_capped(&f, 3 << 20).unwrap().len(), 3 << 20);
        let e = read_capped(&f, (3 << 20) - 1).unwrap_err();
        assert!(e.contains("3 MB") && e.contains("한도 2 MB"), "{e}");
        assert!(read_capped(&dir.join("none.ifc"), 10).is_err());
        fs::remove_dir_all(&dir).unwrap();
    }
}
