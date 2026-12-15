//! Explicit isolated G1 interactive-owner probe. No GUI or remote provider.
//! Runtime must be a separately assembled, local no-auth faux SDK entry.
//! Never deletes a root, kills a child, retries a dispatch, or treats a wait as close.
use std::{collections::{BTreeMap, BTreeSet}, fs::{self, OpenOptions}, io::Write,
    os::unix::fs::{DirBuilderExt, MetadataExt}, path::{Component, Path, PathBuf},
    thread, time::{Duration, Instant}};
use pion_native_dev::{agent_client::ReadOnlyPaths, agent_wire::{AgentMethod as M, Incoming, Response},
    chat_state::{ChatScope, ChatState, EntryId, Role}, history_browser::{HistoryAction, HistoryBrowser, HistoryTarget},
    live_projection::{LiveError, LiveProjection}, read_only_owner::{OwnerEvent, OwnerState, ReadOnlyOwner}};
use serde_json::{json, Value};
type Result<T> = std::result::Result<T, &'static str>;
const EPOCH: u64 = 71;
// Valid empty auth store. The no-auth runtime must leave its exact bytes intact.
const AUTH: &[u8] = b"{}\n";
const MESSAGE: &str = "P3 isolated read write question";
const ABORT_MESSAGE: &str = "P3 isolated abort stream";
const SETTINGS: &[u8] = br#"{"defaultProvider":"pion-p1-fixture","defaultModel":"pion-p1-fixture","defaultTools":["read","write","oneiron_ask_user"],"enabledModels":["pion-p1-fixture/pion-p1-fixture"],"cacheWarming":"off"}"#;
fn require(ok: bool, error: &'static str) -> Result<()> { if ok { Ok(()) } else { Err(error) } }
#[derive(Debug)]
struct Args { node: PathBuf, entry: PathBuf, runtime: PathBuf, root: PathBuf,
    profile: PathBuf, sdk: PathBuf, cwd: PathBuf, message: String, abort_message: String }
fn absolute(path: &Path) -> bool {
    path.is_absolute() && path.to_str().is_some() && !path.as_os_str().as_encoded_bytes().contains(&0)
        && path.components().all(|c| matches!(c, Component::RootDir | Component::Normal(_)))
}
fn parse(args: Vec<String>) -> Result<Args> {
    let mut values = BTreeMap::new();
    require(args.len() == 18, "require --node --entry --runtime --root --profile --sdk --cwd --message --abort-message pairs")?;
    for pair in args.chunks_exact(2) {
        require(matches!(pair[0].as_str(), "--node"|"--entry"|"--runtime"|"--root"|"--profile"|"--sdk"|"--cwd"|"--message"|"--abort-message"), "unknown argument")?;
        require(values.insert(pair[0].clone(), pair[1].clone()).is_none(), "duplicate argument")?;
    }
    let get = |key: &str| values.get(key).cloned().ok_or("missing argument");
    let a = Args { node:get("--node")?.into(), entry:get("--entry")?.into(), runtime:get("--runtime")?.into(),
        root:get("--root")?.into(), profile:get("--profile")?.into(), sdk:get("--sdk")?.into(), cwd:get("--cwd")?.into(),
        message:get("--message")?, abort_message:get("--abort-message")? };
    for p in [&a.node,&a.entry,&a.runtime,&a.root,&a.profile,&a.sdk,&a.cwd] { require(absolute(p), "normalized absolute UTF-8 paths required")?; }
    require(a.profile == a.root.join("profile") && a.sdk == a.root.join("sdk") && a.cwd == a.root.join("project"),
        "profile/sdk/cwd must be explicit root/profile root/sdk root/project")?;
    require(a.root.starts_with("/work/tmp") && a.root != Path::new("/work/tmp"), "fixture root must be below /work/tmp")?;
    require(a.message == MESSAGE && a.abort_message == ABORT_MESSAGE, "exact synthetic P3 scenario messages required")?;
    Ok(a)
}
fn new_file(path: &Path, bytes: &[u8]) -> Result<()> {
    let mut file=OpenOptions::new().write(true).create_new(true).open(path).map_err(|_|"exclusive fixture create failed")?;
    file.write_all(bytes).and_then(|_|file.sync_all()).map_err(|_|"fixture write failed")
}
fn prepare(a: &Args) -> Result<(u64,u64)> {
    for path in [&a.node,&a.entry,&a.runtime] {
        require(fs::canonicalize(path).is_ok_and(|p|p==*path)
            && fs::symlink_metadata(path).is_ok_and(|m|m.is_file()), "canonical regular executable/bundle required")?;
    }
    require(a.root.parent().is_some_and(|p|fs::canonicalize(p).is_ok_and(|v|v==p)), "canonical existing root parent required")?;
    match fs::symlink_metadata(&a.root) {
        Err(e) if e.kind()==std::io::ErrorKind::NotFound=>{}, _=>return Err("fresh root required; existing roots/markers preserved"),
    }
    fs::DirBuilder::new().mode(0o700).create(&a.root).map_err(|_|"exclusive root create failed")?;
    // From here onward every failure preserves the entire root.
    for p in [&a.profile,&a.sdk,&a.cwd] { fs::DirBuilder::new().mode(0o700).create(p).map_err(|_|"exclusive fixture directory create failed")?; }
    new_file(&a.sdk.join("auth.json"), AUTH)?;
    new_file(&a.sdk.join("settings.json"), SETTINGS)?;
    new_file(&a.cwd.join("fixture.txt"), b"P3 isolated faux fixture\n")?;
    let m=fs::symlink_metadata(&a.root).map_err(|_|"root stamp failed")?;
    Ok((m.dev(),m.ino()))
}
struct Probe {
    owner: ReadOnlyOwner, serial:u64, replies:BTreeMap<u64,Response>, events:Vec<Value>,
    evidence_root:Option<PathBuf>, state_observations:usize,
    permissions:Vec<Value>, questions:Vec<Value>, answered:BTreeSet<(bool,String)>,
    permission_count:usize, question_count:usize, resolution_tickets:BTreeSet<u64>,
    target:Option<Value>, live:Option<(ChatScope,ChatState,LiveProjection)>,
    stream_events:usize, settled:usize, abort_after_start:Option<Value>, abort_ticket:Option<u64>,
    completed_tools:BTreeSet<String>, permission_tools:BTreeSet<String>, final_seen:bool, aborted_seen:bool,
}
impl Probe {
    fn new()->Self {Self {owner:ReadOnlyOwner::new_interactive(EPOCH),serial:0,replies:BTreeMap::new(),events:Vec::new(),
        evidence_root:None,state_observations:0,
        permissions:Vec::new(),questions:Vec::new(),answered:BTreeSet::new(),permission_count:0,question_count:0,
        resolution_tickets:BTreeSet::new(),target:None,live:None,stream_events:0,settled:0,abort_after_start:None,abort_ticket:None,
        completed_tools:BTreeSet::new(),permission_tools:BTreeSet::new(),final_seen:false,aborted_seen:false}}
    fn send(&mut self, method:M, params:Value)->Result<u64> {
        self.serial+=1; self.owner.request(method,params,self.serial)?; Ok(self.serial)
    }
    fn tick(&mut self)->Result<()> {
        for event in self.owner.poll() {
            match event {
                OwnerEvent::Fault{code,..}=>return Err(code),
                OwnerEvent::Rejected{..}=>return Err("owner rejected admitted request"),
                OwnerEvent::Closed{..}=>return Err("unexpected owner close"),
                OwnerEvent::Response(r)=> {
                    if self.resolution_tickets.remove(&r.ticket) { require(r.result.is_ok(),"interaction response rejected")?; }
                    else { require(self.replies.insert(r.ticket,r).is_none(),"duplicate response ticket")?; }
                },
                OwnerEvent::Domain(Incoming::Event{connection_epoch:EPOCH,channel,value,..})=>match channel.as_str() {
                    "pion:agent-event"=> {
                        self.stream_events+=1;
                        if value["type"]=="agent_settled" { self.settled+=1; }
                        if value["type"]=="tool_execution_end" {
                            require(value["isError"]==false,"fixture tool execution failed")?;
                            self.completed_tools.insert(value["toolName"].as_str().ok_or("tool name missing")?.to_owned());
                        }
                        if value["type"]=="message_end" && value["message"]["role"]=="assistant" {
                            self.final_seen |= value["message"]["content"].as_array().is_some_and(|blocks|
                                blocks.iter().any(|b|b["type"]=="text" && b["text"]=="P3 fixture complete"));
                            self.aborted_seen |= value["message"]["stopReason"]=="aborted";
                        }
                        if value["type"]=="message_start" && value["message"]["role"]=="assistant" {
                            if let Some(target)=self.abort_after_start.take() {
                                self.abort_ticket=Some(self.send(M::ConversationAbort,json!({"target":target}))?);
                            }
                        }
                        require(self.events.len()<8192,"probe event observation budget")?;
                        self.events.push(value);
                    },
                    "pion:tool-permission-requests"=>self.permissions=value.as_array().ok_or("permission array missing")?.clone(),
                    "pion:extension-ui-requests"=>self.questions=value.as_array().ok_or("question array missing")?.clone(),
                    _=>{},
                },
                OwnerEvent::Domain(_)=>return Err("unexpected domain epoch"), _=>{},
            }
        }
        self.resolve()?;
        thread::sleep(Duration::from_millis(10)); Ok(())
    }
    fn resolve(&mut self)->Result<()> {
        let Some(target)=self.target.clone() else { return Ok(()); };
        for (question,values) in [(false,self.permissions.clone()),(true,self.questions.clone())] {
            for v in values {
                if v["cwd"]!=target["cwd"] || v["sessionPath"]!=target["sessionPath"] {continue;}
                let id=v["id"].as_str().ok_or("request id missing")?.to_owned();
                if self.answered.contains(&(question,id.clone())) {continue;}
                let (method,params)=if question {
                    require(v["source"]!="provider-auth" && v["secret"]!=true && v["scope"]!="global", "unexpected auth/secret/global question")?;
                    let response=match v["method"].as_str() {
                        Some("select")=>json!({"value":v["options"].as_array().and_then(|a|a.first()).and_then(Value::as_str).ok_or("question options missing")?}),
                        Some("confirm")=>json!({"confirmed":true}),
                        Some("input"|"editor")=>json!({"value":"P3 isolated faux answer"}),
                        _=>return Err("unsupported fixture question"),
                    };
                    (M::QuestionResolve,json!({"requestId":id,"response":response}))
                } else {
                    let tool=v["toolName"].as_str().ok_or("permission tool name missing")?;
                    require(matches!(tool,"read"|"write"),"unexpected fixture permission tool")?;
                    self.permission_tools.insert(tool.to_owned());
                    (M::PermissionResolve,json!({"requestId":id,"resolution":"allow-once"}))
                };
                let ticket=self.send(method,params)?; self.resolution_tickets.insert(ticket);
                self.answered.insert((question,id));
                if question {self.question_count+=1;} else {self.permission_count+=1;}
            }
        }
        Ok(())
    }
    fn wait_response(&mut self,ticket:u64,method:M)->Result<Response> {
        let deadline=Instant::now()+Duration::from_secs(45);
        loop {
            if let Some(r)=self.replies.remove(&ticket) {
                require(r.method==method && r.connection_epoch==EPOCH,"response owner mismatch")?;
                return Ok(r);
            }
            if Instant::now()>=deadline {eprintln!("[p3-conversation] observation deadline ticket={ticket} state={:?} pending={}",self.owner.state(),self.owner.is_pending());return Err("logical response wait ended; close barrier still required");}
            self.tick()?;
        }
    }
    fn wait(&mut self,ticket:u64,method:M)->Result<Value> {
        self.wait_response(ticket,method)?.result.map_err(|_|"G1 response failed")
    }
    fn rpc(&mut self,method:M,params:Value)->Result<Value> {let t=self.send(method,params)?;self.wait(t,method)}
    fn bind(&mut self,info:&Value,allow_older:bool)->Result<()> {
        // Synthetic isolated fixture evidence only; never logs message bodies.
        self.state_observations+=1;
        require(self.state_observations<=16,"STATE observation budget")?;
        let bytes=serde_json::to_vec(info).map_err(|_|"STATE evidence encoding failed")?;
        require(bytes.len()<=1024*1024,"STATE evidence byte budget")?;
        if let Some(root)=&self.evidence_root {
            new_file(&root.join(format!("state-{}.json",self.state_observations)),&bytes)?;
        }
        let target=self.target.as_ref().ok_or("bound target missing")?;
        require(info["sessionFile"]==target["sessionPath"] && info["sessionId"]==target["sessionId"],"STATE target mismatch")?;
        let scope=ChatScope {connection:EPOCH,selection:1,backend:1,branch:1,
            cwd:target["cwd"].as_str().ok_or("cwd missing")?.into(),session_path:target["sessionPath"].as_str().ok_or("path missing")?.into()};
        if self.live.is_none() {
            let backend=info["liveState"]["backendId"].as_str().ok_or("real backend receipt missing")?.to_owned();
            self.live=Some((scope.clone(),ChatState::new(scope.clone())?,LiveProjection::new(scope,backend).map_err(|_|"live construction failed")?));
        }
        let (scope,chat,live)=self.live.as_mut().ok_or("live missing")?;
        // Deliver buffered real G1 events first, then hydrate the actual STATE.
        for event in &self.events {
            // Startup/session replacement can legitimately publish another scope.
            // Admit only the exact backend UUID pinned by verified actual STATE.
            let source=&event["_pionLive"];
            if source["backendId"].as_str()!=Some(live.backend_id())
                || source["cwd"].as_str()!=Some(scope.cwd.as_str())
                || source["sessionPath"].as_str()!=Some(scope.session_path.as_str()) {continue;}
            match live.accept_event(scope,chat,event) {
                Ok(_)|Err(LiveError::Stale)=>{},
                Err(code)=>{eprintln!("[p3-conversation] event projection code={code:?} sourceRevision={} liveRevision={}",source["revision"],live.revision());return Err("live G1 event projection failed");}
            }
        }
        self.events.clear();
        let result=live.accept_session_state(scope,chat,info);
        eprintln!("[p3-conversation] STATE observation={} code={:?} sourceRevision={} liveRevision={} allowOlder={allow_older}",
            self.state_observations,result.as_ref().err(),info["liveState"]["revision"],live.revision());
        verify_state_result(result.map(|_|()),info["liveState"]["revision"].as_u64(),live.revision(),allow_older)

    }
    fn settled_state(&mut self,before:usize)->Result<Value> {
        let deadline=Instant::now()+Duration::from_secs(45);
        loop {
            self.tick()?;
            if self.settled>before && self.resolution_tickets.is_empty() {
                let info=self.rpc(M::State,Value::Null)?;
                if info["isStreaming"]==false {self.bind(&info,false)?;return Ok(info);}
            }
            if Instant::now()>=deadline {return Err("logical settled observation ended; real close still required");}
        }
    }
    fn exercise(&mut self,a:&Args)->Result<()> {
        let deadline=Instant::now()+Duration::from_secs(15);
        while self.owner.state()!=OwnerState::Ready {
            require(Instant::now()<deadline,"logical ready observation ended")?; self.tick()?;
        }
        let status=self.rpc(M::Status,Value::Null)?;
        require(status["readOnly"]!=true && status["agentEnabled"]==true,"interactive ready mismatch")?;
        self.rpc(M::Sessions,json!({"cwd":a.cwd}))?;
        let intent=json!({"cwd":a.cwd,"sessionPath":null,"sessionId":null,"selectionRevision":1});
        require(self.rpc(M::ConversationSelect,json!({"target":intent}))?["phase"]=="accepted","selection failed")?;
        let metadata_status=self.rpc(M::Status,Value::Null)?;
        require(metadata_status["status"]["phase"]=="stopped" && self.stream_events==0,
            "metadata/select unexpectedly started a backend")?;
        let sdk_files=fs::read_dir(&a.sdk).map_err(|_|"SDK root inspection failed")?
            .map(|e|e.map(|e|e.file_name())).collect::<std::io::Result<BTreeSet<_>>>().map_err(|_|"SDK root inspection failed")?;
        require(sdk_files==["auth.json".into(),"settings.json".into()].into_iter().collect()
            && fs::read(a.sdk.join("auth.json")).is_ok_and(|b|b==AUTH)
            && fs::read(a.sdk.join("settings.json")).is_ok_and(|b|b==SETTINGS),"metadata created or changed SDK/auth state")?;
        eprintln!("[p3-conversation] metadata/select backend stopped; no SDK sessions/events; auth unchanged");
        self.rpc(M::TrustSet,json!({"cwd":a.cwd,"trusted":true}))?;
        require(self.rpc(M::TrustGet,json!({"cwd":a.cwd}))?["decision"]=="trusted","explicit trust receipt missing")?;
        self.rpc(M::PolicySet,json!({"cwd":a.cwd,"updates":{"read":"ask","write":"ask","shell":"deny","network":"deny","external":"deny"}}))?;
        // During preparation, first state push establishes no authority: only the
        // send response's verified info/target may bind interactions and display.
        let before=self.settled;
        let sent=self.rpc(M::ConversationSend,json!({"target":intent,"message":a.message,"kind":"send","mode":"build"}))?;
        require(sent["phase"]=="accepted","send not accepted")?;
        self.target=Some(sent["target"].clone()); self.bind(&sent["info"],true)?;
        self.settled_state(before)?;
        require(self.permission_count==2 && self.question_count==1
            && self.permission_tools==["read".to_owned(),"write".to_owned()].into_iter().collect()
            && self.completed_tools==["read".to_owned(),"write".to_owned(),"oneiron_ask_user".to_owned()].into_iter().collect()
            && self.final_seen,"fixture must complete read/write permissions, real question tool and final reply")?;
        require(fs::read(a.cwd.join("result.txt")).is_ok_and(|b|b==b"P3 isolated faux result\n"),"actual fixture write missing")?;
        let target=self.target.clone().ok_or("target missing")?;
        let history_target=HistoryTarget {cwd:target["cwd"].as_str().ok_or("cwd missing")?.into(),
            session_path:target["sessionPath"].as_str().ok_or("path missing")?.into(),session_id:target["sessionId"].as_str().ok_or("id missing")?.into()};
        let mut browser=HistoryBrowser::new(history_target,EPOCH,1)?;
        self.serial+=1;let request=browser.begin(HistoryAction::Latest,self.serial)?;
        self.owner.request(request.method,request.params,request.ticket)?;
        let response=self.wait_response(request.ticket,request.method)?;
        if let (Some(root),Ok(value))=(&self.evidence_root,&response.result) {
            let bytes=serde_json::to_vec(value).map_err(|_|"history evidence encoding failed")?;
            require(bytes.len()<=1024*1024,"history evidence byte budget")?;
            new_file(&root.join("history-latest.json"),&bytes)?;
        }
        require(browser.receive(response) && browser.error().is_none(),"history browser rejected actual response")?;
        let (_,chat,live)=self.live.as_ref().ok_or("live missing")?;
        let mut shared=0;
        for row in browser.entries().iter().filter(|e|matches!(e.role,Role::User|Role::Assistant)) {
            if let EntryId::Sdk(id)=&row.id {
                if live.identities().any(|i|i.sdk_entry_id.as_ref()==Some(id)) {
                    let projected=chat.entries().iter().find(|e|e.id==row.id).ok_or("live SDK row missing")?;
                    require(projected.text==row.text && projected.final_body==row.final_body,"history/live SDK body mismatch")?;shared+=1;
                }
            }
        }
        // Retain the SDK receipt gate while gathering the independent abort
        // evidence on this same root before reporting any missing-source gate.
        let shared_receipts=shared>=2 && self.stream_events>0;
        eprintln!("[p3-conversation] history/live shared SDK rows={shared}; permissions={} questions={} events={}",self.permission_count,self.question_count,self.stream_events);
        // Second scenario must stream slowly enough for an explicit real abort.
        self.abort_after_start=Some(target.clone());
        let before=self.settled;
        let ticket=self.send(M::ConversationSend,json!({"target":target,"message":a.abort_message,"kind":"send","mode":"build"}))?;
        let result=self.wait(ticket,M::ConversationSend)?;
        require(matches!(result["phase"].as_str(),Some("accepted"|"unknown")),"abort scenario send not invoked")?;
        let deadline=Instant::now()+Duration::from_secs(45);
        while self.abort_ticket.is_none() {require(Instant::now()<deadline,"logical assistant-start observation ended")?;self.tick()?;}
        let abort=self.wait(self.abort_ticket.ok_or("abort ticket missing")?,M::ConversationAbort)?;
        require(abort["phase"]=="accepted","abort receipt unverified")?;
        self.settled_state(before)?;
        require(self.aborted_seen,"actual aborted assistant receipt missing")?;
        eprintln!("[p3-conversation] explicit abort accepted; actual aborted assistant and settled STATE observed");
        require(shared_receipts,"shared actual SDK receipts missing")?; Ok(())
    }
}
fn verify_state_result(result:std::result::Result<(),LiveError>,source:Option<u64>,current:u64,allow_older:bool)->Result<()> {
    match result {
        Ok(())=>Ok(()),
        Err(LiveError::Stale) if allow_older && source.is_some_and(|v|v<current)=>Ok(()),
        Err(_)=>Err("actual STATE projection failed"),
    }
}
fn run()->Result<()> {
    let a=parse(std::env::args().skip(1).collect())?;
    let stamp=prepare(&a)?;
    let mut probe=Probe::new();
    probe.evidence_root=Some(a.root.clone());
    let result=(|| {probe.owner.connect(ReadOnlyPaths {node:a.node.clone(),entry:a.entry.clone(),runtime_entry:a.runtime.clone(),
        user_data:a.profile.clone(),sdk_agent_dir:a.sdk.clone(),catalog_coding_root:None,catalog_ai_root:None,preview_executable:None,external_opener: None, node_pty_root: None, notification_executable: None})?;probe.exercise(&a)})();
    eprintln!("[p3-conversation] exercise={result:?}; entering unlimited owner finish barrier; root retained");
    // Always execute the actual close barrier, including connect/exercise errors.
    let close=probe.owner.finish_blocking();
    eprintln!("[p3-conversation] finish={close:?} state={:?} actualPending={}; successful finish requires CloseReceipt + child/stdio joins",probe.owner.state(),probe.owner.is_pending());
    close?;
    require(probe.owner.state()==OwnerState::Closed && !probe.owner.is_pending(),"clean owner close missing")?;
    require(fs::read(a.sdk.join("auth.json")).is_ok_and(|b|b==AUTH),"auth sentinel changed")?;
    match fs::symlink_metadata(a.profile.join(".pion-profile-writer.lock")) {Err(e) if e.kind()==std::io::ErrorKind::NotFound=>{},_=>return Err("profile marker release missing")}
    let m=fs::symlink_metadata(&a.root).map_err(|_|"root missing")?;
    require(m.is_dir() && (m.dev(),m.ino())==stamp,"root identity changed")?;
    result
}
fn main() {if let Err(code)=run() {eprintln!("[p3-conversation] failed: {code}; isolated root preserved");std::process::exit(1);}}
#[cfg(test)]
mod tests {
    use super::*;
    fn args()->Vec<String> { ["--node","/cache/node","--entry","/cache/sidecar.mjs","--runtime","/cache/faux.mjs",
        "--root","/work/tmp/fresh-p3","--profile","/work/tmp/fresh-p3/profile","--sdk","/work/tmp/fresh-p3/sdk","--cwd","/work/tmp/fresh-p3/project",
        "--message",MESSAGE,"--abort-message",ABORT_MESSAGE].iter().map(|v|v.to_string()).collect() }
    #[test] fn cli_requires_explicit_isolated_paths_and_unique_keys() {
        assert!(parse(args()).is_ok());
        let mut v=args();v[13]="/tmp/other-project".into();assert!(parse(v).is_err());
        let mut v=args();v[0]="--entry".into();assert!(parse(v).is_err());
        let mut v=args();v[5]="relative.mjs".into();assert!(parse(v).is_err());
        let mut v=args();v[15]="arbitrary prompt".into();assert!(parse(v).is_err());
        let v=args().iter().map(|s|s.replace("/work/tmp/fresh-p3","/tmp/fresh-p3")).collect();assert!(parse(v).is_err());
        assert!(parse(Vec::new()).is_err());assert!(!absolute(Path::new("/tmp/../auth")));
    }
    #[test] fn only_verified_older_initial_state_may_be_rejected_safely() {
        assert!(verify_state_result(Err(LiveError::Stale),Some(2),3,true).is_ok());
        for (source,current,allow) in [(Some(3),3,true),(Some(4),3,true),(None,3,true),(Some(2),3,false)] {
            assert!(verify_state_result(Err(LiveError::Stale),source,current,allow).is_err());
        }
        for error in [LiveError::IdentityConflict,LiveError::InvalidSource,LiveError::InvalidEvent] {
            assert!(verify_state_result(Err(error),Some(2),3,true).is_err());
        }
        assert!(verify_state_result(Ok(()),Some(3),3,false).is_ok());
    }
    #[test] fn interactive_owner_metadata_and_close_are_pure() {
        let mut p=Probe::new();assert_eq!(p.owner.state(),OwnerState::Dormant);
        assert!(!p.owner.is_pending());assert!(p.owner.poll().is_empty());
        assert!(p.owner.finish_blocking().is_ok());assert!(!p.owner.is_pending());
    }
}
