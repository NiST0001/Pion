//! Own the sidecar process, its three pipe workers and the G1 session through shutdown.
use super::*;
use crate::agent_wire::FrameDecoder;
use crate::clipboard_transfer::{Namespace, Staged};
use serde_json::json;
use std::{collections::BTreeMap, fs, io::{Read, Write}, process::Stdio};

enum IoEvent {Frame(Vec<u8>),StdoutEnd(bool),StderrEnd(bool),WriterEnd(bool),Fault}

#[derive(Clone,Copy)]
pub(super) enum WriteKind {Ordinary,Control,DrainHistory}
pub(super) struct WriteFrame {
    pub(super) bytes: Vec<u8>,
    pub(super) kind: WriteKind,
}
impl WriteFrame {
    pub(super) fn allowed(&self,retiring:bool,failed:bool)->bool {
        match self.kind {
            WriteKind::Ordinary=>!retiring,
            WriteKind::Control=>true,
            WriteKind::DrainHistory=>!failed,
        }
    }
}
fn queue_frame(tx:&Option<mpsc::Sender<WriteFrame>>,bytes:Vec<u8>,kind:WriteKind)->bool {
    tx.as_ref().is_some_and(|tx|tx.send(WriteFrame {bytes,kind}).is_ok())
}
fn queue_write(tx:&Option<mpsc::Sender<WriteFrame>>,bytes:Vec<u8>,control:bool)->bool {
    queue_frame(tx,bytes,if control {WriteKind::Control} else {WriteKind::Ordinary})
}

impl GuardianWake {
    fn publish_io(&self,tx:&SyncSender<IoEvent>,event:IoEvent)->bool {
        if tx.send(event).is_err() {return false;}
        self.signal();true
    }
}

// Only the guardian blocks here, never the UI. Keep the bounded queue and
// propagate pressure to the pipe reader instead of retiring on an ordinary burst.
pub(super) fn publish(tx:&SyncSender<ClientEvent>,event:ClientEvent)->bool {tx.send(event).is_ok()}
pub(super) fn publish_reply(tx:&SyncSender<ClientEvent>,method:AgentMethod,event:ClientEvent,
    history_wake:Option<&HistoryWakeSender>,closing:&AtomicBool)->bool {
    if !publish(tx,event) {return false;}
    // Hints never carry a receipt or affect backpressure, pending or close.
    if matches!(method,AgentMethod::HistoryPage | AgentMethod::ProjectCatalog) && !closing.load(Ordering::SeqCst)
        && let Some(wake)=history_wake {wake.signal();}
    true
}

