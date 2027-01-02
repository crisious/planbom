//! Multi-AI CLI provider management: Claude (`claude`), Codex (`codex`), and
//! Antigravity (`agy`). Handles auto-detection, version checks, read-only
//! non-interactive execution without console windows on Windows, and graceful
//! stubs on `wasm32`.

use crate::i18n::t;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::mpsc;
use serde_json::{json,Value};
#[cfg(not(target_arch="wasm32"))]
mod process;
use std::time::Duration;

/// How PlanBOM connects to AI features.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
pub enum AiMode {
    /// Use locally installed CLIs (Claude, Codex, Antigravity).
    #[default]
    LocalCli,
    /// Use direct Anthropic HTTPS API with an API key.
    ApiKey,
}

/// The three supported local AI CLIs.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug, Serialize, Deserialize)]
pub enum CliKind {
    Claude,
    Codex,
    Agy,
}

/// Wave 4 public alias for `CliKind`.
pub type Wave4CliKind = CliKind;

impl CliKind {
    pub const ALL: [CliKind; 3] = [CliKind::Claude, CliKind::Codex, CliKind::Agy];

    pub fn id(self) -> &'static str {
        match self {
            CliKind::Claude => "claude",
            CliKind::Codex => "codex",
            CliKind::Agy => "agy",
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            CliKind::Claude => "Claude CLI",
            CliKind::Codex => "Codex CLI",
            CliKind::Agy => "Antigravity CLI",
        }
    }

    pub fn role_title(self) -> &'static str {
        match self {
            CliKind::Claude => t("설계·물량 초안 / 계통 분석", "Design / Quantity Draft & Systems"),
            CliKind::Codex => t("수치·규격·간섭 정밀 검증", "Numbers / Specs / Clash Verification"),
            CliKind::Agy => t("교차 검증 의견 (도구 차단 확인 전)", "Review only (tool isolation unverified)"),
        }
    }

    pub fn role_brief(self) -> &'static str {
        match self {
            CliKind::Claude => t(
                "모델 물량·부자재 누락 공종 도출, 설비 계통 및 시공성 관점 초안 작성",
                "Missing BOM items, MEP systems and constructability draft",
            ),
            CliKind::Codex => t(
                "수량·단가·풍속/압력손실·간섭 좌표/치수 수치 검증 및 이상치 해결책 도출",
                "Verify quantities, prices, duct velocity/loss, clash geometry and fixes",
            ),
            CliKind::Agy => t(
                "도면 지표를 검토하고 빠진 검사를 제안합니다.",
                "Review drawing metrics and suggest additional checks.",
            ),
        }
    }

    pub fn index(self) -> usize {
        match self {
            CliKind::Claude => 0,
            CliKind::Codex => 1,
            CliKind::Agy => 2,
        }
    }

    pub fn exe_names(self) -> &'static [&'static str] {
        match self {
            CliKind::Claude => &["claude.exe", "claude.cmd", "claude"],
            CliKind::Codex => &["codex.exe", "codex.cmd", "codex"],
            CliKind::Agy => &["agy.exe", "agy.cmd", "agy", "antigravity.exe", "antigravity"],
        }
    }
}

/// Persisted per-CLI configuration.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct CliConfig {
    pub enabled: bool,
    pub consent_version:u32,
    pub projects:Vec<u64>,
    /// Optional manual override path; empty means auto-detect.
    pub path: String,
}

impl Default for CliConfig {
    fn default() -> Self {
        Self { enabled: false, consent_version:0,projects:Vec::new(),path: String::new() }
    }
}


#[derive(Clone, Debug, Default)]
pub struct CliStatus {
    pub detected_path: Option<PathBuf>,
    pub version: Option<String>,
    pub ok: Option<bool>,
    pub message: String,
}

