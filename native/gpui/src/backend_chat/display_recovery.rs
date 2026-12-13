//! Bounded owner-wide display resampling. A hint changes no runtime eligibility.
use super::{BackendChat, Method, Value};

impl BackendChat {
    /// Coalesce model hints behind the real State flight. The old reply can
    /// predate the new level; keep the last confirmed display until adoption.
    pub(super) fn request_status_sample(&mut self) {
        self.state_ticket = None;
        self.status_dirty = true;
    }

    pub(super) fn advance_display_recovery(&mut self) {
        if self.closing {
            self.display_dirty_again = false;
            self.display_history_dirty = false;
            return;
        }
        if !(self.display_dirty_again || self.status_dirty) || !self.selected_on_host()
            // state_ticket is only the adoption fence. Older scopes still own
            // real wire requests after that fence has retired.
            || self.pending.values().any(|pending| pending.method == Method::State) { return; }
        let refresh_history = std::mem::take(&mut self.display_dirty_again);
        self.status_dirty = false;
        // Reuse the ordinary scoped adoption gate without invalidating pinned
        // runtime/idle/mode or removing the visible transcript and rail.
        match self.request(Method::State, Value::Null, self.selected.clone()) {
            Ok(ticket) => {
                self.state_ticket = Some(ticket);
                self.display_state_ticket = Some(ticket);
                self.display_history_dirty |= refresh_history;
            }
            Err(error) => { self.error.get_or_insert(error); }
        }
        // Failure consumes this hint. Only a newer hint can ask for another read.
    }

    pub(crate) fn has_display_history_refresh(&self) -> bool {
        self.display_history_dirty && !self.closing && self.selected_on_host()
    }

    /// Workspace owns measured placement. Consume once before its ordinary
    /// anchored Refresh, retaining the old body/index while that read settles.
    /// Never invalidate_source on the hint: it retires the rail's index ticket.
    pub(crate) fn take_display_history_refresh(&mut self) -> bool {
        if !self.has_display_history_refresh()
            || !self.history().is_some_and(|history| history.loaded() && !history.pending()) { return false; }
        self.display_history_dirty = false;
        true
    }
}

#[cfg(test)]
#[path = "display_recovery_tests.rs"]
mod tests;
