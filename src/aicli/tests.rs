//! No installed AI executable, PATH or user configuration is used here.
use super::*;
use std::{fs,thread,time::Instant};
fn request(dir:&process::Folder,kind:CliKind)->CliRequest{
    CliRequest{
        cli:ReadyCli{kind,path:dir.0.join("fake.cmd"),version:"1.2.3".into()},
        system:String::new(),prompt:"0123456789".into(),schema:OPINION_SCHEMA,timeout:Duration::from_secs(5)
    }
}
#[test]
fn versions_arguments_stream_and_legacy_settings(){
    for (s,ok) in [("2.1.99",false),("2.1.259",true),("2.1.358",true)]{
        assert_eq!(version(s).unwrap()>=[2,1,259],ok);
    }
    let d=process::Folder::new().unwrap();
    let mut state=CliState::default();
    let cfg:[CliConfig;3]=std::array::from_fn(|_|serde_json::from_str(r#"{"enabled":true}"#).unwrap());
    for k in CliKind::ALL{
        let mut r=request(&d,k);let a=cli_args(&r,&d).unwrap();
        r.prompt="x".repeat(200000);
        assert_eq!(a,cli_args(&r,&d).unwrap());assert!(a.join(" ").len()<8191);
        r.prompt="a\n\"b\"\nc".into();
        if k==CliKind::Agy{
            assert_eq!(r.stdin().matches('\n').count(),1);
            assert_eq!(serde_json::from_str::<Value>(&r.stdin()).unwrap()["message"]["content"],r.prompt);
            assert!(!r.cli.can_edit());
        }
        state.status[k.index()]=CliStatus{detected_path:Some(r.cli.path),version:Some("1.2.3".into()),ok:Some(true),..Default::default()};
        state.manual[k.index()]=Some(String::new());
    }
    assert_eq!(state.ready(&cfg).len(),3);assert!(state.ready_and_allowed(&cfg).is_empty());
    assert!(!CliConfig::default().enabled);
}
#[test]
fn structured_results_are_strict(){
    let e=parse_reply(CliKind::Claude,r#"{"type":"result","subtype":"success","is_error":true,"result":"login"}"#,None).unwrap_err();
    assert!(e.contains("login"));
    let msg=parse_reply(CliKind::Claude,r#"{"type":"result","is_error":false,"result":"","structured_output":{"commands":["MOVE id=1 dx=0 dy=300"],"reason":"r","unfixable":[]}}"#,None).unwrap();
    assert_eq!(msg["commands"].as_array().unwrap().len(),1);
    let schema=serde_json::from_str(COMMAND_SCHEMA).unwrap();
    assert!(matches_schema(&msg,&schema));assert!(!matches_schema(&json!({"commands":[1],"reason":"","unfixable":[]}),&schema));
    assert!(parse_reply(CliKind::Codex,"{\"type\":\"thread.started\"}\n{\"type\":\"turn.started\"}\n{\"type\":\"turn.failed\"}",Some("{}")).is_err());
    assert!(parse_reply(CliKind::Agy,r#"{"event":"result","status":"FAIL"}"#,None).is_err());
}
#[cfg(windows)]
fn fake(d:&process::Folder,body:&str){
    fs::write(d.0.join("fake.cmd"),format!("@echo off\r\n{}\r\n",body.replace('\n',"\r\n"))).unwrap();
}
#[cfg(windows)]
#[test]
fn three_local_programs_success_failure_limits_and_cleanup(){
    for (k,text,n) in [
        (CliKind::Claude,r#"{"type":"result","is_error":false,"structured_output":{"opinion":"yes"}}"#,1),
        (CliKind::Codex,r#"{"type":"turn.completed"}"#,1),
        (CliKind::Agy,r#"{"event":"result","status":"SUCCESS","structured_output":{"opinion":"yes"}}"#,2)
    ]{
        let d=process::Folder::new().unwrap();
        let mut req=request(&d,k);
        let body=r#"cd > "%~dp0cwd.txt"
dir /b /a > "%~dp0files.txt"
type "%~dp0bytes" 1>&2
type "%~dp0reply"
echo {"opinion":"yes"}>last.json
echo done>marker"#;
        fs::write(d.0.join("bytes"),[b'a',0xff,b'b']).unwrap();
        fs::write(d.0.join("reply"),text).unwrap();
        fake(&d,&format!("{body}\nexit /b 0"));
        req.prompt="z".repeat(262145);
        assert!(matches!(run_cli(&req,&Default::default()).outcome,CliOutcome::Failed(_)));
        assert!(!d.0.join("cwd.txt").exists());
        req.prompt="x".into();let r=run_cli(&req,&Default::default());
        assert!(matches!(&r.outcome,CliOutcome::Reply(v) if v["opinion"]=="yes"),"{r:?}");
        assert_eq!(r.stderr_tail,"a\u{fffd}b");
        let wd=fs::read_to_string(d.0.join("cwd.txt")).unwrap();
        assert!(!std::path::Path::new(wd.trim()).exists());
        assert_eq!(fs::read_to_string(d.0.join("files.txt")).unwrap().lines().count(),n);
        fake(&d,&format!("{body}\nexit /b 1"));
        let r=run_cli(&req,&Default::default());
        assert_eq!(r.exit_code,Some(1));assert!(matches!(r.outcome,CliOutcome::Failed(_)));
    }
}
#[cfg(windows)]
#[test]
fn cancellation_timeout(){
    // Each provider has its own folder, process tree, deadline and cancel token.
    // Overlap independent waits, keeping both checks in order per provider.
    thread::scope(|scope| {
        for k in CliKind::ALL {
            scope.spawn(move || {
                let d=process::Folder::new().unwrap();
                let mut req=request(&d,k);
                let block="ping -n 61 127.0.0.1 >nul";
                fake(&d,block);
                let c=CliCancelHandle::new();let token=c.clone();
                let t=Instant::now();thread::spawn(move||{thread::sleep(Duration::from_secs(1));token.cancel();});
                let run=run_cli(&req,&c);assert!(matches!(run.outcome,CliOutcome::Cancelled),"{run:?}");assert!(t.elapsed().as_secs_f32()<6.);
                fs::write(d.0.join("big"),vec![b'a';2_000_000]).unwrap();
                req.timeout=Duration::from_secs(2);
                req.prompt="x".repeat(REQUEST_LIMIT-if k==CliKind::Agy{256}else{0});
                fake(&d,&format!("type \"%~dp0big\"\n{block}"));
                let t=Instant::now();let run=run_cli(&req,&Default::default());
                assert!(matches!(run.outcome,CliOutcome::TimedOut),"{run:?}");assert!(t.elapsed().as_secs_f32()<6.);
            });
        }
    });
}
#[cfg(windows)]
#[test]
fn descendant_stops(){
    let d=process::Folder::new().unwrap();let mut req=request(&d,CliKind::Claude);
    req.timeout=Duration::from_secs(3);
    fs::write(d.0.join("beat.cmd"),"@echo off\r\nfor /L %%k in (1,1,15) do (\r\necho %%k >> \"%~dp0beat\"\r\nping -n 2 127.0.0.1 >nul\r\n)\r\n").unwrap();
    fake(&d,"start \"\" /b cmd.exe /d /c call \"%~dp0beat.cmd\"\nping -n 61 127.0.0.1 >nul");
    assert!(matches!(run_cli(&req,&Default::default()).outcome,CliOutcome::TimedOut));
    let beat=||fs::read(d.0.join("beat")).unwrap();
    let n=beat();assert!(!n.is_empty());thread::sleep(Duration::from_secs(3));assert_eq!(n,beat());
}
#[cfg(windows)]
#[test]
fn hanging_and_superseded_probes(){
    let slow=process::Folder::new().unwrap();let fast=process::Folder::new().unwrap();
    fake(&slow,"ping -n 61 127.0.0.1 >nul");
    fake(&fast,&format!("echo 2.1.358\necho {}\nexit /b 0",flags(CliKind::Claude)));
    let cfg=|d:&process::Folder|CliConfig{path:d.0.join("fake.cmd").display().to_string(),..Default::default()};
    let mut state=CliState::default();
    let wait=|s:&mut CliState|{
        let t=Instant::now();
        while s.any_probing(){s.poll();thread::sleep(Duration::from_millis(20));assert!(t.elapsed()<Duration::from_secs(9));}
    };
    state.probe(CliKind::Claude,&cfg(&slow));state.probe(CliKind::Claude,&cfg(&fast));
    state.probe(CliKind::Codex,&cfg(&slow));
    wait(&mut state);
    assert_eq!(state.status[0].ok,Some(true));assert_eq!(state.status[0].version.as_deref(),Some("2.1.358"));
    assert_eq!(state.status[1].ok,Some(false));assert!(state.status[1].message.contains("실행 안 됨"));
}


#[test]
fn cancel_handle_toggles(){
    let c=CliCancelHandle::new();let b=c.clone();assert!(!c.is_cancelled());
    b.cancel();assert!(c.is_cancelled());
}
#[cfg(windows)]
#[test]
fn running_repair_cancel_keeps_draft_and_verdict(){
    use crate::{autobim::{run_autonomous_bim_loop,AutoBimStage,AutoBimConfig},model::Project};
    let d=process::Folder::new().unwrap();
    fake(&d,"echo started>\"%~dp0started\"\nping -n 61 127.0.0.1 >nul");
    let rb=crate::brief::brief_from_value(&json!({"preset":"office","levels":1,"width_mm":26000,
        "depth_mm":19500,"floor_height_mm":3900,"rooms_x":5,"rooms_y":2,
        "ref_obstacles":[[[0,0,0],[26000,19500,3900]]]})).unwrap();
    let base=Project::blank();
    let offline=run_autonomous_bim_loop(&base,&rb,&AutoBimConfig::default(),None);
    let cfg=AutoBimConfig{available_clis:vec![request(&d,CliKind::Claude).cli],
        offline_mode:false,headless:true,..AutoBimConfig::default()};
    let c=CliCancelHandle::new();let token=c.clone();
    let flag=d.0.join("started");
    let worker=thread::spawn(move||{
        let t=Instant::now();
        while !flag.exists() && t.elapsed()<Duration::from_secs(15){thread::sleep(Duration::from_millis(25));}
        let now=Instant::now();
        thread::sleep(Duration::from_secs(1));token.cancel();(flag.exists(),now)
    });
    let actual=run_autonomous_bim_loop(&base,&rb,&cfg,Some(&c));
    let (began,t)=worker.join().unwrap();assert!(began&&t.elapsed()<Duration::from_secs(6));
    assert_eq!(actual.stage,AutoBimStage::Cancelled);
    assert_eq!(actual.scorecard.verdict,offline.scorecard.verdict);
    assert_eq!(actual.final_score,offline.final_score);
    let model=|p:&Project|{
        let mut v=serde_json::to_value(p).unwrap();
        v["run_table"].as_object_mut().unwrap().remove("log");
        v
    };
    assert_eq!(model(&actual.project),model(&offline.project));
    assert_eq!(actual.trace_events.iter().filter(|e|e.ai.is_some()).count(),1);
}


// Separate from the guard unit tests. Run the actual three process adapters and
// prove an answer with one executable line plus one bad line never edits a run.
#[cfg(windows)]
#[test]
fn mixed_commands_from_local_programs_are_not_a_partial_repair(){
    use crate::{autobim::{run_autonomous_bim_loop,AutoBimStage,AutoBimConfig},model::{Kind,Project}};
    let rb=crate::brief::brief_from_value(&json!({"preset":"office","levels":1,"width_mm":26000,
        "depth_mm":19500,"floor_height_mm":3900,"rooms_x":5,"rooms_y":2,
        "ref_obstacles":[[[0,0,0],[26000,19500,3900]]]})).unwrap();
    let base=Project::blank();
    let draft=run_autonomous_bim_loop(&base,&rb,&AutoBimConfig::default(),None);
    let id=draft.project.elements.iter().find(|e|matches!(e.kind,Kind::Light{..})).unwrap().id;
    let line=format!("MOVE id={id} dx=25");
    let good=crate::planscript::preview_script(&draft.project,0,&line);
    assert_eq!(good.ok_count,1);assert_eq!(good.delta.modified,[id]);
    let commands=json!({"commands":[line,"BAD"],"reason":"fake","unfixable":[]});
    for k in CliKind::ALL{
        let dir=process::Folder::new().unwrap();
        let mut req=request(&dir,k);req.schema=COMMAND_SCHEMA;
        let message=match k{
            CliKind::Claude=>json!({"type":"result","is_error":false,"structured_output":commands}),
            CliKind::Codex=>json!({"type":"turn.completed"}),
            CliKind::Agy=>json!({"event":"result","status":"SUCCESS","structured_output":commands}),
        };
        fs::write(dir.0.join("reply"),message.to_string()).unwrap();
        fs::write(dir.0.join("last"),commands.to_string()).unwrap();
        fake(&dir,"findstr \"^\" >nul\necho ran>>\"%~dp0calls\"\ntype \"%~dp0last\" >last.json\ntype \"%~dp0reply\"\nexit /b 0");
        let answer=run_cli(&req,&Default::default());
        assert!(matches!(&answer.outcome,CliOutcome::Reply(v) if *v==commands),"{answer:?}");
        let cfg=AutoBimConfig{available_clis:vec![req.cli],offline_mode:false,headless:true,..AutoBimConfig::default()};
        let actual=run_autonomous_bim_loop(&base,&rb,&cfg,None);
        assert_eq!(actual.stage,AutoBimStage::Completed);
        let calls=actual.trace_events.iter().filter_map(|e|e.ai.as_ref()).collect::<Vec<_>>();
        let count=if k==CliKind::Agy {0}else{2};
        assert_eq!(calls.len(),count,"{k:?}");
        assert_eq!(fs::read_to_string(dir.0.join("calls")).unwrap().lines().count(),1+count);
        if count>0{
            assert_eq!(calls[0].refused_lines,[2]);
            assert!(calls.iter().all(|c|json!(c)["result"]=="Rejected"&&c.added.is_empty()&&c.changed.is_empty()&&c.deleted.is_empty()));
            assert!(actual.iterations.iter().filter(|it|it.stage==AutoBimStage::AiRepair).all(|it|!it.accepted));
        }
        assert_eq!(actual.scorecard.verdict,draft.scorecard.verdict);
        assert_eq!(actual.final_score,draft.final_score);
        let state=|p:&Project|{
            let mut v=serde_json::to_value(p).unwrap();
            v["run_table"].as_object_mut().unwrap().remove("log");
            v
        };
        assert_eq!(state(&actual.project),state(&draft.project),"{k:?}");
    }
}
