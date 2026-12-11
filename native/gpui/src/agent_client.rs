//! Explicit inherited-pipe owner; default spawn remains strictly read-only.
use std::{collections::BTreeMap,fs,io::{Read,Write},path::PathBuf,process::{Child,Command,Stdio},
    sync::{Arc,Weak,atomic::{AtomicBool,AtomicUsize,Ordering},mpsc::{self,Receiver,SyncSender,TryRecvError}},
    thread::{self,JoinHandle},time::Duration};
use serde_json::{Value,json};
use gpui_base::async_util::{self,Sender};
use crate::clipboard_transfer::{self,Namespace,Staged};
#[path = "text_transport.rs"]
pub(crate) mod text_transport;
use crate::agent_wire::{AgentMethod,AgentMode,FrameDecoder,Incoming,ReadMethod,Response,Session,validate_request};

#[derive(Clone)]
pub struct ReadOnlyPaths {
    pub node:PathBuf,pub entry:PathBuf,pub user_data:PathBuf,pub sdk_agent_dir:PathBuf,pub runtime_entry:PathBuf,
    pub catalog_coding_root:Option<PathBuf>,pub catalog_ai_root:Option<PathBuf>,
    pub preview_executable:Option<PathBuf>,
    pub external_opener:Option<PathBuf>,
    pub node_pty_root:Option<PathBuf>,
    pub notification_executable:Option<PathBuf>,
}
impl ReadOnlyPaths {
    /// Pure path-shape validation; filesystem checks occur only in explicit spawn().
    pub fn validate(&self)->Result<(),&'static str> {
        for path in [&self.node,&self.entry,&self.user_data,&self.sdk_agent_dir,&self.runtime_entry] {
            if !path.is_absolute() || path.as_os_str().as_encoded_bytes().contains(&0) { return Err("explicit absolute paths required"); }
        }
        if self.preview_executable.as_ref().is_some_and(|path| !path.is_absolute() || path.as_os_str().as_encoded_bytes().contains(&0)) {
            return Err("explicit absolute preview executable required");
        }
        if self.external_opener.as_ref().is_some_and(|path| !path.is_absolute() || path.as_os_str().as_encoded_bytes().contains(&0)) {
            return Err("explicit absolute external opener required");
        }
        for path in [&self.node_pty_root,&self.notification_executable].into_iter().flatten() {
            if !path.is_absolute() || path.as_os_str().as_encoded_bytes().contains(&0) { return Err("explicit absolute system helper path required"); }
        }
        validate_catalog_paths(self.catalog_coding_root.as_ref(),self.catalog_ai_root.as_ref())?;
        Ok(())
    }
}
/// Pure lexical validation; optional public library metadata stays independent of SDK configuration.
pub fn validate_catalog_paths(coding:Option<&PathBuf>,ai:Option<&PathBuf>)->Result<(),&'static str> {
    match (coding,ai) {
        (None,None)=>Ok(()),
        (Some(coding),Some(ai)) if [coding,ai].iter().all(|path|path.is_absolute() && !path.as_os_str().as_encoded_bytes().contains(&0))=>Ok(()),
        _=>Err("catalog roots require paired explicit absolute paths"),
    }
}
#[derive(Debug)]
pub enum ClientEvent { Started {epoch:u64,pid:u32},Ready {epoch:u64},Response(Response),
    Domain(Incoming),Rejected {ticket:u64},Fault {epoch:u64,code:&'static str} }
/// Constructed only after the owner joins all I/O workers and observes normal child exit.
#[derive(Debug)]
pub struct CloseReceipt { epoch:u64,pid:u32,pending_at_shutdown:usize }
impl CloseReceipt {
    pub fn epoch(&self)->u64 {self.epoch}
    pub fn pid(&self)->u32 {self.pid}
    pub fn pending_at_shutdown(&self)->usize {self.pending_at_shutdown}
}
#[derive(Debug)]
pub struct CloseFailure {pub epoch:u64,pub pid:Option<u32>,pub code:&'static str, completed:bool, _child:Option<Box<Child>>}
impl CloseFailure {
    pub fn completion_observed(&self)->bool { self.completed }
}
struct ReadCommand {method:ReadMethod,params:Value,ticket:u64,clipboard:Option<(&'static str,Vec<u8>)>}
enum CommandEntry {
    Owner(ReadCommand),
    History {params:Value,retired:Option<Arc<AtomicBool>>,reply:PrivateHistoryReply},
}
enum IoEvent {Frame(Vec<u8>),StdoutEnd(bool),StderrEnd(bool),WriterEnd(bool),Fault}
#[derive(Clone,Copy)]
enum WriteKind {Ordinary,Control,DrainHistory}
struct WriteFrame {bytes:Vec<u8>,kind:WriteKind}
impl WriteFrame {
    fn allowed(&self,retiring:bool,failed:bool)->bool {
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

// Payloads stay in their original bounded FIFO lanes. A single coalesced
// notification lets either producer wake the guardian without posting a frame.
#[derive(Clone)]
struct GuardianWake(SyncSender<()>);
impl GuardianWake {
    fn signal(&self) {let _=self.0.try_send(());}
    fn publish_io(&self,tx:&SyncSender<IoEvent>,event:IoEvent)->bool {
        if tx.send(event).is_err() {return false;}
        self.signal();true
    }
}
struct CommandLane {
    tx:mpsc::Sender<CommandEntry>,wake:GuardianWake,closing:Arc<AtomicBool>,pending:Arc<AtomicUsize>,
}
impl CommandLane {
    fn channel()->(Arc<Self>,Receiver<CommandEntry>,Receiver<()>) {
        let (tx,rx)=mpsc::channel();
        let (wake,hints)=mpsc::sync_channel(1);
        (Arc::new(Self {tx,wake:GuardianWake(wake),closing:Arc::new(AtomicBool::new(false)),
            pending:Arc::new(AtomicUsize::new(0))}),rx,hints)
    }
    fn enqueue(&self,entry:CommandEntry)->Result<(),&'static str> {
        self.tx.send(entry).map_err(|_|"agent command admission failed")?;
        self.wake.signal();Ok(())
    }
}

/// One original request in the owner's actual pending count. Once committed, only
/// explicit settlement releases the slot; losing a reply receiver (or an
/// unverified guardian exit) leaves actual pending conservative.
struct PendingSlot {count:Arc<AtomicUsize>,release_on_drop:bool}
impl PendingSlot {
    fn reserve(count:&Arc<AtomicUsize>,_method:AgentMethod)->Result<Self,&'static str> {
        count.fetch_add(1,Ordering::AcqRel);
        Ok(Self {count:count.clone(),release_on_drop:true})
    }
    fn commit(&mut self) {self.release_on_drop=false;}
}
impl Drop for PendingSlot {
    fn drop(&mut self) {if self.release_on_drop {self.count.fetch_sub(1,Ordering::AcqRel);}}
}

/// The real G1 reply, without the transport's UI ticket field. Selection and
/// browser-local read tickets remain the caller's display validation.
#[derive(Debug)]
pub struct HistoryReadResponse {
    pub connection_epoch:u64,pub id:u64,pub result:Result<Value,String>,
}
/// A narrow capability for the existing connection. Clones hold no Child, FD,
/// guardian handle, or command sender. Await one page before asking for the next.
#[derive(Clone)]
pub struct HistoryReadPort {lane:Weak<CommandLane>,mode:AgentMode}
impl HistoryReadPort {
    /// The outer error covers local rejection or a missing transport receipt.
    /// The inner result preserves the sidecar's exact response, success or error.
    /// Dropping this future after enqueue only abandons delivery. A committed
    /// page holds its pending slot until the guardian sees the real reply.
    pub async fn read_page(&self,params:Value)->Result<HistoryReadResponse,&'static str> {
        self.queue_read(AgentMethod::HistoryPage,params,None).await
    }
    /// Check the root's display retirement up to guardian admission. Once
    /// admitted, keep awaiting the original G1 reply even after retirement.
    pub async fn read_page_until_retired(&self,params:Value,retired:Arc<AtomicBool>)->Result<HistoryReadResponse,&'static str> {
        self.queue_read(AgentMethod::HistoryPage,params,Some(retired)).await
    }
    pub async fn read_index_until_retired(&self,params:Value,retired:Arc<AtomicBool>)->Result<HistoryReadResponse,&'static str> {
        self.queue_read(AgentMethod::HistoryIndex,params,Some(retired)).await
    }
    async fn queue_read(&self,method:AgentMethod,params:Value,retired:Option<Arc<AtomicBool>>)->Result<HistoryReadResponse,&'static str> {
        let rx={
            let lane=self.lane.upgrade().ok_or("owner client unavailable")?;
            if lane.closing.load(Ordering::SeqCst) {return Err("connection retiring");}
            validate_request(self.mode,method,&params)?;
            if history_retired(retired.as_deref()) {return Err("history read retired");}
            let slot=PendingSlot::reserve(&lane.pending,method)?;
            let (tx,rx)=async_util::unbounded();
            lane.enqueue(CommandEntry::History {params,retired,reply:PrivateHistoryReply {method,tx,slot}})?;
            rx
        };
        rx.recv().await.map_err(|_|"history response unverified")?
    }
}
fn history_retired(retired:Option<&AtomicBool>)->bool {
    retired.is_some_and(|flag|flag.load(Ordering::Acquire))
}
// Session needs a nonzero ticket. The private reply belongs to the real G1 ID;
// this fixed placeholder stays within the guardian.
const HISTORY_WIRE_TICKET:u64=u64::MAX;
struct PrivateHistoryReply {method:AgentMethod,tx:Sender<Result<HistoryReadResponse,&'static str>>,slot:PendingSlot}
impl PrivateHistoryReply {
    fn admit(mut self,wire:&mut Session,params:Value,retired:Option<&AtomicBool>)->Option<(u64,Vec<u8>,Self)> {
        if history_retired(retired) {
            self.settle(Err("history read retired"));
            return None;
        }
        match wire.read(self.method,params,HISTORY_WIRE_TICKET) {
            Ok((id,frame))=>{self.slot.commit();Some((id,frame,self))},
            Err(code)=>{self.settle(Err(code));None},
        }
    }
    // Moving the sole sender makes this async_util mailbox single-shot. Release
    // before waking the worker so the next page sees the returned budget slot.
    fn settle(self,result:Result<HistoryReadResponse,&'static str>) {
        let Self {tx,mut slot,..}=self;
        slot.release_on_drop=true;drop(slot);
        let _=tx.try_send(result);
    }
}

/// Best-effort hint after publishing history work to its original result lane.
/// Worker handles do not keep the guardian's wake stream connected.
#[derive(Clone)]
pub struct HistoryWakeNotifier(Weak<HistoryWakeSender>);
impl HistoryWakeNotifier {
    pub fn notify(&self) {
        if let Some(sender)=self.0.upgrade() {sender.signal();}
    }
}

pub struct HistoryWakeReceiver {
    rx:async_util::Receiver<()>,queued:Arc<AtomicBool>,
}
impl HistoryWakeReceiver {
    /// Wait for one hint; `false` means the stream disconnected.
    pub async fn recv(&self)->bool {self.consumed(self.rx.recv().await.is_ok())}
    /// Consume a hint if one is queued.
    pub fn try_recv(&self)->bool {self.consumed(self.rx.try_recv().is_ok())}

