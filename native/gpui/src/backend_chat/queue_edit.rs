//! Queue take receipts, separate from the editor's permission to adopt them.
use super::{BackendChat, BackendEvent, Method, QueueRemoveTarget, Selection, Value, json};
use crate::draft_media::DraftMedia;
use std::collections::BTreeMap;

const MAX_EDITS: usize = 8;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum QueueEditRecovery { Restore(u64), Retry(u64) }

#[derive(Default)]
pub(super) struct QueueEdits {
    pending: Option<EditFlight>,
    unknown: Option<UnknownEdit>,
    retained: BTreeMap<u64, (QueueRemoveTarget, EditPayload)>,
    notice: Option<(&'static str, Selection)>,
}

struct EditFlight { ticket: u64, target: QueueRemoveTarget, recovery_of: Option<u64> }
struct UnknownEdit { initial_ticket: u64, target: QueueRemoveTarget, retryable: bool }
struct EditPayload { text: String, media: DraftMedia }

enum EditReceipt { Edited(EditPayload, bool), Rejected, Unknown { retryable: bool } }

impl QueueEdits {
    pub(super) fn in_flight(&self) -> bool { self.pending.is_some() }
    pub(super) fn blocked(&self) -> bool { self.unknown.is_some() }
}

impl UnknownEdit {
    fn retry_target(&self, initial_ticket: u64, epoch: u64, scope: &Selection, backend: Option<&str>) -> Option<QueueRemoveTarget> {
        (self.retryable && self.initial_ticket == initial_ticket && self.target.epoch == epoch
            && self.target.scope.target == scope.target && backend == Some(self.target.backend.as_str()))
            .then(|| QueueRemoveTarget { scope: scope.clone(), ..self.target.clone() })
    }
}

fn parse_payload(value: &Value) -> Option<EditPayload> {
    if value.as_object()?.len() != 2 { return None; }
    let text = value["text"].as_str()?;
    let attachments = DraftMedia::parse(&value["attachments"], &json!([]))?;
    let mut media = DraftMedia::default();
    // Reuse the Composer journal limits and keep the receipt array's order.
    (media.append(attachments, text) && (!text.is_empty() || !media.is_empty()))
        .then(|| EditPayload { text: text.to_owned(), media })
}

fn edit_receipt(target: &QueueRemoveTarget, value: Option<&Value>) -> EditReceipt {
    let unverified = EditReceipt::Unknown { retryable: false };
    let Some(value) = value else { return unverified; };
    let Some(publishable) = value["publishable"].as_bool() else { return unverified; };
    if value["target"] != target.scope.target.wire(target.scope.revision)
        || value["runId"].as_str() != Some(target.run_id.as_str()) { return unverified; }
    if value.as_object().map(|v| v.len()) != Some(5) { return unverified; }
    match (value["phase"].as_str(), value["errorCode"].as_str()) {
        (Some("edited"), None) if value.get("errorCode").is_none() => parse_payload(&value["payload"])
            .map_or(unverified, |payload| EditReceipt::Edited(payload, publishable)),
        // Only this matched host receipt proves the real edit lane has settled
        // with an original identity eligible for exact recovery.
        (Some("unknown"), Some("operation-unknown")) if value.get("payload").is_none() => EditReceipt::Unknown { retryable: true },
        (Some("rejected"), Some("scope-unverified" | "stale-owner")) if value.get("payload").is_none() => EditReceipt::Rejected,
        _ => unverified,
    }
}

impl BackendChat {
    pub fn current_queue_edit_pending(&self) -> bool {
        self.queue_edit.pending.as_ref().is_some_and(|flight| self.selection() == Some(&flight.target.scope))
    }

    pub fn queue_edit_source_current(&self) -> bool {
        self.queue_edit.pending.as_ref().is_some_and(|flight| self.selected_on_host() && self.current_queue_scope(&flight.target))
    }

    pub fn queue_edit_allowed(&self) -> bool {
        self.selected_on_host() && !self.mutation_pending() && !self.queue_edit.blocked()
            && self.queue_edit.retained.len() < MAX_EDITS
            && !self.queue_edit.retained.values().any(|(target, _)| self.in_edit_session(target))
    }

    pub fn edit_queued(&mut self, target: &QueueRemoveTarget) -> Result<u64, &'static str> {
        if !self.queue_edit_allowed() || !self.current_queue_scope(target) {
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
        if !self.selected_on_host() || self.mutation_pending() { return None; }
        self.queue_edit.unknown.as_ref()?.retry_target(original, self.epoch, self.selection()?, self.queue_backend())
    }

    pub fn retry_queue_edit(&mut self, original: u64) -> Result<u64, &'static str> {
        let target = self.retry_edit_target(original).ok_or("原排队取回归属尚未确认")?;
        self.submit_queue_edit(target, Some(original))
    }

