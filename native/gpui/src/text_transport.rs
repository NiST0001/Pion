//! Transparent text adaptation inside the existing guardian/session lane.
use std::collections::BTreeMap;
use serde_json::{Value,json};
use crate::agent_wire::{AgentMethod,Response,Session};
pub const CHUNK:usize=crate::agent_wire::FRAME_BYTES;
fn exact(v:&Value,keys:&[&str])->bool {v.as_object().is_some_and(|m|keys.iter().all(|k|m.contains_key(*k)))}
pub fn receipt(v:&Value)->bool {exact(v,&["textReceipt"])&&v["textReceipt"].as_str().is_some_and(valid_id)}
fn valid_id(s:&str)->bool {s.strip_prefix("text-").is_some_and(|s|crate::agent_wire::generated_image_id(s))}
fn field(method:AgentMethod)->Option<&'static str> {match method {AgentMethod::ConversationSend=>Some("message"),AgentMethod::DraftsSave=>Some("text"),_=>None}}
pub fn valid_params(method:AgentMethod,p:&Value)->bool {
    if method==AgentMethod::TextBegin {
        if !exact(p,&["operation","params"]) {return false;}
        let original=match p["operation"].as_str(){Some("conversation.send")=>AgentMethod::ConversationSend,Some("drafts.save")=>AgentMethod::DraftsSave,_=>return false};
        return p["params"][field(original).unwrap()]=="" && p["params"].get("clipboard").is_none()
            && crate::agent_wire::validate_request(crate::agent_wire::AgentMode::Interactive,original,&p["params"]).is_ok();
    }
    let keys:&[&str]=match method {AgentMethod::TextAppend=>&["target","id","sequence","text"],AgentMethod::TextRead|AgentMethod::TextFinish=>&["target","id","sequence"],AgentMethod::TextRelease=>&["target","id"],_=>return false};
    exact(p,keys)&&crate::agent_wire::conversation_target(&p["target"],true)&&p["id"].as_str().is_some_and(valid_id)
        && (method==AgentMethod::TextRelease||p["sequence"].as_u64().is_some_and(|v|v<=crate::agent_wire::SAFE_INTEGER))
        && (method!=AgentMethod::TextAppend||p["text"].as_str().is_some_and(|s|!s.is_empty()))
}
pub fn original_admission(method:AgentMethod,p:&Value)->Result<(),&'static str> {
    if matches!(method,AgentMethod::TextBegin|AgentMethod::TextAppend|AgentMethod::TextFinish|AgentMethod::TextRead|AgentMethod::TextRelease) {
        return Err("text transport is guardian-private");
    }
    if field(method).is_some_and(|field| !p[field].is_string()) {return Err("original text payload required");}
    Ok(())
}
pub fn receipt_request(method:AgentMethod,p:&Value)->Option<Value> {
    let field=field(method)?;
    if !receipt(&p[field]) {return None;}
    let mut original=p.clone(); original[field]=json!(""); Some(original)
}
fn download_field(response:&Response)->Option<(&'static str,Value)> {
    let value=response.result.as_ref().ok()?;
    let (path,target)=match response.method {
        AgentMethod::DraftsLoad=>("/text",&value["target"]),
        AgentMethod::QueueEdit=>("/payload/text",&value["target"]),
        AgentMethod::BusinessRequest if value["domain"]=="sessions" && value["operation"]=="effect.take" =>("/payload/text",&value["payload"]["target"]),
        _=>return None,
    };
    receipt(value.pointer(path)?).then(|| (path,target.clone()))
}
struct Transfer {download_path:&'static str,method:AgentMethod,params:Value,ticket:u64,id:String,text:String,offset:usize,sequence:u64,phase:Phase,download:Option<Response>,failure:Option<Response>}
#[derive(Clone,Copy)] enum Phase {Begin,Append,Finish,Operation,Read,Release}
#[derive(Default)] pub struct Transport {pending:BTreeMap<u64,Transfer>}
pub enum Action {Frame(Vec<u8>),Response(Response)}
impl Transport {
    pub fn retire_response(&mut self,response:Response)->Response {
        if let Some(transfer)=self.pending.remove(&response.id) {
            if let Some(mut original)=transfer.download {original.result=Err("operation-stopping".into());return original;}
            return Response {method:transfer.method,ticket:transfer.ticket,result:Err("operation-stopping".into()),..response};
        }
        response
    }
    pub fn request(&mut self, wire: &mut Session, method: AgentMethod, mut params: Value, ticket: u64)
        -> Result<(u64, Vec<u8>), &'static str> {
        let Some(field) = field(method) else { return wire.read(method, params, ticket); };
        let text = params[field].as_str().ok_or("original text payload required")?;
        // A fitting request is already encoded and registered. A frame budget error
        // leaves the ID unused, so only oversized text needs a private upload.
        if text.len() <= CHUNK {
            match wire.request_ref(method, &params, ticket) {
                Err("frame budget") => {}
                result => return result,
            }
        }
        let Value::String(text) = std::mem::replace(&mut params[field], Value::String(String::new())) else { unreachable!() };
        let (request, frame) = wire.read(AgentMethod::TextBegin, json!({"operation":method.name(),"params":params}), ticket)?;
        self.pending.insert(request, Transfer {download_path:"/text",method,params,ticket,id:String::new(),
            text,offset:0,sequence:0,phase:Phase::Begin,download:None,failure:None});
        Ok((request,frame))
    }
    pub fn receive(&mut self,wire:&mut Session,response:Response)->Action {
        let (transfer,response)=if let Some(transfer)=self.pending.remove(&response.id) {(transfer,Some(response))}
        else if let Some((path,target))=download_field(&response) {
            let id=response.result.as_ref().unwrap().pointer(path).unwrap()["textReceipt"].as_str().unwrap().into();
            (Transfer {download_path:path,method:response.method,params:json!({"target":target}),ticket:response.ticket,
                id,text:String::new(),offset:0,sequence:0,phase:Phase::Read,download:Some(response),failure:None},None)
        } else {return Action::Response(response);};
        // Only scalar identity is needed if a transfer step fails. Keep payloads owned
        // by the transfer/response instead of cloning a successful Value as backup.
        let original=transfer.download.as_ref().or(response.as_ref()).unwrap();
        let (connection_epoch,id)=(original.connection_epoch,original.id);
        let (method,ticket)=(transfer.method,transfer.ticket);
        match self.receive_inner(wire,response,transfer) {
            Ok(action)=>action,
            Err(code)=>Action::Response(Response {connection_epoch,id,method,ticket,result:Err(code.into())}),
        }
    }
    fn receive_inner(&mut self,wire:&mut Session,response:Option<Response>,mut transfer:Transfer)->Result<Action,&'static str> {
        if let Some(original)=transfer.failure.take() {return Ok(Action::Response(original));}
        if let Some(response)=response {
        if transfer.download.is_none() {
            let value=match response.result {Ok(v)=>v,Err(code)=>{
                let original=Response {method:transfer.method,ticket:transfer.ticket,result:Err(code),..response};
                if transfer.id.is_empty() {return Ok(Action::Response(original));}
                let (id,frame)=wire.read(AgentMethod::TextRelease,json!({"target":transfer.params["target"],"id":transfer.id}),transfer.ticket)?;
                transfer.failure=Some(original);transfer.phase=Phase::Release;self.pending.insert(id,transfer);return Ok(Action::Frame(frame));
            }};
            match transfer.phase {
                Phase::Begin=>{transfer.id=value["id"].as_str().filter(|s|valid_id(s)).ok_or("text begin receipt")?.into();transfer.phase=Phase::Append;},
                Phase::Append=>{transfer.sequence+=1;if value["sequence"].as_u64()!=Some(transfer.sequence){return Err("text append receipt");}},
                Phase::Finish=>{if value["id"]!=transfer.id{return Err("text finish receipt");}transfer.phase=Phase::Operation;},
                _=>return Err("text upload order"),
            }
        } else if response.method==AgentMethod::TextRead {
            let value=match response.result {Ok(v)=>v,Err(code)=>{
                let mut original=transfer.download.take().unwrap();original.result=Err(code);
                let (id,frame)=wire.read(AgentMethod::TextRelease,json!({"target":transfer.params["target"],"id":transfer.id}),transfer.ticket)?;
                transfer.failure=Some(original);transfer.phase=Phase::Release;self.pending.insert(id,transfer);return Ok(Action::Frame(frame));
            }};
            if value["id"]!=transfer.id || value["sequence"].as_u64()!=Some(transfer.sequence+1){return Err("text read receipt");}
            let text=value["text"].as_str().ok_or("text read chunk")?;
            let done=value["done"].as_bool().ok_or("text read completion")?;
            if !done&&text.is_empty(){return Err("text read progress");}
            transfer.text.push_str(text);transfer.sequence+=1;
            if done {transfer.phase=Phase::Release;}
        } else if response.method==AgentMethod::TextRelease {
            if !response.result.as_ref().is_ok_and(|v|v["released"]==true){return Err("text release receipt");}
            let mut original=transfer.download.take().unwrap();if let Ok(value)=&mut original.result {*value.pointer_mut(transfer.download_path).ok_or("text download field")?=Value::String(transfer.text);}
            return Ok(Action::Response(original));
        }
        }
        let (method,params)=match transfer.phase {
            Phase::Append if transfer.offset<transfer.text.len()=>{
                let mut params=json!({"target":transfer.params["target"],"id":transfer.id,"sequence":transfer.sequence,"text":""});
                let available = wire.next_request_headroom(AgentMethod::TextAppend, &params);
                let rest = &transfer.text[transfer.offset..];
                let size = crate::agent_wire::json_string_prefix(rest, available);
                if size == 0 { return Err("text frame budget"); }
                params["text"] = Value::String(rest[..size].to_owned());
                transfer.offset += size;
                (AgentMethod::TextAppend,params)
            },
            Phase::Append=>{transfer.phase=Phase::Finish;(AgentMethod::TextFinish,json!({"target":transfer.params["target"],"id":transfer.id,"sequence":transfer.sequence}))},
            Phase::Operation=>{
                // The receipt now owns the upload. The operation reply carries
                // the original method and ticket, so it needs no transfer entry.
                transfer.params[field(transfer.method).unwrap()]=json!({"textReceipt":transfer.id});
                let (_,frame)=wire.read(transfer.method,transfer.params,transfer.ticket)?;
                return Ok(Action::Frame(frame));
            },
            Phase::Read=>(AgentMethod::TextRead,json!({"target":transfer.params["target"],"id":transfer.id,"sequence":transfer.sequence})),
            Phase::Release=>(AgentMethod::TextRelease,json!({"target":transfer.params["target"],"id":transfer.id})),
            _=>return Err("text transfer order"),
        };
        let (id,frame)=wire.read(method,params,transfer.ticket)?;self.pending.insert(id,transfer);Ok(Action::Frame(frame))
    }
}
#[cfg(test)] mod tests {
    use super::*;
    use crate::agent_wire::{AgentMode,validate_request};
    use std::{alloc::{GlobalAlloc,Layout,System},cell::Cell};
    thread_local! {static ALLOCATIONS:Cell<Option<usize>>=const {Cell::new(None)};}
    struct CountingAllocator;
    fn count_allocation() {ALLOCATIONS.with(|count| {if let Some(n)=count.get() {count.set(Some(n+1));}});}
    unsafe impl GlobalAlloc for CountingAllocator {
        unsafe fn alloc(&self,layout:Layout)->*mut u8 {count_allocation();unsafe {System.alloc(layout)}}
        unsafe fn alloc_zeroed(&self,layout:Layout)->*mut u8 {count_allocation();unsafe {System.alloc_zeroed(layout)}}
        unsafe fn realloc(&self,ptr:*mut u8,layout:Layout,size:usize)->*mut u8 {count_allocation();unsafe {System.realloc(ptr,layout,size)}}
        unsafe fn dealloc(&self,ptr:*mut u8,layout:Layout) {unsafe {System.dealloc(ptr,layout)}}
    }
    #[global_allocator] static ALLOCATOR:CountingAllocator=CountingAllocator;
    fn without_allocations<T>(f:impl FnOnce()->T)->T {
        ALLOCATIONS.with(|count|count.set(Some(0)));
        let value=f();
        let allocations=ALLOCATIONS.with(|count|count.replace(None).unwrap());
        assert_eq!(allocations,0,"ordinary response adaptation allocated");value
    }
    fn target()->Value {json!({"cwd":"/project","sessionPath":null,"sessionId":null,"selectionRevision":1})}
    fn ready()->Session {
        let mut wire=Session::new(7).unwrap();
        let hello=wire.hello().unwrap();wire.receive(&hello[4..]).unwrap();
        wire.receive(br#"{"kind":"desktop-selected","major":1,"minor":0,"families":["agent","control"]}"#).unwrap();
        wire.accept().unwrap();wire.receive(br#"{"kind":"ready","agentEnabled":true}"#).unwrap();wire
    }
    const TEXT_ID:&str="text-11111111-1111-4111-8111-111111111111";
    fn frame_value(frame:&[u8])->Value {crate::agent_wire::parse_json(&frame[4..]).unwrap()}
    fn respond(wire:&mut Session,id:u64,result:Result<Value,&str>)->Response {
        let value=match result {Ok(value)=>json!({"kind":"response","id":id,"ok":true,"value":value}),
            Err(code)=>json!({"kind":"response","id":id,"ok":false,"error":code})};
        let crate::agent_wire::Incoming::Response(response)=wire.receive(&serde_json::to_vec(&value).unwrap()).unwrap() else {panic!("response missing")};
        response
    }
    fn response_action(action:Action)->Response {match action {Action::Response(response)=>response,_=>panic!("response missing")}}
    fn frame_action(action:Action)->Value {match action {Action::Frame(frame)=>frame_value(&frame),_=>panic!("frame missing")}}
    fn download(wire:&mut Session,transport:&mut Transport)->(Value,u64,usize) {
        let params=json!({"target":target(),"key":{"cwd":"/project","sessionPath":null,"sessionId":null,
            "localDraftId":"11111111-1111-4111-8111-111111111111"}});
        let (id,_)=wire.read(AgentMethod::DraftsLoad,params,91).unwrap();
        let response=respond(wire,id,Ok(json!({"target":target(),"text":{"textReceipt":TEXT_ID},"metadata":"kept".repeat(1024)})));
        let ptr=response.result.as_ref().unwrap()["metadata"].as_str().unwrap().as_ptr() as usize;
        (frame_action(transport.receive(wire,response)),id,ptr)
    }
    #[test] fn ordinary_responses_move_the_original_value_and_error_allocations() {
        let mut wire=ready();let mut transport=Transport::default();
        for method in [AgentMethod::State,AgentMethod::ConversationResume] {
            let params=if method==AgentMethod::State {Value::Null} else {json!({"target":{"cwd":"/project","sessionPath":"/project/session.jsonl","sessionId":"session","selectionRevision":1}})};
            let (id,_)=wire.read(method,params,91).unwrap();
            let response=respond(&mut wire,id,Ok(json!({"payload":[{"text":"x".repeat(128*1024)}]})));
            let value=response.result.as_ref().unwrap();
            let (items,text)=(value["payload"].as_array().unwrap().as_ptr(),value["payload"][0]["text"].as_str().unwrap().as_ptr());
            ALLOCATIONS.with(|count|count.set(Some(0)));
            drop(std::hint::black_box(response.clone()));
            assert!(ALLOCATIONS.with(|count|count.replace(None).unwrap())>0,"counter must detect the previous backup clone");
            let response=response_action(without_allocations(||transport.receive(&mut wire,response)));
            assert_eq!((response.connection_epoch,response.ticket,response.id,response.method),(7,91,id,method));
            let value=response.result.unwrap();
            assert_eq!(value["payload"].as_array().unwrap().as_ptr(),items);
            assert_eq!(value["payload"][0]["text"].as_str().unwrap().as_ptr(),text);
            assert_eq!(wire.pending_len(),0);
        }
        let (id,_)=wire.read(AgentMethod::State,Value::Null,92).unwrap();
        let response=respond(&mut wire,id,Err("ordinary-failure"));
        let ptr=response.result.as_ref().unwrap_err().as_ptr();
        let response=response_action(without_allocations(||transport.receive(&mut wire,response)));
        assert_eq!(response.result.as_ref().unwrap_err().as_ptr(),ptr);
        assert_eq!((response.ticket,response.id),(92,id));
        assert!(transport.pending.is_empty());assert_eq!(wire.pending_len(),0);
    }
    #[test] fn ordinary_response_clone_drop_comparison() {
        use std::{hint::black_box,time::Instant};
        let mut wire=ready();let mut transport=Transport::default();
        for mib in [1,8] {
            let mut response=Response {connection_epoch:7,ticket:91,id:1,method:AgentMethod::State,
                result:Ok(json!({"rows":(0..128).map(|_| json!({"text":"x".repeat(mib*1024*1024/128)})).collect::<Vec<_>>()}))};
            let pointer=response.result.as_ref().unwrap()["rows"][0]["text"].as_str().unwrap().as_ptr();
            let start=Instant::now();
            for _ in 0..32 {
                // Previous no-transfer wrapper cloned a backup, returned the input,
                // then dropped the backup on the successful path.
                let backup=black_box(&response).clone();drop(black_box(backup));
            }
            let clone_drop_ms=start.elapsed().as_secs_f64()*1000.;
            let start=Instant::now();
            for _ in 0..32 {response=response_action(transport.receive(&mut wire,black_box(response)));}
            let move_ms=start.elapsed().as_secs_f64()*1000.;
            assert_eq!(response.result.as_ref().unwrap()["rows"][0]["text"].as_str().unwrap().as_ptr(),pointer);
            println!("TEXT_TRANSPORT mib={mib} iterations=32 previous_clone_drop_ms={clone_drop_ms:.6} fixed_move_ms={move_ms:.6}");
        }
    }
    #[test] fn download_moves_original_payload_and_settles_only_after_release() {
        let mut wire=ready();let mut transport=Transport::default();
        let (read,original_id,metadata)=download(&mut wire,&mut transport);
        assert_eq!(read["method"],AgentMethod::TextRead.name());assert_eq!(read["params"]["target"],target());
        assert_eq!(transport.pending.len(),1);assert_eq!(wire.pending_len(),1);
        let response=respond(&mut wire,read["id"].as_u64().unwrap(),Ok(json!({"id":TEXT_ID,"sequence":1,"text":"first","done":false})));
        let read=frame_action(transport.receive(&mut wire,response));
        assert_eq!(read["params"]["sequence"],1);
        let response=respond(&mut wire,read["id"].as_u64().unwrap(),Ok(json!({"id":TEXT_ID,"sequence":2,"text":"\0界","done":true})));
        let release=frame_action(transport.receive(&mut wire,response));
        assert_eq!(release["method"],AgentMethod::TextRelease.name());assert_eq!(wire.pending_len(),1);
        let response=respond(&mut wire,release["id"].as_u64().unwrap(),Ok(json!({"released":true})));
        let response=response_action(transport.receive(&mut wire,response));
        assert_eq!((response.connection_epoch,response.id,response.ticket,response.method),(7,original_id,91,AgentMethod::DraftsLoad));
        let value=response.result.unwrap();assert_eq!(value["text"],"first\0界");
        assert_eq!(value["metadata"].as_str().unwrap().as_ptr() as usize,metadata);
        assert!(transport.pending.is_empty());assert_eq!(wire.pending_len(),0);
    }
    #[test] fn download_errors_preserve_original_identity_and_release_original_failure() {
        for malformed in [true,false] {
            let mut wire=ready();let mut transport=Transport::default();
            let (read,original_id,_)=download(&mut wire,&mut transport);
            let response=respond(&mut wire,read["id"].as_u64().unwrap(),if malformed {Ok(json!({"id":TEXT_ID,"sequence":9,"text":"x","done":true}))} else {Err("read-failed")});
            let action=transport.receive(&mut wire,response);
            let response=if malformed {response_action(action)} else {
                let release=frame_action(action);assert_eq!(release["method"],AgentMethod::TextRelease.name());
                // Release failure still settles the actual original read error.
                let response=respond(&mut wire,release["id"].as_u64().unwrap(),Err("release-failed"));
                response_action(transport.receive(&mut wire,response))
            };
            assert_eq!((response.connection_epoch,response.id,response.ticket,response.method),(7,original_id,91,AgentMethod::DraftsLoad));
            assert_eq!(response.result.unwrap_err(),if malformed {"text read receipt"} else {"read-failed"});
            assert!(transport.pending.is_empty());assert_eq!(wire.pending_len(),0);
        }
    }
    #[test] fn download_release_validation_and_retirement_keep_original_identity() {
        for retiring in [false,true] {
            let mut wire=ready();let mut transport=Transport::default();
            let (read,original_id,_)=download(&mut wire,&mut transport);
            let response=respond(&mut wire,read["id"].as_u64().unwrap(),Ok(json!({"id":TEXT_ID,"sequence":1,"text":"done","done":true})));
            let release=frame_action(transport.receive(&mut wire,response));
            let response=respond(&mut wire,release["id"].as_u64().unwrap(),Ok(json!({"released":false})));
            let response=if retiring {transport.retire_response(response)} else {response_action(transport.receive(&mut wire,response))};
            assert_eq!((response.connection_epoch,response.id,response.ticket,response.method),(7,original_id,91,AgentMethod::DraftsLoad));
            assert_eq!(response.result.unwrap_err(),if retiring {"operation-stopping"} else {"text release receipt"});
            assert!(transport.pending.is_empty());assert_eq!(wire.pending_len(),0);
        }
    }
    #[test] fn upload_success_and_failure_keep_original_ticket_and_scope() {
        for fail_append in [false,true] {
            let mut wire=ready();let mut transport=Transport::default();
            let params=json!({"target":target(),"message":"x".repeat(CHUNK+1),"kind":"send","mode":"build"});
            let (_,frame)=transport.request(&mut wire,AgentMethod::ConversationSend,params,73).unwrap();
            let mut request=frame_value(&frame);
            loop {
                let method=request["method"].as_str().unwrap();
                let result=match method {
                    "session.text.begin"=>Ok(json!({"id":TEXT_ID})),
                    "session.text.append" if fail_append=>Err("append-failed"),
                    "session.text.append"=>Ok(json!({"sequence":request["params"]["sequence"].as_u64().unwrap()+1})),
                    "session.text.finish"=>Ok(json!({"id":TEXT_ID})),
                    "conversation.send"=>{assert_eq!(request["params"]["message"]["textReceipt"],TEXT_ID);Ok(json!({"sent":true}))},
                    "session.text.release"=>Err("release-failed"),
                    _=>panic!("unexpected method {method}"),
                };
                if method!=AgentMethod::TextBegin.name() {assert_eq!(request["params"]["target"],target());}
                let response=respond(&mut wire,request["id"].as_u64().unwrap(),result);
                match transport.receive(&mut wire,response) {
                    Action::Frame(frame)=>{
                        request=frame_value(&frame);
                        assert_eq!(wire.pending_len(),1);
                        assert_eq!(transport.pending.is_empty(),request["method"]=="conversation.send");
                    },
                    Action::Response(response)=>{
                        assert_eq!((response.connection_epoch,response.ticket,response.method),(7,73,AgentMethod::ConversationSend));
                        if fail_append {assert_eq!(response.result.unwrap_err(),"append-failed");} else {assert_eq!(response.result.unwrap()["sent"],true);}
                        assert!(transport.pending.is_empty());assert_eq!(wire.pending_len(),0);break;
                    },
                }
            }
        }
    }
    #[test] fn download_next_request_failure_maps_to_original_request() {
        let mut wire=ready();let mut transport=Transport::default();
        let (read,original_id,_)=download(&mut wire,&mut transport);
        let response=respond(&mut wire,read["id"].as_u64().unwrap(),Err("read-failed"));
        wire.shutdown().unwrap();
        let response=response_action(transport.receive(&mut wire,response));
        assert_eq!((response.id,response.ticket,response.method),(original_id,91,AgentMethod::DraftsLoad));
        assert!(response.result.is_err());assert!(transport.pending.is_empty());assert_eq!(wire.pending_len(),0);
    }
    #[test] fn transfer_threshold_and_chunks_follow_actual_encoded_frame() {
        let mut wire=ready();let mut transport=Transport::default();
        let mut params=json!({"target":target(),"message":"界".repeat(30_000),"kind":"send","mode":"build"});
        let (direct,frame)=transport.request(&mut wire,AgentMethod::ConversationSend,params.clone(),9).unwrap();
        assert_eq!(frame_value(&frame)["method"],"conversation.send");
        assert!(transport.pending.is_empty());
        respond(&mut wire,direct,Ok(json!({})));
        let text = "\"界\0".repeat(CHUNK / 6); // Raw text fits; escaped payload needs a transfer.
        params["message"]=json!(text);
        let (id,begin)=transport.request(&mut wire,AgentMethod::ConversationSend,params,9).unwrap();
        assert_eq!(frame_value(&begin)["method"],"session.text.begin");
        assert_eq!(id,direct+1);
        let response=Response {connection_epoch:7,ticket:9,id,method:AgentMethod::TextBegin,
            result:Ok(json!({"id":"text-11111111-1111-4111-8111-111111111111","extension":true}))};
        let Action::Frame(frame)=transport.receive(&mut wire,response) else {panic!("append missing")};
        assert!(frame.len()<=CHUNK+4);
        let append=crate::agent_wire::parse_json(&frame[4..]).unwrap();
        assert!(append["params"]["text"].as_str().unwrap().len()>32*1024);
        assert_eq!(append["params"]["sequence"],0);
        assert!(text.starts_with(append["params"]["text"].as_str().unwrap()));
        assert!(frame.len() > CHUNK + 4 - 6);
    }
    #[test] fn malformed_transfer_receipt_fails_original_ticket_only() {
        let mut wire=ready();let mut transport=Transport::default();
        let params=json!({"target":target(),"message":"x".repeat(CHUNK+1),"kind":"send","mode":"build"});
        let (_,frame)=transport.request(&mut wire,AgentMethod::ConversationSend,params,9).unwrap();
        let id=crate::agent_wire::parse_json(&frame[4..]).unwrap()["id"].as_u64().unwrap();
        let response=Response {connection_epoch:7,ticket:9,id,method:AgentMethod::TextBegin,result:Ok(json!({"id":null}))};
        let Action::Response(response)=transport.receive(&mut wire,response) else {panic!("original failure missing")};
        assert_eq!(response.ticket,9);assert_eq!(response.method,AgentMethod::ConversationSend);
        assert!(response.result.is_err());assert!(transport.pending.is_empty());
        assert!(wire.read(AgentMethod::Status,Value::Null,10).is_ok());
    }
    #[test] fn text_admission_keeps_original_schema_and_mode() {
        let original=json!({"target":target(),"message":"界".repeat(500_000),"kind":"send","mode":"build"});
        assert!(validate_request(AgentMode::Interactive,AgentMethod::ConversationSend,&original).is_ok());
        assert!(validate_request(AgentMode::ReadOnly,AgentMethod::ConversationSend,&original).is_err());
        let mut bad=original;bad["kind"]=json!("invalid");
        assert!(validate_request(AgentMode::Interactive,AgentMethod::ConversationSend,&bad).is_err());
        let append=json!({"target":target(),"id":"text-11111111-1111-4111-8111-111111111111","sequence":0,"text":"界".repeat(10_000)});
        assert!(validate_request(AgentMode::Interactive,AgentMethod::TextAppend,&append).is_ok());
        assert!(validate_request(AgentMode::ReadOnly,AgentMethod::TextAppend,&append).is_err());
        let mut large=append;large["text"]=json!("x".repeat(100_000));
        assert!(validate_request(AgentMode::Interactive,AgentMethod::TextAppend,&large).is_ok());
    }
}
