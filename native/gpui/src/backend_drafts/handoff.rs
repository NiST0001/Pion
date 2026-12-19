//! Source retirement and destination staging for move, copy and fork.
use super::*;

pub(super) struct StagedDestination {
    pub(super) editor: DraftReceipt,
    restore_after_ack: bool,
    pub(super) ack: Option<(u64, Value)>,
}

impl BackendDrafts {
    fn movable_source(&self, source: &Selection) -> Option<SourceId> {
        let id = source_id(source)?;
        let a = self.source(source)?;
        (self.pending.as_ref().is_none_or(|p| p.source != id) && a.sending.is_none() && a.accepted_clear.is_none()
            && a.journal.clear.is_none() && a.rewind.is_none()).then_some(id)
    }

    pub(crate) fn ready_to_move(&self, s: &Selection, editor: &DraftReceipt, allocated: bool) -> bool {
        // After first send, the old local journal and persisted source share one
        // editor. Only the persisted source owns its current text.
        self.movable_source(s).is_some() && self.editor_ready(s)
            && (allocated && s.target.session_path.is_none() || self.saved_exact(s, editor)
                || self.source(s).is_some_and(|a| !a.present && !a.journal.failed && editor.text.is_empty() && media_empty(editor)))
    }

    /// The source file and its editor have moved. Release just the old
    /// in-memory key so a later move back can stage that path again.
    pub(crate) fn retire_migrated_source(&mut self, source: &Selection) -> bool {
        let Some(id) = self.movable_source(source) else { return false; };
        self.sources.remove(&id);
        true
    }

    /// A session effect destination must have neither a cached editor (checked by
    /// Root) nor any journal authority already tracked by this owner.
    pub(crate) fn can_stage_destination(&self, s: &Selection) -> bool {
        !self.stopped && Self::scope(s).is_some() && self.original_local(s).is_none()
            && source_id(s).is_some_and(|id| !self.sources.contains_key(&id))
    }

    /// Only after the exact host Take and chat selection commit. The editor
    /// remains staged until the host acknowledges the applied revision.
    pub(crate) fn stage_destination(&mut self, s: &Selection, editor: DraftReceipt, ack: &Value, restore_after_ack: bool) -> bool {
        let args = &ack["args"];
        let target = s.target.wire(s.revision);
        let Some(ticket) = ack["intentRevision"].as_u64().filter(|n| (1..=SAFE).contains(n)) else { return false; };
        if !self.can_stage_destination(s) || ack["domain"] != "sessions" || ack["operation"] != "effect.ack"
            || ack["target"] != target || args["target"] != target || args["viewEpoch"] != self.epoch
            || !args["effectId"].as_str().is_some_and(|id| !id.is_empty()) || args["appliedReceipt"] != editor.revision
            || !(1..=SAFE).contains(&editor.revision)
            || args["draftRevision"].as_u64() != Some(editor.revision - 1) { return false; }
        let mut source = Source::new(s, key_for(s).unwrap());
        source.staged = Some(StagedDestination { editor, restore_after_ack, ack: Some((ticket, json!({
            "domain":"sessions", "operation":"effect.ack", "target":target, "intentRevision":ticket,
            "payload":{"phase":"acknowledged", "target":target, "effectId":args["effectId"], "appliedReceipt":args["appliedReceipt"]}
        }))) });
        self.sources.insert(source_id(s).unwrap(), source);
        true
    }

    /// The caller has settled this actual ACK flight; pass None for rejection
    /// or retired display. Copy/fork bind a fresh journal; a move can return to
    /// a path with a previous draft or a nonzero clear revision.
    pub(crate) fn finish_destination_ack(&mut self, s: &Selection, response: Option<&Response>) -> bool {
        let Some(a) = source_id(s).and_then(|id| self.sources.get_mut(&id)).filter(|a| &a.selection == s) else { return false; };
        let Some(stage) = a.staged.as_mut() else { return false; };
        let Some((ticket, expected)) = stage.ack.take() else { return false; };
        if !self.stopped && !a.journal.failed && response.is_some_and(|r| r.connection_epoch == self.epoch
            && r.ticket == ticket && r.method == Method::BusinessRequest && r.result.as_ref() == Ok(&expected)) {
            if stage.restore_after_ack { a.staged = None; }
            return true;
        }
        a.lock(CONFLICT);
        false
    }

    #[cfg(test)]
    pub fn transaction_pending(&self) -> bool {
        self.visible.as_ref().is_some_and(|selection| self.transaction_pending_for(selection))
    }
    pub(crate) fn transaction_pending_for(&self, selection: &Selection) -> bool {
        self.source(selection).is_some_and(|source| source.staged.is_some())
    }
}
