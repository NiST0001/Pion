//! G1 reading metadata coordination; the parent owns restore, user/geometry
//! gates, debounce timing, the shared owner pump and the shutdown barrier.
use std::cell::Cell;

use pion_native_dev::{
    agent_wire::{AgentMethod as Method, AgentMode},
    read_only_owner::{OwnerEvent, ReadOnlyOwner},
};
use serde::Deserialize;
use serde_json::{Value, json};

const SAFE_INTEGER: u64 = 9_007_199_254_740_991;
const INVALID: &str = "invalid reading metadata";

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ReadingTarget {
    pub cwd: String,
    pub session_path: String,
    pub selection_revision: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
pub enum ReadingReference {
    #[serde(rename = "legacy-user-anchor-v1")]
    LegacyUserAnchorV1,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ReadingPosition {
    pub entry_id: Option<String>,
    pub offset: f64,
    pub follow: bool,
    pub reference: Option<ReadingReference>,
}

fn text(value: &str, limit: usize) -> bool {
    !value.is_empty() && value.encode_utf16().count() <= limit && !value.chars().any(|c| c <= '\u{1f}')
}

impl ReadingTarget {
    fn valid(&self) -> bool {
        text(&self.cwd, 4096) && text(&self.session_path, 4096)
            && (1..=SAFE_INTEGER).contains(&self.selection_revision)
    }

    fn encode(&self) -> Value {
        json!({"cwd": self.cwd, "sessionPath": self.session_path, "selectionRevision": self.selection_revision})
    }

    pub fn get_params(&self) -> Result<Value, &'static str> {
        self.valid().then(|| json!({"target": self.encode()})).ok_or(INVALID)
    }

    pub fn set_params(&self, position: &ReadingPosition) -> Result<Value, &'static str> {
        (self.valid() && position.valid() && position.reference.is_none()).then(|| json!({
            "target": self.encode(),
            "position": {"entryId": position.entry_id, "offset": position.offset, "follow": position.follow}
        })).ok_or(INVALID)
    }
}

impl ReadingPosition {
    fn valid(&self) -> bool {
        self.entry_id.as_deref().map_or(self.follow, |id| text(id, 512))
            && (self.reference.is_none() || !self.follow)
            && self.offset.is_finite() && self.offset.abs() <= 10_000_000.
            && (self.offset != 0. || !self.offset.is_sign_negative())
    }
}

/// Strict schema over G1's already bounded, duplicate-key-checked JSON.
/// A present null position is a successful read of an absent record.
pub fn parse_reading_reply(value: &Value, expected: &ReadingTarget) -> Result<Option<ReadingPosition>, &'static str> {
    let fields = value.as_object().filter(|fields| fields.len() == 2).ok_or(INVALID)?;
    let target: ReadingTarget = serde_json::from_value(fields.get("target").ok_or(INVALID)?.clone()).map_err(|_| INVALID)?;
    if !target.valid() || &target != expected { return Err(INVALID); }
    let value = fields.get("position").ok_or(INVALID)?;
    if value.is_null() { return Ok(None); }
    // Serde Option alone also accepts missing fields or explicit null tags.
    let fields = value.as_object().ok_or(INVALID)?;
    if !fields.contains_key("entryId") || fields.get("reference").is_some_and(Value::is_null) {
        return Err(INVALID);
    }
    let position: ReadingPosition = serde_json::from_value(value.clone()).map_err(|_| INVALID)?;
    position.valid().then_some(Some(position)).ok_or(INVALID)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ReadingScope { epoch: u64, generation: u64 }

#[derive(Debug, PartialEq)]
pub struct ReadingEvent {
    pub scope: ReadingScope,
    pub ticket: u64,
    pub outcome: ReadingOutcome,
}

#[derive(Debug, PartialEq)]
pub enum ReadingOutcome { Loaded(Option<ReadingPosition>), Saved, SaveFailed(&'static str), Failed(&'static str) }

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ReadGate { Unread, Ready, Failed }
struct Active {
    scope: ReadingScope,
    target: ReadingTarget,
    gate: ReadGate,
    captured: Option<ReadingPosition>,
}

