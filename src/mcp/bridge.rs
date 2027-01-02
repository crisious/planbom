use super::*;
use std::{net::{Shutdown,TcpListener,TcpStream}, sync::{Arc,Mutex,atomic::{AtomicBool,AtomicU8,Ordering},mpsc},time::{SystemTime,Duration},thread};
use std::hash::{BuildHasher,RandomState};
const WAITING:u8=0;
const RUNNING:u8=1;
const CANCELLED:u8=2;
pub struct BridgeReq{
    pub raw_json:String,
    pub reply_tx:mpsc::Sender<Option<String>>,
    state:Arc<AtomicU8>
}
impl BridgeReq{
    pub fn begin(&self)->bool{self.state.compare_exchange(WAITING,RUNNING,Ordering::AcqRel,Ordering::Acquire).is_ok()}
    pub fn reject(self,message:&str){
        let id=serde_json::from_str::<Value>(&self.raw_json).ok().and_then(|x|x.get("id").cloned());
        let _=self.reply_tx.send(id.map(|id|tool_error(id,message).to_string()));
    }
}
pub struct Completed {
    pub req: BridgeReq, pub response:Option<String>,pub next:McpServer,
    pub original:Project,pub revision:u64,pub seq:u64,
}
pub struct McpBridge{
    pub port:u16,rx:mpsc::Receiver<BridgeReq>, stop:Arc<AtomicBool>,
    pub finished:mpsc::Receiver<Completed>,pub send:mpsc::Sender<Completed>,
}
pub fn bridge_state_path()->std::path::PathBuf{
    std::env::temp_dir().join(format!("planbom-mcp-bridge-{}.json",std::process::id()))
}
impl McpBridge{
    pub fn start(ctx:eframe::egui::Context)->io::Result<Self>{
        let listener=TcpListener::bind("127.0.0.1:0")?;
        let port=listener.local_addr()?.port();
        listener.set_nonblocking(true)?;
        let (tx,rx)=mpsc::channel();
        let (send,finished)=mpsc::channel();
        let stop=Arc::new(AtomicBool::new(false));let stopped=stop.clone();
        let started=SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).unwrap_or_default().as_micros() as u64;
        let word=||RandomState::new().hash_one((started,port));
        let token=format!("{:016x}{:016x}",word(),word());
        let info=json!({"port":port,"pid":std::process::id(),"token":token,"started":started});
        write_one(&bridge_state_path(),info.to_string().as_bytes(),true)?;
        thread::spawn(move||{
            while !stopped.load(Ordering::Acquire){
                match listener.accept(){
                    Ok((stream,_))=>{
                        let(tx,ctx,token)=(tx.clone(),ctx.clone(),token.clone());
                        thread::spawn(move||if let Err(e)=serve(stream,tx,ctx,&token,Duration::from_secs(30)){eprintln!("MCP: {e}");});
                    }
                    Err(e) if e.kind()==io::ErrorKind::WouldBlock=>thread::sleep(Duration::from_millis(20)),
                    Err(e)=>{eprintln!("MCP: {e}");break;}
                }
            }
        });
        Ok(Self{port,rx,send,finished,stop})
    }
    pub fn try_recv(&self)->Option<BridgeReq>{self.rx.try_recv().ok()}
}
impl Drop for McpBridge{
    fn drop(&mut self){
        self.stop.store(true,Ordering::Release);
        let path=bridge_state_path();
        if std::fs::read(&path).ok().and_then(|b|serde_json::from_slice::<Value>(&b).ok()).is_some_and(|v|v["port"]==self.port){
            let _=std::fs::remove_file(path);
        }
    }
}

