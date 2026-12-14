//! One metadata snapshot per interactive workspace owner. The workspace owns
//! transport polling, row adoption, and any later user-initiated selection.
use std::{cell::Cell, collections::BTreeMap};

use pion_native_dev::{
    agent_wire::{AgentMethod, AgentMode},
    draft_persistence::ListPages,
    read_only_owner::{OwnerEvent, OwnerState, ReadOnlyOwner},
};
use serde_json::{Value, json};

const INVALID: &str = "invalid draft catalog page";

type Outcome = Result<Vec<String>, &'static str>;

#[derive(Default)]
struct Snapshot {
    validator: ListPages,
    cursor: Option<String>,
    routes: Vec<String>,
    revisions: BTreeMap<String, u64>,
}

impl Snapshot {
    fn accept(&mut self, cwd: &str, value: &Value) -> Result<(), &'static str> {
        let rows = value["drafts"].as_array().ok_or(INVALID)?;
        let (keys, next) = self.validator.accept(value).ok_or(INVALID)?;
        // ListPages verifies UUID v4, exclusive local/persisted identity, and
        // global key uniqueness. Exact cwd makes each admitted UUID unique here.
        for (key, row) in keys.into_iter().zip(rows) {
            if key.cwd != cwd { continue; }
            if let Some(id) = key.local_draft_id {
                let route = format!("local-draft:{id}");
                self.revisions.insert(route.clone(), row["revision"].as_u64().ok_or(INVALID)?);
                self.routes.push(route);
            }
        }
        self.cursor = next;
        Ok(())
    }
}

struct PageReceipt {
    ticket: u64,
    cursor: Option<String>,
}

impl PageReceipt {
    fn params(&self) -> Value {
        self.cursor.as_ref().map_or(Value::Null, |cursor| json!({ "cursor": cursor }))
    }
}

pub struct DraftCatalog {
    epoch: u64,
    cwd: String,
    snapshot: Option<Snapshot>,
    pending: Option<PageReceipt>,
    refresh_after_pending: bool,
    revisions: BTreeMap<String, u64>,
}

impl DraftCatalog {
    /// Construct once per actual owner, using its fixed workspace cwd and epoch.
    pub fn new(epoch: u64, cwd: String) -> Self {
        Self { epoch, cwd, snapshot: Some(Snapshot::default()), pending: None, refresh_after_pending: false, revisions: BTreeMap::new() }
    }

    pub(crate) fn cwd(&self) -> &str { &self.cwd }

    pub(crate) fn revision(&self, cwd: &str, route: &str) -> Option<u64> {
        if cwd != self.cwd { return None; }
        self.revisions.get(route).copied()
    }

    /// Explicit refresh/new directory intent. Keep the adopted directory until
    /// a complete replacement arrives, and let an old wire request settle first.
    pub fn refresh(&mut self) {
        self.refresh_after_pending = self.pending.is_some();
        self.snapshot = if self.refresh_after_pending { None } else { Some(Snapshot::default()) };
    }

    fn settle_page(&mut self) -> bool {
        self.pending = None;
        if !self.refresh_after_pending { return false; }
        self.refresh_after_pending = false;
        self.snapshot = Some(Snapshot::default());
        true
    }