    fn submit_queue_edit(&mut self, target: QueueRemoveTarget, recovery_of: Option<u64>) -> Result<u64, &'static str> {
        let ticket = self.request(Method::QueueEdit, target.params(), Some(target.scope.clone()))?;
        self.queue_edit.pending = Some(EditFlight { ticket, target, recovery_of });
        self.queue_edit.notice = None;
        Ok(ticket)
    }

    pub fn queue_edit_recovery(&self) -> Option<QueueEditRecovery> {
        if self.mutation_pending() { return None; }
        if let Some((&ticket, _)) = self.queue_edit.retained.iter().find(|(_, (target, _))| self.in_edit_session(target)) {
            return Some(QueueEditRecovery::Restore(ticket));
        }
        let initial = self.queue_edit.unknown.as_ref()?.initial_ticket;
        self.retry_edit_target(initial).map(|_| QueueEditRecovery::Retry(initial))
    }

    pub fn queue_edit_notice(&self) -> Option<&'static str> {
        if self.queue_edit.retained.values().any(|(target, _)| self.in_edit_session(target)) {
            Some("排队内容已取回并保留 · 请在空草稿中恢复")
        } else if let Some(unknown) = &self.queue_edit.unknown {
            Some(if self.retry_edit_target(unknown.initial_ticket).is_some() {
                "取回结果未知 · 清空草稿后可核对原消息"
            } else { "排队取回归属待确认 · 队列操作已暂停" })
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
        if self.queue_edit.pending.as_ref().is_some_and(|p| p.ticket == ticket) {
            let EditFlight { target, recovery_of, .. } = self.queue_edit.pending.take().unwrap();
            let current = current && self.selected_on_host() && self.current_queue_scope(&target);
            let receipt = if not_submitted { EditReceipt::Rejected } else { edit_receipt(&target, value) };
            match receipt {
                EditReceipt::Edited(payload, publishable) => {
                    if let Some(original) = recovery_of {
                        debug_assert_eq!(self.queue_edit.unknown.as_ref().map(|u| u.initial_ticket), Some(original));
                        self.queue_edit.unknown = None;
                    }
                    publish = current && publishable;
                    self.queue_edit.retained.insert(ticket, (target.clone(), payload));
                    self.fence_edited_row(target.clone());
                }
                EditReceipt::Rejected => {
                    if current { self.queue_edit.notice = Some(("排队取回未获确认 · 草稿保持原样", target.scope.clone())); }
                }
                EditReceipt::Unknown { retryable } => {
                    if recovery_of.is_none() {
                        self.queue_edit.unknown = Some(UnknownEdit { initial_ticket: ticket, target: target.clone(), retryable });
                    } else if !retryable && let Some(original) = &mut self.queue_edit.unknown {
                        // A transport/malformed recovery reply cannot establish that the lane is safe to retry again.
                        original.retryable = false;
                    }
                }
            }
            if !not_submitted && self.same_runtime(&target.scope.target)
                && self.queue_backend().is_none_or(|id| id == target.backend) {
                self.refresh_state_now();
            }
        }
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
        let mut unknown = UnknownEdit { initial_ticket: 12, target: target.clone(), retryable: true };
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
        unknown.retryable = false;
        assert!(unknown.retry_target(12, 1, &target.scope, Some("backend-a")).is_none());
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
        receipt["payload"]["attachments"][1] = receipt["payload"]["attachments"][0].clone();
        assert!(matches!(edit_receipt(&target, Some(&receipt)), EditReceipt::Unknown { retryable: false }));
    }

    #[test]
    fn unverified_recovery_quarantines_the_original_ticket() {
        let mut chat = BackendChat::new(Rc::new(RefCell::new(ReadOnlyOwner::new_interactive(1))), "/work".into()).unwrap();
        let target = target();
        let unknown = json!({"target":target.scope.target.wire(7),"runId":"run-a","phase":"unknown",
            "errorCode":"operation-unknown","publishable":true});
        chat.queue_edit.pending = Some(EditFlight { ticket: 10, target: target.clone(), recovery_of: None });
        chat.finish_queue_edit(10, Some(&unknown), false, false);
        assert!(chat.queue_edit.unknown.as_ref().unwrap().retryable);
        chat.queue_edit.pending = Some(EditFlight { ticket: 11, target: target.clone(), recovery_of: Some(10) });
        let mut wrong = unknown;
        wrong["runId"] = json!("run-b");
        chat.finish_queue_edit(11, Some(&wrong), false, false);
        let quarantine = chat.queue_edit.unknown.unwrap();
        assert_eq!(quarantine.initial_ticket, 10);
        assert_eq!(quarantine.target, target);
        assert!(!quarantine.retryable);
    }
}
