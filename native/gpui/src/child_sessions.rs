//! Window-owned, memory-only subagent views. No parent selection, SDK or editor operations.
use gpui::SharedString;
use pion_native_dev::{
    agent_wire::{Incoming, display_invalidated_domains},
    business_wire::{BusinessPanelState, BusinessScope},
    conversation_state::ConversationTarget,
    p4_tasks::{Child, child_session_view::ChildProjection},
    read_only_owner::{OwnerEvent, OwnerState, ReadOnlyOwner},
};
use serde_json::{Value, json};
use std::{cell::Cell, collections::HashMap, rc::Rc, time::Instant};

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) struct Key {
    pub parent: ConversationTarget,
    pub backend: String,
    pub id: String,
    runtime: String,
    call: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Label {
    pub key: Rc<Key>,
    pub name: SharedString,
    pub status: &'static str,
}

struct Entry {
    label: Label,
    child: Child,
}

impl Entry {
    fn parse(s: &Value, started: Instant) -> Option<Self> {
        let child = Child::parse(s, started)?;
        let parent = ConversationTarget {
            cwd: s["cwd"].as_str()?.into(), session_path: Some(s["parentSessionPath"].as_str()?.into()),
            session_id: Some(s["parentSessionId"].as_str()?.into()),
        };
        let key = Rc::new(Key { parent, backend: s["backendId"].as_str()?.into(), id: child.id.clone(),
            runtime: child.runtime.clone(), call: child.parent_tool_call.clone() });
        let status = match child.state.as_str() {
            "starting" => "启动中", "running" => "运行中", "cancelling" => "取消中",
            "completed" => "已完成", "failed" => "失败", _ => "已中止",
        };
        Some(Self { label: Label { key, name: child.name.clone().into(), status }, child })
    }
}

pub(crate) struct ChildSessions {
    wire: BusinessPanelState,
    dirty: bool,
    started: Instant,
    deadlines: HashMap<Rc<Key>, Instant>,
    pub labels: Rc<Vec<Label>>,
    pub selected: Option<Rc<Key>>,
    pub body: Option<ChildProjection>,
    pub failed: bool,
}

impl ChildSessions {
    pub fn new(epoch: u64, tickets: Rc<Cell<u64>>) -> Self {
        let mut wire = BusinessPanelState::new("tasks", tickets);
        wire.set_scope(BusinessScope { epoch, target: None, selection: 0, active: true });
        Self { wire, dirty: false, started: Instant::now(), deadlines: HashMap::new(), labels: Rc::default(),
            selected: None, body: None, failed: false }
    }

    #[cfg(test)]
    pub fn fixture(sessions: Value) -> Self {
        let mut view = Self::new(1, Rc::default());
        view.adopt(&json!({"readOnly":true,"sessions":sessions}), Instant::now()).unwrap();
        view
    }

    #[cfg(test)]
    pub fn show_fixture(&mut self, session: Value) {
        self.select(Some(self.labels[0].key.clone()));
        self.adopt(&json!({"readOnly":true, "sessions":[session], "session":session}), Instant::now()).unwrap();
    }

    pub fn selection(&self) -> u64 { self.wire.scope().selection }

    pub fn current(&self) -> Option<&Label> {
        let key = self.selected.as_ref()?;
        self.labels.iter().find(|row| row.key == *key)
    }

    pub fn select(&mut self, next: Option<Rc<Key>>) {
        if self.selected == next {
            self.dirty |= next.is_some() && self.failed;
            return;
        }
        if next.as_ref().is_some_and(|key| !self.labels.iter().any(|row| row.key == *key)) { return; }
        let mut scope = self.wire.scope().clone();
        scope.selection += 1;
        self.wire.set_scope(scope);
        self.dirty |= next.is_some() || self.wire.busy();
        self.selected = next;
        self.body = None;
        self.failed = false;
    }

    fn publish(&mut self, labels: Vec<Label>) {
        if *self.labels == labels { return; }
        self.labels = Rc::new(labels);
        if self.current().is_none() { self.select(None); }
    }

    fn adopt(&mut self, value: &Value, now: Instant) -> Option<()> {
        if value["readOnly"] != true { return None; }
        let mut entries = value["sessions"].as_array()?.iter().map(|s| Entry::parse(s, self.started))
            .collect::<Option<Vec<_>>>()?;
        self.deadlines = entries.iter_mut().filter_map(|entry| {
            let key = &entry.label.key;
            let deadline = self.deadlines.get(key).copied().into_iter().chain(entry.child.deadline).min()?;
            entry.child.deadline = Some(deadline);
            Some((key.clone(), deadline))
        }).collect();
        entries.retain(|e| e.child.deadline.is_none_or(|d| d > now));
        self.publish(entries.iter().map(|entry| entry.label.clone()).collect());
        if let Some(key) = &self.selected {
            let entry = entries.iter().find(|entry| entry.label.key == *key)?;
            if self.body.as_ref().is_none_or(|old| old.revision < entry.child.revision) {
                let scope = BusinessScope { target: Some(key.parent.clone()), ..self.wire.scope().clone() };
                self.body = Some(entry.child.projection(&scope, &key.backend, &value["session"])?);
            }
        }
        Some(())
    }

    pub fn observe(&mut self, event: &OwnerEvent) {
        match event {
            OwnerEvent::Domain(Incoming::Event { connection_epoch, channel, value, .. })
                if *connection_epoch == self.wire.scope().epoch && (channel == "pion:subagent-sessions"
                    || channel == "pion:display-invalidated" && display_invalidated_domains(value).is_some_and(|bits| bits & 128 != 0)) => {
                self.dirty = true;
            }
            OwnerEvent::Response(response) => {
                if let Some(reply) = self.wire.receive(response) && reply.current {
                    self.failed = reply.error || self.adopt(&reply.payload, Instant::now()).is_none();
                }
            }
            OwnerEvent::Rejected { ticket } if self.wire.busy() => {
                self.wire.rejected(*ticket);
                if !self.wire.busy() { self.failed = true; }
            }
            OwnerEvent::Closed { epoch } if *epoch == self.wire.scope().epoch => {
                self.wire.owner_closed(*epoch);
                self.deadlines.clear();
                self.publish(Vec::new());
            }
            _ => {}
        }
    }

    fn expire(&mut self, now: Instant) -> bool {
        if !self.deadlines.values().any(|d| *d <= now) { return false; }
        let before = self.labels.len();
        self.publish(self.labels.iter().filter(|row| self.deadlines.get(&row.key).is_none_or(|d| *d > now))
            .cloned().collect());
        // A list already in flight still carries the old remaining lifetime.
        if !self.wire.busy() { self.deadlines.retain(|_, d| *d > now); }
        before != self.labels.len()
    }

    pub fn tick(&mut self, owner: &mut ReadOnlyOwner, visible: bool) -> bool {
        let now = Instant::now();
        let expired = self.expire(now);
        if visible && self.dirty && !self.wire.busy() && owner.state() == OwnerState::Ready {
            let args = self.selected.as_ref().map_or_else(|| json!({}), |key| json!({
                "backendId": key.backend, "id": key.id, "runtimeId": key.runtime, "parentToolCallId": key.call,
                "revision": self.body.as_ref().map(|p| p.revision),
            }));
            if let Some(request) = self.wire.request("subagent.sidebar", args) {
                self.started = now;
                self.dirty = false;
                if owner.request(request.method, request.params, request.ticket).is_err() {
                    self.wire.rejected(request.ticket);
                    self.failed = true;
                    return true;
                }
            }
        }
        expired
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pion_native_dev::agent_wire::Response;
    use std::time::Duration;

    #[test]
    fn child_notifications_refresh_only_the_current_instance_and_never_extend_retention() {
        let child = json!({"id":"c","name":"Task","status":"running","revision":1,"truncated":false,
            "runtimeId":"r","backendId":"b","parentToolCallId":"t","parentSessionPath":"/p/s","parentSessionId":"s","cwd":"/p",
            "rows":[{"id":"1","kind":"assistant","text":"answer"}]});
        let mut state = ChildSessions::fixture(json!([child]));
        let event = |connection_epoch, channel: &str| OwnerEvent::Domain(Incoming::Event {
            connection_epoch, channel: channel.into(), sequence: 1, value: json!({"domains":128}),
        });
        state.observe(&event(2, "pion:subagent-sessions"));
        assert!(!state.dirty);
        state.observe(&event(1, "pion:subagent-sessions"));
        assert!(state.dirty);
        state.dirty = false;
        state.observe(&event(1, "pion:display-invalidated"));
        assert!(state.dirty);
        let key = state.labels[0].key.clone();
        state.select(Some(key.clone()));
        let flight = state.wire.request("subagent.sidebar", json!({})).unwrap();
        state.select(None);
        state.select(Some(key.clone()));
        assert!(state.wire.busy());
        state.observe(&OwnerEvent::Response(Response { connection_epoch: 1, ticket: flight.ticket, id: 1, method: flight.method,
            result: Ok(json!({"payload":{"readOnly":true,"sessions":[]}})) }));
        assert!(!state.wire.busy() && state.body.is_none() && state.current().is_some());
        state.show_fixture(child.clone());
        let mut end = child.clone();
        end["status"] = json!("completed");
        end["revision"] = json!(2);
        end["retentionRemainingMs"] = json!(500);
        let now = state.started;
        assert!(state.adopt(&json!({"readOnly":true,"sessions":[end],"session":child}), now).is_none());
        assert_eq!(state.body.as_ref().unwrap().revision, 1);
        state.started += Duration::from_millis(300);
        let list = json!({"readOnly":true,"sessions":[end],"session":end});
        state.adopt(&list, state.started).unwrap();
        assert_eq!(state.body.as_ref().unwrap().deadline, Some(now + Duration::from_millis(500)));
        let unchanged = state.body.as_ref().unwrap().rows.as_ptr();
        state.adopt(&json!({"readOnly":true,"sessions":[end]}), state.started).unwrap();
        assert_eq!(state.body.as_ref().unwrap().rows.as_ptr(), unchanged);

        let flight = state.wire.request("subagent.sidebar", json!({})).unwrap();
        let expired = now + Duration::from_millis(501);
        assert!(state.expire(expired));
        assert!(state.labels.is_empty() && state.selected.is_none() && state.body.is_none());
        state.wire.rejected(flight.ticket);
        state.adopt(&list, expired).unwrap();
        assert!(state.labels.is_empty(), "a late snapshot cannot revive the expired entry");
        state.observe(&OwnerEvent::Closed { epoch: 1 });
        assert!(state.deadlines.is_empty());
    }
}