fn serve(mut socket:TcpStream,tx:mpsc::Sender<BridgeReq>,ctx:eframe::egui::Context,token:&str,timeout:Duration)->io::Result<()>{
    // Winsock inherits FIONBIO from the listener. A pause between requests is not EOF.
    socket.set_nonblocking(false)?;
    let mut reader=io::BufReader::new(socket.try_clone()?);
    // Winsock keeps SO_RCVTIMEO on the duplicated handle. Configure and clear
    // the deadline on the handle doing the reads, never on the reply writer.
    reader.get_ref().set_read_timeout(Some(Duration::from_secs(2)))?;
    let mut hello=String::new();
    use std::io::Read;
    reader.by_ref().take(64).read_line(&mut hello)?;
    if hello.trim_end()!=token{return Ok(())}
    reader.get_ref().set_read_timeout(None)?;
    socket.write_all(b"OK\n")?;
    let mut first=true;
    while let Some(raw)=line(&mut reader,&mut first)?{
        let (reply_tx,rx)=mpsc::channel();
        let state=Arc::new(AtomicU8::new(WAITING));
        let id=serde_json::from_str::<Value>(&raw).ok().and_then(|v|v.get("id").cloned());
        let req=BridgeReq{raw_json:raw,reply_tx,state:state.clone()};
        if tx.send(req).is_err(){break;}
        ctx.request_repaint();
        let response=match rx.recv_timeout(timeout){
            Ok(x)=>x,
            Err(mpsc::RecvTimeoutError::Disconnected)=>break,
            Err(_) if state.compare_exchange(WAITING,CANCELLED,Ordering::AcqRel,Ordering::Acquire).is_ok()=>
                id.map(|id|tool_error(id,"대기 시간 초과로 실행하지 않음.").to_string()),
            Err(_)=>match rx.recv(){Ok(x)=>x,Err(_)=>break}
        };
        if let Some(resp)=response{writeln!(socket,"{resp}")?;}
    }
    Ok(())
}
pub fn try_run_bridged_stdio()->Option<io::Result<()>>{
    let mut files=vec![];
    for e in std::fs::read_dir(std::env::temp_dir()).ok()?.flatten(){
        let n=e.file_name();let Some(pid)=n.to_str().and_then(|s|s.strip_prefix("planbom-mcp-bridge-")).and_then(|s|s.strip_suffix(".json")).and_then(|s|s.parse::<u32>().ok()) else{continue};
        let Ok(bytes)=std::fs::read(e.path()) else{continue};
        let Ok(v)=serde_json::from_slice::<Value>(&bytes) else{continue};
        if v["pid"]==pid{files.push((v["started"].as_u64().unwrap_or_default(),e.path(),bytes,v));}
    }
    files.sort_by_key(|f|std::cmp::Reverse(f.0));
    for (_,path,bytes,info) in files{
        let connect=||->Option<TcpStream>{
            let deadline=Duration::from_secs(2);
            let port=u16::try_from(info["port"].as_u64()?).ok()?;
            let mut s=TcpStream::connect_timeout(&([127,0,0,1],port).into(),deadline).ok()?;
            s.set_read_timeout(Some(deadline)).ok()?;
            let token=info["token"].as_str()?;
            if token.len()!=32 || !token.bytes().all(|c|c.is_ascii_hexdigit()){return None;}
            writeln!(s,"{token}").ok()?;
            let mut ack=[0;3];std::io::Read::read_exact(&mut s,&mut ack).ok()?;
            if &ack!=b"OK\n"{return None;}
            s.set_read_timeout(None).ok()?;
            Some(s)
        };
        if let Some(stream)=connect(){return Some(proxy(stream));}
        if std::fs::read(&path).ok().as_ref()==Some(&bytes){let _=std::fs::remove_file(path);}
    }
    None
}
fn proxy(mut writer:TcpStream)->io::Result<()>{
    let mut reader=io::BufReader::new(writer.try_clone()?);
    let pending=Arc::new(Mutex::new((Vec::<Value>::new(),false)));
    let queue=pending.clone();
    thread::spawn(move||{
        let mut first=true;
        let result=(||->io::Result<()>{
            let mut input=io::stdin().lock();
            while let Some(raw)=line(&mut input,&mut first)?{
                let request=serde_json::from_str::<Value>(&raw);
                let id=match request{
                    Ok(v) if v.get("method").is_none()&&(v.get("result").is_some()||v.get("error").is_some())=>None,
                    Ok(v) if v["method"].is_string()&&v.get("id").is_none()=>None,
                    Ok(v) if v["id"].is_number()||v["id"].is_string()=>Some(v["id"].clone()),
                    _=>Some(Value::Null)
                };
                if let Some(id)=id{queue.lock().unwrap().0.push(id);}
                writeln!(writer,"{raw}")?;
            }
            queue.lock().unwrap().1=true;Ok(())
        })();
        if let Err(e)=result{eprintln!("MCP input: {e}");}
        let _=writer.shutdown(Shutdown::Write);
    });
    let mut out=io::stdout().lock();let mut first=true;
    let end=loop{
        match line(&mut reader,&mut first){
            Ok(Some(reply))=>{
                let v:Value=serde_json::from_str(&reply)?;
                let mut q=pending.lock().unwrap();
                if let Some(i)=q.0.iter().position(|id|*id==v["id"]){q.0.remove(i);}
                writeln!(out,"{reply}")?;out.flush()?;
            }
            other=>break other,
        }
    };
    let q=pending.lock().unwrap();
    if q.1&&q.0.is_empty(){end?;return Ok(());}
    for id in &q.0{writeln!(out,"{}",tool_error(id.clone(),"창 연결 종료. 적용 여부를 먼저 확인하세요. 자동 재시도하지 않습니다."))?;}
    out.flush()?;Err(io::Error::other("창 연결 종료"))
}