pub(super) fn before_spawn_failure(epoch:u64,code:&'static str)->CloseFailure {
    CloseFailure {completed:true,..failure(epoch,None,code)}
}
#[allow(clippy::too_many_arguments)]
pub(super) fn own(paths:ReadOnlyPaths,epoch:u64,commands:Receiver<CommandEntry>,events:SyncSender<ClientEvent>,closing:Arc<AtomicBool>,mode:AgentMode,
    history_wake:Option<Arc<HistoryWakeSender>>,wake:GuardianWake,hints:Receiver<()>)
    ->Result<CloseReceipt,CloseFailure> {
    // Before Child::spawn there is no process/stdio receipt to issue; preserve
    // the original pid=None startup failures, including an already-retired start.
    for path in [&paths.node,&paths.entry,&paths.runtime_entry] {
        if closing.load(Ordering::SeqCst){return Err(before_spawn_failure(epoch,"start retired"));}
        if !fs::metadata(path).is_ok_and(|m|m.is_file()){return Err(before_spawn_failure(epoch,"explicit regular executable/entry required"));}
    }
    if closing.load(Ordering::SeqCst){return Err(before_spawn_failure(epoch,"start retired"));}
    let mut command=Command::new(&paths.node);
    configure_environment(&mut command,&paths,mode,std::env::vars_os());
    configure_command(&mut command,&paths,mode);
    let clipboard=if mode==AgentMode::Interactive {
        clipboard_transfer::nonce().ok().map(|window| {
            command.arg("--clipboard-window").arg(&window);
            (paths.user_data,window)
        })
    } else {None};
    let mut child=command
        .stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn()
        .map_err(|_|before_spawn_failure(epoch,"node spawn failed"))?;
    let pid=child.id();
    let panic_closing=closing.clone();
    let failed=Arc::new(AtomicBool::new(false));
    // Keep each actual I/O worker outside the unwind scope so recovery can join it.
    let mut workers = Vec::new();
    let outcome=std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
    let started=publish(&events,ClientEvent::Started {epoch,pid});
    let mut stdin=child.stdin.take().expect("piped stdin");
    let mut stdout=child.stdout.take().expect("piped stdout");
    let mut stderr=child.stderr.take().expect("piped stderr");
    let (io_tx,io_rx)=mpsc::sync_channel(8);
    let (writer_tx,writer_rx)=mpsc::channel::<WriteFrame>();
    let write_failed=failed.clone();
    let write_events=io_tx.clone();let write_closing=closing.clone();let write_wake=wake.clone();
    workers.push(thread::spawn(move || {
        let mut clean=true;
        for frame in writer_rx {
            if !frame.allowed(write_closing.load(Ordering::SeqCst),write_failed.load(Ordering::SeqCst)) {continue;}
            if stdin.write_all(&frame.bytes).and_then(|_|stdin.flush()).is_err(){clean=false;break;}
        }
        drop(stdin);
        write_wake.publish_io(&write_events,IoEvent::WriterEnd(clean));
    }));
    let stdout_events=io_tx.clone();let stdout_wake=wake.clone();
    workers.push(thread::spawn(move || {
        let mut decoder=FrameDecoder::default(); let mut parsing=true; let mut buf=[0u8;4096];
        let eof=loop {
            match stdout.read(&mut buf) {
                Ok(0)=>break true,
                Ok(n) if parsing=>match decoder.push(&buf[..n]) {
                    Ok(frames)=>for frame in frames {if !stdout_wake.publish_io(&stdout_events,IoEvent::Frame(frame)){return;}},
                    Err(_)=>{parsing=false;stdout_wake.publish_io(&stdout_events,IoEvent::Fault);},
                },
                Ok(_)=>{},
                Err(error) if error.kind()==std::io::ErrorKind::Interrupted=>{},
                Err(_)=>break false,
            }
        };
        let clean=eof && parsing && decoder.finish().is_ok();
        drop(stdout);stdout_wake.publish_io(&stdout_events,IoEvent::StdoutEnd(clean));
    }));
    let stderr_events=io_tx.clone();
    workers.push(thread::spawn(move || {
        // Drain, never publish raw sidecar stderr, paths, payloads or credentials.
        let mut buf=[0u8;4096]; let eof=loop {
            match stderr.read(&mut buf) {Ok(0)=>break true,Ok(_)=>{},
                Err(e) if e.kind()==std::io::ErrorKind::Interrupted=>{},Err(_)=>break false}
        };
        drop(stderr);wake.publish_io(&stderr_events,IoEvent::StderrEnd(eof));
    }));
    drop(io_tx);
    supervise(&mut child,epoch,pid,commands,events,closing,failed.clone(),io_rx,hints,Some(writer_tx),&mut workers,!started,mode,clipboard,history_wake.as_deref())
    }));
    match outcome {
        Ok(result)=>result,
        Err(_)=>{
            failed.store(true,Ordering::SeqCst);
            panic_closing.store(true,Ordering::SeqCst);
            drop(child.stdin.take());drop(child.stdout.take());drop(child.stderr.take());
            let reaped = child.wait().is_ok();
            for worker in workers.drain(..) { let _ = worker.join(); }
            let mut error = failure(epoch,Some(pid),if reaped {"guardian panicked; child and I/O ended"} else {"guardian panicked; child wait failed"});
            error.completed = reaped;
            if !reaped { error._child = Some(Box::new(child)); }
            Err(error)
        }
    }
}
#[allow(clippy::too_many_arguments)]
fn supervise(child:&mut Child,epoch:u64,pid:u32,commands:Receiver<CommandEntry>,events:SyncSender<ClientEvent>,closing:Arc<AtomicBool>,
    failed:Arc<AtomicBool>,io:Receiver<IoEvent>,hints:Receiver<()>,mut writer_tx:Option<mpsc::Sender<WriteFrame>>,
    workers:&mut Vec<JoinHandle<()>>,mut bad:bool,mode:AgentMode,
    clipboard:Option<(PathBuf,String)>,history_wake:Option<&HistoryWakeSender>)
    ->Result<CloseReceipt,CloseFailure> {
    let reply=|method,event|publish_reply(&events,method,event,history_wake,&closing);
    let mut wire=match mode {
        AgentMode::ReadOnly=>Session::new_read_only(epoch),
        AgentMode::Interactive=>Session::new_interactive(epoch),
    }.expect("validated epoch");
    // Startup control must finish even if retirement raced with Child::spawn.
    if !queue_write(&writer_tx,wire.hello().expect("static hello"),true){bad=true;}
    let (mut ready,mut stop_sent,mut stopped)=(false,false,false);
    let (mut stdout_end,mut stderr_end,mut writer_end)=(None,None,None);
    let mut exit=None;
    let mut namespace:Option<Namespace>=None;
    let mut staged:Option<(u64,Staged)>=None;
    let mut sequence=0u64;
    let mut display_sequence=0u64;
    let mut text_transfers=text_transport::Transport::default();
    let mut history_pending=BTreeMap::new();
    loop {
        if bad {failed.store(true,Ordering::SeqCst);closing.store(true,Ordering::SeqCst);wire.retire();writer_tx.take();}
        // The peer suppresses ordinary replies once it receives shutdown. First
        // drain every committed private page, even if its awaiting task is gone.
        // Startup still requires strict hello/accept/mode-specific Ready. No
        // timeout or kill supplies a receipt for an unresponsive peer.
        if closing.load(Ordering::SeqCst) && ready && !bad && !stop_sent && history_pending.is_empty() {
            stop_sent=true;
            if let Ok(frame)=wire.shutdown() {
                if !queue_write(&writer_tx,frame,true){bad=true;}
            }else{bad=true;}
        }
        for _ in 0..32 {
            let command=match commands.try_recv() {
                Ok(CommandEntry::Owner(command))=>command,
                Ok(CommandEntry::History {params,retired,reply})=>{
                    if !ready || bad || closing.load(Ordering::SeqCst) {
                        reply.settle(Err("history request rejected"));continue;
                    }
                    if let Some((id,frame,reply))=reply.admit(&mut wire,params,retired.as_deref()) {
                        history_pending.insert(id,reply);
                        // This page owns its wire slot. Keep it in writer FIFO
                        // across display retirement and graceful close.
                        if !queue_frame(&writer_tx,frame,WriteKind::DrainHistory) {bad=true;}
                    }
                    continue;
                },
                Err(TryRecvError::Empty)=>break,
                Err(TryRecvError::Disconnected)=>{closing.store(true,Ordering::SeqCst);break;},
            };
            let ack=command.method==AgentMethod::ClipboardAck && mode==AgentMode::Interactive && !stopped;
            if !ready || (closing.load(Ordering::SeqCst) && !ack) || bad {
                if !reply(command.method,ClientEvent::Rejected {ticket:command.ticket}){bad=true;} continue;
            }
            let params=if let Some((mime,bytes))=command.clipboard {
                let prepared=(|| {
                    if staged.is_some() || sequence>=crate::agent_wire::SAFE_INTEGER {return Err("clipboard transfer unavailable");}
                    let (root,window)=clipboard.as_ref().ok_or("clipboard transfer unavailable")?;
                    if namespace.is_none() {namespace=Some(Namespace::create(root,window)?);}
                    sequence+=1;
                    namespace.as_ref().expect("created namespace").stage(sequence,mime,&bytes)
                })();
                match prepared {
                    Ok((file,transfer))=>{staged=Some((command.ticket,file));json!({"target":command.params,"transfer":transfer})},
                    Err(code)=>{
                        if clipboard_transfer::close_unknown(code) {bad=true;break;}
                        if !publish(&events,ClientEvent::Rejected {ticket:command.ticket}){bad=true;}
                        continue;
                    },
                }
            }else{command.params};
            match text_transfers.request(&mut wire,command.method,params,command.ticket) {
                Ok((_,frame))=>if !queue_write(&writer_tx,frame,ack){
                    // The write queue refused admission: no writer can have this frame.
                    if command.method==AgentMethod::AttachmentsImportClipboard {
                        let (_,file)=staged.take().expect("staged transfer");
                        let _=namespace.as_ref().expect("created namespace").remove(&file);
                    }
                    bad=true;
                },
                Err(_)=>{
                    if command.method==AgentMethod::AttachmentsImportClipboard {
                        let (_,file)=staged.take().expect("staged transfer");
                        if namespace.as_ref().expect("created namespace").remove(&file).is_err(){bad=true;break;}
                    }
                    if !reply(command.method,ClientEvent::Rejected {ticket:command.ticket}){bad=true;}
                },
            }
        }
        let io_event=io.try_recv();
        let idle=io_event.is_err();
        match io_event {
            Ok(IoEvent::Frame(bytes)) if !bad=>match wire.receive(&bytes) {
                Ok(Incoming::Hello)=>{},
                Ok(Incoming::Selected)=>match wire.accept() {
                    Ok(frame)=>if !queue_write(&writer_tx,frame,true){bad=true;},Err(_)=>bad=true,
                },
                Ok(Incoming::Ready)=>{
                    ready=true;
                    if !closing.load(Ordering::SeqCst) && !publish(&events,ClientEvent::Ready {epoch}){bad=true;}
                },
                Ok(Incoming::Stopped)=>{stopped=true;writer_tx.take();},
                Ok(Incoming::ResponseChunk | Incoming::EventChunk)=>{},
                Ok(Incoming::Response(response))=>{
                    if let Some(reply)=history_pending.remove(&response.id) {
                        if response.connection_epoch!=epoch || response.method!=reply.method
                            || response.ticket!=HISTORY_WIRE_TICKET {reply.settle(Err("history response identity mismatch"));continue;}
                        reply.settle(Ok(HistoryReadResponse {connection_epoch:response.connection_epoch,
                            id:response.id,result:response.result}));
                        continue;
                    }
                    let mut response=if closing.load(Ordering::SeqCst) {text_transfers.retire_response(response)} else {
                        match text_transfers.receive(&mut wire,response) {
                            text_transport::Action::Frame(frame)=>{if !queue_write(&writer_tx,frame,false){bad=true;}continue;},
                            text_transport::Action::Response(response)=>response,
                        }
                    };
                    if response.method==AgentMethod::AttachmentsImportClipboard {
                        if staged.as_ref().is_some_and(|(ticket,_)| *ticket==response.ticket) {
                            let (_,file)=staged.take().expect("matched transfer");
                            if namespace.as_ref().expect("created namespace").remove(&file).is_err(){bad=true;continue;}
                        } else {response.result=Err("clipboard response identity mismatch".into());}
                    }
                    if !reply(response.method,ClientEvent::Response(response)){bad=true;}
                },
                Ok(event@Incoming::Event {sequence,..})=>{
                    if sequence > display_sequence.saturating_add(1) {
                        let hint=Incoming::Event {connection_epoch:epoch,sequence,channel:"pion:display-invalidated".into(),
                            value:serde_json::json!({"domains":127})};
                        if !publish(&events,ClientEvent::Domain(hint)){bad=true;}
                    }
                    display_sequence=sequence;
                    if !publish(&events,ClientEvent::Domain(event)){bad=true;}
                },
                Err("stale response" | "stale event" | "unknown response" | "unknown message" | "unknown channel") if wire.accepting_messages()=>{},
                Err(_) if wire.accepting_messages()=>{
                    let hint=Incoming::Event {connection_epoch:epoch,sequence:display_sequence,
                        channel:"pion:display-invalidated".into(),value:serde_json::json!({"domains":127})};
                    if !publish(&events,ClientEvent::Domain(hint)){bad=true;}
                },
                Err(_)=>{let _=publish(&events,ClientEvent::Fault {epoch,code:"protocol retired"});bad=true;},
            },
            Ok(IoEvent::Frame(_))=>{},
            Ok(IoEvent::StdoutEnd(clean))=>{stdout_end=Some(clean);if !stopped || !clean{bad=true;}},
            Ok(IoEvent::StderrEnd(clean))=>{stderr_end=Some(clean);if !clean{bad=true;}},
            Ok(IoEvent::WriterEnd(clean))=>{writer_end=Some(clean);if !clean{bad=true;}},
            Ok(IoEvent::Fault)=>{bad=true;},
            Err(TryRecvError::Empty)=>{},
            Err(TryRecvError::Disconnected)=>{
                if stdout_end.is_none() || stderr_end.is_none() || writer_end.is_none(){bad=true;}
            },
        }
        if exit.is_none(){match child.try_wait(){Ok(Some(status))=>{exit=Some(status);writer_tx.take();},Ok(None)=>{},Err(_)=>{bad=true;}}}
        if exit.is_some() && stdout_end.is_some() && stderr_end.is_some() && writer_end.is_some(){break;}
        if idle {
            // Keep the existing child-exit probe interval. Published commands,
            // retirement and stdio events all interrupt the idle wait.
            let interval=Duration::from_millis(10);
            if hints.recv_timeout(interval)==Err(mpsc::RecvTimeoutError::Disconnected) {thread::sleep(interval);}
        }
    }
    closing.store(true,Ordering::SeqCst);
    let joined=workers.drain(..).map(|worker|worker.join()).fold(true,|clean,result| result.is_ok() && clean);
    if !bad && stopped && history_pending.is_empty() && exit.is_some_and(|s|s.success())
        && stdout_end==Some(true) && stderr_end==Some(true) && writer_end==Some(true) && joined {
        if let Some(namespace)=namespace {
            // A clean stop drains actual Node operations even if retirement suppressed their replies.
            if let Some((_,file))=staged {namespace.remove(&file).map_err(|code| failure(epoch,Some(pid),code))?;}
            namespace.finish().map_err(|code| failure(epoch,Some(pid),code))?;
        }
        Ok(CloseReceipt {epoch,pid,pending_at_shutdown:wire.pending_len()})
    }else{
        let code=if !joined {"I/O join unverified"} else if !exit.is_some_and(|s|s.success()) {"child exit unsuccessful"}
            else if !stopped {"stop acknowledgement missing"} else {"read-only transport close unverified"};
        let mut error = failure(epoch,Some(pid),code);
        error.completed = exit.is_some() && stdout_end.is_some() && stderr_end.is_some() && writer_end.is_some();
        Err(error)
    }
}