/// One CLI execution result.
#[derive(Clone, Debug)]
pub struct CliReply {
    pub kind: CliKind,
    pub ok: bool,
    pub text: String,
    pub error: String,
    pub elapsed_ms: u64,
}
#[cfg(not(target_arch = "wasm32"))]
fn standard_install_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Ok(home) = std::env::var("USERPROFILE").or_else(|_| std::env::var("HOME")) {
        let h = PathBuf::from(home);
        dirs.push(h.join(".local").join("bin"));
        dirs.push(h.join(".cargo").join("bin"));
    }
    if let Ok(local) = std::env::var("LOCALAPPDATA") {
        let l = PathBuf::from(local);
        dirs.push(l.join("Programs").join("OpenAI").join("Codex").join("bin"));
        dirs.push(l.join("agy").join("bin"));
        dirs.push(l.join("Programs").join("antigravity").join("bin"));
    }
    if let Ok(appdata) = std::env::var("APPDATA") {
        dirs.push(PathBuf::from(appdata).join("npm"));
    }
    dirs
}

/// Cooperative cancellation handle shared between UI/orchestrator and CLI runner.
#[derive(Clone)]
pub struct CliCancelHandle(std::sync::Arc<std::sync::atomic::AtomicBool>);

impl Default for CliCancelHandle {
    fn default() -> Self {
        Self::new()
    }
}

impl CliCancelHandle {
    pub fn new() -> Self {
        Self(std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)))
    }

    pub fn cancel(&self) {
        self.0.store(true, std::sync::atomic::Ordering::SeqCst);
    }

    pub fn is_cancelled(&self) -> bool {
        self.0.load(std::sync::atomic::Ordering::SeqCst)
    }
}