#[cfg(test)]
mod tests{
    use super::*;
    #[test]
    fn idle_and_fragmented_lines_do_not_expire_or_duplicate_edits(){
        let listen=TcpListener::bind("127.0.0.1:0").unwrap();
        let mut stream=TcpStream::connect(listen.local_addr().unwrap()).unwrap();
        stream.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        let (tx,rx)=mpsc::channel();
        let worker=thread::spawn(move||serve(listen.accept().unwrap().0,tx,Default::default(),"local-test",Duration::from_millis(250)));
        let mut reader=io::BufReader::new(stream.try_clone().unwrap());
        let mut read=||{
            let mut row=String::new();
            assert!(reader.read_line(&mut row).unwrap()>0);
            row.trim().to_owned()
        };
        writeln!(stream,"local-test").unwrap();assert_eq!(read(),"OK");
        let line=|id|json!({"id":id,"method":"tools/call","params":{"name":"run_planscript","arguments":{"script":"WALL a=(0,0) b=(800,0)"}}}).to_string();
        let next=||rx.recv_timeout(Duration::from_secs(3)).unwrap();
        let mut applied=Vec::new();
        for id in [71,72]{
            if id==72{
                // The former 2 s handshake deadline killed an idle verified connection.
                thread::sleep(Duration::from_millis(2350));
                stream.write_all(&line(id).as_bytes()[..10]).unwrap();
                assert!(matches!(rx.recv_timeout(Duration::from_millis(350)),Err(mpsc::RecvTimeoutError::Timeout)));
                stream.write_all(&line(id).as_bytes()[10..]).unwrap();
                writeln!(stream).unwrap();
            }else{writeln!(stream,"{}",line(id)).unwrap();}
            let req=next();assert!(req.begin());assert!(!req.begin());
            assert_eq!(req.raw_json,line(id));applied.push(id);
            if id==72{thread::sleep(Duration::from_millis(350));}
            let reply=json!({"id":id,"result":{"isError":false}}).to_string();
            req.reply_tx.send(Some(reply.clone())).unwrap();assert_eq!(read(),reply);
        }
        writeln!(stream,"{}",line(73)).unwrap();
        let expired=next();
        let err:Value=serde_json::from_str(&read()).unwrap();
        assert_eq!(err["id"],73);assert_eq!(err["result"]["isError"],true);
        assert!(!expired.begin());
        // A retry is safe after a confirmed pre-execution cancellation.
        writeln!(stream,"{}",line(74)).unwrap();
        let retry=next();assert!(retry.begin());applied.push(74);
        retry.reply_tx.send(Some(json!({"id":74}).to_string())).unwrap();
        assert_eq!(serde_json::from_str::<Value>(&read()).unwrap()["id"],74);
        stream.shutdown(Shutdown::Write).unwrap();
        worker.join().unwrap().unwrap();
        assert!(rx.try_recv().is_err());assert_eq!(applied,[71,72,74]);
    }
    #[test]
    fn handshake_and_queued_timeout(){
        for allowed in [false,true]{
            let listen=TcpListener::bind("127.0.0.1:0").unwrap();
            let mut stream=TcpStream::connect(listen.local_addr().unwrap()).unwrap();
            let (tx,rx)=mpsc::channel();
            let worker=thread::spawn(move||serve(listen.accept().unwrap().0,tx,Default::default(),"local-test",Duration::from_millis(50)));
            let mut reader=io::BufReader::new(stream.try_clone().unwrap());
            writeln!(stream,"{}",if allowed{"local-test"}else{"wrong"}).unwrap();
            let mut answer=String::new();reader.read_line(&mut answer).unwrap();
            if allowed{
                assert_eq!(answer,"OK\n");
                writeln!(stream,"{}",json!({"id":7,"method":"tools/call","params":{"name":"run_planscript","arguments":{"script":"WALL a=(0,0) b=(800,0)"}}})).unwrap();
                let req=rx.recv_timeout(Duration::from_secs(2)).unwrap();
                answer.clear();reader.read_line(&mut answer).unwrap();
                let r:Value=serde_json::from_str(&answer).unwrap();assert_eq!(r["id"],7);assert_eq!(r["result"]["isError"],true);
                assert!(!req.begin());
            }else{assert!(answer.is_empty());assert!(rx.try_recv().is_err());}
            stream.shutdown(Shutdown::Write).ok();worker.join().unwrap().unwrap();
        }
    }
}
