//! Queue take receipts, separate from the editor's permission to adopt them.
use super::{BackendChat, BackendEvent, Method, QueueRemoveTarget, Selection, Value, json};
use crate::draft_media::DraftMedia;
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum QueueEditRecovery { Restore(u64), Retry(u64) }

#[derive(Default)]
pub(super) struct QueueEdits {
    pending: Option<EditFlight>,
    parked: BTreeMap<u64, EditFlight>,
    unknown: Option<UnknownEdit>,
    parked_unknown: BTreeMap<u64, UnknownEdit>,
    retained: BTreeMap<u64, (QueueRemoveTarget, EditPayload)>,
    notice: Option<(&'static str, Selection)>,
}

struct EditFlight { ticket: u64, target: QueueRemoveTarget, recovery_of: Option<u64> }
struct UnknownEdit { initial_ticket: u64, target: QueueRemoveTarget }
struct EditPayload { text: String, media: DraftMedia }

enum EditReceipt { Edited(EditPayload, bool), Rejected, Unknown }

impl QueueEdits {
    pub(super) fn blocks_target(&self, target: &QueueRemoveTarget) -> bool {
        let same = |other: &QueueRemoveTarget| other.epoch == target.epoch
            && other.scope.target == target.scope.target && other.backend == target.backend && other.run_id == target.run_id;
        self.pending.iter().chain(self.parked.values()).any(|flight| same(&flight.target))
    }
}

impl UnknownEdit {
    fn retry_target(&self, initial_ticket: u64, epoch: u64, scope: &Selection, backend: Option<&str>) -> Option<QueueRemoveTarget> {
        (self.initial_ticket == initial_ticket && self.target.epoch == epoch
            && self.target.scope.target == scope.target && backend == Some(self.target.backend.as_str()))
            .then(|| QueueRemoveTarget { scope: scope.clone(), ..self.target.clone() })
    }
}

fn parse_payload(value: &Value) -> Option<EditPayload> {
    let text = value["text"].as_str()?;
    let attachments = DraftMedia::parse(&value["attachments"], &json!([]))?;
    let mut media = DraftMedia::default();
    // Reuse the Composer journal limits and keep the receipt array's order.
    (media.append(attachments, text) && (!text.is_empty() || !media.is_empty()))
        .then(|| EditPayload { text: text.to_owned(), media })
}

fn edit_receipt(target: &QueueRemoveTarget, value: Option<&Value>) -> EditReceipt {
    let unverified = EditReceipt::Unknown;
    let Some(value) = value else { return unverified; };
    let Some(publishable) = value["publishable"].as_bool() else { return unverified; };
    if value["target"] != target.scope.target.wire(target.scope.revision)
        || value["runId"].as_str() != Some(target.run_id.as_str()) { return unverified; }
    match (value["phase"].as_str(), value["errorCode"].as_str()) {
        (Some("edited"), None) if value.get("errorCode").is_none() => parse_payload(&value["payload"])
            .map_or(unverified, |payload| EditReceipt::Edited(payload, publishable)),
        // Only this matched host receipt proves the real edit lane has settled
        // with an original identity eligible for exact recovery.
        (Some("unknown"), Some("operation-unknown")) if value.get("payload").is_none() => EditReceipt::Unknown,
        (Some("rejected"), Some("scope-unverified" | "stale-owner")) if value.get("payload").is_none() => EditReceipt::Rejected,
        _ => unverified,
    }
}

impl BackendChat {
    pub fn current_queue_edit_pending(&self) -> bool {
        self.queue_edit.pending.iter().chain(self.queue_edit.parked.values()).any(|flight| self.selection() == Some(&flight.target.scope))
    }

    pub fn queue_edit_source_current(&self) -> bool {
        self.queue_edit.pending.iter().chain(self.queue_edit.parked.values()).any(|flight| self.selected_on_host() && self.current_queue_scope(&flight.target))
    }

    pub fn queue_edit_allowed(&self) -> bool {
        self.selected_on_host() && !self.runtime_rpc_in_flight()
    }

    pub fn edit_queued(&mut self, target: &QueueRemoveTarget) -> Result<u64, &'static str> {
        if !self.queue_edit_allowed() || self.queue_edit.blocks_target(target) || !self.current_queue_scope(target) {
            return Err("当前无法取回排队消息");
        }
        let path = self.session_path().ok_or("排队消息所属会话未确认")?;
        if self.queue_run_fenced(&target.scope.target, &target.run_id)
            || self.queue.run_status(path, &target.backend, &target.run_id) != Some((target.revision, true)) {
            return Err("排队消息来源已变更");
        }
        self.submit_queue_edit(target.clone(), None)
    }

    fn in_edit_session(&self, target: &QueueRemoveTarget) -> bool {
        target.epoch == self.epoch && self.selected_on_host()
            && self.selection().is_some_and(|s| s.target == target.scope.target)
    }

