//! Send receipts and exact-source journal clearing after acceptance.
use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SendAck { NotOurs, NotSent, ClearPending, Unknown }

pub(super) struct AcceptedClear {
    sent: SendReceipt,
    allocated: Option<ConversationTarget>,
}
impl AcceptedClear {
    fn wire_target(&self, source: &Selection, selection: Option<(&Selection, bool)>) -> Option<Value> {
        let Some(target) = &self.allocated else { return Some(source.target.wire(source.revision)); };
        if let Some((next, confirmed)) = selection.filter(|(next, _)| next.target == *target && next.revision > self.sent.selection) {
            // Node advances the accepted clear target before sending the ACK.
            // Wait for that exact ACK; the old revision might already be stale.
            return confirmed.then(|| target.wire(next.revision));
        }
        Some(target.wire(self.sent.selection))
    }
}

impl BackendDrafts {
    /// Send settlement is an editor advisory, independent of journal failures.
    pub(crate) fn send_unconfirmed(&self, s: &Selection) -> bool {
        self.source(s).or_else(|| self.original_local(s)).is_some_and(|a| a.send_unconfirmed)
    }

    /// Latest confirmed authority for each queued clear, including hidden routes.
    pub fn pending_clears(&self) -> Vec<Selection> {
        self.sources.values().filter(|a| !a.journal.failed && a.journal.clear.is_some())
            .map(|a| a.selection.clone()).collect()
    }

    pub fn can_send(&self, s: &Selection, draft: &DraftReceipt) -> bool {
        !self.stopped && !self.discarding(&s.target.cwd, &s.route) && self.visible.as_ref() == Some(s)
            && (!draft.text.trim().is_empty() || !media_empty(draft)) && self.source(s).is_some_and(|a| {
                a.staged.is_none() && a.editor_update.is_none() && a.sending.is_none()
            })
    }

    /// Gate plus synchronous dispatch, so no persistence operation can slip
    /// between admission and protection of the actual chat ticket. `dispatch`
    /// invokes normal chat Send with its additional idle/trust/mode gates.
    /// Autosave is best effort and never a prerequisite for dispatch.
    pub fn send(&mut self, s: &Selection, draft: &DraftReceipt,
        dispatch: impl FnOnce() -> Result<u64, &'static str>) -> Result<u64, &'static str>
    {
        if !self.can_send(s, draft) { return Err("draft not ready to send"); }
        let ticket = dispatch()?;
        let a = self.sources.get_mut(&source_id(s).unwrap()).unwrap();
        a.sending = Some(SendReceipt { ticket, epoch: self.epoch, selection: s.revision,
            target: s.target.clone(), draft: draft.clone() });
        Ok(ticket)
    }

    /// Forward the chat SendFinished original route/receipt/outcome. `editor`
    /// is the *original* cached entity's live, IME-free draft, even when hidden.
    /// Acceptance may clear only that unchanged original. A local first Send
    /// also requires the validated allocation from that exact Send receipt.
    /// Edits made during Send stay usable. An unconfirmed outcome leaves the
    /// draft and journal untouched; the matched response still drains the slot.
    pub fn acknowledge_send(&mut self, route: &str, sent: &SendReceipt, outcome: &SendOutcome,
        editor: Option<&DraftReceipt>) -> SendAck
    {
        let original = Selection { route: route.to_owned(), target: sent.target.clone(), revision: sent.selection };
        let Some(id) = source_id(&original) else { return SendAck::NotOurs; };
        let local = matches!(&id, SourceId::Local(_));
        let Some(a) = self.sources.get_mut(&id) else { return SendAck::NotOurs; };
        if a.selection.route != route || a.sending.as_ref() != Some(sent) { return SendAck::NotOurs; }
        a.sending = None;
        match outcome {
            SendOutcome::NotSent => SendAck::NotSent,
            SendOutcome::Accepted(actual) => {
                let target_matches = if local {
                    actual.as_ref().is_some_and(|t| t.cwd == sent.target.cwd && t.session_path.is_some()
                        && key_for(&Selection { target: t.clone(), ..original.clone() }).is_some())
                } else { actual.as_ref().is_none_or(|t| t == &sent.target) };
                if !target_matches {
                    a.send_unconfirmed = true;
                    return SendAck::Unknown;
                }
                a.send_unconfirmed = false;
                // The editor is reconciled immediately by Workspace using the
                // sent revision. New text and media retain their own revision.
                let _ = editor;
                let p = &mut a.journal;
                if a.accepted_clear.is_none() {
                    if p.loaded && !p.failed { p.clear = Some((p.key.clone().unwrap(), p.revision)); }
                    a.accepted_clear = Some(AcceptedClear { sent: sent.clone(), allocated: if local { actual.clone() } else { None } });
                }
                SendAck::ClearPending
            }
            SendOutcome::Unknown => {
                a.send_unconfirmed = true;
                SendAck::Unknown
            }
        }
    }

    /// A first Send may renew selection for the same allocated conversation.
    /// Only its confirmed revision replaces the clear target; the UUID/CAS
    /// and any already submitted flight stay on the original source.
    pub fn flush_clear(&mut self, owner: &mut ReadOnlyOwner, tickets: &Cell<u64>,
        s: &Selection, selection: Option<(&Selection, bool)>) -> Result<Option<u64>, &'static str>
    {
        let owned = self.owns_transport(owner);
        self.flush_clear_via(tickets, s, selection, |method, params, ticket| {
            if !owned { return Err("draft requires its interactive owner"); }
            owner.request(method, params, ticket)
        })
    }

    pub(super) fn flush_clear_via(&mut self, tickets: &Cell<u64>, s: &Selection, selection: Option<(&Selection, bool)>,
        dispatch: impl FnOnce(Method, Value, u64) -> Result<(), &'static str>) -> Result<Option<u64>, &'static str>
    {
        if self.is_pending() { return Ok(None); }
        let Some(a) = self.source(s) else { return Ok(None); };
        let Some(clear) = a.accepted_clear.as_ref().filter(|_| !a.journal.failed && a.journal.clear.is_some())
            else { return Ok(None); };
        let Some(target) = clear.wire_target(s, selection) else { return Ok(None); };
        self.submit_via(tickets, s, Method::DraftsClear, target, content(&clear.sent.draft), dispatch).map(Some)
    }
}
