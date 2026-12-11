//! Lossy display hints resample the existing interaction caches, never actions.
use super::{App, InteractionKind, Method, Value, Workspace};

#[derive(Default)]
pub(super) struct InteractionRecovery {
    epoch: Option<u64>,
    slots: [SnapshotSlot; 2],
}

#[derive(Default)]
struct SnapshotSlot {
    ticket: Option<u64>,
    dirty_again: bool,
}

impl InteractionRecovery {
    pub(super) fn synchronize(&mut self, epoch: u64) {
        if self.epoch != Some(epoch) {
            self.epoch = Some(epoch);
            self.slots = Default::default();
        }
    }

    pub(super) fn retire(&mut self, epoch: u64) {
        if self.epoch == Some(epoch) { *self = Self::default(); }
    }

    pub(super) fn invalidate(&mut self, epoch: u64, domains: u8) {
        if self.epoch != Some(epoch) { return; }
        for (index, bit) in [2, 4].into_iter().enumerate() {
            if domains & bit != 0 { self.slots[index].dirty_again = true; }
        }
    }

    fn take_attempt(&mut self, index: usize) -> bool {
        let slot = &mut self.slots[index];
        slot.ticket.is_none() && std::mem::take(&mut slot.dirty_again)
    }

    fn started(&mut self, index: usize, ticket: u64) { self.slots[index].ticket = Some(ticket); }

    pub(super) fn settled(&mut self, ticket: u64) {
        for slot in &mut self.slots {
            if slot.ticket == Some(ticket) { slot.ticket = None; }
        }
    }
}

impl Workspace {
    pub(super) fn advance_cached_display_recovery(&mut self, images_visible: bool, cx: &mut App) {
        if let Some(view) = self.workbench().cloned()
            && view.read(cx).scope().epoch == self.chat.epoch()
        {
            let domains = self.cached_display_dirty & (16 | 32);
            self.cached_display_dirty &= !(16 | 32);
            view.update(cx, |pane, cx| pane.cached_display_invalidated(self.chat.epoch(), domains, cx));
        }
        if self.cached_display_dirty & 64 != 0 && images_visible
            && self.chat.interactive() && self.chat.panel_active() && self.chat.history().is_some()
            && let Some(selection) = self.chat.selection().cloned()
        {
            self.cached_display_dirty &= !64;
            // Reuse the existing generated-image hint handler. It clears queried
            // anchors; sync_tool_images issues generated.list with each actual
            // current binding and retains the real list/preview flights.
            let hint = pion_native_dev::read_only_owner::OwnerEvent::Domain(
                pion_native_dev::agent_wire::Incoming::Event {
                    connection_epoch: self.chat.epoch(), sequence: 0,
                    channel: "pion:native-generated-image".into(),
                    value: serde_json::json!({"target": selection.target.wire(selection.revision)}),
                });
            let _ = self.chat.handle_event_with_sidebar_open(hint, self.pending_sidebar_open.is_some());
        }
    }

    pub(super) fn advance_interaction_recovery(&mut self, cx: &mut App) {
        let tickets = self.chat.tickets();
        for (index, (kind, method)) in [(InteractionKind::Permissions, Method::Permissions),
            (InteractionKind::Questions, Method::Questions)].into_iter().enumerate() {
            if !self.interaction_recovery.take_attempt(index) { continue; }
            // Capture the original model revision before issuing the query.
            // Pushes and resolutions retire it through apply_snapshot's gate.
            let Some(receipt) = self.panel.update(cx, |view, _| view.snapshot_receipt(kind)) else { continue; };
            let Some(ticket) = tickets.get().checked_add(1) else { continue; };
            tickets.set(ticket);
            if self.owner.borrow_mut().read(method, Value::Null, ticket).is_ok() {
                self.interaction_recovery.started(index, ticket);
                self.snapshots.insert(ticket, receipt);
            }
            // Admission failure spends this hint; only a later hint requests more.
        }
    }
}

#[cfg(test)]
#[path = "display_recovery_tests.rs"]
mod tests;