    fn retry_edit_target(&self, original: u64) -> Option<QueueRemoveTarget> {
        if !self.selected_on_host() || self.runtime_rpc_in_flight() { return None; }
        self.queue_edit.unknown.iter().chain(self.queue_edit.parked_unknown.values())
            .find(|unknown| unknown.initial_ticket == original)?
            .retry_target(original, self.epoch, self.selection()?, self.queue_backend())
    }

    pub fn retry_queue_edit(&mut self, original: u64) -> Result<u64, &'static str> {
        let target = self.retry_edit_target(original).ok_or("原排队取回归属尚未确认")?;
        self.submit_queue_edit(target, Some(original))
    }

    fn submit_queue_edit(&mut self, target: QueueRemoveTarget, recovery_of: Option<u64>) -> Result<u64, &'static str> {
        let ticket = self.request(Method::QueueEdit, target.params(), Some(target.scope.clone()))?;
        if let Some(old) = self.queue_edit.pending.take() { self.queue_edit.parked.insert(old.ticket, old); }
        self.queue_edit.pending = Some(EditFlight { ticket, target, recovery_of });
        self.queue_edit.notice = None;
        Ok(ticket)
    }

    pub fn queue_edit_recovery(&self) -> Option<QueueEditRecovery> {
        if self.runtime_rpc_in_flight() { return None; }
        if let Some((&ticket, _)) = self.queue_edit.retained.iter().find(|(_, (target, _))| self.in_edit_session(target)) {
            return Some(QueueEditRecovery::Restore(ticket));
        }
        self.queue_edit.unknown.iter().chain(self.queue_edit.parked_unknown.values()).find_map(|unknown|
            self.retry_edit_target(unknown.initial_ticket).map(|_| QueueEditRecovery::Retry(unknown.initial_ticket)))
    }

    pub fn queue_edit_notice(&self) -> Option<&'static str> {
        if self.queue_edit.retained.values().any(|(target, _)| self.in_edit_session(target)) {
            Some("排队内容已取回并保留 · 请在空草稿中恢复")
        } else if let Some(unknown) = self.queue_edit.unknown.iter().chain(self.queue_edit.parked_unknown.values())
            .find(|unknown| self.in_edit_session(&unknown.target)) {
            Some(if self.retry_edit_target(unknown.initial_ticket).is_some() {
                "取回结果未知 · 清空草稿后可核对原消息"
            } else { "原排队消息归属待确认 · 其他消息可继续操作" })
        } else {
            self.queue_edit.notice.as_ref().filter(|(_, s)| self.selection() == Some(s)).map(|(notice, _)| *notice)
        }
    }

    pub fn retained_queue_edit(&self, ticket: u64) -> Option<(&str, &DraftMedia)> {
        let (target, payload) = self.queue_edit.retained.get(&ticket)?;
        self.in_edit_session(target).then_some((&payload.text, &payload.media))
    }

    pub fn acknowledge_queue_edit(&mut self, ticket: u64) {
        if self.retained_queue_edit(ticket).is_some() { self.queue_edit.retained.remove(&ticket); }
    }

    pub(super) fn finish_queue_edit(&mut self, ticket: u64, value: Option<&Value>, current: bool, not_submitted: bool) -> BackendEvent {
        let mut publish = false;
        let parked = self.queue_edit.parked.remove(&ticket);
        let active = if parked.is_some() { std::mem::replace(&mut self.queue_edit.pending, parked) } else { None };
        if self.queue_edit.pending.as_ref().is_some_and(|p| p.ticket == ticket) {
            let EditFlight { target, recovery_of, .. } = self.queue_edit.pending.take().unwrap();
            let current = current && self.selected_on_host() && self.current_queue_scope(&target);
            let receipt = if not_submitted { EditReceipt::Rejected } else { edit_receipt(&target, value) };
            match receipt {
                EditReceipt::Edited(payload, publishable) => {
                    if let Some(original) = recovery_of {
                        if self.queue_edit.unknown.as_ref().is_some_and(|u| u.initial_ticket == original) {
                            self.queue_edit.unknown = None;
                        }
                        self.queue_edit.parked_unknown.remove(&original);
                    }
                    publish = current && publishable;
                    self.queue_edit.retained.insert(ticket, (target.clone(), payload));
                    self.fence_edited_row(target.clone());
                }
                EditReceipt::Rejected => {
                    if current { self.queue_edit.notice = Some(("排队取回未获确认 · 草稿保持原样", target.scope.clone())); }
                }
                EditReceipt::Unknown => {
                    if recovery_of.is_none() {
                        if let Some(old) = self.queue_edit.unknown.take() { self.queue_edit.parked_unknown.insert(old.initial_ticket, old); }
                        self.queue_edit.unknown = Some(UnknownEdit { initial_ticket: ticket, target: target.clone() });
                    }
                }
            }
            if !not_submitted && self.same_runtime(&target.scope.target)
                && self.queue_backend().is_none_or(|id| id == target.backend) {
                self.refresh_state_now();
            }
        }
        if let Some(active) = active { self.queue_edit.pending = Some(active); }
        BackendEvent::QueueEditFinished { ticket, publish }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::{ConversationTarget, ReadOnlyOwner, Rc, RefCell};

    fn target() -> QueueRemoveTarget {
        QueueRemoveTarget { epoch: 1, scope: Selection { route: "a".into(), revision: 7,
            target: ConversationTarget { cwd: "/work".into(), session_path: Some("/sdk/a.jsonl".into()),
                session_id: Some("a".into()) } }, backend: "backend-a".into(), revision: 2, run_id: "run-a".into() }
    }

    #[test]
    fn exact_unknown_recovery_keeps_original_queue_identity() {
        let target = target();
        let unknown = UnknownEdit { initial_ticket: 12, target: target.clone() };
        let mut selection = target.scope.clone();
        selection.revision += 2;
        let retry = unknown.retry_target(12, 1, &selection, Some("backend-a")).unwrap();
        assert_eq!(retry.params()["queue"], target.params()["queue"]);
        assert_eq!(retry.params()["target"], selection.target.wire(9));
        assert!(unknown.retry_target(13, 1, &selection, Some("backend-a")).is_none());
        assert!(unknown.retry_target(12, 2, &selection, Some("backend-a")).is_none());
        assert!(unknown.retry_target(12, 1, &selection, Some("backend-b")).is_none());
        assert!(unknown.retry_target(12, 1, &selection, None).is_none());
        selection.target.session_id = Some("b".into());
        assert!(unknown.retry_target(12, 1, &selection, Some("backend-a")).is_none());
        assert!(unknown.retry_target(12, 1, &target.scope, Some("backend-a")).is_some());
    }

    #[test]
    fn unresolved_edit_keeps_recovery_without_blocking_the_next_explicit_action() {
        let original = target();
        let mut edits = QueueEdits { unknown: Some(UnknownEdit { initial_ticket: 12, target: original.clone() }), ..Default::default() };
        assert!(!edits.blocks_target(&original));
        let mut other_run = original.clone();
        other_run.run_id = "run-b".into();
        assert!(!edits.blocks_target(&other_run));
        let mut other_session = original.clone();
        other_session.scope.target.session_id = Some("b".into());
        assert!(!edits.blocks_target(&other_session));
        edits.pending = Some(EditFlight { ticket: 13, target: original.clone(), recovery_of: Some(12) });
        assert!(edits.blocks_target(&original));
        assert!(!edits.blocks_target(&other_session));
    }

    #[test]
    fn verified_retired_payload_keeps_original_text_and_order() {
        let target = target();
        let ids = ["attachment-00000000-0000-4000-8000-000000000002", "attachment-00000000-0000-4000-8000-000000000001"];
        let images = ids.map(|id| json!({"id":id,"mimeType":"image/png","name":"same.png","width":1,"height":1,"byteLength":8}));
        let mut receipt = json!({"target":target.scope.target.wire(7), "runId":"run-a", "phase":"edited", "publishable":false,
            "payload":{"text":"  original\n", "attachments":images}});
        let EditReceipt::Edited(payload, false) = edit_receipt(&target, Some(&receipt)) else { panic!("valid receipt"); };
        assert_eq!(payload.text, "  original\n");
        assert_eq!(payload.media.attachment_ids(), ids.map(str::to_owned).to_vec());
        receipt["payload"]["futureMetadata"] = json!(true);
        assert!(matches!(edit_receipt(&target, Some(&receipt)), EditReceipt::Edited(_, false)));
        receipt["payload"]["attachments"][1] = receipt["payload"]["attachments"][0].clone();
        assert!(matches!(edit_receipt(&target, Some(&receipt)), EditReceipt::Unknown));
    }

    #[test]
    fn unverified_recovery_quarantines_the_original_ticket() {
        let mut chat = BackendChat::new(Rc::new(RefCell::new(ReadOnlyOwner::new_interactive(1))), "/work".into()).unwrap();
        let target = target();
        let unknown = json!({"target":target.scope.target.wire(7),"runId":"run-a","phase":"unknown",
            "errorCode":"operation-unknown","publishable":true});
        chat.queue_edit.pending = Some(EditFlight { ticket: 10, target: target.clone(), recovery_of: None });
        chat.finish_queue_edit(10, Some(&unknown), false, false);
        assert!(chat.queue_edit.unknown.as_ref().unwrap().retry_target(10, 1, &target.scope, Some("backend-a")).is_some());
        chat.queue_edit.pending = Some(EditFlight { ticket: 11, target: target.clone(), recovery_of: Some(10) });
        let mut wrong = unknown;
        wrong["runId"] = json!("run-b");
        chat.finish_queue_edit(11, Some(&wrong), false, false);
        let quarantine = chat.queue_edit.unknown.unwrap();
        assert_eq!(quarantine.initial_ticket, 10);
        assert_eq!(quarantine.target, target);
        assert!(quarantine.retry_target(10, 1, &target.scope, Some("backend-a")).is_some());
    }
}