struct Pending {
    ticket: u64,
    scope: ReadingScope,
    target: ReadingTarget,
    write: Option<ReadingPosition>,
}
impl Pending {
    fn method(&self) -> Method {
        if self.write.is_some() { Method::ReadingSet } else { Method::ReadingGet }
    }
}

/// One instance per owner epoch; one actual slot shared by get/set, even across
/// scope changes. Only explicit parent calls can admit work.
pub struct BackendReading {
    epoch: u64,
    generation: u64,
    stopped: bool,
    active: Option<Active>,
    pending: Option<Pending>,
    unknown_write: Option<Pending>,
}

impl BackendReading {
    pub fn new(epoch: u64) -> Self {
        Self { epoch, generation: 0, stopped: epoch == 0, active: None, pending: None, unknown_write: None }
    }

    pub fn scope(&self) -> Option<ReadingScope> { self.active.as_ref().map(|active| active.scope) }
    pub fn is_pending(&self) -> bool { self.pending.is_some() }
    #[cfg(test)]
    fn write_pending(&self) -> bool { self.pending.as_ref().is_some_and(|p| p.write.is_some()) }
    #[cfg(test)]
    fn write_unknown(&self) -> bool { self.unknown_write.is_some() }

    /// Call after forwarding the owner's final poll batch, including any real
    /// Closed event. A remaining save has no reply path; keep its exact request
    /// as unknown and end only the wait. The owner retains its close result.
    pub fn observe_owner_close(&mut self, owner: &ReadOnlyOwner) -> bool {
        self.retire_wait_after_join(owner.connection_epoch(), owner.close_observed())
    }

    fn retire_wait_after_join(&mut self, epoch: u64, close_observed: bool) -> bool {
        if epoch != self.epoch || !close_observed { return false; }
        self.stopped = true;
        self.active = None;
        if let Some(write) = self.pending.take().filter(|p| p.write.is_some()) {
            self.unknown_write = Some(write);
        }
        true
    }