    fn consumed(&self,received:bool)->bool {
        // Release the slot before polling the result lanes. A producer that
        // coalesced with this hint finished publishing before the slot cleared.
        if received {self.queued.swap(false,Ordering::AcqRel);}
        received
    }
}

pub(crate) struct HistoryWakeSender {
    tx:Sender<()>,queued:Arc<AtomicBool>,
}
impl HistoryWakeSender {
    pub(crate) fn channel()->(Arc<Self>,HistoryWakeReceiver) {
        let (tx,rx)=async_util::unbounded();
        let queued=Arc::new(AtomicBool::new(false));
        (Arc::new(Self {tx,queued:queued.clone()}),HistoryWakeReceiver {rx,queued})
    }
    pub(crate) fn notifier(self:&Arc<Self>)->HistoryWakeNotifier {HistoryWakeNotifier(Arc::downgrade(self))}
    fn signal(&self) {
        // Reserve the single hint slot before touching the unbounded channel.
        if !self.queued.swap(true,Ordering::AcqRel) && self.tx.try_send(()).is_err() {
            self.queued.store(false,Ordering::Release);
        }
    }
}

pub struct ReadOnlyClient {
    commands:Arc<CommandLane>,events:Receiver<ClientEvent>,closed:Receiver<Result<CloseReceipt,CloseFailure>>,
    guardian:Option<JoinHandle<()>>,epoch:u64,mode:AgentMode,
    close_result:Option<Result<CloseReceipt,CloseFailure>>,close_delivered:bool,
}
impl ReadOnlyClient {
    pub fn spawn(paths:ReadOnlyPaths,epoch:u64)->Result<Self,&'static str> {
        Self::spawn_mode(paths,epoch,AgentMode::ReadOnly,None)
    }
    pub fn spawn_interactive(paths:ReadOnlyPaths,epoch:u64)->Result<Self,&'static str> {
        Self::spawn_interactive_with_history_wake(paths,epoch,None)
    }
    pub(crate) fn spawn_interactive_with_history_wake(paths:ReadOnlyPaths,epoch:u64,history_wake:Option<Arc<HistoryWakeSender>>)->Result<Self,&'static str> {
        Self::spawn_mode(paths,epoch,AgentMode::Interactive,history_wake)
    }
    fn spawn_mode(paths:ReadOnlyPaths,epoch:u64,mode:AgentMode,history_wake:Option<Arc<HistoryWakeSender>>)->Result<Self,&'static str> {
        paths.validate()?;
        if mode==AgentMode::ReadOnly && (paths.preview_executable.is_some() || paths.external_opener.is_some() || paths.node_pty_root.is_some() || paths.notification_executable.is_some()) {return Err("read-only system executable forbidden");}
        if epoch==0 {return Err("missing connection epoch");}
        let (commands,rx,hints)=CommandLane::channel();
        let (tx,events)=mpsc::sync_channel(8);
        let (close_tx,closed)=mpsc::sync_channel(1);
        let stop=commands.closing.clone();let wake=commands.wake.clone();
        // The guardian exists before Child::spawn; no child is handed to a failing thread spawn.
        let guardian=thread::Builder::new().name("pion-readonly-owner".into()).spawn(move || {
            let result=own(paths,epoch,rx,tx,stop,mode,history_wake,wake,hints);
            let _=close_tx.send(result);
        }).map_err(|_|"guardian start failed")?;
        Ok(Self {commands,events,closed,guardian:Some(guardian),epoch,mode,close_result:None,close_delivered:false})
    }
    /// Readiness is proved by the UI owner before issuing a capability, and
    /// checked again by the guardian when the command reaches the wire.
    pub(crate) fn history_read_port(&self)->Option<HistoryReadPort> {
        (!self.is_retiring()).then(||HistoryReadPort {lane:Arc::downgrade(&self.commands),mode:self.mode})
    }
    pub(crate) fn admit_owner_request(&self,method:AgentMethod,enqueue:impl FnOnce()->Result<(),&'static str>)->Result<(),&'static str> {
        let mut slot=PendingSlot::reserve(&self.commands.pending,method)?;
        enqueue()?;
        slot.commit();Ok(())
    }
    pub(crate) fn settle_owner_requests(&self,count:usize) {
        self.commands.pending.fetch_sub(count,Ordering::AcqRel);
    }
    /// Draft journal requests use this same guardian-owned command/pending lane;
    /// shutdown drains their actual RPCs before the child/stdio close receipt.
    /// Success means command admission, not RPC acceptance or completion.
    pub fn read(&self,method:ReadMethod,params:Value,ticket:u64)->Result<(),&'static str> {
        self.request(method,params,ticket)
    }
    pub fn request(&self,method:AgentMethod,params:Value,ticket:u64)->Result<(),&'static str> {
        if self.is_retiring() && method!=AgentMethod::ClipboardAck {return Err("connection retiring");}
        if ticket==0 {return Err("missing request ticket");}
        validate_request(self.mode,method,&params)?;
        text_transport::original_admission(method,&params)?;
        if method==AgentMethod::AttachmentsImportClipboard {return Err("clipboard import requires owned bytes");}
        self.commands.enqueue(CommandEntry::Owner(ReadCommand {method,params,ticket,clipboard:None}))
    }
    pub(crate) fn import_clipboard_image(&self,target:Value,mime_type:&str,bytes:Vec<u8>,ticket:u64)->Result<(),&'static str> {
        if !cfg!(target_os="linux") || self.mode!=AgentMode::Interactive || self.is_retiring() || ticket==0
            || bytes.is_empty() || bytes.len()>clipboard_transfer::MAX_BYTES || !crate::agent_wire::conversation_target(&target,true) {
            return Err("clipboard image admission rejected");
        }
        let mime=match mime_type {"image/png"=>"image/png", "image/jpeg"=>"image/jpeg", _=>return Err("unsupported clipboard image")};
        self.commands.enqueue(CommandEntry::Owner(ReadCommand {method:AgentMethod::AttachmentsImportClipboard,
            params:target,ticket,clipboard:Some((mime,bytes))}))
    }
    /// Ending this wait does not retire the connection or complete any pending operation.
    pub fn next_timeout(&self,timeout:Duration)->Result<ClientEvent,&'static str> {
        self.events.recv_timeout(timeout).map_err(|_|"event wait ended")
    }
    pub fn try_event(&self)->Result<Option<ClientEvent>,&'static str> {
        match self.events.try_recv(){Ok(event)=>Ok(Some(event)),Err(TryRecvError::Empty)=>Ok(None),
            Err(TryRecvError::Disconnected)=>Err("event stream ended")}
    }
    pub fn try_closed(&mut self)->Option<Result<CloseReceipt,CloseFailure>> {
        if self.close_delivered{return None;}
        if self.close_result.is_none(){
            match self.closed.try_recv(){Ok(result)=>self.close_result=Some(result),Err(TryRecvError::Empty)=>return None,
                Err(TryRecvError::Disconnected)=>self.close_result=Some(Err(failure(self.epoch,None,"guardian receipt unavailable")))}
        }
        if self.guardian.as_ref().is_some_and(|guardian|!guardian.is_finished()){return None;}
        if let Some(guardian)=self.guardian.take(){
            if guardian.join().is_err(){self.close_result=Some(Err(failure(self.epoch,None,"guardian join failed")));}
        }
        self.close_delivered=true;
        self.close_result.take()
    }
    pub fn is_retiring(&self)->bool {self.commands.closing.load(Ordering::SeqCst)}
    pub fn request_shutdown(&self) {
        if !self.commands.closing.swap(true,Ordering::SeqCst) {self.commands.wake.signal();}
    }
    /// A caller may stop waiting separately; the guardian continues to own actual pending.
    pub fn wait_closed(&mut self)->Result<CloseReceipt,CloseFailure> {
        if self.close_delivered{return Err(failure(self.epoch,None,"close receipt already consumed"));}
        loop {
            // Retired consumers still drain bounded publication backpressure. The
            // authoritative receipt remains the actual child/stdio/guardian join.
            while self.events.try_recv().is_ok() {}
            if let Some(result)=self.try_closed() {return result;}
            thread::sleep(Duration::from_millis(10));
        }
    }
}
impl Drop for ReadOnlyClient {
    fn drop(&mut self) {
        self.request_shutdown();
        // Detaching this handle keeps the guardian and its child/I/O ownership alive.
        // The GUI must await wait_closed before treating business shutdown as complete.
    }
}
// Match main's normal environment inheritance; only the captured SDK root is overridden.
// Read-only hosts retain their minimal isolated environment.
fn configure_environment(command:&mut Command,paths:&ReadOnlyPaths,mode:AgentMode,
    inherited:impl IntoIterator<Item=(std::ffi::OsString,std::ffi::OsString)>) {
    command.env_clear();
    if mode==AgentMode::Interactive {command.envs(inherited);}
    else {command.env("HOME",&paths.user_data);}
    command.env("PI_CODING_AGENT_DIR",&paths.sdk_agent_dir);
}
fn configure_command(command:&mut Command,paths:&ReadOnlyPaths,mode:AgentMode) {
    command.arg(&paths.entry).arg("--user-data").arg(&paths.user_data)
        .arg("--sdk-agent-dir").arg(&paths.sdk_agent_dir).arg("--node").arg(&paths.node)
        .arg("--runtime-entry").arg(&paths.runtime_entry);
    if let (Some(coding),Some(ai))=(&paths.catalog_coding_root,&paths.catalog_ai_root) {
        command.arg("--catalog-coding-root").arg(coding).arg("--catalog-ai-root").arg(ai);
    }
    if mode==AgentMode::ReadOnly {command.arg("--read-only");}
    else {
        if let Some(path)=&paths.preview_executable {command.arg("--preview-executable").arg(path);}
        if let Some(path)=&paths.external_opener {command.arg("--external-opener").arg(path);}
        if let Some(path)=&paths.node_pty_root {command.arg("--node-pty-root").arg(path);}
        if let Some(path)=&paths.notification_executable {
            command.arg("--notification-executable").arg(path);
        }
    }
}
// Only the guardian blocks here, never the UI. Keep the bounded queue and
// propagate pressure to the pipe reader instead of retiring on an ordinary burst.
fn publish(tx:&SyncSender<ClientEvent>,event:ClientEvent)->bool {tx.send(event).is_ok()}
fn publish_reply(tx:&SyncSender<ClientEvent>,method:AgentMethod,event:ClientEvent,
    history_wake:Option<&HistoryWakeSender>,closing:&AtomicBool)->bool {
    if !publish(tx,event) {return false;}
    // Hints never carry a receipt or affect backpressure, pending or close.
    if matches!(method,AgentMethod::HistoryPage | AgentMethod::ProjectCatalog) && !closing.load(Ordering::SeqCst)
        && let Some(wake)=history_wake {wake.signal();}
    true
}
fn failure(epoch:u64,pid:Option<u32>,code:&'static str)->CloseFailure {CloseFailure {epoch,pid,code,completed:false,_child:None}}
fn before_spawn_failure(epoch:u64,code:&'static str)->CloseFailure {
    CloseFailure {completed:true,..failure(epoch,None,code)}
}
#[allow(clippy::too_many_arguments)]
fn own(paths:ReadOnlyPaths,epoch:u64,commands:Receiver<CommandEntry>,events:SyncSender<ClientEvent>,closing:Arc<AtomicBool>,mode:AgentMode,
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
    let clipboard=if cfg!(target_os="linux") && mode==AgentMode::Interactive {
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
                    if staged.is_some() || sequence>=9_007_199_254_740_991 {return Err("clipboard transfer unavailable");}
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
            match text_transfers.start(&mut wire,command.method,&params,command.ticket) {
                Ok(Some(frame))=>{if !queue_write(&writer_tx,frame,false){bad=true;}continue;},
                Ok(None)=>{},
                Err(_)=>{if !reply(command.method,ClientEvent::Rejected {ticket:command.ticket}){bad=true;}continue;},
            }
            match wire.read(command.method,params,command.ticket) {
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

#[cfg(test)]
#[path = "agent_client_history_tests.rs"]
mod history_read_tests;

#[cfg(test)]
mod tests {
    #[cfg(unix)]
    #[test]
    fn ordinary_interactive_environment_is_inherited_without_an_opt_in_marker() {
        use std::{collections::BTreeMap,ffi::OsString};
        let paths=ReadOnlyPaths {node:"/fixture/node".into(),entry:"/fixture/entry".into(),user_data:"/fixture/profile".into(),
            sdk_agent_dir:"/fixture/sdk".into(),runtime_entry:"/fixture/runtime".into(),catalog_coding_root:None,catalog_ai_root:None,
            preview_executable:None,external_opener:None,node_pty_root:None,notification_executable:None};
        let environment=BTreeMap::from([("HOME","/fixture/home"),
            ("PATH",":relative:/bin"),("SHELL","relative"),("PI_CODING_AGENT_DIR","/fixture/wrong-root"),
            ("NODE_OPTIONS","--no-warnings"),("CUSTOM_PROVIDER_TOKEN","fixture-only"),
            ("HTTPS_PROXY","http://fixture.invalid"),("WAYLAND_DISPLAY","wayland-fixture"),
            ("DISPLAY",":42"),("DBUS_SESSION_BUS_ADDRESS","unix:path=/fixture/bus")]);
        for mode in [AgentMode::Interactive,AgentMode::ReadOnly] {
            let mut command=Command::new(&paths.node);
            configure_environment(&mut command,&paths,mode,environment.iter().map(|(key,value)|(OsString::from(*key),OsString::from(*value))));
            let actual=command.get_envs().map(|(key,value)|(key.to_str().unwrap(),value.unwrap().to_str().unwrap())).collect::<BTreeMap<_,_>>();
            let mut expected=if mode==AgentMode::Interactive {environment.clone()}
                else {BTreeMap::from([("HOME","/fixture/profile")])};
            expected.insert("PI_CODING_AGENT_DIR","/fixture/sdk");
            assert_eq!(actual,expected);
        }
    }
    use super::*;
    #[test]
    fn history_wake_coalesces_only_enqueued_receipts_without_affecting_delivery() {
        let (tx,events)=mpsc::sync_channel(8);
        let (wake,hints)=HistoryWakeSender::channel();
        let (_other_wake,other_hints)=HistoryWakeSender::channel();
        let closing=AtomicBool::new(false);
        let history=AgentMethod::HistoryPage;
        let page=Response {connection_epoch:3,ticket:2,id:11,method:history,result:Ok(Value::Null)};
        let send=|method,event|publish_reply(&tx,method,event,Some(&wake),&closing);
        assert!(send(AgentMethod::HistoryIndex,ClientEvent::Rejected {ticket:1}));
        assert!(!hints.try_recv());
        assert!(send(history,ClientEvent::Response(page.clone())));
        assert!(send(history,ClientEvent::Rejected {ticket:3}));
        assert!(hints.try_recv());
        assert!(!hints.try_recv());
        assert!(!other_hints.try_recv());
        assert!(matches!(events.try_recv(),Ok(ClientEvent::Rejected {ticket:1})));
        assert!(matches!(events.try_recv(),Ok(ClientEvent::Response(response)) if response==page));
        assert!(matches!(events.try_recv(),Ok(ClientEvent::Rejected {ticket:3})));
        assert!(events.try_recv().is_err());

        assert!(send(history,ClientEvent::Rejected {ticket:4}));
        assert!(hints.try_recv());
        assert!(matches!(events.try_recv(),Ok(ClientEvent::Rejected {ticket:4})));
        closing.store(true,Ordering::SeqCst);
        assert!(send(history,ClientEvent::Rejected {ticket:5}));
        assert!(!hints.try_recv());
        assert!(matches!(events.try_recv(),Ok(ClientEvent::Rejected {ticket:5})));
        closing.store(false,Ordering::SeqCst);
        drop(events);
        assert!(!send(history,ClientEvent::Rejected {ticket:6}));
        assert!(!hints.try_recv());

        drop(hints);
        let (tx,events)=mpsc::sync_channel(1);
        assert!(publish_reply(&tx,history,ClientEvent::Rejected {ticket:7},Some(&wake),&closing));
        assert!(matches!(events.try_recv(),Ok(ClientEvent::Rejected {ticket:7})));
        wake.notifier().notify();
        assert!(!wake.queued.load(Ordering::Acquire));
    }
    #[test]
    fn thousand_catalog_receipts_reuse_the_owner_wake_without_timer_ticks() {
        let (tx, events) = mpsc::sync_channel(1);
        let (wake, hints) = HistoryWakeSender::channel();
        let closing = AtomicBool::new(false);
        for ticket in 1..=1000 {
            let method = AgentMethod::ProjectCatalog;
            let reply = Response { connection_epoch: 3, ticket, id: ticket, method, result: Ok(Value::Null) };
            assert!(publish_reply(&tx, method, ClientEvent::Response(reply), Some(&wake), &closing));
            assert!(hints.try_recv(), "page {ticket} must wake the existing pump");
            assert!(matches!(events.try_recv(), Ok(ClientEvent::Response(r)) if r.ticket == ticket));
            assert!(!hints.try_recv());
        }
        assert!(publish_reply(&tx, AgentMethod::ProjectCatalog, ClientEvent::Rejected { ticket: 1001 }, Some(&wake), &closing));
        assert!(hints.try_recv());
        assert!(matches!(events.try_recv(), Ok(ClientEvent::Rejected { ticket: 1001 })));
        closing.store(true, Ordering::SeqCst);
        assert!(publish_reply(&tx, AgentMethod::ProjectCatalog, ClientEvent::Rejected { ticket: 1002 }, Some(&wake), &closing));
        assert!(!hints.try_recv());
    }
    #[test]
    fn history_wake_coalesces_concurrent_wire_and_workers() {
        let (wire,hints)=HistoryWakeSender::channel();
        let start=std::sync::Barrier::new(5);
        let worker=wire.notifier();
        thread::scope(|scope| {
            for _ in 0..4 {
                let (start,worker)=(&start,worker.clone());
                scope.spawn(move || {
                    start.wait();
                    for _ in 0..128 {worker.notify();}
                });
            }
            start.wait();
            for _ in 0..128 {wire.signal();}
        });
        assert!(hints.try_recv());
        assert!(!hints.try_recv());
        worker.notify();
        assert!(hints.try_recv());
        assert!(!hints.try_recv());
    }
    #[test]
    #[ignore = "requires explicit isolated PION_READONLY_TEST_NODE/ENTRY/ROOT; no GUI or SDK client"]
    fn real_read_only_child_closes_all_stdio_and_releases_its_profile() {
        let node=PathBuf::from(std::env::var_os("PION_READONLY_TEST_NODE").expect("explicit node"));
        let entry=PathBuf::from(std::env::var_os("PION_READONLY_TEST_ENTRY").expect("explicit sidecar bundle"));
        let root=PathBuf::from(std::env::var_os("PION_READONLY_TEST_ROOT").expect("fresh test root"));
        assert!(root.is_absolute()); fs::create_dir(&root).unwrap();
        let sdk=root.join("sdk");fs::create_dir(&sdk).unwrap();
        let sentinel="auth must remain unopened by an SDK client";
        fs::write(sdk.join("auth.json"),sentinel).unwrap();
        let paths=ReadOnlyPaths {node,entry:entry.clone(),runtime_entry:entry,user_data:root.join("profile"),sdk_agent_dir:sdk.clone(),catalog_coding_root:None,catalog_ai_root:None,preview_executable:None,external_opener:None,node_pty_root:None,notification_executable:None};
        let mut client=ReadOnlyClient::spawn(paths.clone(),19).unwrap();
        let result=(||->Result<(),&'static str>{
            loop {match client.next_timeout(Duration::from_secs(15))? {ClientEvent::Started {..}=>{},ClientEvent::Ready {epoch:19}=>break,_=>return Err("startup")}}
            client.read(ReadMethod::Status,Value::Null,31)?;
            loop {match client.next_timeout(Duration::from_secs(15))? {
                ClientEvent::Response(response) if response.ticket==31=>{
                    let value=response.result.map_err(|_|"status")?;
                    if value["agentEnabled"]!=false || value["readOnly"]!=true{return Err("mode");}break;
                },ClientEvent::Domain(_)=>{},_=>return Err("response"),
            }}
            Ok(())
        })();
        client.request_shutdown(); let closed=client.wait_closed();
        // Failed/unknown close deliberately retains the test root and marker for diagnosis.
        assert!(closed.is_ok(),"{closed:?}"); result.unwrap();
        assert_eq!(fs::read_to_string(sdk.join("auth.json")).unwrap(),sentinel);
        assert!(!paths.user_data.join(".pion-profile-writer.lock").exists());
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn bounded_publication_preserves_burst_order_without_retirement() {
        let (tx,rx)=mpsc::sync_channel(8);
        for ticket in 1..=8 {assert!(publish(&tx,ClientEvent::Rejected {ticket}));}
        let (entered_tx,entered_rx)=mpsc::sync_channel(1);
        let worker=thread::spawn(move || {
            entered_tx.send(()).unwrap();
            for ticket in 9..=256 {assert!(publish(&tx,ClientEvent::Rejected {ticket}));}
        });
        entered_rx.recv().unwrap();
        // Eight occupied slots keep the producer owned until a consumer drains.
        assert!(!worker.is_finished());
        for expected in 1..=256 {
            assert!(matches!(rx.recv().unwrap(),ClientEvent::Rejected {ticket} if ticket==expected));
        }
        worker.join().unwrap();
    }
    #[test]
    fn retired_blocking_close_drains_burst_and_waits_for_actual_guardian_end() {
        let (commands,_rx,_hints)=CommandLane::channel();
        let (tx,events)=mpsc::sync_channel(8);
        let (close_tx,closed)=mpsc::sync_channel(1);
        let stop=commands.closing.clone();
        let (drained_tx,drained_rx)=mpsc::sync_channel(1);
        let (release_tx,release_rx)=mpsc::sync_channel(1);
        let guardian=thread::spawn(move || {
            for ticket in 1..=256 {assert!(publish(&tx,ClientEvent::Rejected {ticket}));}
            assert!(stop.load(Ordering::SeqCst));
            drained_tx.send(()).unwrap();
            release_rx.recv().unwrap(); // represents the still-owned I/O joins
            close_tx.send(Ok(CloseReceipt {epoch:13,pid:29,pending_at_shutdown:0})).unwrap();
        });
        let mut client=ReadOnlyClient {commands,events,closed,guardian:Some(guardian),epoch:13,
            mode:AgentMode::Interactive,close_result:None,close_delivered:false};
        client.request_shutdown();
        let waiter=thread::spawn(move ||client.wait_closed());
        drained_rx.recv().unwrap();assert!(!waiter.is_finished());
        release_tx.send(()).unwrap();
        assert_eq!(waiter.join().unwrap().unwrap().epoch(),13);
    }
    #[test]
    fn close_receipt_waits_for_actual_guardian_join_and_is_delivered_once() {
        let (commands,_rx,_hints)=CommandLane::channel();
        let (_events_tx,events)=mpsc::sync_channel(1);
        let (_closed_tx,closed)=mpsc::sync_channel(1);
        let (release_tx,release_rx)=mpsc::sync_channel(1);
        let guardian=thread::spawn(move ||{release_rx.recv().unwrap();});
        let mut client=ReadOnlyClient {commands,events,closed,
            guardian:Some(guardian),epoch:11,mode:AgentMode::ReadOnly,close_result:Some(Ok(CloseReceipt {epoch:11,pid:23,pending_at_shutdown:0})),
            close_delivered:false};
        assert!(client.try_closed().is_none());
        release_tx.send(()).unwrap();
        while !client.guardian.as_ref().unwrap().is_finished(){thread::yield_now();}
        assert_eq!(client.try_closed().unwrap().unwrap().epoch(),11);
        assert!(client.guardian.is_none());assert!(client.try_closed().is_none());
    }
    #[test]
    fn missing_guardian_receipt_is_failure_after_join() {
        let (commands,_rx,_hints)=CommandLane::channel();
        let (_events_tx,events)=mpsc::sync_channel(1);
        let (closed_tx,closed)=mpsc::sync_channel(1);drop(closed_tx);
        let guardian=thread::spawn(||{});
        while !guardian.is_finished(){thread::yield_now();}
        let mut client=ReadOnlyClient {commands,events,closed,
            guardian:Some(guardian),epoch:12,mode:AgentMode::ReadOnly,close_result:None,close_delivered:false};
        assert_eq!(client.try_closed().unwrap().unwrap_err().epoch,12);
        assert!(client.guardian.is_none());assert!(client.try_closed().is_none());
    }
    #[test]
    fn queued_requests_and_pre_child_failures_have_no_artificial_pending_gate() {
        let (lane,commands,_)=CommandLane::channel();
        for ticket in 1..=100 {
            lane.enqueue(CommandEntry::Owner(ReadCommand {method:AgentMethod::Status,params:Value::Null,ticket,clipboard:None})).unwrap();
        }
        assert_eq!(commands.try_iter().count(),100);
        assert!(before_spawn_failure(7,"spawn failed").completion_observed());
        assert!(!failure(7,None,"guardian receipt unavailable").completion_observed());
        assert!(!failure(7,Some(100),"child wait unknown").completion_observed());
    }
    #[test]
    fn panic_recovery_joins_original_io_without_artificial_parking() {
        let source=include_str!("agent_client.rs");
        let panic_branch=source.split("match outcome {").nth(1).unwrap()
            .split("fn supervise(").next().unwrap();
        assert!(panic_branch.contains("child.wait()"));
        assert!(panic_branch.contains("workers.drain(..)"));
        assert!(panic_branch.contains("worker.join()"));
        assert!(panic_branch.contains("error._child = Some(Box::new(child))"));
        assert!(!panic_branch.contains("thread::park()"));
        assert!(!panic_branch.contains(".kill("));
    }
    #[test]
    fn default_client_rejects_mutation_before_enqueue_and_interactive_retirement_still_blocks() {
        let (commands,rx,_hints)=CommandLane::channel();
        let (_events_tx,events)=mpsc::sync_channel(1);
        let (_closed_tx,closed)=mpsc::sync_channel(1);
        let mut client=ReadOnlyClient {commands,events,closed,
            guardian:None,epoch:1,mode:AgentMode::ReadOnly,close_result:None,close_delivered:true};
        let params=serde_json::json!({"message":"hello"});
        assert!(client.request(AgentMethod::Send,params.clone(),1).is_err());
        assert!(rx.try_recv().is_err());
        client.mode=AgentMode::Interactive;
        client.request(AgentMethod::Send,params.clone(),2).unwrap();
        assert!(matches!(rx.try_recv(),Ok(CommandEntry::Owner(command)) if command.method==AgentMethod::Send));
        client.request_shutdown();
        assert!(client.request(AgentMethod::Send,params,3).is_err());
        assert!(rx.try_recv().is_err());
    }
    #[test]
    fn command_modes_are_explicit_and_share_the_same_path_arguments() {
        let mut paths=ReadOnlyPaths {node:"/fixture/node".into(),entry:"/fixture/entry".into(),user_data:"/fixture/profile".into(),
            sdk_agent_dir:"/fixture/sdk".into(),runtime_entry:"/fixture/runtime".into(),catalog_coding_root:None,catalog_ai_root:None,preview_executable:None,external_opener:None,node_pty_root:None,notification_executable:None};
        let mut readonly=Command::new(&paths.node);configure_command(&mut readonly,&paths,AgentMode::ReadOnly);
        let mut interactive=Command::new(&paths.node);configure_command(&mut interactive,&paths,AgentMode::Interactive);
        let mut args:Vec<_>=readonly.get_args().collect();
        assert_eq!(args.pop(),Some(std::ffi::OsStr::new("--read-only")));
        assert_eq!(args,interactive.get_args().collect::<Vec<_>>());
        assert_eq!(args.len(),9);
        paths.preview_executable=Some("/fixture/native".into());
        let mut explicit=Command::new(&paths.node);configure_command(&mut explicit,&paths,AgentMode::Interactive);
        let explicit:Vec<_>=explicit.get_args().collect();
        assert_eq!(&explicit[..9],args.as_slice());
        assert_eq!(&explicit[9..],[std::ffi::OsStr::new("--preview-executable"),std::ffi::OsStr::new("/fixture/native")]);
        paths.external_opener=Some("/usr/bin/xdg-open".into());
        let mut both=Command::new(&paths.node);configure_command(&mut both,&paths,AgentMode::Interactive);
        let both:Vec<_>=both.get_args().collect();
        assert_eq!(&both[11..],[std::ffi::OsStr::new("--external-opener"),std::ffi::OsStr::new("/usr/bin/xdg-open")]);
        assert!(ReadOnlyClient::spawn(paths,1).is_err());
    }
    #[test]
    fn catalog_paths_validate_without_io_and_reach_both_sidecar_modes() {
        let mut paths=ReadOnlyPaths {node:"/fixture/node".into(),entry:"/fixture/entry".into(),user_data:"/fixture/profile".into(),
            sdk_agent_dir:"/fixture/auth".into(),runtime_entry:"/fixture/runtime".into(),catalog_coding_root:None,catalog_ai_root:None,
            preview_executable:None,external_opener:None,node_pty_root:None,notification_executable:None};
        paths.validate().unwrap();
        paths.catalog_coding_root=Some("/missing coding/./root".into());assert!(paths.validate().is_err());
        paths.catalog_ai_root=Some("relative".into());assert!(paths.validate().is_err());
        paths.catalog_ai_root=Some("/missing/../ai".into());paths.validate().unwrap();
        for mode in [AgentMode::ReadOnly,AgentMode::Interactive] {
            let mut command=Command::new(&paths.node);configure_command(&mut command,&paths,mode);
            let args:Vec<_>=command.get_args().collect();
            assert_eq!(&args[9..13],[std::ffi::OsStr::new("--catalog-coding-root"),std::ffi::OsStr::new("/missing coding/./root"),
                std::ffi::OsStr::new("--catalog-ai-root"),std::ffi::OsStr::new("/missing/../ai")]);
            assert_eq!(args.last()==Some(&std::ffi::OsStr::new("--read-only")),mode==AgentMode::ReadOnly);
        }
    }
    #[test]
    fn retirement_preserves_control_writes_and_skips_ordinary_requests() {
        let control=WriteFrame {bytes:Vec::new(),kind:WriteKind::Control};
        let request=WriteFrame {bytes:Vec::new(),kind:WriteKind::Ordinary};
        let history=WriteFrame {bytes:Vec::new(),kind:WriteKind::DrainHistory};
        assert!(control.allowed(false,false));assert!(control.allowed(true,true));
        assert!(request.allowed(false,false));assert!(!request.allowed(true,false));
        assert!(history.allowed(true,false));assert!(!history.allowed(true,true));
    }
    #[test]
    fn p6_helpers_are_explicit_interactive_arguments_and_rejected_by_readonly_spawn() {
        let mut paths=ReadOnlyPaths {node:"/fixture/node".into(),entry:"/fixture/entry".into(),user_data:"/fixture/profile".into(),
            sdk_agent_dir:"/fixture/sdk".into(),runtime_entry:"/fixture/runtime".into(),catalog_coding_root:None,catalog_ai_root:None,
            preview_executable:None,external_opener:None,node_pty_root:Some("/private pty/./root".into()),
            notification_executable:Some("/private helper/notify-send".into())};
        paths.validate().unwrap();
        let mut command=Command::new(&paths.node);configure_command(&mut command,&paths,AgentMode::Interactive);
        let args:Vec<_>=command.get_args().collect();
        assert_eq!(&args[9..],[std::ffi::OsStr::new("--node-pty-root"),std::ffi::OsStr::new("/private pty/./root"),
            std::ffi::OsStr::new("--notification-executable"),std::ffi::OsStr::new("/private helper/notify-send")]);
        assert!(ReadOnlyClient::spawn(paths.clone(),21).is_err());
        paths.node_pty_root=None;assert!(ReadOnlyClient::spawn(paths.clone(),21).is_err());
        paths.notification_executable=Some("relative".into());assert!(paths.validate().is_err());
        paths.notification_executable=None;paths.node_pty_root=Some("relative".into());assert!(paths.validate().is_err());
    }
    #[test]
    fn path_validation_is_pure_and_requires_every_explicit_root() {
        let mut paths=ReadOnlyPaths {node:"/fixture/node".into(),entry:"/fixture/entry".into(),user_data:"/fixture/profile".into(),
            sdk_agent_dir:"/fixture/sdk".into(),runtime_entry:"/fixture/runtime".into(),catalog_coding_root:None,catalog_ai_root:None,preview_executable:None,external_opener:None,node_pty_root:None,notification_executable:None};
        paths.validate().unwrap();
        paths.preview_executable=Some("relative".into()); assert!(paths.validate().is_err());
        paths.preview_executable=None;
        paths.external_opener=Some("relative".into()); assert!(paths.validate().is_err());
        paths.external_opener=None;
        paths.sdk_agent_dir="relative".into();assert!(paths.validate().is_err());
    }
}
