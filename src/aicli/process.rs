//! C3/C4. A request owns its scratch directory, process tree and pipe readers.
use super::*;
use std::{io::{Read,Write},process::{Child,Command,Stdio},sync::{Arc,mpsc,atomic::{AtomicBool,AtomicU64,Ordering}},time::Instant};

pub(super) struct Folder(pub PathBuf);
impl Folder{
    pub fn new()->Result<Self,String>{
        static SEQ:AtomicU64=AtomicU64::new(0);
        let p=std::env::temp_dir().join(format!("planbom-cli-{}-{}",std::process::id(),SEQ.fetch_add(1,Ordering::Relaxed)));
        std::fs::create_dir(&p).map_err(|e|e.to_string())?;
        Ok(Self(p))
    }
}
impl Drop for Folder{
    fn drop(&mut self){let _=std::fs::remove_dir_all(&self.0);}
}
#[cfg(windows)]
mod tree{
    use super::*;
    use std::{os::windows::{io::AsRawHandle,process::CommandExt},ffi::c_void};
    #[repr(C)]
    #[derive(Default)]
    struct Basic{
        process:i64,job:i64,flags:u32,min:usize,max:usize,n:u32,mask:usize,priority:u32,schedule:u32
    }
    #[repr(C)]
    #[derive(Default)]
    pub(super) struct Limits{basic:Basic,io:[u64;6],memory:[usize;4]}
    #[link(name="kernel32")]
    extern "system"{
        fn CreateJobObjectW(attr:*const c_void,name:*const u16)->isize;
        fn SetInformationJobObject(job:isize,k:u32,info:*const Limits,n:u32)->i32;
        fn AssignProcessToJobObject(job:isize,process:isize)->i32;
        fn TerminateJobObject(job:isize,code:u32)->i32;
        fn CloseHandle(h:isize)->i32;
    }
    pub struct Tree(isize);
    impl Tree{
        pub fn new(cmd:&mut Command)->std::io::Result<Self>{
            cmd.creation_flags(0x08000000);
            // SAFETY: no inherited handles or name, and a C-layout extended limit buffer.
            unsafe{
                let h=CreateJobObjectW(std::ptr::null(),std::ptr::null());
                if h==0{return Err(std::io::Error::last_os_error());}
                let tree=Self(h);
                let mut lim=Limits::default();lim.basic.flags=0x2000;
                if SetInformationJobObject(h,9,&lim,std::mem::size_of::<Limits>() as u32)==0{return Err(std::io::Error::last_os_error());}
                Ok(tree)
            }
        }
        pub fn attach(&self,p:&Child)->std::io::Result<()>{
            // SAFETY: both handles remain live across the call.
            if unsafe{AssignProcessToJobObject(self.0,p.as_raw_handle() as isize)}==0{return Err(std::io::Error::last_os_error());}
            Ok(())
        }
        pub fn stop(&self,p:&mut Child,live:bool){
            if live{
                if let Some(root)=std::env::var_os("SystemRoot"){
                    let mut cmd=Command::new(PathBuf::from(root).join("System32/taskkill.exe"));
                    cmd.args(["/PID",&p.id().to_string(),"/T","/F"]).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).creation_flags(0x08000000);
                    if let Ok(mut kill)=cmd.spawn(){
                        let end=Instant::now()+Duration::from_secs(2);
                        while matches!(kill.try_wait(),Ok(None)){
                            if Instant::now()>=end{let _=kill.kill();let _=kill.wait();break;}
                            std::thread::sleep(Duration::from_millis(20));
                        }
                    }
                }
            }
            // SAFETY: the owning job handle is closed only by Drop.
            unsafe{TerminateJobObject(self.0,1);}
        }
    }
    impl Drop for Tree{fn drop(&mut self){unsafe{CloseHandle(self.0);}}}
    #[cfg(all(test,target_pointer_width="64"))]
    #[test]
    fn extended_layout(){assert_eq!(std::mem::size_of::<Limits>(),144);}
}
#[cfg(unix)]
mod tree{
    use super::*;
    pub struct Tree;
    impl Tree{
        pub fn new(c:&mut Command)->std::io::Result<Self>{
            use std::os::unix::process::CommandExt;
            c.process_group(0);Ok(Self)
        }
        pub fn attach(&self,_:&Child)->std::io::Result<()>{Ok(())}
        pub fn stop(&self,p:&mut Child,_:bool){
            extern "C"{fn kill(pid:i32,signal:i32)->i32;}
            // SAFETY: the child was started in a dedicated process group.
            if let Ok(pid)=i32::try_from(p.id()){if pid>1{unsafe{kill(-pid,9);}}}
        }
    }
}
fn pipe(mut file:impl Read+Send+'static,limit:usize,over:Arc<AtomicBool>)->mpsc::Receiver<Result<Vec<u8>,String>>{
    let (tx,rx)=mpsc::channel();
    std::thread::spawn(move||{
        let mut v=Vec::new();
        let res=file.by_ref().take((limit+1) as u64).read_to_end(&mut v);
        if v.len()>limit{over.store(true,Ordering::Release);}
        let _=tx.send(res.map(|_|v).map_err(|e|e.to_string()));
    });
    rx
}
pub(super) struct Raw{pub code:Option<i32>,pub stdout:String,pub stderr:String,pub sent:usize,pub stop:Option<CliOutcome>}
pub(super) fn execute(path:&std::path::Path,args:&[String],dir:&Folder,data:Vec<u8>,end:Instant,cancel:&CliCancelHandle)->Result<Raw,String>{
    let mut cmd=Command::new(path);
    cmd.current_dir(&dir.0).args(args).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
    let tree=tree::Tree::new(&mut cmd).map_err(|e|e.to_string())?;
    let mut child=cmd.spawn().map_err(|e|e.to_string())?;
    if let Err(e)=tree.attach(&child){
        tree.stop(&mut child,true);let _=child.kill();let _=child.wait();return Err(e.to_string());
    }
    let over=Arc::new(AtomicBool::new(false));
    let stdout=pipe(child.stdout.take().unwrap(),4<<20,over.clone());
    let stderr=pipe(child.stderr.take().unwrap(),1<<20,over.clone());
    let mut stdin=child.stdin.take().unwrap();
    let (tx,rx)=mpsc::channel();
    std::thread::spawn(move||{
        let mut written=0;
        while written<data.len(){
            match stdin.write(&data[written..]){
                Ok(0)=>break,Ok(n)=>written+=n,
                Err(e)=>{eprintln!("CLI stdin: {e}");break;}
            }
        }
        drop(stdin);let _=tx.send(written);
    });
    let (mut code,mut stop)=loop{
        if cancel.is_cancelled(){break(None,Some(CliOutcome::Cancelled));}
        if Instant::now()>=end{break(None,Some(CliOutcome::TimedOut));}
        if over.load(Ordering::Acquire){break(None,Some(CliOutcome::Failed("출력이 너무 큼".into())));}
        match child.try_wait(){
            Err(e)=>break(None,Some(CliOutcome::Failed(e.to_string()))),
            Ok(Some(s))=>break(s.code(),None),Ok(None)=>std::thread::sleep(Duration::from_millis(50))
        }
    };
    tree.stop(&mut child,stop.is_some());
    if stop.is_some(){let _=child.kill();code=child.wait().ok().and_then(|s|s.code());}
    drop(tree);
    let until=Instant::now()+Duration::from_secs(2);
    let remaining=||until.saturating_duration_since(Instant::now());
    let sent=rx.recv_timeout(remaining()).unwrap_or(0);
    let mut read=|r:mpsc::Receiver<Result<Vec<u8>,String>>|match r.recv_timeout(remaining()){
        Ok(Ok(v))=>String::from_utf8_lossy(&v).into_owned(),
        _=>{stop.get_or_insert(CliOutcome::Failed("출력 읽기 실패".into()));String::new()}
    };
    let stdout=read(stdout);let stderr=read(stderr);
    if over.load(Ordering::Acquire){stop=Some(CliOutcome::Failed("출력이 너무 큼".into()));}
    Ok(Raw{code,stdout,stderr,sent,stop})
}

