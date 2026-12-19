//! Keep the model picker bound to the same backend across first-send allocation.
use super::{DraftReceipt, OwnerEvent, Selection, SendAck, SendOutcome, Workspace};
use pion_native_dev::conversation_state::SendReceipt;

pub(super) enum DraftAuthorityRenewal {
    Waiting { bound: Selection, backend: Option<String> },
    Registering { bound: Selection, renewed: Selection, backend: String },
}

impl Workspace {
    pub(super) fn model_selection(&self) -> Option<&Selection> {
        // A confirmed local selection is sufficient for catalog browsing. Do
        // not gate this on draft CAS, trust, mode or an existing SDK backend.
        self.chat.selection().filter(|_| self.active && self.chat.draft_selection_ready())
    }

    pub(super) fn parked_model_selection(&self) -> Option<&Selection> {
        let Some(DraftAuthorityRenewal::Registering { bound, renewed, .. }) = &self.draft_authority_renewal else { return None; };
        (self.active && self.chat.allocated_draft_registration_pending(renewed)).then_some(bound)
    }

    fn handoff_model_projection(&mut self, from: &Selection, to: &Selection, backend: &str) -> bool {
        let observed = self.observed_model_backend(to).map(str::to_owned);
        if !self.models.handoff_selection(from, to, backend, observed.as_deref()) { return false; }
        if self.model_scope.as_ref() == Some(from) { self.model_scope = Some(to.clone()); }
        if let Some(command) = self.model_command.as_mut().filter(|cmd| &cmd.selection == from) {
            command.selection.clone_from(to);
        }
        true
    }

    fn handoff_send_allocation(&mut self, route: &str, receipt: &SendReceipt, backend: &str) -> Option<String> {
        let bound = self.model_selection().filter(|s| s.route == route && s.revision == receipt.selection)?.clone();
        let original = Selection { target: receipt.target.clone(), ..bound.clone() };
        self.handoff_model_projection(&original, &bound, backend).then(|| backend.to_owned())
    }

    pub(super) fn settle_send_draft(&mut self, route: &str, receipt: &SendReceipt, outcome: &SendOutcome,
        allocated_backend: Option<&str>, editor: Option<&DraftReceipt>,
    ) -> SendAck {
        let backend = allocated_backend.and_then(|id| self.handoff_send_allocation(route, receipt, id));
        let ack = self.drafts.acknowledge_send(route, receipt, outcome, editor);
        if matches!(ack, SendAck::ClearPending) {
            self.accepted_drafts.push((route.to_owned(), receipt.draft.clone()));
            if receipt.target.session_path.is_none() && let SendOutcome::Accepted(Some(target)) = outcome {
                self.consumed_drafts.insert(route.to_owned());
                self.draft_debounce.remove(route);
                if let Some(bound) = self.chat.selection().filter(|s| s.route == route && s.target == *target).cloned() {
                    self.draft_authority_renewal = Some(DraftAuthorityRenewal::Waiting { bound, backend });
                }
            }
        }
        ack
    }

    pub(super) fn advance_draft_authority_renewal(&mut self) -> bool {
        match self.draft_authority_renewal.take() {
            Some(DraftAuthorityRenewal::Waiting { bound, backend }) if self.chat.selection() == Some(&bound)
                && self.chat.selection_revision() == bound.revision => {
                if self.models.pending_at(bound.revision) {
                    self.draft_authority_renewal = Some(DraftAuthorityRenewal::Waiting { bound, backend });
                    return false;
                }
                if self.chat.renew_allocated_draft_authority(&bound.route, &bound.target).is_ok()
                    && let Some(backend) = backend
                    && let Some(renewed) = self.chat.selection().filter(|s| *s != &bound).cloned()
                {
                    self.draft_authority_renewal = Some(DraftAuthorityRenewal::Registering { bound, renewed, backend });
                }
                true
            }
            Some(renewal @ DraftAuthorityRenewal::Registering { .. }) => {
                self.draft_authority_renewal = Some(renewal);
                false
            }
            _ => false,
        }
    }

    pub(super) fn reconcile_draft_authority_renewal(&mut self) {
        let Some(DraftAuthorityRenewal::Registering { bound, renewed, backend }) = &self.draft_authority_renewal else { return; };
        if self.model_selection() == Some(renewed) {
            let (bound, renewed, backend) = (bound.clone(), renewed.clone(), backend.clone());
            self.draft_authority_renewal = None;
            self.handoff_model_projection(&bound, &renewed, &backend);
        } else if self.parked_model_selection().is_none() {
            self.draft_authority_renewal = None;
        }
    }

    pub(super) fn model_owner_event(&mut self, event: &OwnerEvent) {
        self.reconcile_draft_authority_renewal();
        let parked = self.parked_model_selection().is_some();
        if !parked { self.observe_models(); }
        let current = match &self.draft_authority_renewal {
            Some(DraftAuthorityRenewal::Registering { bound, .. }) if parked => Some(bound),
            _ => self.chat.selection().filter(|_| self.active && self.chat.draft_selection_ready()),
        };
        self.models.owner_event(event, current);
    }

    pub(super) fn model_action_selection(&self) -> Option<&Selection> {
        self.model_selection().filter(|selection| self.models.choice_backend(selection).is_some_and(|backend| {
                self.observed_model_backend(selection).is_none_or(|current| current == backend)
            }))
    }
}