pub const REQUEST_LIMIT:usize=262_144;
pub const CLI_TIMEOUT:Duration=Duration::from_secs(120);
pub const PROBE_TIMEOUT:Duration=Duration::from_secs(5);
pub const AI_PHASE:Duration=Duration::from_secs(300);
pub const AGY_VERIFIED:bool=false;
pub const CONSENT_VERSION:u32=1;
pub const COMMAND_SCHEMA:&str=r#"{"type":"object","additionalProperties":false,"required":["commands","reason","unfixable"],"properties":{"commands":{"type":"array","items":{"type":"string"}},"reason":{"type":"string"},"unfixable":{"type":"array","items":{"type":"string"}}}}"#;
pub const OPINION_SCHEMA:&str=r#"{"type":"object","additionalProperties":false,"required":["opinion"],"properties":{"opinion":{"type":"string"}}}"#;
pub const BOM_SCHEMA:&str=r#"{"type":"object","additionalProperties":false,"required":["title","summary","lines","notes"],"properties":{"title":{"type":"string"},"summary":{"type":"string"},"notes":{"type":"array","items":{"type":"string"}},"lines":{"type":"array","items":{"type":"object","additionalProperties":false,"required":["item","spec","unit","qty","basis"],"properties":{"item":{"type":"string"},"spec":{"type":"string"},"unit":{"type":"string"},"qty":{"type":"number"},"basis":{"type":"string"}}}}}}"#;
#[derive(Clone,Debug,PartialEq,Eq,Serialize,Deserialize)]
pub struct ReadyCli{pub kind:CliKind,pub path:PathBuf,pub version:String}
impl ReadyCli{
    pub fn can_edit(&self)->bool{self.kind!=CliKind::Agy||AGY_VERIFIED}
    pub fn vendor(&self)->&'static str{match self.kind{CliKind::Claude=>"Anthropic",CliKind::Codex=>"OpenAI",CliKind::Agy=>"Google"}}
}
#[derive(Clone,Debug)]
pub struct CliRequest{
    pub cli:ReadyCli,pub system:String,pub prompt:String,pub schema:&'static str,pub timeout:Duration
}
impl CliRequest{
    pub fn stdin(&self)->String{
        let joined=if self.system.is_empty(){self.prompt.clone()}else{format!("{}\n{}",self.system,self.prompt)};
        match self.cli.kind{
            CliKind::Claude=>self.prompt.clone(),
            CliKind::Codex=>joined,
            CliKind::Agy=>format!("{}\n",json!({"event":"user","message":{"content":joined}}))
        }
    }
    pub fn content(&self)->String{
        if self.cli.kind==CliKind::Claude{format!("system.txt\n{}\nstdin\n{}",self.system,self.stdin())}else{self.stdin()}
    }
    pub fn bytes(&self)->usize{self.stdin().len()+if self.cli.kind==CliKind::Claude{self.system.len()}else{0}}
}
#[derive(Clone,Debug)]
pub enum CliOutcome{Reply(Value),Failed(String),TimedOut,Cancelled}
#[derive(Clone,Debug)]
pub struct CliRun{pub kind:CliKind,pub version:String,pub path:PathBuf,pub exit_code:Option<i32>,pub elapsed_ms:u64,pub sent_bytes:usize,pub outcome:CliOutcome,pub stderr_tail:String}
impl CliRun{
    pub fn empty(req:&CliRequest,outcome:CliOutcome)->Self{Self{kind:req.cli.kind,path:req.cli.path.clone(),version:req.cli.version.clone(),exit_code:None,elapsed_ms:0,sent_bytes:0,outcome,stderr_tail:String::new()}}
    pub fn reply(self)->CliReply{
        let (ok,text,error)=match self.outcome{
            CliOutcome::Reply(v)=>(true,v["opinion"].as_str().map(str::to_owned).unwrap_or_else(||v.to_string()),String::new()),
            CliOutcome::Failed(msg)=>(false,String::new(),msg),
            CliOutcome::TimedOut=>(false,String::new(),"시간 초과".into()),
            CliOutcome::Cancelled=>(false,String::new(),"취소됨".into())
        };
        CliReply{kind:self.kind,ok,text,error,elapsed_ms:self.elapsed_ms}
    }
}
fn tail(s:&str)->String{s.chars().rev().take(2000).collect::<String>().chars().rev().collect()}
fn matches_schema(v:&Value,s:&Value)->bool{
    match s["type"].as_str(){
        Some("object")=>v.as_object().is_some_and(|o|s["required"].as_array().is_some_and(|keys|keys.iter().all(|k|k.as_str().is_some_and(|k|o.contains_key(k))))&&o.iter().all(|(k,x)|matches_schema(x,&s["properties"][k]))),
        Some("array")=>v.as_array().is_some_and(|a|a.iter().all(|x|matches_schema(x,&s["items"]))),
        Some("number")=>v.is_number(),Some("string")=>v.is_string(),_=>false
    }
}
fn parse_reply(kind:CliKind,out:&str,last:Option<&str>)->Result<Value,String>{
    let read=|s:&str|serde_json::from_str::<Value>(s).map_err(|_|"JSON 응답 오류".to_string());
    match kind{
        CliKind::Claude=>{
            let v=read(out)?;
            if v["type"]!="result"||v["is_error"]!=false{return Err(tail(out));}
            v.get("structured_output").cloned().ok_or("structured_output 누락".into())
        }
        CliKind::Codex=>{
            let mut done=false;let mut msg=None;
            for line in out.lines().filter(|s|!s.trim().is_empty()){
                let v=read(line)?;
                match v["type"].as_str(){
                    Some("turn.failed"|"error")=>return Err(tail(line)),
                    Some("turn.completed")=>done=true,
                    Some("item.completed") if v["item"]["type"]=="agent_message"=>msg=v["item"]["text"].as_str().map(str::to_string),
                    _=>{}
                }
            }
            if !done{return Err("turn.completed 누락".into());}
            read(last.or(msg.as_deref()).ok_or("응답 파일 누락")?)
        }
        CliKind::Agy=>{
            let mut result=None;
            for line in out.lines().filter(|s|!s.trim().is_empty()){
                let v=read(line)?;
                if v["event"]=="result"||v["type"]=="result"{result=Some(v);}
            }
            let v=result.ok_or("result 누락")?;
            if v["status"]!="SUCCESS"{return Err(tail(&v.to_string()));}
            v.get("structured_output").cloned().ok_or("structured_output 누락".into())
        }
    }
}
fn flags(kind:CliKind)->&'static str{
    match kind{
        CliKind::Claude=>"-p --safe-mode --tools --disallowedTools --strict-mcp-config --no-session-persistence --permission-mode --permission-prompts --disable-slash-commands --no-chrome --output-format --json-schema",
        CliKind::Codex=>"--ephemeral --skip-git-repo-check --ignore-user-config --ignore-rules -s --web-search --no-subagents --no-read-memories --disable -C --color --json --output-schema -o",
        CliKind::Agy=>"--no-server --disable-slash-commands --mode --sandbox --print-timeout --input-format --output-format --json-schema --settings"
    }
}
#[cfg(not(target_arch="wasm32"))]
fn cli_args(req:&CliRequest,dir:&process::Folder)->Result<Vec<String>,String>{
    let save=|name:&str,txt:&str|{
        let file=dir.0.join(name);
        std::fs::write(&file,txt).map_err(|e|e.to_string())?;
        file.into_os_string().into_string().map_err(|_|"UTF-8 경로가 필요합니다.".to_owned())
    };
    let schema=req.schema;
    let mut args=Vec::new();
    let mut put=|s:&[&str]|args.extend(s.iter().map(|a|a.to_string()));
    match req.cli.kind{
        CliKind::Claude=>put(&["-p","--safe-mode","--tools","","--disallowedTools","mcp__*","--strict-mcp-config","--no-session-persistence","--permission-mode","dontAsk","--permission-prompts","none","--disable-slash-commands","--no-chrome","--output-format","json","--system-prompt-file",&save("system.txt",&req.system)?,"--json-schema",schema]),
        CliKind::Codex=>put(&["exec","--ephemeral","--skip-git-repo-check","--ignore-user-config","--ignore-rules","-s","read-only","--web-search","disabled","--no-subagents","--no-read-memories","--disable","shell_tool","--disable","view_image","--disable","apps","--disable","hooks","-C",dir.0.to_str().ok_or("UTF-8 경로가 필요합니다.")?,"--color","never","--json","--output-schema",&save("schema.json",schema)?,"-o",dir.0.join("last.json").to_str().unwrap(),"-"]),
        CliKind::Agy=>put(&["--no-server","--disable-slash-commands","--mode","plan","--sandbox","--print-timeout",&format!("{}s",req.timeout.as_secs().max(1)),"--input-format","stream-json","--output-format","stream-json","--json-schema",&save("schema.json",schema)?,"--settings",&save("settings.json",r#"{"permissions":{"deny":["read_file(*)","write_file(*)","command(*)","mcp(*)","read_url(*)","execute_url(*)","download_url(*)"]}}"#)?])
    }
    Ok(args)
}
#[cfg(not(target_arch="wasm32"))]
pub fn run_cli(req:&CliRequest,cancel:&CliCancelHandle)->CliRun{
    use std::time::Instant;
    let start=Instant::now();
    let mut r=CliRun::empty(req,CliOutcome::Cancelled);
    let mut go=||->Result<CliOutcome,String>{
        if cancel.is_cancelled(){return Ok(CliOutcome::Cancelled);}
        if req.bytes()>REQUEST_LIMIT{return Err("보낼 내용이 너무 큼".into());}
        if !req.cli.path.is_absolute(){return Err("절대 경로를 지정하세요.".into());}
        let schema=serde_json::from_str(req.schema).map_err(|_|"스키마 오류")?;
        let dir=process::Folder::new()?;
        let args=cli_args(req,&dir)?;
        if start.elapsed()>=req.timeout{return Ok(CliOutcome::TimedOut);}
        let raw=process::execute(&req.cli.path,&args,&dir,req.stdin().into_bytes(),start+req.timeout,cancel)?;
        r.exit_code=raw.code;r.stderr_tail=tail(&raw.stderr);
        r.sent_bytes=raw.sent+if req.cli.kind==CliKind::Claude{req.system.len()}else{0};
        if let Some(stop)=raw.stop{return Ok(stop);}
        if raw.code==Some(0)&&raw.sent!=req.stdin().len(){return Err("요청을 모두 보내지 못했습니다.".into());}
        if raw.code!=Some(0){return Err(format!("종료 {:?}: {}",raw.code,if raw.stderr.is_empty(){tail(&raw.stdout)}else{tail(&raw.stderr)}));}
        let last=dir.0.join("last.json");
        let text=if req.cli.kind==CliKind::Codex&&last.exists(){
            let meta=last.symlink_metadata().map_err(|e|e.to_string())?;
            if !meta.is_file()||meta.len()>4<<20{return Err("응답 파일 형식 또는 크기 오류".into());}
            Some(std::fs::read_to_string(last).map_err(|e|e.to_string())?)
        }else{None};
        let v=parse_reply(req.cli.kind,&raw.stdout,text.as_deref())?;
        if !matches_schema(&v,&schema){return Err("응답 필드 또는 형식 오류".into());}
        Ok(CliOutcome::Reply(v))
    };
    r.outcome=go().unwrap_or_else(CliOutcome::Failed);
    r.elapsed_ms=start.elapsed().as_millis() as u64;
    r
}
#[cfg(target_arch="wasm32")]
pub fn run_cli(req:&CliRequest,_:&CliCancelHandle)->CliRun{
    CliRun::empty(req,CliOutcome::Failed("웹판에서는 AI 프로그램을 쓸 수 없음".into()))
}

fn version(s:&str)->Option<[u32;3]>{
    s.split(|c:char|!c.is_ascii_digit()&&c!='.').find_map(|v|{
        let mut x=v.split('.');
        Some([x.next()?.parse().ok()?,x.next()?.parse().ok()?,x.next()?.parse().ok()?])
    })
}

#[cfg(not(target_arch="wasm32"))]
fn resolve(kind:CliKind,manual:&str)->Option<PathBuf>{
    let supported=|p:&std::path::Path|{
        p.is_absolute()&&p.is_file()&&(!cfg!(windows)||p.extension().and_then(|x|x.to_str()).is_some_and(|e|["exe","cmd"].iter().any(|a|e.eq_ignore_ascii_case(a))))
    };
    if !manual.trim().is_empty(){
        let p=PathBuf::from(manual.trim());
        return supported(&p).then_some(p);
    }
    let path=std::env::var_os("PATH").unwrap_or_default();
    for group in [std::env::split_paths(&path).filter(|p|p.is_absolute()).collect::<Vec<_>>(),standard_install_dirs()]{
        for n in kind.exe_names(){
            if !cfg!(windows)&&n.contains('.') {continue;}
            if let Some(p)=group.iter().map(|dir|dir.join(n)).find(|p|supported(p)){return Some(p);}
        }
    }
    None
}
pub fn detect_cli(kind:CliKind,cfg:&CliConfig)->CliStatus{
    #[cfg(target_arch="wasm32")]
    {let _=(kind,cfg);CliStatus{ok:Some(false),message:"웹판에서는 AI 프로그램을 쓸 수 없음".into(),..Default::default()}}
    #[cfg(not(target_arch="wasm32"))]
    {
        let mut st=CliStatus{ok:Some(false),message:"찾지 못함".into(),..Default::default()};
        let Some(path)=resolve(kind,&cfg.path)else{return st};
        st.detected_path=Some(path.clone());
        let probe=|args:&[&str]|->Result<String,String>{
            let t=std::time::Instant::now();
            let dir=process::Folder::new()?;
            let r=process::execute(&path,&args.iter().map(|v|v.to_string()).collect::<Vec<_>>(),&dir,vec![],t+PROBE_TIMEOUT,&Default::default())?;
            if r.stop.is_some()||r.code!=Some(0){return Err(format!("실행 안 됨 {:?} {:?}",r.stop,r.code));}
            Ok(format!("{}\n{}",r.stdout,r.stderr))
        };
        let res=(||->Result<String,String>{
            let v=version(&probe(&["--version"])?).ok_or("실행 안 됨 · 버전 형식")?;
            st.version=Some(format!("{}.{}.{}",v[0],v[1],v[2]));
            if kind==CliKind::Claude&&v<[2,1,259]{return Err("버전 낮음 · 2.1.259 이상 필요".into());}
            let help=probe(if kind==CliKind::Codex{&["exec","--help"]}else{&["--help"]})?;
            let missing=flags(kind).split_whitespace().filter(|k|!help.split(|c:char|!c.is_alphanumeric()&&c!='-').any(|x|x==*k)).collect::<Vec<_>>();
            if !missing.is_empty(){return Err(format!("기능 부족 · {}",missing.join(", ")));}
            st.ok=Some(true);
            let msg=match kind{CliKind::Codex if v<[0,180,0]=>" · 확인하지 않은 버전",CliKind::Agy if v<[1,6,4]=>" · 확인하지 않은 버전 · 도구 차단 확인 전 (수정 불가)",CliKind::Agy if !AGY_VERIFIED=>" · 도구 차단 확인 전 (수정 불가)",_=>""};
            Ok(format!("사용 가능{msg}"))
        })();
        st.message=res.unwrap_or_else(|e|e);
        st
    }
}



/// The worker submits the very request that will be executed. Approval is scoped
/// to this project and exact executable. An unsaved project is one-shot only.
#[derive(Debug,Clone)]
pub struct Consent{tx:mpsc::Sender<Approval>,file:Option<PathBuf>,ctx:eframe::egui::Context}
struct Approval{
    req:CliRequest,file:Option<PathBuf>,send:mpsc::Sender<bool>,cancel:CliCancelHandle,
    expires:std::time::Instant
}
impl Consent{
    pub fn for_file(&self,file:&Option<PathBuf>)->bool{self.file==*file}
    pub fn send(&self,req:&CliRequest,cancel:&CliCancelHandle)->CliRun{
        let no=||CliRun::empty(req,CliOutcome::Cancelled);
        if req.bytes()>REQUEST_LIMIT{return CliRun::empty(req,CliOutcome::Failed("보낼 내용이 너무 큼".into()));}
        let (tx,rx)=mpsc::channel();
        let expires=std::time::Instant::now()+req.timeout;
        if self.tx.send(Approval{req:req.clone(),file:self.file.clone(),send:tx,cancel:cancel.clone(),expires}).is_err(){return no();}
        self.ctx.request_repaint();
        while !cancel.is_cancelled(){
            if std::time::Instant::now()>=expires{return CliRun::empty(req,CliOutcome::TimedOut);}
            match rx.recv_timeout(Duration::from_millis(100)){
                Ok(true)=>{
                    let mut req=req.clone();req.timeout=expires.saturating_duration_since(std::time::Instant::now());
                    return run_cli(&req,cancel)
                }
                Err(mpsc::RecvTimeoutError::Timeout)=>continue,
                _=>{cancel.cancel();return no()}
            }
        }
        no()
    }
}
#[derive(Default)]
pub struct CliState{
    pub status:[CliStatus;3],pub probing:[bool;3],
    sequence:[u64;3],manual:[Option<String>;3],
    jobs:[Option<crate::platform::Job<(u64,CliStatus)>>;3],
    approvals:Vec<mpsc::Receiver<Approval>>,
    pending:Option<Approval>
}
impl CliState{
    pub fn ensure_detected(&mut self,cfg:&[CliConfig;3]){
        for k in CliKind::ALL{
            let i=k.index();
            if self.manual[i].as_ref()!=Some(&cfg[i].path){self.probe(k,&cfg[i]);}
        }
    }
    fn probe(&mut self,k:CliKind,cfg:&CliConfig){
        let i=k.index();self.sequence[i]+=1;
        let n=self.sequence[i];self.manual[i]=Some(cfg.path.clone());
        self.status[i]=Default::default();self.probing[i]=true;
        let cfg=cfg.clone();
        self.jobs[i]=Some(crate::platform::Job::new(move||(n,detect_cli(k,&cfg))));
    }
    pub fn start_probe(&mut self,cfg:&[CliConfig;3],target:Option<CliKind>,ctx:&eframe::egui::Context){
        for k in CliKind::ALL{if target.is_none_or(|t|t==k){self.probe(k,&cfg[k.index()]);}}
        ctx.request_repaint()
    }
    pub fn poll(&mut self){
        for i in 0..3{
            if let Some(v)=self.jobs[i].as_mut().and_then(|j|j.poll()){
                self.jobs[i]=None;self.probing[i]=false;
                self.status[i]=match v{
                    Some((seq,status)) if seq==self.sequence[i]=>status,
                    _=>CliStatus{ok:Some(false),message:"확인 실패".into(),..Default::default()}
                };
            }
        }
    }
    pub fn any_probing(&self)->bool{self.probing.contains(&true)}
    pub fn ready(&self,cfg:&[CliConfig;3])->Vec<ReadyCli>{
        CliKind::ALL.into_iter().filter_map(|kind|{
            let i=kind.index();let s=&self.status[i];
            if !cfg[i].enabled||s.ok!=Some(true)||self.manual[i].as_ref()!=Some(&cfg[i].path){return None}
            Some(ReadyCli{kind,path:s.detected_path.clone()?,version:s.version.clone()?})
        }).collect()
    }
    pub fn ready_and_allowed(&self,cfg:&[CliConfig;3])->Vec<ReadyCli>{
        self.ready(cfg).into_iter().filter(|cli|cfg[cli.kind.index()].consent_version==CONSENT_VERSION).collect()
    }
    pub fn any_ready(&self,cfg:&[CliConfig;3])->bool{!self.ready(cfg).is_empty()}
    pub fn active_kinds(&self,cfg:&[CliConfig;3])->Vec<CliKind>{self.ready(cfg).into_iter().map(|cli|cli.kind).collect()}
    pub fn consent(&mut self,file:Option<PathBuf>,ctx:&eframe::egui::Context)->Consent{
        let(tx,rx)=mpsc::channel();self.approvals.push(rx);Consent{tx,file,ctx:ctx.clone()}
    }
}
impl crate::app::App{
    pub fn cli_approval(&mut self,ctx:&eframe::egui::Context){
        use std::hash::{Hash,Hasher};
        use eframe::egui;
        self.aicli.poll();
        let state=&mut self.aicli;
        if state.any_probing()||!state.approvals.is_empty(){ctx.request_repaint_after(Duration::from_millis(100));}
        let next=&mut state.pending;
        state.approvals.retain(|rx|{
            if next.is_some(){return true;}
            match rx.try_recv(){Ok(v)=>*next=Some(v),Err(mpsc::TryRecvError::Disconnected)=>return false,_=>{}}
            true
        });
        let Some(q)=state.pending.as_ref()else{return};
        let cli=&q.req.cli;
        let key=q.file.as_ref().map(|p|{
            let mut h=std::collections::hash_map::DefaultHasher::new();
            (p,cli.kind,&cli.path,&cli.version).hash(&mut h);h.finish()
        });
        let allowed=self.settings.ai_enabled&&self.settings.ai_mode==AiMode::LocalCli&&self.file==q.file
            &&state.ready(&self.settings.cli).contains(cli)&&!q.cancel.is_cancelled()&&std::time::Instant::now()<q.expires;
        let cfg=&mut self.settings.cli[cli.kind.index()];
        let mut decision=if !allowed{Some(false)}else if cfg.consent_version==CONSENT_VERSION&&key.is_some_and(|k|cfg.projects.contains(&k)){Some(true)}else{None};
        let mut remember=false;
        if decision.is_none(){
            egui::Window::new("AI 전송 확인").collapsible(false).resizable(true).default_width(600.).show(ctx,|ui|{
                ui.strong(format!("{} {} · {} · {} bytes",cli.kind.name(),cli.version,cli.vendor(),q.req.bytes()));
                ui.label(cli.path.display().to_string());
                if !cli.can_edit(){ui.label("도구 차단 확인 전 · 자동 수정에 사용하지 않습니다.");}
                ui.label("도면 좌표와 크기가 들어 있을 수 있습니다. 이 회사의 약관이 적용됩니다.");
                ui.label("코파일럿에서는 직접 입력한 글도 그대로 보냅니다.");
                egui::ScrollArea::vertical().max_height(320.).show(ui,|ui|{ui.monospace(q.req.content());});
                ui.horizontal_wrapped(|ui|{
                    if ui.button("이번만 보내기").clicked(){decision=Some(true);}
                    if ui.add_enabled(key.is_some(),egui::Button::new("이 프로젝트에서 계속 허용")).clicked(){remember=true;decision=Some(true);}
                    if ui.button("취소").clicked(){decision=Some(false);}
                });
            });
        }
        if let Some(permit)=decision{
            if permit && remember {
                if cfg.consent_version!=CONSENT_VERSION{cfg.projects.clear();}
                cfg.consent_version=CONSENT_VERSION;
                if let Some(key)=key{cfg.projects.push(key);}
            }
            if let Some(q)=state.pending.take(){let _=q.send.send(permit);}
            if permit && remember{self.save_settings();}
        }
    }
}


#[cfg(all(test,not(target_arch="wasm32")))]
mod tests;
