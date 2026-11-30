//! Transparent text adaptation inside the existing guardian/session lane.
use std::collections::BTreeMap;
use serde_json::{Value,json};
use crate::agent_wire::{AgentMethod,Response,Session};
pub const CHUNK:usize=32*1024;
fn exact(v:&Value,keys:&[&str])->bool {v.as_object().is_some_and(|m|m.len()==keys.len()&&keys.iter().all(|k|m.contains_key(*k)))}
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
        && (method==AgentMethod::TextRelease||p["sequence"].as_u64().is_some_and(|v|v<=9_007_199_254_740_991))
        && (method!=AgentMethod::TextAppend||p["text"].as_str().is_some_and(|s|!s.is_empty()&&!s.contains('\0')&&s.len()<=CHUNK))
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
            if matches!(transfer.phase,Phase::Operation) {return response;}
            if let Some(mut original)=transfer.download {original.result=Err("operation-stopping".into());return original;}
            return Response {method:transfer.method,ticket:transfer.ticket,result:Err("operation-stopping".into()),..response};
        }
        response
    }
    pub fn start(&mut self,wire:&mut Session,method:AgentMethod,params:&Value,ticket:u64)->Result<Option<Vec<u8>>,&'static str> {
        let Some(field)=field(method) else {return Ok(None)};
        let Some(text)=params[field].as_str().filter(|s|s.len()>16*1024) else {return Ok(None)};
        let mut original=params.clone();original[field]=json!("");
        let (request,frame)=wire.read(AgentMethod::TextBegin,json!({"operation":method.name(),"params":original}),ticket)?;
        self.pending.insert(request,Transfer {download_path:"/text",method,params:original,ticket,id:String::new(),text:text.into(),offset:0,sequence:0,phase:Phase::Begin,download:None,failure:None});
        Ok(Some(frame))
    }
    pub fn receive(&mut self,wire:&mut Session,response:Response)->Result<Action,&'static str> {
        let mut transfer=if let Some(transfer)=self.pending.remove(&response.id) {transfer}
        else if let Some((path,target))=download_field(&response) {
            let value=response.result.as_ref().unwrap();
            Transfer {download_path:path,method:response.method,params:json!({"target":target}),ticket:response.ticket,
                id:value.pointer(path).unwrap()["textReceipt"].as_str().unwrap().into(),text:String::new(),offset:0,sequence:0,phase:Phase::Read,download:Some(response.clone()),failure:None}
        } else {return Ok(Action::Response(response));};
        if let Some(original)=transfer.failure.take() {return Ok(Action::Response(original));}
        if transfer.download.is_none() {
            let value=match response.result {Ok(v)=>v,Err(code)=>{
                let original=Response {method:transfer.method,ticket:transfer.ticket,result:Err(code),..response};
                if transfer.id.is_empty() || matches!(transfer.phase,Phase::Operation) {return Ok(Action::Response(original));}
                let (id,frame)=wire.read(AgentMethod::TextRelease,json!({"target":transfer.params["target"],"id":transfer.id}),transfer.ticket)?;
                transfer.failure=Some(original);transfer.phase=Phase::Release;self.pending.insert(id,transfer);return Ok(Action::Frame(frame));
            }};
            match transfer.phase {
                Phase::Begin=>{transfer.id=value["id"].as_str().filter(|s|valid_id(s)).ok_or("text begin receipt")?.into();transfer.phase=Phase::Append;},
                Phase::Append=>{transfer.sequence+=1;if value["sequence"].as_u64()!=Some(transfer.sequence){return Err("text append receipt");}},
                Phase::Finish=>{if value["id"]!=transfer.id{return Err("text finish receipt");}transfer.phase=Phase::Operation;},
                Phase::Operation=>return Ok(Action::Response(Response {method:transfer.method,ticket:transfer.ticket,result:Ok(value),..response})),
                _=>return Err("text upload order"),
            }
        } else if response.method==AgentMethod::TextRead {
            let value=match response.result {Ok(v)=>v,Err(code)=>{
                let mut original=transfer.download.take().unwrap();original.result=Err(code);
                let (id,frame)=wire.read(AgentMethod::TextRelease,json!({"target":transfer.params["target"],"id":transfer.id}),transfer.ticket)?;
                transfer.failure=Some(original);transfer.phase=Phase::Release;self.pending.insert(id,transfer);return Ok(Action::Frame(frame));
            }};
            if value["id"]!=transfer.id || value["sequence"].as_u64()!=Some(transfer.sequence+1){return Err("text read receipt");}
            let text=value["text"].as_str().filter(|s|s.len()<=CHUNK&&!s.contains('\0')).ok_or("text read chunk")?;
            let done=value["done"].as_bool().ok_or("text read completion")?;
            if !done&&text.is_empty(){return Err("text read progress");}
            transfer.text.push_str(text);transfer.sequence+=1;
            if done {transfer.phase=Phase::Release;}
        } else if response.method==AgentMethod::TextRelease {
            if !response.result.as_ref().is_ok_and(|v|v["released"]==true){return Err("text release receipt");}
            let mut original=transfer.download.take().unwrap();if let Ok(value)=&mut original.result {*value.pointer_mut(transfer.download_path).ok_or("text download field")?=json!(transfer.text);}
            return Ok(Action::Response(original));
        }
        let (method,params)=match transfer.phase {
            Phase::Append if transfer.offset<transfer.text.len()=>{
                let mut end=(transfer.offset+CHUNK).min(transfer.text.len());while !transfer.text.is_char_boundary(end){end-=1;}
                let chunk=&transfer.text[transfer.offset..end];transfer.offset=end;
                (AgentMethod::TextAppend,json!({"target":transfer.params["target"],"id":transfer.id,"sequence":transfer.sequence,"text":chunk}))
            },
            Phase::Append=>{transfer.phase=Phase::Finish;(AgentMethod::TextFinish,json!({"target":transfer.params["target"],"id":transfer.id,"sequence":transfer.sequence}))},
            Phase::Operation=>{let mut params=transfer.params.clone();params[field(transfer.method).unwrap()]=json!({"textReceipt":transfer.id});(transfer.method,params)},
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
    fn target()->Value {json!({"cwd":"/project","sessionPath":null,"sessionId":null,"selectionRevision":1})}
    #[test] fn text_admission_keeps_original_schema_and_mode() {
        let original=json!({"target":target(),"message":"界".repeat(500_000),"kind":"send","mode":"build"});
        assert!(validate_request(AgentMode::Interactive,AgentMethod::ConversationSend,&original).is_ok());
        assert!(validate_request(AgentMode::ReadOnly,AgentMethod::ConversationSend,&original).is_err());
        let mut bad=original;bad["extra"]=json!(true);
        assert!(validate_request(AgentMode::Interactive,AgentMethod::ConversationSend,&bad).is_err());
        let append=json!({"target":target(),"id":"text-11111111-1111-4111-8111-111111111111","sequence":0,"text":"界".repeat(10_000)});
        assert!(validate_request(AgentMode::Interactive,AgentMethod::TextAppend,&append).is_ok());
        assert!(validate_request(AgentMode::ReadOnly,AgentMethod::TextAppend,&append).is_err());
        let mut bad=append;bad["text"]=json!("x".repeat(CHUNK+1));
        assert!(validate_request(AgentMode::Interactive,AgentMethod::TextAppend,&bad).is_err());
    }
}
