//! Root-side correlation for private session effect take/ack. No navigation, IO,
//! or draft observation occurs here; Root supplies fresh evidence from its owner.
use super::{BusinessScope, ConversationTarget, Response, SAFE, SessionOperationReceipt};
use pion_native_dev::{agent_wire::AgentMethod, conversation_state::DraftReceipt};
use serde_json::{Value, json};

pub struct SessionTakeover {
    source: BusinessScope,
    draft: DraftReceipt,
    fresh: Value,
    effect: String,
    view_epoch: u64,
    navigation: u64,
    ticket: u64,
}

impl SessionTakeover {
    /// Call only from the pane's explicit open event, after Root has checked
    /// composer visibility, ownership, and settled draft/media/IME state.
    pub fn capture(event: &SessionOperationReceipt, source: &BusinessScope, draft: DraftReceipt,
        view_epoch: u64, navigation: u64, ticket: u64) -> Option<Self> {
        if !draft.text.is_empty() || !draft.attachment_ids.is_empty() || !draft.reference_ids.is_empty()
            || draft.revision >= SAFE || !(1..=SAFE).contains(&view_epoch) || !(1..=SAFE).contains(&ticket) { return None; }
        let (effect, fresh) = event.take_candidate(source)?;
        Some(Self { source: source.clone(), draft, fresh, effect, view_epoch, navigation, ticket })
    }
    pub fn selection_revision(&self) -> u64 { self.fresh["selectionRevision"].as_u64().unwrap() }
    pub fn matches_draft(&self, current: Option<&DraftReceipt>, view_epoch: u64, navigation: u64) -> bool {
        self.view_epoch == view_epoch && self.navigation == navigation && current == Some(&self.draft)
    }
    pub fn take_params(&self) -> Value {
        json!({"domain":"sessions","operation":"effect.take","target":self.old_target(),"intentRevision":self.ticket,
            "args":{"effectId":self.effect,"target":self.fresh,"viewEpoch":self.view_epoch,
                "draftRevision":self.draft.revision,"selectionEpoch":self.source.epoch,
                "selectionIntent":self.source.selection,"rootEmpty":true}})
    }
    pub fn owns(&self, response: &Response) -> bool {
        response.connection_epoch == self.source.epoch && response.method == AgentMethod::BusinessRequest && response.ticket == self.ticket
    }
    pub fn taken<'a>(&self, response: &'a Response) -> Option<&'a Value> {
        if !self.owns(response) { return None; }
        let value = response.result.as_ref().ok()?;
        if value["domain"] != "sessions" || value["operation"] != "effect.take"
            || value["target"] != self.old_target() || value["intentRevision"] != self.ticket { return None; }
        let payload = &value["payload"];
        if payload["phase"] != "taken" || payload["effectId"] != self.effect || payload["target"] != self.fresh
            || payload["viewEpoch"] != self.view_epoch || payload["draftRevision"] != self.draft.revision
            || !payload["text"].is_string() || !payload["attachments"].is_array() { return None; }
        if self.fresh["sessionPath"].is_null() {
            if payload["kind"] != "new-draft" || payload["text"] != "" || payload["attachments"] != json!([]) { return None; }
        } else if payload.get("kind").is_some() { return None; }
        Some(payload)
    }
    pub fn ack_params(self, applied: &ConversationTarget, applied_receipt: u64, ticket: u64) -> Option<Value> {
        if applied.wire(self.selection_revision()) != self.fresh || applied_receipt != self.draft.revision + 1
            || ticket <= self.ticket || ticket > SAFE { return None; }
        Some(json!({"domain":"sessions","operation":"effect.ack","target":self.fresh,"intentRevision":ticket,
            "args":{"effectId":self.effect,"target":self.fresh,"viewEpoch":self.view_epoch,
                "draftRevision":self.draft.revision,"appliedReceipt":applied_receipt}}))
    }
    fn old_target(&self) -> Value { self.source.target.as_ref().map_or(Value::Null, |target| target.wire(self.source.selection)) }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn take_and_ack_require_exact_host_target_and_actual_applied_revision() {
        let old = ConversationTarget { cwd: "/w".into(), session_path: Some("/old.jsonl".into()), session_id: Some("old".into()) };
        let source = BusinessScope { target: Some(old.clone()), epoch: 1, selection: 2, active: true };
        let next = ConversationTarget { cwd: "/w".into(), session_path: Some("/actual.jsonl".into()), session_id: Some("sdk-id".into()) };
        let event = SessionOperationReceipt { current: true, payload: json!({"phase":"accepted","operation":"copy",
            "selectionEpoch":1,"selectionIntent":2,"effect":{"effectId":"fact","adoptedTarget":next.wire(3)}}) };
        let draft = DraftReceipt { revision: 17, text: String::new(), attachment_ids: vec![], reference_ids: vec![] };
        let take = || SessionTakeover::capture(&event, &source, draft.clone(), 1, 9, 20).unwrap();
        let result = json!({"domain":"sessions","operation":"effect.take","target":old.wire(2),"intentRevision":20,
            "payload":{"phase":"taken","effectId":"fact","target":next.wire(3),"viewEpoch":1,"draftRevision":17,
                "text":"retained body","attachments":[]}});
        let mut reply = Response { connection_epoch: 1, ticket: 20, id: 1, method: AgentMethod::BusinessRequest, result: Ok(result.clone()) };
        assert_eq!(take().taken(&reply).unwrap()["text"], "retained body");
        reply.ticket = 21;
        assert!(take().taken(&reply).is_none());
        reply.ticket = 20;
        let mut changed = result;
        changed["payload"]["target"]["sessionPath"] = json!("/guessed.jsonl");
        reply.result = Ok(changed);
        assert!(take().taken(&reply).is_none());
        assert!(take().ack_params(&next, 19, 21).is_none());
        assert!(take().ack_params(&old, 18, 21).is_none());
        let ack = take().ack_params(&next, 18, 21).unwrap();
        assert_eq!(ack["target"], next.wire(3));
        assert_eq!(ack["args"]["appliedReceipt"], 18);
    }

    #[test]
    fn creation_survives_adoption_retirement_but_draft_aba_never_authorizes_take() {
        let source = BusinessScope { target: Some(ConversationTarget { cwd: "/w".into(),
            session_path: Some("/a".into()), session_id: Some("a".into()) }), epoch: 1, selection: 2, active: true };
        let mut receipt = SessionOperationReceipt { current: true, payload: json!({"phase":"accepted","operation":"fork",
            "selectionEpoch":1,"selectionIntent":2,"effect":{"effectId":"fact","adoptedTarget":
                {"cwd":"/w","sessionPath":"/b","sessionId":"b","selectionRevision":3}}}) };
        let empty = DraftReceipt { revision: 9, text: String::new(), attachment_ids: vec![], reference_ids: vec![] };
        let take = SessionTakeover::capture(&receipt, &source, empty.clone(), 1, 7, 18).unwrap();
        assert_eq!(take.take_params()["args"]["draftRevision"], 9);
        assert!(take.matches_draft(Some(&empty), 1, 7));
        assert!(!take.matches_draft(Some(&empty), 1, 8));
        let changed = DraftReceipt { revision: 11, ..empty.clone() };
        assert!(!take.matches_draft(Some(&changed), 1, 7));
        let typed = DraftReceipt { text: "draft".into(), ..empty.clone() };
        assert!(SessionTakeover::capture(&receipt, &source, typed, 1, 7, 18).is_none());
        receipt.current = false;
        assert_eq!(receipt.created_target().unwrap().session_id.as_deref(), Some("b"));
        assert!(SessionTakeover::capture(&receipt, &source, empty, 1, 7, 18).is_none());
    }
}