    /// Drive after forwarding the current batch of owner events. At most one
    /// request is admitted per tick; use the same ticket counter as other lanes.
    /// A synchronous submission failure is returned once and ends the scan.
    pub fn tick(&mut self, owner: &mut ReadOnlyOwner, tickets: &Cell<u64>) -> Result<Option<u64>, &'static str> {
        if owner.connection_epoch() != self.epoch || owner.mode() != AgentMode::Interactive {
            return Ok(None);
        }
        match owner.state() {
            OwnerState::Ready => (),
            OwnerState::Dormant | OwnerState::Connecting => return Ok(None),
            _ => { self.retire(); return Ok(None); }
        }
        if self.pending.is_some() { return Ok(None); }
        let Some(snapshot) = self.snapshot.as_mut() else { return Ok(None); };
        let Some(ticket) = tickets.get().checked_add(1).filter(|ticket| *ticket <= crate::agent_wire::SAFE_INTEGER) else {
            self.retire();
            return Err("draft catalog ticket space exhausted");
        };
        tickets.set(ticket);
        let receipt = PageReceipt { ticket, cursor: snapshot.cursor.take() };
        if let Err(error) = owner.request(AgentMethod::DraftsList, receipt.params(), ticket) {
            self.retire();
            return Err(error);
        }
        self.pending = Some(receipt);
        Ok(Some(ticket))
    }

    /// Forward events from the same owner (including events without an embedded
    /// epoch). Success returns the entire ordered route list once, even if empty.
    pub fn handle_event(&mut self, owner_epoch: u64, event: &OwnerEvent) -> Option<Result<Vec<String>, &'static str>> {
        if owner_epoch != self.epoch { return None; }
        match event {
            OwnerEvent::Fault { epoch, .. } if *epoch == self.epoch => {
                let scanning = self.snapshot.is_some();
                self.retire();
                scanning.then_some(Err("draft catalog owner fault"))
            }
            OwnerEvent::Closed { epoch } if *epoch == self.epoch => {
                self.retire();
                self.pending = None;
                None
            }
            OwnerEvent::Rejected { ticket } if self.owns_ticket(*ticket) => {
                if self.settle_page() { return None; }
                self.snapshot.take().map(|_| Err("draft catalog request rejected"))
            }
            OwnerEvent::Response(reply) if reply.connection_epoch == self.epoch
                && reply.method == AgentMethod::DraftsList && self.owns_ticket(reply.ticket) => {
                if self.settle_page() { return None; }
                let mut snapshot = self.snapshot.take()?;
                let result: Outcome = match &reply.result {
                    Ok(value) => match snapshot.accept(&self.cwd, value) {
                        Ok(()) if snapshot.cursor.is_some() => {
                            self.snapshot = Some(snapshot);
                            return None;
                        }
                        Ok(()) => {
                            self.revisions = snapshot.revisions;
                            Ok(snapshot.routes)
                        },
                        Err(error) => Err(error),
                    },
                    Err(_) => Err("draft catalog request failed"),
                };
                Some(result)
            }
            _ => None,
        }
    }

    fn owns_ticket(&self, ticket: u64) -> bool {
        self.pending.as_ref().is_some_and(|receipt| receipt.ticket == ticket)
    }

    /// Stop admission/publication before shutdown. A submitted page still holds
    /// its receipt until exact response/rejection or matching actual Closed.
    pub fn retire(&mut self) {
        self.snapshot = None;
        self.refresh_after_pending = false;
    }

    #[cfg(test)]
    fn is_pending(&self) -> bool { self.pending.is_some() }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pion_native_dev::agent_wire::Response;

    const FIRST: &str = "d80d353f-08d4-44f4-9c17-06f376b33c45";
    const SECOND: &str = "d80d353f-08d4-44f4-9c17-06f376b33c46";

    fn row(cwd: &str, id: &str) -> Value {
        json!({"key":{"cwd":cwd,"sessionPath":null,"sessionId":null,"localDraftId":id},
            "revision":1,"present":true})
    }

    fn reply(ticket: u64, value: Value) -> OwnerEvent {
        OwnerEvent::Response(Response { connection_epoch: 7, ticket, id: ticket,
            method: AgentMethod::DraftsList, result: Ok(value) })
    }

    #[test]
    fn only_the_final_exact_page_publishes_routes_once() {
        let mut catalog = DraftCatalog::new(7, "/work".into());
        catalog.pending = Some(PageReceipt { ticket: 23, cursor: None });
        let first = reply(23, json!({"drafts":[row("/work", FIRST), row("/work/", FIRST)],
            "nextCursor":format!("draft-list-{FIRST}")}));
        assert_eq!(catalog.handle_event(8, &first), None);
        assert!(catalog.is_pending());
        assert_eq!(catalog.handle_event(7, &first), None);
        assert_eq!(catalog.revision("/work", &format!("local-draft:{FIRST}")), None);
        let cursor = catalog.snapshot.as_mut().unwrap().cursor.take();
        catalog.pending = Some(PageReceipt { ticket: 25, cursor });
        assert_eq!(catalog.handle_event(7, &first), None);
        let final_page = reply(25, json!({"drafts":[row("/work", SECOND)], "nextCursor":null}));
        assert_eq!(catalog.handle_event(7, &final_page), Some(Ok(vec![
            format!("local-draft:{FIRST}"), format!("local-draft:{SECOND}"),
        ])));
        assert_eq!(catalog.revision("/work", &format!("local-draft:{FIRST}")), Some(1));
        assert_eq!(catalog.revision("/work/", &format!("local-draft:{FIRST}")), None);
        assert_eq!(catalog.handle_event(7, &final_page), None);
    }

    #[test]
    fn failed_page_keeps_old_directory_until_explicit_refresh_completes() {
        let mut catalog = DraftCatalog::new(7, "/work".into());
        let route = format!("local-draft:{FIRST}");
        catalog.revisions.insert(route.clone(), 3);
        catalog.pending = Some(PageReceipt { ticket: 23, cursor: None });
        assert!(matches!(catalog.handle_event(7, &reply(23, json!({}))), Some(Err(_))));
        assert!(catalog.snapshot.is_none(), "ticks have no scan to retry");
        assert_eq!(catalog.revision("/work", &route), Some(3));
        catalog.refresh();
        catalog.pending = Some(PageReceipt { ticket: 24, cursor: None });
        catalog.refresh();
        assert!(catalog.is_pending());
        assert!(catalog.snapshot.is_none());
        assert_eq!(catalog.handle_event(7, &reply(23, json!({}))), None);
        assert!(catalog.is_pending());
        assert_eq!(catalog.handle_event(7, &reply(24, json!({}))), None);
        assert!(catalog.snapshot.is_some());
        catalog.pending = Some(PageReceipt { ticket: 25, cursor: None });
        assert_eq!(catalog.handle_event(7, &reply(25, json!({"drafts":[row("/work", SECOND)], "nextCursor":null}))),
            Some(Ok(vec![format!("local-draft:{SECOND}")])));
        assert_eq!(catalog.revision("/work", &route), None);
    }

    #[test]
    fn fault_retires_publication_but_only_matching_close_releases_an_unanswered_page() {
        let mut catalog = DraftCatalog::new(7, "/work".into());
        catalog.pending = Some(PageReceipt { ticket: 23, cursor: None });
        assert!(matches!(catalog.handle_event(7, &OwnerEvent::Fault { epoch: 7, code: "fault" }), Some(Err(_))));
        assert_eq!(catalog.handle_event(7, &OwnerEvent::Closed { epoch: 8 }), None);
        assert!(catalog.is_pending());
        assert_eq!(catalog.handle_event(7, &OwnerEvent::Closed { epoch: 7 }), None);
        assert!(!catalog.is_pending());
        assert_eq!(catalog.handle_event(7, &reply(23, json!({"drafts":[], "nextCursor":null}))), None);
    }
}
