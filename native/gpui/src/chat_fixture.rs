//! Explicit in-process G1 envelope loopback. No Node child, SDK, authentication or model.
use serde_json::{json, Value};
use crate::{agent_wire::{self, FrameDecoder, Incoming, ReadMethod, Session},
    chat_state::{ChatScope, ChatState, Entry, EntryId, HistoryError, HistoryTicket, HistoryWindow, Role}};

const CHUNKS: &[&str] = &["这是固定的合成回复。", "\n\n中文、🙂、e\u{301} 与列表：", "\n\n- 原身份追加\n- 手动逐片", "\n\n```rust\nlet local_only = true;\n```\n"];
struct Held { ticket: HistoryTicket, request_id: u64, window: HistoryWindow }
pub struct FixtureSession {
    pub state: ChatState,
    wire: Session, decoder: FrameDecoder, store: Vec<Entry>, label: &'static str,
    revision: u64, turn: u64, reply: Option<EntryId>, chunk: usize, held: Option<Held>,
}
fn synthetic(id: String, role: Role, text: String, final_body: bool) -> Entry {
    Entry { id:EntryId::Synthetic(id),role,text,final_body,truncated:false }
}
fn role_name(role: Role) -> &'static str {
    match role { Role::User=>"user", Role::Assistant=>"assistant", Role::Thinking=>"thinking", Role::Tool=>"tool", Role::System=>"system" }
}
fn window_value(scope: &ChatScope, window: &HistoryWindow) -> Value {
    json!({"source":"synthetic", "cwd":scope.cwd,"sessionPath":scope.session_path,"hasNewer":window.has_newer,
        "entries":window.entries.iter().map(|entry| {
            let EntryId::Synthetic(id)=&entry.id else { unreachable!("fixture identities only") };
            json!({"id":id,"role":role_name(entry.role),"text":entry.text,"final":entry.final_body})
        }).collect::<Vec<_>>()})
}
fn decode_window(scope: &ChatScope, value: &Value) -> Result<HistoryWindow, &'static str> {
    if value["source"] != "synthetic" || value["cwd"].as_str() != Some(scope.cwd.as_str())
        || value["sessionPath"].as_str() != Some(scope.session_path.as_str()) { return Err("fixture scope mismatch"); }
    let raw=value["entries"].as_array().ok_or("fixture entries")?;
    let mut entries=Vec::new();
    for row in raw {
        let role=match row["role"].as_str() {
            Some("user")=>Role::User,Some("assistant")=>Role::Assistant,Some("thinking")=>Role::Thinking,
            Some("tool")=>Role::Tool,Some("system")=>Role::System,_=>return Err("fixture role"),
        };
        entries.push(synthetic(row["id"].as_str().ok_or("fixture identity")?.into(),role,
            row["text"].as_str().ok_or("fixture text")?.into(),row["final"].as_bool().ok_or("fixture final")?));
    }
    Ok(HistoryWindow {entries,has_newer:value["hasNewer"].as_bool().ok_or("fixture window")?})
}
impl FixtureSession {
    pub fn new(label: &'static str, selection: u64) -> Result<Self, &'static str> {
        if !matches!(label,"a"|"b") { return Err("unknown fixture session"); }
        let scope=ChatScope { connection:1,selection,backend:1,branch:1,cwd:"synthetic:/project".into(),session_path:format!("synthetic:/sessions/{label}.jsonl") };
        let mut wire=Session::new(scope.connection)?;
        let hello=wire.hello()?;
        let mut decoder=FrameDecoder::default();
        let server_hello=decoder.push(&hello)?.pop().ok_or("fixture hello")?;
        wire.receive(&server_hello)?;
        wire.receive(br#"{"kind":"desktop-selected","major":1,"minor":0,"families":["agent","control"]}"#)?;
        wire.accept()?;
        wire.receive(br#"{"kind":"ready","agentEnabled":true}"#)?;
        let store=vec![synthetic(format!("synthetic:{label}:intro"),Role::System,
            format!("## 合成会话 {}\n\n仅内存 G1 信封回环，无 Node/SDK 连接。\n\n输入回车加入本地预览，再按“下一片”；可暂存旧历史后追加新内容，核对迟到覆盖保护。",label.to_uppercase()),true)];
        let mut this=Self {state:ChatState::new(scope)?,wire,decoder,store,label,revision:0,turn:0,reply:None,chunk:0,held:None};
        this.reload()?; Ok(this)
    }
    fn begin_read(&mut self) -> Result<(HistoryTicket,u64), &'static str> {
        let ticket=self.state.begin_history()?;
        let (request_id,frame)=self.wire.read(ReadMethod::Entries,Value::Null,ticket.token())?;
        // The fixture server decodes the same bytes a future inherited-pipe driver will write.
        let request=self.decoder.push(&frame)?.pop().ok_or("fixture request")?;
        let request=agent_wire::parse_json(&request)?;
        if request["method"]!="session.entries" || request["id"].as_u64()!=Some(request_id) { return Err("fixture request mismatch"); }
        Ok((ticket,request_id))
    }
    fn respond(&mut self,ticket:HistoryTicket,request_id:u64,window:Result<HistoryWindow,HistoryError>) -> Result<bool,&'static str> {
        let reply=match &window {
            Ok(window)=>json!({"kind":"response","id":request_id,"ok":true,"value":window_value(ticket.scope(),window)}),
            Err(_)=>json!({"kind":"response","id":request_id,"ok":false,"error":"operation-failed"}),
        };
        let frame=agent_wire::encode(&reply)?;
        let payload=self.decoder.push(&frame)?.pop().ok_or("fixture reply")?;
        let Incoming::Response(response)=self.wire.receive(&payload)? else { return Err("fixture response type"); };
        if response.connection_epoch!=ticket.scope().connection || response.ticket!=ticket.token() || response.method!=ReadMethod::Entries {
            return Err("fixture response owner");
        }
        let value=match response.result {
            Ok(value)=>decode_window(ticket.scope(),&value), Err(_)=>return self.state.finish_history(&ticket,Err(HistoryError::ReadFailed)),
        }?;
        self.state.finish_history(&ticket,Ok(value))
    }
    pub fn reload(&mut self) -> Result<bool,&'static str> {
        let (ticket,id)=self.begin_read()?;
        self.respond(ticket,id,Ok(HistoryWindow {entries:self.store.clone(),has_newer:false}))
    }
    pub fn activate(&mut self, selection:u64) -> Result<(),&'static str> {
        let mut scope=self.state.scope().clone(); scope.selection=selection;
        self.state.rebind(scope)?; self.reload()?; Ok(())
    }
    pub fn preview(&mut self,text:&str) -> Result<(),&'static str> {
        if text.trim().is_empty() || text.len()>16*1024 { return Err("invalid local preview"); }
        if self.reply.as_ref().is_some_and(|id| self.store.iter().any(|entry| &entry.id==id && !entry.final_body)) {
            return Err("fixture reply still open");
        }
        // Until the shared native slash catalogue is wired, consume every slash locally.
        if text.trim_start().starts_with('/') { return Err("native slash dispatch pending"); }
        let turn=self.turn.checked_add(1).ok_or("fixture turn exhausted")?;
        let revision=self.revision.checked_add(2).ok_or("fixture revision exhausted")?;
        let user=synthetic(format!("synthetic:{}:user:{turn}",self.label),Role::User,text.into(),true);
        let reply=synthetic(format!("synthetic:{}:assistant:{turn}",self.label),Role::Assistant,String::new(),false);
        let scope=self.state.scope().clone();
        self.state.apply_live_batch(&scope,vec![(revision-1,user.clone()),(revision,reply.clone())])?;
        self.store.push(user); self.store.push(reply.clone());
        self.revision=revision; self.turn=turn; self.reply=Some(reply.id); self.chunk=0; Ok(())
    }
    pub fn next_chunk(&mut self) -> Result<bool,&'static str> {
        if self.chunk>=CHUNKS.len() { return Ok(false); }
        let Some(id)=&self.reply else { return Ok(false); };
        let mut entry=self.store.iter().find(|entry| &entry.id==id).ok_or("fixture reply missing")?.clone();
        entry.text.push_str(CHUNKS[self.chunk]); entry.final_body=self.chunk+1==CHUNKS.len();
        self.commit_reply(entry)?; self.chunk+=1; Ok(true)
    }
    pub fn empty_final(&mut self) -> Result<bool,&'static str> {
        let Some(id)=&self.reply else { return Ok(false); };
        let mut entry=self.store.iter().find(|entry| &entry.id==id).ok_or("fixture reply missing")?.clone();
        entry.text.clear(); entry.final_body=true; self.commit_reply(entry)?; self.chunk=CHUNKS.len(); Ok(true)
    }
    fn commit_reply(&mut self,entry:Entry) -> Result<(),&'static str> {
        let revision=self.revision.checked_add(1).ok_or("fixture revision exhausted")?;
        let scope=self.state.scope().clone();
        if !self.state.apply_live(&scope,revision,entry.clone())? { return Err("stale fixture reply"); }
        let target=self.store.iter_mut().find(|old| old.id==entry.id).ok_or("fixture reply missing")?;
        *target=entry;
        self.revision=revision; Ok(())
    }
    pub fn hold_history(&mut self) -> Result<(),&'static str> {
        if self.held.is_some() { return Err("fixture read already pending"); }
        let (ticket,request_id)=self.begin_read()?;
        self.held=Some(Held {ticket,request_id,window:HistoryWindow {entries:self.store.clone(),has_newer:false}}); Ok(())
    }
    pub fn deliver_history(&mut self) -> Result<bool,&'static str> {
        let held=self.held.take().ok_or("no held fixture read")?;
        self.respond(held.ticket,held.request_id,Ok(held.window))
    }
    pub fn fail_history(&mut self) -> Result<bool,&'static str> {
        let (ticket,id)=self.begin_read()?; self.respond(ticket,id,Err(HistoryError::ReadFailed))
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn loopback_old_history_cannot_replace_new_preview_or_empty_final() {
        let mut fixture=FixtureSession::new("a",1).unwrap(); fixture.hold_history().unwrap();
        fixture.preview("same").unwrap(); fixture.next_chunk().unwrap(); fixture.empty_final().unwrap();
        fixture.deliver_history().unwrap();
        assert_eq!(fixture.state.entries().len(),3); assert_eq!(fixture.state.entries()[2].text,"");
        assert!(fixture.state.entries()[2].final_body);
        fixture.preview("same").unwrap(); assert_eq!(fixture.state.entries().len(),5);
    }
    #[test]
    fn selection_epoch_retires_held_receipt_and_slashes_stay_local() {
        let mut fixture=FixtureSession::new("a",1).unwrap(); fixture.hold_history().unwrap();
        fixture.activate(3).unwrap(); assert!(!fixture.deliver_history().unwrap());
        let before=fixture.state.entries().len(); assert!(fixture.preview("/login").is_err());
        assert_eq!(fixture.state.entries().len(),before); assert_eq!(fixture.state.pending_history(),0);
    }
}
