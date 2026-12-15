//! Pure admission/receipt state for the ordinary workspace conversation.
//! No transport, SDK, retries, synthetic messages or clocks.
use serde_json::{json, Value};
use crate::history_browser::HistoryTarget;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct ConversationTarget {
    pub cwd: String,
    pub session_path: Option<String>,
    pub session_id: Option<String>,
}
impl From<HistoryTarget> for ConversationTarget {
    fn from(t: HistoryTarget) -> Self {
        Self { cwd: t.cwd, session_path: Some(t.session_path), session_id: Some(t.session_id) }
    }
}
impl ConversationTarget {
    pub fn new_session(cwd: String) -> Self { Self { cwd, session_path: None, session_id: None } }
    pub fn wire(&self, selection: u64) -> Value {
        json!({"cwd": self.cwd, "sessionPath": self.session_path, "sessionId": self.session_id,
            "selectionRevision": selection})
    }
    pub fn history_target(&self) -> Option<HistoryTarget> {
        if !self.valid() { return None; }
        Some(HistoryTarget { cwd: self.cwd.clone(), session_path: self.session_path.clone()?,
            session_id: self.session_id.clone()? })
    }
    /// A snapshot is forwarded unchanged; HistoryPane applies producer/revision fences.
    pub fn matches_snapshot(&self, info: &Value) -> bool {
        let Some(path) = self.session_path.as_deref() else { return false; };
        let state = &info["liveState"];
        self.valid() && info["sessionFile"].as_str() == Some(path)
            && state["sessionPath"].as_str() == Some(path)
            && state["cwd"].as_str() == Some(self.cwd.as_str())
            && state["backendId"].as_str().is_some_and(|id| !id.is_empty())
    }
    pub fn valid(&self) -> bool {
        fn path(s: &str) -> bool { !s.is_empty() && !s.contains('\0') }
        path(&self.cwd) && match (&self.session_path, &self.session_id) {
            (None, None) => true,
            (Some(p), Some(id)) => path(p) && !id.is_empty(),
            _ => false,
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConversationMode { Build, Plan }
impl ConversationMode {
    pub fn wire(self) -> &'static str { match self { Self::Build => "build", Self::Plan => "plan" } }
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DraftReceipt { pub revision: u64, pub text: String, pub attachment_ids: Vec<String>, pub reference_ids: Vec<String> }
impl DraftReceipt {
    /// Only the exact captured text is clearable. Accepted opaque media tokens
    /// retire independently so edits made during Send never retain consumed IDs.
    pub fn accepted_remainder(&self, sent: &Self) -> Self {
        Self { revision: self.revision, text: if self == sent { String::new() } else { self.text.clone() },
            attachment_ids: self.attachment_ids.iter().filter(|id| !sent.attachment_ids.contains(id)).cloned().collect(),
            reference_ids: self.reference_ids.iter().filter(|id| !sent.reference_ids.contains(id)).cloned().collect() }
    }
}
/// Transport identity and original draft/target survive UI selection retirement.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SendReceipt {
    pub ticket: u64,
    pub epoch: u64,
    pub selection: u64,
    pub target: ConversationTarget,
    pub draft: DraftReceipt,
}
#[derive(Debug, PartialEq, Eq)]
pub enum SendOutcome { Accepted(Option<ConversationTarget>), NotSent, Unknown }
impl SendReceipt {
    pub fn displays(&self, active: bool, retired: bool, epoch: u64, selection: u64) -> bool {
        active && !retired && epoch == self.epoch && selection == self.selection
    }
    pub fn outcome(&self, value: &Value) -> SendOutcome {
        let receipt = &value["target"];
        let exact = receipt == &self.target.wire(self.selection);
        if exact && value["phase"].as_str() == Some("not-sent") { return SendOutcome::NotSent; }
        if value["phase"].as_str() != Some("accepted") { return SendOutcome::Unknown; }
        if exact { return SendOutcome::Accepted(None); }
        let allocation = ConversationTarget { cwd: self.target.cwd.clone(),
            session_path: receipt["sessionPath"].as_str().map(str::to_owned),
            session_id: receipt["sessionId"].as_str().map(str::to_owned) };
        if self.target.session_path.is_none() && allocation.history_target().is_some()
            && receipt == &allocation.wire(self.selection)
            && value["info"]["sessionId"] == receipt["sessionId"]
            && allocation.matches_snapshot(&value["info"]) {
            SendOutcome::Accepted(Some(allocation))
        } else { SendOutcome::Unknown }
    }
}
/// A validated allocation belongs to the original cached entity, independently
/// of its current selection revision. Hidden entities retain it until activation.
#[derive(Default)]
pub struct AllocationFact(Option<HistoryTarget>);
impl AllocationFact {
    pub fn bind(&mut self, current: &mut ConversationTarget, receipt: &SendReceipt, epoch: u64,
        outcome: &SendOutcome) -> bool {
        let SendOutcome::Accepted(Some(target)) = outcome else { return false; };
        if epoch != receipt.epoch || *current != receipt.target { return false; }
        let Some(history) = target.history_target() else { return false; };
        *current = target.clone(); self.0 = Some(history); true
    }
    pub fn pending(&self) -> bool { self.0.is_some() }
    pub fn publish(&mut self, active: bool) -> Option<HistoryTarget> {
        if active { self.0.take() } else { None }
    }
}
#[derive(Default)]
pub struct Admission {
    pub selected: bool,
    pub trusted: bool,
    pub policy_ready: bool,
    pub attempt: Option<SendReceipt>,
}
impl Admission {
    pub fn ready(&self) -> bool { self.selected && self.trusted && self.policy_ready && self.attempt.is_none() }
    pub fn begin(&mut self, receipt: SendReceipt) -> bool {
        if !self.ready() { return false; }
        self.attempt = Some(receipt); true
    }
    /// UI retirement leaves the attempt with transport. An exact response
    /// releases the slot regardless of outcome; only acceptance can clear a draft.
    pub fn finish(&mut self, receipt: &SendReceipt, epoch: u64, outcome: &SendOutcome, current: &DraftReceipt) -> bool {
        if epoch != receipt.epoch || self.attempt.as_ref() != Some(receipt) { return false; }
        self.attempt = None;
        matches!(outcome, SendOutcome::Accepted(_)) && receipt.draft == *current
    }
    pub fn owner_closed(&mut self, epoch: u64) {
        if self.attempt.as_ref().is_some_and(|r| r.epoch == epoch) { self.attempt = None; }
    }
}

fn slash_name(text: &str) -> Option<&str> {
    // Match JavaScript trim/\s, including BOM and excluding NEL.
    let space = |ch: char| ch == '\u{feff}' || (ch != '\u{85}' && ch.is_whitespace());
    text.trim_start_matches(space).strip_prefix('/')?.split(space).next().filter(|name| !name.is_empty())
}

pub const RETIRED_SLASH_NAME: &str = "agents";
pub const RETIRED_SLASH_NOTICE: &str = "此命令已移除，草稿已保留。";

pub fn retired_slash_command(text: &str) -> bool {
    slash_name(text).is_some_and(|name| name.eq_ignore_ascii_case(RETIRED_SLASH_NAME))
}

/// The shared source supplies the active vocabulary; retired names are only
/// intercepted for local rejection. Unknown resources continue through the SDK.
pub fn desktop_command_name(text: &str) -> Option<&'static str> {
    let name = slash_name(text)?.to_lowercase();
    if name == RETIRED_SLASH_NAME { return None; }
    include_str!("../../../src/shared/slash-commands.ts").lines().find_map(|line| {
        let candidate = line.trim().strip_prefix("{ name: '")?.split('\'').next()?;
        (candidate == name.as_str()).then_some(candidate)
    })
}

pub fn desktop_command(text: &str) -> bool {
    retired_slash_command(text) || desktop_command_name(text).is_some()
}

#[cfg(test)]
mod tests {
    use super::*;
    fn send_receipt(draft: DraftReceipt) -> SendReceipt {
        SendReceipt { ticket: 12, epoch: 4, selection: 2,
            target: ConversationTarget::new_session("/project".into()), draft }
    }
    #[test]
    fn accepted_send_retires_only_captured_media_and_preserves_all_new_text() {
        let sent = DraftReceipt { revision: 1, text: "sent".into(), attachment_ids: vec!["old-image".into()], reference_ids: vec!["old-reference".into()] };
        let current = DraftReceipt { revision: 2, text: "edited while sending".into(), attachment_ids: vec!["old-image".into(), "new-image".into()], reference_ids: vec!["old-reference".into(), "new-reference".into()] };
        let remainder = current.accepted_remainder(&sent);
        assert_eq!(remainder.text, current.text);
        assert_eq!(remainder.attachment_ids, ["new-image"]);
        assert_eq!(remainder.reference_ids, ["new-reference"]);
        let exact = sent.accepted_remainder(&sent);
        assert!(exact.text.is_empty() && exact.attachment_ids.is_empty() && exact.reference_ids.is_empty());
        let new_same_text = DraftReceipt { revision: 3, ..sent.clone() };
        assert_eq!(new_same_text.accepted_remainder(&sent).text, "sent");
    }
    #[test]
    fn consumers_final_target_uses_path_format_and_actual_identity() {
        let mut target = ConversationTarget { cwd: format!("/{}", "x".repeat(5000)),
            session_path: Some(format!("/{}", "p".repeat(5000))), session_id: Some("i".repeat(600)) };
        assert!(target.valid());
        target.session_path = Some("/x\0y".into());
        assert!(!target.valid());
        target.session_path = Some("/session.jsonl".into());
        target.session_id = None;
        assert!(!target.valid());
    }
    #[test]
    fn long_draft_receipt_retains_full_text_until_exact_acceptance() {
        let draft = DraftReceipt { revision: 1, text: "界".repeat(17_000), attachment_ids: vec![], reference_ids: vec![] };
        let receipt = send_receipt(draft.clone());
        let mut admission = Admission { selected: true, trusted: true, policy_ready: true, ..Default::default() };
        assert!(admission.begin(receipt.clone()));
        assert_eq!(admission.attempt.as_ref().unwrap().draft.text, draft.text);
        let mut edited = draft.clone(); edited.text.push('!');
        assert!(!admission.finish(&receipt, 4, &SendOutcome::Accepted(None), &edited));
    }
    #[test]
    fn matched_unknown_releases_attempt_without_clearing_draft() {
        let mut a = Admission { selected: true, trusted: true, policy_ready: true, ..Default::default() };
        let draft = DraftReceipt { revision: 2, text: "中文\n👩🏽‍💻".into(), attachment_ids: vec![], reference_ids: vec![] };
        let receipt = send_receipt(draft.clone());
        assert!(a.begin(receipt.clone()));
        assert!(!a.finish(&receipt, 4, &SendOutcome::Unknown, &draft));
        assert!(a.attempt.is_none()); assert!(a.ready());
    }
    #[test]
    fn accepted_old_revision_keeps_new_same_text_draft() {
        let old = DraftReceipt { revision: 1, text: "same".into(), attachment_ids: vec![], reference_ids: vec![] };
        let current = DraftReceipt { revision: 3, text: "same".into(), attachment_ids: vec![], reference_ids: vec![] };
        let receipt = send_receipt(old);
        let mut a = Admission { attempt: Some(receipt.clone()), ..Default::default() };
        assert!(!a.finish(&receipt, 4, &SendOutcome::Accepted(None), &current)); assert!(a.attempt.is_none());
    }
    #[test]
    fn accepted_same_text_preserves_new_or_reordered_attachments() {
        let draft = DraftReceipt { revision: 1, text: "same".into(), attachment_ids: vec!["a".into(), "b".into()], reference_ids: vec![] };
        let receipt = send_receipt(draft.clone());
        for ids in [vec!["b".into(), "a".into()], vec!["a".into(), "b".into(), "c".into()]] {
            let current = DraftReceipt { attachment_ids: ids, ..draft.clone() };
            let mut a = Admission { attempt: Some(receipt.clone()), ..Default::default() };
            assert!(!a.finish(&receipt, 4, &SendOutcome::Accepted(None), &current));
        }
        let mut a = Admission { attempt: Some(receipt.clone()), ..Default::default() };
        assert!(a.finish(&receipt, 4, &SendOutcome::Accepted(None), &draft));
    }
    #[test]
    fn accepted_old_reference_capture_preserves_new_reference_draft() {
        let draft = DraftReceipt { revision: 1, text: String::new(), attachment_ids: vec![], reference_ids: vec!["old".into()] };
        let receipt = send_receipt(draft.clone());
        let current = DraftReceipt { reference_ids: vec!["old".into(), "new".into()], ..draft.clone() };
        let mut admission = Admission { attempt: Some(receipt.clone()), ..Default::default() };
        assert!(!admission.finish(&receipt, 4, &SendOutcome::Accepted(None), &current));
        assert!(admission.attempt.is_none());
        let mut admission = Admission { attempt: Some(receipt.clone()), ..Default::default() };
        assert!(admission.finish(&receipt, 4, &SendOutcome::Accepted(None), &draft));
    }
    #[test]
    fn hidden_acceptance_retires_only_the_original_attempt() {
        let draft = DraftReceipt { revision: 1, text: "A draft".into(), attachment_ids: vec![], reference_ids: vec![] };
        let receipt = send_receipt(draft.clone());
        let mut a = Admission { selected: true, trusted: true, policy_ready: true, ..Default::default() };
        assert!(a.begin(receipt.clone()));
        // A→B: visibility/selection is display state, not invocation ownership.
        a.selected = false;
        assert!(!receipt.displays(false, true, 4, 3));
        // Returning to A creates a new selection, even before the old send ACK.
        assert!(!receipt.displays(true, true, 4, 4));
        assert!(!receipt.displays(true, false, 4, 4));
        assert!(receipt.displays(true, false, 4, 2));
        let outcome = receipt.outcome(&json!({"phase":"accepted", "target":receipt.target.wire(2)}));
        assert!(a.finish(&receipt, 4, &outcome, &draft));
        assert!(a.attempt.is_none());
        // A→B→A: a fresh Select restores admission without replaying the send.
        a.selected = true;
        assert!(a.ready());
    }
    #[test]
    fn old_epoch_or_other_ticket_never_retires_an_attempt() {
        let draft = DraftReceipt { revision: 1, text: "A".into(), attachment_ids: vec![], reference_ids: vec![] };
        let receipt = send_receipt(draft.clone());
        let mut a = Admission { attempt: Some(receipt.clone()), ..Default::default() };
        assert!(!a.finish(&receipt, 5, &SendOutcome::Accepted(None), &draft));
        let mut other = receipt.clone(); other.ticket += 1;
        assert!(!a.finish(&other, 4, &SendOutcome::NotSent, &draft));
        assert_eq!(a.attempt, Some(receipt));
    }
    #[test]
    fn attempt_without_a_response_survives_selection_changes_until_its_real_owner_closes() {
        let draft = DraftReceipt { revision: 1, text: "A".into(), attachment_ids: vec![], reference_ids: vec![] };
        let receipt = send_receipt(draft.clone());
        let mut a = Admission { attempt: Some(receipt.clone()), ..Default::default() };
        a.selected = false; a.selected = true;
        a.owner_closed(5);
        assert_eq!(a.attempt, Some(receipt));
        a.owner_closed(4);
        assert!(a.attempt.is_none());
    }
    #[test]
    fn hidden_allocation_requires_original_selection_and_real_info() {
        let receipt = send_receipt(DraftReceipt { revision: 1, text: "A".into(), attachment_ids: vec![], reference_ids: vec![] });
        let target = ConversationTarget::from(HistoryTarget { cwd: "/project".into(),
            session_path: "/sdk/a.jsonl".into(), session_id: "a".into() });
        let mut value = json!({"phase":"accepted", "target":target.wire(2), "info":{
            "sessionFile":"/sdk/a.jsonl", "sessionId":"a", "liveState":{
                "cwd":"/project", "sessionPath":"/sdk/a.jsonl", "backendId":"backend"}}});
        assert_eq!(receipt.outcome(&value), SendOutcome::Accepted(Some(target)));
        value["target"]["selectionRevision"] = json!(3);
        assert_eq!(receipt.outcome(&value), SendOutcome::Unknown);
        value["target"]["selectionRevision"] = json!(2);
        value["info"]["sessionId"] = json!("other");
        assert_eq!(receipt.outcome(&value), SendOutcome::Unknown);
    }
    #[test]
    fn new_allocation_converges_after_a_b_a_without_replaying_send() {
        let draft = DraftReceipt { revision: 1, text: "A".into(), attachment_ids: vec![], reference_ids: vec![] };
        let receipt = send_receipt(draft.clone());
        let mut current = receipt.target.clone();
        let mut a = Admission { attempt: Some(receipt.clone()), selected: true, ..Default::default() };
        // A→B→A: the newer null Select is accepted before the original send.
        assert!(!receipt.displays(true, true, 4, 8));
        let value = json!({"phase":"accepted", "target":{
            "cwd":"/project", "sessionPath":"/sdk/a.jsonl", "sessionId":"a", "selectionRevision":2},
            "info":{"sessionFile":"/sdk/a.jsonl", "sessionId":"a", "liveState":{
                "cwd":"/project", "sessionPath":"/sdk/a.jsonl", "backendId":"backend"}}});
        let outcome = receipt.outcome(&value);
        assert!(a.finish(&receipt, 4, &outcome, &draft));
        let mut fact = AllocationFact::default();
        assert!(!fact.bind(&mut current, &receipt, 5, &outcome));
        assert!(fact.bind(&mut current, &receipt, 4, &outcome));
        a.selected = false;
        assert!(fact.publish(false).is_none()); assert!(fact.pending());
        // Active publication needs no second null-target Select receipt.
        let published = fact.publish(true).unwrap();
        assert_eq!(published.session_path, "/sdk/a.jsonl");
        assert_eq!(published.session_id, "a");
        assert!(fact.publish(true).is_none());
        assert!(!fact.bind(&mut current, &receipt, 4, &outcome));
        let mut newer_entity = ConversationTarget::new_session("/other-project".into());
        assert!(!fact.bind(&mut newer_entity, &receipt, 4, &outcome));
        // Only a fresh actual-target Select reopens admission; no send is made.
        assert!(a.attempt.is_none()); assert!(!a.ready());
    }
    #[test]
    fn source_not_sent_releases_attempt_without_clearing_draft() {
        let draft = DraftReceipt { revision: 1, text: "A".into(), attachment_ids: vec![], reference_ids: vec![] };
        let receipt = send_receipt(draft.clone());
        let mut a = Admission { attempt: Some(receipt.clone()), ..Default::default() };
        let outcome = receipt.outcome(&json!({"phase":"not-sent", "target":receipt.target.wire(2)}));
        assert_eq!(outcome, SendOutcome::NotSent);
        assert!(!a.finish(&receipt, 4, &outcome, &draft));
        assert!(a.attempt.is_none());
    }
    #[test]
    fn native_commands_with_multiline_arguments_stay_local() {
        for value in [" /MODEL provider/id\nmore", "/plan", "/reload", "/stats"] { assert!(desktop_command(value)); }
        assert_eq!(desktop_command_name("\u{feff}/MODEL\u{feff}provider/id"), Some("model"));
        for retired in ["/agents", " \u{feff}/AGeNTS\tgoal", "/agents\nmore"] {
            assert!(desktop_command(retired));
            assert_eq!(desktop_command_name(retired), None);
        }
        assert!(!desktop_command("/agents-extra"));
        for value in ["/my-resource hello", "/model-extra", "/model/path", "/ model", "text /model"] {
            assert!(!desktop_command(value));
        }
    }
    #[test]
    fn snapshot_forwarding_requires_real_matching_target_and_producer() {
        let target = ConversationTarget::from(HistoryTarget { cwd: "/project".into(),
            session_path: "/sdk/a.jsonl".into(), session_id: "a".into() });
        let mut info = json!({"sessionFile":"/sdk/a.jsonl", "liveState":{
            "cwd":"/project", "sessionPath":"/sdk/a.jsonl", "backendId":"actual-backend"}});
        assert!(target.matches_snapshot(&info));
        assert!(!ConversationTarget::new_session("/project".into()).matches_snapshot(&info));
        info["liveState"]["sessionPath"] = json!("/sdk/b.jsonl");
        assert!(!target.matches_snapshot(&info));
        info["liveState"]["sessionPath"] = json!("/sdk/a.jsonl");
        info["liveState"]["backendId"] = Value::Null;
        assert!(!target.matches_snapshot(&info));
        assert!(target.history_target().is_some());
        assert!(ConversationTarget::new_session("/project".into()).history_target().is_none());
    }
    #[test]
    fn new_session_has_explicit_null_identity() {
        assert_eq!(ConversationTarget::new_session("/project".into()).wire(7),
            json!({"cwd":"/project","sessionPath":null,"sessionId":null,"selectionRevision":7}));
    }
}
