//! Local UUID deletion, including drafts known only from the directory listing.
use super::*;

pub(super) struct LocalDiscard { ticket: u64, key: DraftKey, route: String, cas: u64, present: bool }

impl BackendDrafts {
    pub(crate) fn discarding(&self, cwd: &str, route: &str) -> bool {
        self.discard.as_ref().is_some_and(|f| f.key.cwd == cwd && f.route == route)
    }

    pub(crate) fn discard_local(&mut self, owner: &mut ReadOnlyOwner, tickets: &Cell<u64>, cwd: &str,
        route: &str, listed_cas: Option<u64>) -> Result<(), &'static str>
    {
        if !self.owns_transport(owner) { return Err(NOT_DISPATCHED); }
        self.discard_local_via(tickets, cwd, route, listed_cas, |method, params, ticket| owner.request(method, params, ticket))
    }

    pub(super) fn discard_local_via(&mut self, tickets: &Cell<u64>, cwd: &str, route: &str, listed_cas: Option<u64>,
        dispatch: impl FnOnce(Method, Value, u64) -> Result<(), &'static str>) -> Result<(), &'static str>
    {
        if self.stopped || self.is_pending() { return Err(NOT_DISPATCHED); }
        let id = local_id(route).ok_or(INVALID)?;
        let key = DraftKey { cwd: cwd.to_owned(), session_path: None, session_id: None, local_draft_id: Some(id.to_owned()) };
        let source = self.sources.get(&SourceId::Local(id.to_owned()));
        if source.is_some_and(|s| s.journal.key.as_ref() != Some(&key) || s.sending.is_some()
            || s.accepted_clear.is_some() || s.journal.uncertain.is_some()) {
            return Err(NOT_DISPATCHED);
        }
        // Prefer live load/save facts, even if editor adoption was retired.
        // The initial listing is metadata-only; an unknown slot requires CAS 0.
        let (cas, present) = source.filter(|s| s.journal.loaded_target.is_some())
            .map_or((listed_cas.unwrap_or(0), listed_cas.is_some()), |s| (s.journal.revision, s.present));
        let params = json!({"key": key.wire(), "expectedRevision": cas});
        let method = Method::DraftsDiscardLocal;
        if !valid_params(method, &params) { return Err(INVALID); }
        let ticket = tickets.get().checked_add(1).filter(|t| *t <= SAFE).ok_or(NOT_DISPATCHED)?;
        tickets.set(ticket);
        dispatch(method, params, ticket)?;
        self.discard = Some(LocalDiscard { ticket, key, route: route.to_owned(), cas, present });
        Ok(())
    }

    pub(super) fn discard_event(&mut self, event: &OwnerEvent) -> Option<DraftEvent> {
        let f = self.discard.as_ref()?;
        let result = match event {
            OwnerEvent::Rejected { ticket } if *ticket == f.ticket => Err(NOT_DISPATCHED),
            OwnerEvent::Response(r) if r.connection_epoch == self.epoch && r.ticket == f.ticket && r.method == Method::DraftsDiscardLocal => {
                match &r.result {
                    Ok(value) if value.as_object().is_some_and(|o| o.len() == 3)
                        && DraftKey::parse(&value["key"]).as_ref() == Some(&f.key)
                        && value["present"] == false
                        && value["revision"].as_u64().is_some_and(|n| n <= SAFE && f.cas.checked_add(u64::from(f.present)) == Some(n)) => Ok(()),
                    Err(code) if code == "operation-busy" => Err(NOT_DISPATCHED),
                    _ => Err(UNKNOWN),
                }
            }
            _ => return None,
        };
        let f = self.discard.take().unwrap();
        if result.is_ok() {
            self.sources.remove(&SourceId::Local(f.key.local_draft_id.unwrap()));
            if self.visible.as_ref().is_some_and(|s| s.route == f.route && s.target.cwd == f.key.cwd) {
                self.visible = None;
            }
        }
        Some(DraftEvent::DiscardLocal { cwd: f.key.cwd, route: f.route, result })
    }
}