    /// Same target is idempotent. Pass None for hide/reset before re-entering
    /// the same target; same-selection history snapshots use refresh_scope.
    /// Retiring a scope drops only its UI intent.
    pub fn set_scope(&mut self, target: Option<ReadingTarget>) -> Result<Option<ReadingScope>, &'static str> {
        if self.stopped { return Ok(None); }
        if self.active.as_ref().map(|active| &active.target) == target.as_ref() { return Ok(self.scope()); }
        self.active = None;
        let Some(target) = target else { return Ok(None); };
        if !target.valid() { return Err(INVALID); }
        self.generation = self.generation.checked_add(1).ok_or("reading scope exhausted")?;
        let scope = ReadingScope { epoch: self.epoch, generation: self.generation };
        self.active = Some(Active { scope, target, gate: ReadGate::Unread, captured: None });
        Ok(Some(scope))
    }

    /// A new history snapshot under the exact same selection retires geometry,
    /// while preserving the original metadata read/write gate and actual slot.
    /// Pending metadata targets contain no history revision; their receipts may
    /// settle the renewed scope. Only an initial read failure disables writes.
    pub(crate) fn refresh_scope(&mut self, scope: ReadingScope)
        -> Result<Option<(ReadingScope, ReadGate)>, &'static str>
    {
        if self.stopped { return Ok(None); }
        let Some(active) = self.active.as_mut().filter(|active| active.scope == scope) else { return Ok(None); };
        self.generation = self.generation.checked_add(1).ok_or("reading scope exhausted")?;
        let fresh = ReadingScope { epoch: self.epoch, generation: self.generation };
        active.scope = fresh;
        active.captured = None;
        if let Some(pending) = self.pending.as_mut().filter(|pending| pending.scope == scope) {
            pending.scope = fresh;
        }
        Ok(Some((fresh, active.gate)))
    }

    /// Use the parent app's actual owner and shared last-issued ticket counter.
    /// An explicit call may reread a failed scope; only a successful read arms
    /// capture/save. Ok(None) means stale scope, busy slot, or a ready scope.
    pub fn request_get(&mut self, owner: &mut ReadOnlyOwner, tickets: &Cell<u64>, scope: ReadingScope)
        -> Result<Option<u64>, &'static str>
    {
        if self.pending.is_some() { return Ok(None); }
        let Some(active) = self.active.as_ref().filter(|active| active.scope == scope && !matches!(active.gate, ReadGate::Ready))
            else { return Ok(None); };
        self.submit(owner, tickets, scope, active.target.clone(), None).map(Some)
    }

    /// Parent calls only for an explicit user capture after its history/restore
    /// and geometry gates pass. Replaces the previous unsent snapshot.
    pub fn capture(&mut self, scope: ReadingScope, position: ReadingPosition) -> bool {
        let Some(active) = self.active.as_mut().filter(|a| a.scope == scope && matches!(a.gate, ReadGate::Ready))
            else { return false; };
        active.captured = (position.valid() && position.reference.is_none()).then_some(position);
        active.captured.is_some()
    }

    pub fn discard_capture(&mut self, scope: ReadingScope) {
        if let Some(active) = self.active.as_mut().filter(|a| a.scope == scope) { active.captured = None; }
    }

    /// Attempt only this receipt's captured snapshot. Call before switching,
    /// hiding or beginning owner shutdown. A busy slot defers a regular flush;
    /// retiring the scope afterward drops that deferred snapshot. Admission
    /// failure consumes the attempt, with no retry of that snapshot.
    pub fn flush(&mut self, owner: &mut ReadOnlyOwner, tickets: &Cell<u64>, scope: ReadingScope)
        -> Result<Option<u64>, &'static str>
    {
        if self.pending.is_some() { return Ok(None); }
        let Some(active) = self.active.as_mut().filter(|a| a.scope == scope && matches!(a.gate, ReadGate::Ready))
            else { return Ok(None); };
        let Some(position) = active.captured.take() else { return Ok(None); };
        let target = active.target.clone();
        self.submit(owner, tickets, scope, target, Some(position)).map(Some)
    }

    fn submit(&mut self, owner: &mut ReadOnlyOwner, tickets: &Cell<u64>, scope: ReadingScope,
        target: ReadingTarget, write: Option<ReadingPosition>) -> Result<u64, &'static str>
    {
        if owner.connection_epoch() != self.epoch || owner.mode() != AgentMode::Interactive {
            return Err("reading requires its interactive owner");
        }
        let params = match &write { Some(position) => target.set_params(position), None => target.get_params() }?;
        let ticket = tickets.get().checked_add(1).filter(|t| *t <= SAFE_INTEGER).ok_or("reading ticket exhausted")?;
        tickets.set(ticket);
        let pending = Pending { ticket, scope, target, write };
        owner.request(pending.method(), params, ticket)?;
        self.pending = Some(pending);
        Ok(ticket)
    }

    /// Forward the shared owner's events in order, including after UI retirement.
    /// Pass the source owner epoch (Rejected carries only the shared ticket).
    /// Owner shutdown may suppress replies. A clean Closed settles the slot;
    /// observe_owner_close handles a joined guardian without that receipt.
    pub fn handle_event(&mut self, owner_epoch: u64, event: &OwnerEvent) -> Option<ReadingEvent> {
        if owner_epoch != self.epoch { return None; }
        match event {
            OwnerEvent::Fault { epoch, .. } if *epoch == owner_epoch => {
                self.stopped = true;
                self.active = None;
                return None; // Unknown completion continues to occupy the slot.
            }
            OwnerEvent::Closed { epoch } if *epoch == owner_epoch => {
                self.stopped = true;
                self.active = None;
                self.pending = None; // Joined clean-close receipt.
                return None;
            }
            _ => {}
        }
        let pending = self.pending.as_ref()?;
        let result = match event {
            OwnerEvent::Response(reply) if reply.connection_epoch == owner_epoch && reply.ticket == pending.ticket
                && reply.method == pending.method() => reply.result.as_ref().map_err(|_| "reading RPC failed"),
            OwnerEvent::Rejected { ticket } if *ticket == pending.ticket => Err("reading RPC rejected"),
            _ => return None,
        };
        let pending = self.pending.take()?;
        let active = self.active.as_mut().filter(|a| a.scope == pending.scope && a.target == pending.target)?;
        let outcome = match (pending.write, result.and_then(|value| parse_reading_reply(value, &pending.target))) {
            (None, Ok(position)) => { active.gate = ReadGate::Ready; ReadingOutcome::Loaded(position) }
            (None, Err(error)) => {
                active.gate = ReadGate::Failed;
                active.captured = None;
                ReadingOutcome::Failed(error)
            }
            // A returned save settles only this attempt. The host store owns
            // any source or close failure; keep the successful read gate.
            (Some(expected), Ok(Some(position))) if expected == position => ReadingOutcome::Saved,
            (Some(_), Ok(_)) => ReadingOutcome::SaveFailed("reading write receipt mismatch"),
            (Some(_), Err(error)) => ReadingOutcome::SaveFailed(error),
        };
        Some(ReadingEvent { scope: pending.scope, ticket: pending.ticket, outcome })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pion_native_dev::agent_wire::Response;

    fn target() -> ReadingTarget {
        ReadingTarget { cwd: "/work".into(), session_path: "/sdk/session".into(), selection_revision: 1 }
    }

    #[test]
    fn strict_read_and_three_field_write() {
        let target = target();
        let mut reply = json!({"target": target.encode(), "position": {
            "entryId": "sdk-user", "offset": -1.25, "follow": false,
            "reference": "legacy-user-anchor-v1"
        }});
        let mut position = parse_reading_reply(&reply, &target).unwrap().unwrap();
        assert_eq!(position.reference, Some(ReadingReference::LegacyUserAnchorV1));
        assert!(target.set_params(&position).is_err());
        position.reference = None;
        assert_eq!(target.set_params(&position).unwrap()["position"],
            json!({"entryId": "sdk-user", "offset": -1.25, "follow": false}));
        reply["position"]["reference"] = Value::Null;
        assert!(parse_reading_reply(&reply, &target).is_err());
        reply["position"] = json!({"offset": 0, "follow": true});
        assert!(parse_reading_reply(&reply, &target).is_err());
    }

    #[test]
    fn read_gate_and_old_scope_settlement() {
        let mut reading = BackendReading::new(7);
        let target = target();
        let old = reading.set_scope(Some(target.clone())).unwrap().unwrap();
        let bottom = ReadingPosition { entry_id: None, offset: 0., follow: true, reference: None };
        assert!(!reading.capture(old, bottom.clone()));
        reading.pending = Some(Pending { ticket: 10, scope: old, target: target.clone(), write: None });
        reading.set_scope(None).unwrap();
        let current = reading.set_scope(Some(target.clone())).unwrap().unwrap();
        let response = |ticket| OwnerEvent::Response(Response {
            connection_epoch: 7, ticket, id: ticket, method: Method::ReadingGet,
            result: Ok(json!({"target": target.encode(), "position": null})),
        });
        assert!(reading.is_pending());
        assert!(reading.handle_event(99, &response(10)).is_none());
        assert!(reading.is_pending());
        assert!(reading.handle_event(7, &response(10)).is_none());
        assert!(!reading.is_pending());
        assert!(!reading.capture(current, bottom.clone()));
        reading.pending = Some(Pending { ticket: 11, scope: current, target: target.clone(), write: None });
        assert_eq!(reading.handle_event(7, &response(11)).unwrap().outcome, ReadingOutcome::Loaded(None));
        assert!(reading.capture(current, bottom.clone()));
        reading.pending = Some(Pending { ticket: 12, scope: current, target: target.clone(), write: Some(bottom.clone()) });
        reading.handle_event(7, &OwnerEvent::Fault { epoch: 7, code: "fault" });
        assert!(!reading.capture(current, bottom));
        assert!(reading.is_pending());
        reading.handle_event(7, &OwnerEvent::Closed { epoch: 7 });
        assert!(!reading.is_pending());
        assert!(!reading.write_unknown());
    }

    #[test]
    fn failed_read_allows_explicit_retry_without_arming_capture() {
        let mut reading = BackendReading::new(7);
        let target = target();
        let scope = reading.set_scope(Some(target.clone())).unwrap().unwrap();
        reading.pending = Some(Pending { ticket: 12, scope, target, write: None });
        assert!(matches!(reading.handle_event(7, &OwnerEvent::Rejected { ticket: 12 }).unwrap().outcome,
            ReadingOutcome::Failed(_)));
        assert!(!reading.is_pending());
        let (scope, gate) = reading.refresh_scope(scope).unwrap().unwrap();
        assert_eq!(gate, ReadGate::Failed);
        assert!(!reading.capture(scope, ReadingPosition { entry_id: None, offset: 0., follow: true, reference: None }));
        let mut owner = ReadOnlyOwner::new_interactive(7);
        let tickets = Cell::new(12);
        assert_eq!(reading.flush(&mut owner, &tickets, scope), Ok(None));
        assert_eq!(tickets.get(), 12);
        // A dormant owner rejects admission; the failed read still protects the source.
        assert_eq!(reading.request_get(&mut owner, &tickets, scope), Err("owner not ready"));
        assert_eq!(tickets.get(), 13);
        assert_eq!(reading.active.as_ref().unwrap().gate, ReadGate::Failed);
        assert_eq!(reading.flush(&mut owner, &tickets, scope), Ok(None));
        let target = reading.active.as_ref().unwrap().target.clone();
        reading.pending = Some(Pending { ticket: 14, scope, target: target.clone(), write: None });
        assert!(reading.request_get(&mut owner, &tickets, scope).unwrap().is_none());
        assert!(matches!(reading.handle_event(7, &OwnerEvent::Rejected { ticket: 14 }).unwrap().outcome,
            ReadingOutcome::Failed(_)));
        assert!(!reading.capture(scope, ReadingPosition { entry_id: None, offset: 0., follow: true, reference: None }));
        reading.pending = Some(Pending { ticket: 15, scope, target: target.clone(), write: None });
        assert_eq!(reading.handle_event(7, &OwnerEvent::Response(Response {
            connection_epoch: 7, ticket: 15, id: 15, method: Method::ReadingGet,
            result: Ok(json!({"target": target.encode(), "position": null})),
        })).unwrap().outcome, ReadingOutcome::Loaded(None));
        assert!(reading.capture(scope, ReadingPosition { entry_id: None, offset: 0., follow: true, reference: None }));
    }

    #[test]
    fn snapshot_refresh_keeps_read_gate_and_retires_old_capture() {
        let mut reading = BackendReading::new(7);
        let target = target();
        let old = reading.set_scope(Some(target.clone())).unwrap().unwrap();
        let position = ReadingPosition { entry_id: Some("sdk-user".into()), offset: -12., follow: false, reference: None };
        reading.pending = Some(Pending { ticket: 10, scope: old, target: target.clone(), write: None });
        let (fresh, gate) = reading.refresh_scope(old).unwrap().unwrap();
        assert_ne!(fresh, old);
        assert_eq!(gate, ReadGate::Unread);
        assert!(reading.is_pending());
        assert!(!reading.capture(fresh, position.clone()));
        let event = reading.handle_event(7, &OwnerEvent::Response(Response {
            connection_epoch: 7, ticket: 10, id: 10, method: Method::ReadingGet,
            result: Ok(json!({"target": target.encode(), "position": null})),
        })).unwrap();
        assert_eq!(event.scope, fresh);
        assert_eq!(event.outcome, ReadingOutcome::Loaded(None));
        assert!(!reading.capture(old, position.clone()));
        assert!(reading.capture(fresh, position.clone()));
        let (next, gate) = reading.refresh_scope(fresh).unwrap().unwrap();
        assert_eq!(gate, ReadGate::Ready);
        assert!(reading.active.as_ref().unwrap().captured.is_none());
        assert!(!reading.capture(fresh, position.clone()));
        assert!(reading.capture(next, position));
    }

    #[test]
    fn returned_save_failure_releases_slot_for_new_capture_without_replay() {
        let target = target();
        let position = ReadingPosition { entry_id: Some("sdk-user".into()), offset: -12., follow: false, reference: None };
        let mismatched = ReadingPosition { offset: -16., ..position.clone() };
        let receipt = |ticket, result| OwnerEvent::Response(Response {
            connection_epoch: 7, ticket, id: ticket, method: Method::ReadingSet, result,
        });
        for (reply, error) in [
            (OwnerEvent::Rejected { ticket: 12 }, "reading RPC rejected"),
            (receipt(12, Err("operation-failed".into())), "reading RPC failed"),
            (receipt(12, Ok(target.set_params(&mismatched).unwrap())), "reading write receipt mismatch"),
            (receipt(12, Ok(ReadingTarget { selection_revision: 2, ..target.clone() }.set_params(&position).unwrap())), INVALID),
        ] {
            let mut reading = BackendReading::new(7);
            let old = reading.set_scope(Some(target.clone())).unwrap().unwrap();
            reading.pending = Some(Pending { ticket: 11, scope: old, target: target.clone(), write: None });
            assert_eq!(reading.handle_event(7, &OwnerEvent::Response(Response {
                connection_epoch: 7, ticket: 11, id: 11, method: Method::ReadingGet,
                result: Ok(json!({"target": target.encode(), "position": null})),
            })).unwrap().outcome, ReadingOutcome::Loaded(None));
            reading.pending = Some(Pending { ticket: 12, scope: old, target: target.clone(), write: Some(position.clone()) });
            let (fresh, _) = reading.refresh_scope(old).unwrap().unwrap();
            let mut owner = ReadOnlyOwner::new_interactive(7);
            let tickets = Cell::new(12);
            assert!(reading.handle_event(7, &receipt(13, Err("operation-failed".into()))).is_none());
            assert!(reading.is_pending());
            assert_eq!(reading.flush(&mut owner, &tickets, fresh), Ok(None));
            let event = reading.handle_event(7, &reply).unwrap();
            assert_eq!(event.scope, fresh);
            assert_eq!(event.outcome, ReadingOutcome::SaveFailed(error));
            assert!(!reading.is_pending());
            assert_eq!(reading.request_get(&mut owner, &tickets, fresh), Ok(None));
            assert_eq!(reading.flush(&mut owner, &tickets, fresh), Ok(None));
            assert_eq!(tickets.get(), 12);
            assert!(reading.capture(fresh, ReadingPosition { offset: -20., ..position.clone() }));
            // A new capture reaches owner admission; the test owner is dormant.
            assert_eq!(reading.flush(&mut owner, &tickets, fresh), Err("owner not ready"));
            assert_eq!(tickets.get(), 13);
            assert_eq!(reading.flush(&mut owner, &tickets, fresh), Ok(None));
        }
    }

    #[test]
    fn fault_keeps_waiting_until_join_then_retains_unanswered_write() {
        let mut reading = BackendReading::new(7);
        let target = target();
        let scope = reading.set_scope(Some(target.clone())).unwrap().unwrap();
        let write = ReadingPosition { entry_id: None, offset: 0., follow: true, reference: None };
        reading.pending = Some(Pending { ticket: 12, scope, target: target.clone(), write: Some(write.clone()) });
        reading.set_scope(None).unwrap();
        assert!(reading.handle_event(7, &OwnerEvent::Fault { epoch: 7, code: "fault" }).is_none());
        assert!(!reading.observe_owner_close(&ReadOnlyOwner::new_interactive(7)));
        assert!(!reading.retire_wait_after_join(8, true));
        assert!(reading.write_pending());
        assert!(!reading.write_unknown());

        // Model observation after the guardian joined without emitting Closed.
        assert!(reading.retire_wait_after_join(7, true));
        assert!(reading.retire_wait_after_join(7, true));
        assert!(!reading.is_pending());
        assert!(!reading.write_pending());
        assert!(reading.write_unknown());
        let unknown = reading.unknown_write.as_ref().unwrap();
        assert_eq!((unknown.ticket, unknown.scope, &unknown.target, unknown.write.as_ref()),
            (12, scope, &target, Some(&write)));
        assert!(reading.handle_event(7, &OwnerEvent::Rejected { ticket: 12 }).is_none());
        assert!(reading.write_unknown());
        assert_eq!(reading.set_scope(Some(target)).unwrap(), None);
    }
}
