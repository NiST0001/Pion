//! Explicit inherited-pipe owner; default spawn remains strictly read-only.
mod guardian;
#[path = "text_transport.rs"]
pub(crate) mod text_transport;

use crate::agent_wire::{AgentMethod, AgentMode, Incoming, ReadMethod, Response, Session, validate_request};
use crate::clipboard_transfer;
use gpui_base::async_util::{self, Sender};
use serde_json::Value;
use std::{
    path::PathBuf,
    process::{Child, Command},
    sync::{
        Arc, Weak,
        atomic::{AtomicBool, AtomicUsize, Ordering},
        mpsc::{self, Receiver, SyncSender, TryRecvError},
    },
    thread::{self, JoinHandle},
    time::Duration,
};

#[cfg(test)]
use {serde_json::json, std::fs};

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

// Payloads stay in their original bounded FIFO lanes. A single coalesced
// notification lets either producer wake the guardian without posting a frame.
#[derive(Clone)]
struct GuardianWake(SyncSender<()>);
impl GuardianWake {
    fn signal(&self) {let _=self.0.try_send(());}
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
        let guardian=thread::Builder::new().name("oneiron-readonly-owner".into()).spawn(move || {
            let result=guardian::own(paths,epoch,rx,tx,stop,mode,history_wake,wake,hints);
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
        if self.mode!=AgentMode::Interactive || self.is_retiring() || ticket==0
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
    else {
        command.env("HOME",&paths.user_data);
        #[cfg(windows)]
        command.env("USERPROFILE",&paths.user_data);
    }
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

fn failure(epoch:u64,pid:Option<u32>,code:&'static str)->CloseFailure {CloseFailure {epoch,pid,code,completed:false,_child:None}}

#[cfg(test)]
#[path = "agent_client_history_tests.rs"]
mod history_read_tests;

#[cfg(test)]
mod tests;
