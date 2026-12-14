//! UI-independent connection owner. Default constructors remain strictly read-only.
use std::{collections::BTreeMap,sync::Arc,thread,time::Duration};
use serde_json::Value;
use crate::{agent_client::{ClientEvent,HistoryWakeNotifier,HistoryWakeReceiver,HistoryWakeSender,ReadOnlyClient,ReadOnlyPaths},agent_wire::{AgentMethod,AgentMode,Incoming,ReadMethod,Response,validate_request}};
pub use crate::agent_client::HistoryReadPort;

#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub enum OwnerState {Dormant,Connecting,Ready,Closing,Closed,Failed}
#[derive(Debug)]
pub enum OwnerEvent {
    Started {epoch:u64,pid:u32},Ready {epoch:u64},Response(Response),Domain(Incoming),
    Rejected {ticket:u64},Fault {epoch:u64,code:&'static str},Closed {epoch:u64},
}

enum HistoryWake {
    Prepared(Arc<HistoryWakeSender>),
    Guardian(HistoryWakeNotifier),
}

pub struct ReadOnlyOwner {
    epoch:u64,state:OwnerState,client:Option<ReadOnlyClient>,retired:bool,mode:AgentMode,
    pending:BTreeMap<u64,ReadMethod>,queued:Vec<OwnerEvent>,failure:Option<&'static str>,
    history_wake:Option<HistoryWake>,
    // Actual unverified close retains pending; completed failure keeps only its error.
    close_observed:bool,clean_close:bool,close_failure:Option<crate::agent_client::CloseFailure>,
}
impl ReadOnlyOwner {
    /// Pure metadata: no filesystem, environment, threads, defaults or child process.
    pub fn new(epoch:u64)->Self {Self::with_mode(epoch,AgentMode::ReadOnly)}
    pub fn new_interactive(epoch:u64)->Self {Self::with_mode(epoch,AgentMode::Interactive)}
    fn with_mode(epoch:u64,mode:AgentMode)->Self {
        Self {epoch,state:OwnerState::Dormant,client:None,retired:false,mode,pending:BTreeMap::new(),
            queued:Vec::new(),failure:None,history_wake:None,close_observed:false,clean_close:false,close_failure:None}
    }
    /// Attach the ordinary GPUI pump before connect. This port only carries hints.
    pub fn attach_history_wake(&mut self)->Option<HistoryWakeReceiver> {
        if self.mode!=AgentMode::Interactive || self.retired || self.state!=OwnerState::Dormant
            || self.history_wake.is_some() {return None;}
        let (tx,rx)=HistoryWakeSender::channel();
        self.history_wake=Some(HistoryWake::Prepared(tx));
        Some(rx)
    }
    /// Capture on the UI thread at dispatch; notify after the worker publishes its result.
    pub fn history_wake_notifier(&self)->Option<HistoryWakeNotifier> {
        match self.history_wake.as_ref()? {
            HistoryWake::Prepared(tx)=>Some(tx.notifier()),
            HistoryWake::Guardian(notifier)=>Some(notifier.clone()),
        }
    }
    /// The ordinary root page still uses `request`. Capture this capability
    /// on the owner thread for sequential continuation reads on the executor.
    pub fn history_read_port(&self)->Option<HistoryReadPort> {
        if self.retired || self.state!=OwnerState::Ready {return None;}
        self.client.as_ref()?.history_read_port()
    }
    pub fn state(&self)->OwnerState {self.state}
    pub fn connection_epoch(&self)->u64 {self.epoch}
    pub fn mode(&self)->AgentMode {self.mode}
    /// `poll` consumed the final outcome after joining the guardian and draining
    /// its event tail. A failed outcome ends reply delivery but leaves close
    /// unverified; only `OwnerEvent::Closed` reports a clean receipt.
    pub fn close_observed(&self)->bool {self.close_observed}
    /// Includes connecting, idle live transport, closing and unverified close ownership.
    pub fn is_pending(&self)->bool {self.client.is_some() && !self.clean_close}
    pub fn connect(&mut self,paths:ReadOnlyPaths)->Result<(),&'static str> {
        if self.retired || self.state!=OwnerState::Dormant {return Err("owner already used or retired");}
        let history_wake=match self.history_wake.take() {
            Some(HistoryWake::Prepared(tx))=>{
                self.history_wake=Some(HistoryWake::Guardian(tx.notifier()));
                Some(tx)
            },
            _=>None,
        };
        let result=if self.epoch==0 {Err("missing connection epoch")} else {match self.mode {
            AgentMode::ReadOnly=>ReadOnlyClient::spawn(paths,self.epoch),
            AgentMode::Interactive=>ReadOnlyClient::spawn_interactive_with_history_wake(paths,self.epoch,history_wake),
        }};
        match result {
            Ok(client)=>{self.client=Some(client);self.state=OwnerState::Connecting;Ok(())},
            Err(code)=>{self.fault(code);Err(code)},
        }
    }
    /// Admission retains the exact owner epoch, method and unique live ticket until completion.
    pub fn read(&mut self,method:ReadMethod,params:Value,ticket:u64)->Result<(),&'static str> {
        self.request(method,params,ticket)
    }
    pub fn request(&mut self,method:AgentMethod,params:Value,ticket:u64)->Result<(),&'static str> {
        let ack = method==AgentMethod::ClipboardAck && self.mode==AgentMode::Interactive
            && !self.close_observed && matches!(self.state,OwnerState::Ready|OwnerState::Closing);
        if !ack && (self.retired || self.state!=OwnerState::Ready) {return Err("owner not ready");}
        if ticket==0 || self.pending.contains_key(&ticket) {return Err("owner request admission");}
        validate_request(self.mode,method,&params)?;
        crate::agent_client::text_transport::original_admission(method,&params)?;
        let client=self.client.as_ref().ok_or("owner client unavailable")?;
        client.admit_owner_request(method,||client.request(method,params,ticket))?;
        self.pending.insert(ticket,method);
        Ok(())
    }
    /// Move one original PNG/JPEG from the captured window/selection to the guardian.
    /// The response has the same value schema as AttachmentsPrepare; the distinct
    /// method and ticket identify the import. Callers still gate draft adoption.
    pub fn import_clipboard_image(&mut self,target:Value,mime_type:&str,bytes:Vec<u8>,ticket:u64)->Result<(),&'static str> {
        let method=AgentMethod::AttachmentsImportClipboard;
        if self.retired || self.state!=OwnerState::Ready || self.mode!=AgentMode::Interactive || ticket==0
            || self.pending.contains_key(&ticket) || self.pending.values().any(|m| *m==method) {
            return Err("owner clipboard admission rejected");
        }
        let client=self.client.as_ref().ok_or("owner client unavailable")?;
        client.admit_owner_request(method,||client.import_clipboard_image(target,mime_type,bytes,ticket))?;
        self.pending.insert(ticket,method);
        Ok(())
    }
    pub fn request_shutdown(&mut self) {
        self.retired=true;
        self.history_wake=None;
        self.queued.retain(|event|match event {
            OwnerEvent::Response(r)=>r.method==AgentMethod::ClipboardAck,
            OwnerEvent::Domain(Incoming::Event {channel,..})=>channel=="pion:native-clipboard",
            OwnerEvent::Domain(_)=>false, _=>true,
        });
        if let Some(client)=&self.client {
            client.request_shutdown();
            if !matches!(self.state,OwnerState::Closed|OwnerState::Failed) {self.state=OwnerState::Closing;}
        }
    }
    fn fault(&mut self,code:&'static str) {
        if self.failure.is_none() {
            self.failure=Some(code);
            self.queued.push(OwnerEvent::Fault {epoch:self.epoch,code});
        }
        // Only actual connection/start/close failures reach this path.
        // Ordinary response and display failures settle through their own tickets.
        self.state=OwnerState::Failed;
    }
    fn receive(&mut self,event:ClientEvent) {
        match event {
            ClientEvent::Started {epoch,pid} if epoch==self.epoch=>{
                if !self.retired {self.queued.push(OwnerEvent::Started {epoch,pid});}
            },
            ClientEvent::Ready {epoch} if epoch==self.epoch=>{
                if !self.retired && self.state==OwnerState::Connecting {
                    self.state=OwnerState::Ready;self.queued.push(OwnerEvent::Ready {epoch});
                }
            },
            ClientEvent::Response(response)=>{
                if response.connection_epoch!=self.epoch || self.pending.get(&response.ticket)!=Some(&response.method) {
                    eprintln!("[oneiron-native] ignored response outside its owner ticket");return;
                }
                self.pending.remove(&response.ticket);
                if let Some(client)=&self.client {client.settle_owner_requests(1);}
                if !self.retired || response.method==AgentMethod::ClipboardAck {self.queued.push(OwnerEvent::Response(response));}
            },
            ClientEvent::Rejected {ticket}=>{
                if self.pending.remove(&ticket).is_none() {return;}
                if let Some(client)=&self.client {client.settle_owner_requests(1);}
                if !self.retired {self.queued.push(OwnerEvent::Rejected {ticket});}
            },
            ClientEvent::Domain(event@Incoming::Event {connection_epoch,..}) if connection_epoch==self.epoch=>{
                let clipboard=matches!(&event,Incoming::Event {channel,..} if channel=="pion:native-clipboard" && self.mode==AgentMode::Interactive);
                if !self.retired || clipboard {self.queued.push(OwnerEvent::Domain(event));}
            },
            ClientEvent::Fault {epoch,code} if epoch==self.epoch=>self.fault(code),
            _=>{},
        }
    }
    /// Nonblocking and bounded per turn; drain remains available after retirement/hiding.
    pub fn poll(&mut self)->Vec<OwnerEvent> {
        if !self.close_observed {
            if self.client.as_ref().is_some_and(|client|client.is_retiring()) {self.request_shutdown();}
            for _ in 0..64 {
                let event=self.client.as_ref().map(|client|client.try_event());
                match event {
                    Some(Ok(Some(event)))=>self.receive(event),
                    // EOF is deliberately not a clean-close or fault receipt; the joined
                    // guardian supplies the authoritative final outcome below.
                    Some(Ok(None))|Some(Err(_))|None=>break,
                }
            }
            if let Some(result)=self.client.as_mut().and_then(|client|client.try_closed()) {
                // The joined guardian has dropped its sender. Consume the final
                // bounded tail before publishing close; responses still retire
                // their exact tickets even when the UI owner is already retired.
                for _ in 0..8 {
                    match self.client.as_ref().map(|client|client.try_event()) {
                        Some(Ok(Some(event)))=>self.receive(event),
                        _=>break,
                    }
                }
                self.close_observed=true;self.retired=true;
                match result {
                    Ok(receipt) if receipt.epoch()==self.epoch=>{
                        self.clean_close=true;
                        if let Some(client)=&self.client {client.settle_owner_requests(self.pending.len());}
                        self.pending.clear();
                        if self.failure.is_none() {self.state=OwnerState::Closed;}
                        self.queued.push(OwnerEvent::Closed {epoch:self.epoch});
                    },
                    Ok(_)=>self.fault("owner close identity mismatch"),
                    Err(error)=>{
                        self.clean_close=error.completion_observed();
                        if self.clean_close {
                            if let Some(client)=&self.client {client.settle_owner_requests(self.pending.len());}
                            self.pending.clear();
                        }
                        self.fault(error.code);self.close_failure=Some(error);
                    },
                }
            }
        }
        std::mem::take(&mut self.queued)
    }
    /// Final post-App.run barrier. No deadline, kill, restart or marker manipulation.
    /// Failed/unverified receipts return an explicit error and keep pending conservative.
    pub fn finish_blocking(&mut self)->Result<(),&'static str> {
        self.request_shutdown();
        loop {
            drop(self.poll());
            if self.close_observed || self.client.is_none() {return self.failure.map_or(Ok(()),Err);}
            thread::sleep(Duration::from_millis(10));
        }
    }
}
impl Drop for ReadOnlyOwner {
    fn drop(&mut self) {
        // Only requests retirement. Actual child/I/O ownership remains with the guardian.
        self.request_shutdown();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn shutdown_retires_immediately_with_draft_work_still_owned() {
        let mut owner=ReadOnlyOwner::new_interactive(7);
        owner.state=OwnerState::Ready;
        let methods=[AgentMethod::DraftsLoad,AgentMethod::DraftsSave,AgentMethod::DraftsClear];
        for (index,method) in methods.iter().enumerate() {owner.pending.insert(index as u64+1,*method);}
        owner.request_shutdown();
        assert!(owner.retired);
        assert_eq!(owner.pending.len(),3);
        assert!(!owner.close_observed());
        // Late receipts drain the original work without reopening UI admission
        // or asking the user to close again. No new save is started by shutdown.
        for (index,method) in methods.iter().enumerate() {
            let ticket=index as u64+1;
            owner.receive(ClientEvent::Response(Response {connection_epoch:7,ticket,id:ticket,
                method:*method,result:Ok(Value::Null)}));
        }
        assert!(owner.pending.is_empty());
        assert!(owner.queued.is_empty());
        assert!(owner.retired);
        assert!(!owner.close_observed());
    }
    #[test]
    fn retired_owner_keeps_only_original_clipboard_event_and_ack_receipt() {
        let mut owner=ReadOnlyOwner::new_interactive(7); owner.state=OwnerState::Ready;
        owner.pending.insert(20,AgentMethod::ConversationSend); owner.pending.insert(21,AgentMethod::ClipboardAck);
        owner.request_shutdown();
        owner.receive(ClientEvent::Domain(Incoming::Event {connection_epoch:7,sequence:1,
            channel:"pion:native-clipboard".into(),value:Value::Null}));
        owner.receive(ClientEvent::Domain(Incoming::Event {connection_epoch:7,sequence:2,
            channel:"pion:agent-state".into(),value:Value::Null}));
        owner.receive(ClientEvent::Response(Response {connection_epoch:7,ticket:21,id:2,method:AgentMethod::ClipboardAck,
            result:Ok(serde_json::json!({"acknowledged":true}))}));
        owner.request_shutdown();
        assert!(owner.pending.contains_key(&20)); assert!(!owner.pending.contains_key(&21));
        assert_eq!(owner.queued.len(),2);
        assert!(matches!(&owner.queued[0],OwnerEvent::Domain(Incoming::Event {channel,..}) if channel=="pion:native-clipboard"));
        assert!(matches!(&owner.queued[1],OwnerEvent::Response(r) if r.ticket==21));
    }
    /// Explicit real owner exercise: synthetic disk history, 25ms GUI cadence, no GUI/SDK client.
    /// Preserve every root (including failures); finish_blocking always owns actual shutdown.
    #[test]
    #[ignore = "requires explicit isolated PION_READONLY_TEST_NODE/ENTRY/ROOT; no GUI or SDK client"]
    fn real_owner_gui_cadence_history_and_pending_shutdown() {
        use std::{fs,path::PathBuf,time::Instant};
        use serde_json::json;
        fn tick(owner:&mut ReadOnlyOwner)->Vec<OwnerEvent> {
            thread::sleep(Duration::from_millis(25));
            let events=owner.poll();
            for event in &events {
                match event {
                    OwnerEvent::Fault {code,..}=>eprintln!("[p3-owner-repro] fault code={code}"),
                    OwnerEvent::Closed {..}=>eprintln!("[p3-owner-repro] joined close observed"),
                    _=>{},
                }
            }
            events
        }
        fn wait_ready(owner:&mut ReadOnlyOwner)->Result<(),&'static str> {
            let deadline=Instant::now()+Duration::from_secs(15);
            while Instant::now()<deadline {
                drop(tick(owner));
                match owner.state() {OwnerState::Ready=>return Ok(()),OwnerState::Failed=>return Err("startup fault"),_=>{}}
            }
            Err("logical startup wait ended")
        }
        fn reply(owner:&mut ReadOnlyOwner,method:ReadMethod,params:Value,ticket:u64)->Result<Value,&'static str> {
            owner.read(method,params,ticket)?;
            let deadline=Instant::now()+Duration::from_secs(15);
            while Instant::now()<deadline {
                for event in tick(owner) {
                    match event {
                        OwnerEvent::Response(response) if response.ticket==ticket=>return response.result.map_err(|_|"RPC rejected"),
                        OwnerEvent::Fault {code,..}=>return Err(code),
                        OwnerEvent::Rejected {..}=>return Err("command rejected"),
                        _=>{},
                    }
                }
            }
            Err("logical response wait ended")
        }
        let node=PathBuf::from(std::env::var_os("PION_READONLY_TEST_NODE").expect("explicit node"));
        let entry=PathBuf::from(std::env::var_os("PION_READONLY_TEST_ENTRY").expect("explicit sidecar bundle"));
        let root=PathBuf::from(std::env::var_os("PION_READONLY_TEST_ROOT").expect("fresh root"));
        assert!(root.is_absolute());fs::create_dir(&root).expect("exclusive fresh root required");
        // Separate fresh profiles isolate sequential/hide and outstanding-request close.
        for scenario in 0..2u64 {
            let case=root.join(format!("case-{scenario}"));fs::create_dir(&case).unwrap();
            let sdk=case.join("sdk");let project=case.join("project");
            fs::create_dir(&sdk).unwrap();fs::create_dir(&project).unwrap();
            let sentinel=b"SYNTHETIC unopened SDK auth sentinel\n";
            fs::write(sdk.join("auth.json"),sentinel).unwrap();
            let cwd=project.to_str().unwrap();
            let encoded:String=cwd.trim_start_matches('/').chars().map(|c|if matches!(c,'/'|'\\'|':') {'-'} else {c}).collect();
            let bucket=sdk.join("sessions").join(format!("--{encoded}--"));fs::create_dir_all(&bucket).unwrap();
            let session=bucket.join("synthetic-owner.jsonl");
            let mut lines=vec![json!({"type":"session","version":3,"id":"synthetic-owner-v3",
                "timestamp":"2026-01-01T00:00:00.000Z","cwd":cwd,"name":"SYNTHETIC owner fixture"}).to_string()];
            let markdown="## SYNTHETIC heading\n\n| a | b |\n| - | - |\n| 1 | 2 |\n\n```rust\nlet x = 1;\n```\n".repeat(50);
            for n in 0..120u64 {
                lines.push(json!({"type":"message","id":format!("synthetic-{n}"),
                    "parentId":if n==0 {Value::Null} else {json!(format!("synthetic-{}",n-1))},
                    "timestamp":"2026-01-01T00:00:01.000Z","message":{"role":if n%2==0 {"user"} else {"assistant"},
                    "content":[{"type":"text","text":markdown}],"timestamp":1767225600000u64+n*1000,"stopReason":"stop"}}).to_string());
            }
            let bytes=lines.join("\n");fs::write(&session,&bytes).unwrap();
            let target=json!({"cwd":cwd,"sessionPath":session,"sessionId":"synthetic-owner-v3","selectionRevision":1});
            let page=json!({"target":target,"before":null,"limit":80,"sourceRevision":null});
            let mut owner=ReadOnlyOwner::new(70+scenario);
            owner.connect(ReadOnlyPaths {node:node.clone(),entry:entry.clone(),runtime_entry:entry.clone(),
                user_data:case.join("profile"),sdk_agent_dir:sdk.clone(),catalog_coding_root:None,catalog_ai_root:None,preview_executable:None,external_opener:None,node_pty_root:None,notification_executable:None}).unwrap();
            let result=(||->Result<(),&'static str>{
                wait_ready(&mut owner)?;
                let status=reply(&mut owner,ReadMethod::Status,Value::Null,1)?;
                if status["readOnly"]!=true || status["agentEnabled"]!=false {return Err("read-only mode mismatch");}
                let _=reply(&mut owner,ReadMethod::Sessions,json!({"cwd":cwd}),2)?;
                let _=reply(&mut owner,ReadMethod::HistoryPage,page.clone(),3)?;
                let _=reply(&mut owner,ReadMethod::HistoryIndex,json!({"target":target,"sourceRevision":null}),4)?;
                eprintln!("[p3-owner-repro] case={scenario} status/list/large-page/index accepted");
                // Hidden UI continues owner draining with no display consumer.
                for ticket in 5..15 {
                    let _=reply(&mut owner,ReadMethod::HistoryPage,page.clone(),ticket)?;
                }
                if scenario==0 {
                    // Stress the six allowed metadata methods together (GUI refresh uses two).
                    for (offset,method) in [ReadMethod::Status,ReadMethod::Sessions,ReadMethod::State,
                        ReadMethod::Entries,ReadMethod::Permissions,ReadMethod::Questions].into_iter().enumerate() {
                        owner.read(method,Value::Null,20+offset as u64)?;
                    }
                    let deadline=Instant::now()+Duration::from_secs(15);
                    while !owner.pending.is_empty() && Instant::now()<deadline {drop(tick(&mut owner));}
                    if owner.failure.is_some() {return Err("metadata burst fault");}
                    if !owner.pending.is_empty() {return Err("logical metadata wait ended");}
                } else {
                    owner.read(ReadMethod::HistoryPage,page,30)?;
                    // Retire while the request is genuinely outstanding; suppress late display.
                    owner.request_shutdown();
                    if owner.poll().iter().any(|event|matches!(event,OwnerEvent::Response(_)|OwnerEvent::Domain(_))) {
                        return Err("retired display publication");
                    }
                }
                Ok(())
            })();
            eprintln!("[p3-owner-repro] case={scenario} exercise={result:?}");
            let closed=owner.finish_blocking();
            eprintln!("[p3-owner-repro] case={scenario} finish={closed:?} state={:?} pending={} failure={:?}",
                owner.state(),owner.is_pending(),owner.failure);
            assert_eq!(fs::read(sdk.join("auth.json")).unwrap(),sentinel);
            assert_eq!(fs::read_to_string(session).unwrap(),bytes);
            assert!(closed.is_ok(),"actual close failed: {closed:?}; root retained");
            assert!(!case.join("profile/.pion-profile-writer.lock").exists());
            assert!(!owner.is_pending());result.unwrap();
        }
    }
    #[test]
    fn explicit_interactive_metadata_does_not_change_the_default_owner() {
        let mut readonly=ReadOnlyOwner::new(31);
        let mut interactive=ReadOnlyOwner::new_interactive(32);
        assert_eq!(readonly.mode(),AgentMode::ReadOnly);
        assert_eq!(interactive.mode(),AgentMode::Interactive);
        for owner in [&mut readonly,&mut interactive] {
            assert_eq!(owner.state(),OwnerState::Dormant);assert!(!owner.is_pending());
            assert!(owner.poll().is_empty());assert!(owner.client.is_none());
        }
        readonly.state=OwnerState::Ready;
        assert_eq!(readonly.request(AgentMethod::Send,serde_json::json!({"message":"hello"}),1),Err("read-only method rejected"));
        assert!(readonly.pending.is_empty());
        interactive.request_shutdown();
        assert!(interactive.request(AgentMethod::Send,serde_json::json!({"message":"hello"}),1).is_err());
        assert!(interactive.finish_blocking().is_ok());
    }
    #[test]
    fn metadata_and_failed_admission_never_allow_reconnect() {
        let mut owner=ReadOnlyOwner::new(7);
        assert_eq!(owner.state(),OwnerState::Dormant);assert!(!owner.is_pending());assert!(owner.poll().is_empty());
        let paths=ReadOnlyPaths {node:"relative".into(),entry:"relative".into(),user_data:"relative".into(),
            sdk_agent_dir:"relative".into(),runtime_entry:"relative".into(),catalog_coding_root:None,catalog_ai_root:None,preview_executable:None,external_opener:None,node_pty_root:None,notification_executable:None};
        assert!(owner.connect(paths.clone()).is_err());assert_eq!(owner.state(),OwnerState::Failed);
        assert!(owner.connect(paths).is_err());assert!(!owner.is_pending());assert!(owner.finish_blocking().is_err());
    }
    #[test]
    fn old_responses_leave_current_tickets_and_owner_usable() {
        let mut owner=ReadOnlyOwner::new(8);owner.state=OwnerState::Ready;
        owner.pending.insert(21,ReadMethod::Status);
        owner.receive(ClientEvent::Response(Response {connection_epoch:7,ticket:21,id:1,
            method:ReadMethod::Status,result:Ok(Value::Null)}));
        owner.receive(ClientEvent::Rejected {ticket:20});
        assert_eq!(owner.pending.get(&21),Some(&ReadMethod::Status));
        assert_eq!(owner.state(),OwnerState::Ready);
        assert!(owner.poll().is_empty());
    }
    #[test]
    fn retirement_drains_matching_response_without_publishing_body() {
        let mut owner=ReadOnlyOwner::new(8);owner.state=OwnerState::Ready;
        owner.pending.insert(21,ReadMethod::Status);owner.request_shutdown();
        owner.receive(ClientEvent::Response(Response {connection_epoch:8,ticket:21,id:1,
            method:ReadMethod::Status,result:Ok(Value::String("late private body".into()))}));
        assert!(owner.pending.is_empty());assert!(owner.poll().is_empty());
        owner.receive(ClientEvent::Response(Response {connection_epoch:9,ticket:21,id:1,
            method:ReadMethod::Status,result:Ok(Value::Null)}));
        assert_eq!(owner.state(),OwnerState::Ready);
        assert!(owner.poll().is_empty());
    }
}
