//! Glass history intents. The original owner and HistoryBrowser retain the
//! actual read slot and validate the selected branch, page, and SDK identities.
use super::{App, Entity, HistoryAction, HistoryEdge, HistoryPlacement, MainView, PageFlight, Workspace};
use crate::{chat_view::{HistoryEdgeInput, HistoryReadingGesture, history_rail}, reading_session::PageStep};
use pion_native_dev::{chat_state::{EntryId, Role}, history_browser::HistoryBrowser, history_index::HistoryIndex};
use std::{cell::RefCell, rc::Rc, sync::Arc};

#[derive(Default)]
pub(super) struct HistoryNavigation {
    selection: Option<u64>,
    pub(super) index_attempt: Option<(u64, u64, String)>,
    active: Option<(u64, history_rail::ActiveEntry)>,
    cache: RefCell<Option<RailIndex>>,
    jump: Rc<RefCell<Option<history_rail::Jump>>>,
    index_read: Option<(u64, u64, HistoryReadingGesture)>,
    // Already validated explicit SDK intent; never starts a read on its own.
    deferred_jump: Option<history_rail::Jump>,
}

struct RailIndex {
    ticket: u64,
    display_ticket: u64,
    index: Arc<HistoryIndex>,
}

#[derive(Default)]
pub(super) enum PageGuard {
    #[default]
    Explicit,
    Edge(HistoryEdgeInput, PageStep),
    Jump(HistoryReadingGesture),
    // Local complete-branch jumps own an SDK target, not a sampled scroll offset.
    CompleteJump { gesture: HistoryReadingGesture, ticket: u64 },
    Bottom(HistoryReadingGesture),
}

impl PageGuard {
    pub(super) fn is_bottom(&self) -> bool { matches!(self, Self::Bottom(_)) }

    pub(super) fn is_complete_jump(&self) -> bool { matches!(self, Self::CompleteJump { .. }) }

    fn accepts_jump(&self, complete: bool) -> bool { complete && self.is_complete_jump() }

    fn reading_current(&self, current: Option<HistoryReadingGesture>) -> bool {
        match self {
            Self::Jump(gesture) | Self::Bottom(gesture) | Self::CompleteJump { gesture, .. } => current == Some(*gesture),
            _ => false,
        }
    }

    pub(super) fn complete_jump_current(&self, browser: Option<&HistoryBrowser>, placement: &HistoryPlacement) -> bool {
        let Self::CompleteJump { ticket, .. } = self else { return false; };
        let HistoryPlacement::Jump { entry_id } = placement else { return false; };
        let Some(browser) = browser.filter(|browser| browser.is_complete_mode() && browser.navigation_index_ticket() == Some(*ticket))
            else { return false; };
        // Context and Full share the root. A completed-read ticket is absent
        // during Context, so requiring one would retire its first valid click.
        // The complete index contains unique SDK users. Its physical position lookup
        // avoids scanning the full body; placement verifies the published user row.
        browser.navigation_index().and_then(|index| index.landmarks.iter().find(|mark| mark.entry_id == *entry_id))
            .is_some_and(|mark| if browser.loaded() {
                browser.physical_position(entry_id) == Some(mark.entry_index)
            } else { browser.context_user_anchor(entry_id) })
    }

    pub(super) fn fill_edge(&self, browser: &HistoryBrowser) -> Option<&HistoryEdgeInput> {
        let Self::Edge(input, step) = self else { return None; };
        let more = match input.edge {
            HistoryEdge::Top => browser.can_older(),
            HistoryEdge::Bottom => browser.can_newer(),
        };
        (more && input.anchor.is_some() && step.advanced(browser.cursor()?)).then_some(input)
    }

    pub(super) fn current(&self, view: &MainView, route: &str) -> bool {
        match self {
            Self::Explicit => true,
            Self::Edge(input, _) => view.history_edge_current(route, input),
            Self::Jump(_) | Self::Bottom(_) | Self::CompleteJump { .. } =>
                self.reading_current(view.history_reading_gesture(route)),
        }
    }
}

impl HistoryNavigation {
    fn synchronize(&mut self, selection: u64, active: bool) -> bool {
        let mut changed = self.selection != Some(selection);
        if changed {
            self.selection = Some(selection);
            self.index_attempt = None;
            self.cache.get_mut().take();
            self.deferred_jump = None;
        }
        if changed || !active {
            changed |= self.active.take().is_some();
            changed |= self.jump.borrow_mut().take().is_some();
        }
        // Input pauses retire sampled movement; explicit SDK intent keeps waiting.
        // The original owner still retains any real request until settlement.
        changed
    }

    fn take_rail_jump(&mut self, browser: Option<&HistoryBrowser>, selection: u64,
        gesture: Option<HistoryReadingGesture>, deliverable: bool, placement: &mut Option<PageFlight>)
        -> (bool, Option<history_rail::Jump>) {
        let mut changed = false;
        if !deliverable && placement.as_ref().is_some_and(|flight| flight.guard.is_complete_jump()) {
            let flight = placement.take().unwrap();
            if let (PageGuard::CompleteJump { gesture, ticket }, HistoryPlacement::Jump { entry_id }) = (flight.guard, flight.placement) {
                self.deferred_jump = Some(history_rail::Jump { selection: flight.selection, ticket, entry_id, gesture });
            }
            changed = true;
        }
        if self.deferred_jump.as_ref().is_some_and(|intent| intent.selection != selection
            || gesture.is_some_and(|current| current != intent.gesture)) {
            self.deferred_jump = None;
            changed = true;
        }
        // Ordinary queued clicks keep their original admission rule. A validated
        // SDK intent is consumed only once the host can actually deliver it.
        let jump = self.jump.borrow_mut().take();
        if !deliverable { return (changed, None); }
        (changed, jump.or_else(|| gesture.and_then(|gesture|
            self.resume_deferred_jump(browser, selection, Some(gesture)))))
    }

    fn resume_deferred_jump(&mut self, browser: Option<&HistoryBrowser>, selection: u64,
        gesture: Option<HistoryReadingGesture>) -> Option<history_rail::Jump> {
        let intent = self.deferred_jump.take()?;
        if intent.selection != selection || gesture != Some(intent.gesture) { return None; }
        let Some(browser) = browser else { return None; };
        if !browser.loaded() && !browser.context_user_anchor(&intent.entry_id) {
            self.deferred_jump = Some(intent);
            return None;
        }
        // A newer Full can replace the branch while this SDK intent waits.
        // Only its actually adopted root and exact user can supply placement.
        let ticket = browser.navigation_index_ticket()?;
        browser.navigation_index()?.landmarks.iter().find(|mark| mark.entry_id == intent.entry_id)?;
        Some(history_rail::Jump { ticket, ..intent })
    }

    pub(super) fn rail(&self, browser: &HistoryBrowser, selection: u64) -> Option<history_rail::Projection> {
        if self.selection != Some(selection) || !(browser.loaded() || browser.is_context_preview()) { return None; }
        let mut cache = self.cache.borrow_mut();
        let Some((ticket, index)) = browser.navigation_index_ticket().zip(browser.navigation_index()) else {
            // Pages and their index arrive separately. Keep the previous rail
            // paint-only for this selection until the replacement is available.
            let old = cache.as_ref()?;
            return Some(history_rail::Projection { selection, ticket: old.ticket, display_ticket: old.display_ticket,
                index: old.index.clone(), active: history_rail::ActiveEntry::SourcePending, busy: true, jump: self.jump.clone() });
        };
        if index.landmarks.len() < 2 { cache.take(); return None; }
        if cache.as_ref().is_none_or(|old| old.ticket != ticket || !Arc::ptr_eq(&old.index.landmarks, &index.landmarks)) {
            let display_ticket = cache.as_ref().filter(|old| old.ticket == ticket ||
                Arc::ptr_eq(&old.index.landmarks, &index.landmarks) ||
                old.index.landmarks.iter().map(|m| &m.entry_id).eq(index.landmarks.iter().map(|m| &m.entry_id))).map_or(ticket, |old| old.display_ticket);
            *cache = Some(RailIndex { ticket, display_ticket, index: Arc::new(index.clone()) });
        }
        let awaiting_window = browser.awaiting_window_confirmation();
        let active = if awaiting_window { history_rail::ActiveEntry::SourcePending } else {
            self.active.as_ref().filter(|(t, _)| *t == ticket)
                .map_or(history_rail::ActiveEntry::Pending, |(_, active)| active.clone())
        };
        let busy = awaiting_window || (browser.pending() && !browser.is_complete_mode());
        let RailIndex { ticket, display_ticket, index } = cache.as_ref()?;
        Some(history_rail::Projection { selection, ticket: *ticket, display_ticket: *display_ticket,
            index: index.clone(), active, busy, jump: self.jump.clone() })
    }
}

impl Workspace {
    pub(super) fn guard_history_completion(&mut self, ticket: u64, index: bool, visible: bool, allowed: bool,
        content: &Entity<MainView>, cx: &App) {
        self.reading.guard_history_reply(&mut self.chat, ticket, content, visible, cx);
        if index {
            self.guard_history_index(ticket, allowed, content, cx);
            return;
        }
        let Some(flight) = self.page.get_mut(&ticket) else { return; };
        let view = content.read(cx);
        let viewport = view.history_viewport(&flight.route);
        if matches!(&flight.guard, PageGuard::Edge(..))
            && let (Some((before, offset)), Some((bounds, now))) = (flight.viewport, viewport)
            && before == bounds
            && let HistoryPlacement::Preserve { relative_y, .. } = &mut flight.placement {
            *relative_y += now.y - offset.y;
            flight.viewport = viewport;
        }
        let scope_current = self.chat.selection_revision() == flight.selection
            && self.chat.route() == Some(flight.route.as_str());
        let complete = self.chat.history().is_some_and(|browser| browser.is_complete_mode());
        let placement_current = allowed && flight.guard.current(view, &flight.route)
            && (complete || viewport == flight.viewport);
        if !scope_current || (!complete && !placement_current) {
            self.chat.retire_history_page(ticket);
        }
        if !scope_current || !placement_current {
            // Retire the old movement, not a still-current complete branch.
            self.page.remove(&ticket);
        }
    }

    pub(super) fn finish_history_completion(&mut self, ticket: u64, index: bool, accepted: bool, current: bool,
        visible: bool, content: &Entity<MainView>, cx: &App) {
        self.finish_keyword_page(ticket, accepted && current);
        self.reading.history_event(&self.chat, ticket, index, accepted, current);
        if index {
            self.finish_history_index(ticket, accepted && current, content, cx);
        } else if let Some(mut flight) = self.page.remove(&ticket)
            && accepted && current && visible && self.chat.selection_revision() == flight.selection
            && self.chat.route() == Some(flight.route.as_str()) && flight.guard.current(content.read(cx), &flight.route)
            && (!flight.guard.is_bottom() || self.chat.history().is_some_and(|browser| browser.loaded() && !browser.can_newer())) {
            // A long stroke may have scrolled the original seam offscreen.
            // Use the last painted SDK row shared by both windows if available.
            if let PageGuard::Edge(input, _) = &flight.guard
                && matches!(flight.placement, HistoryPlacement::Preserve { .. })
                && let Some((entry_id, relative_y)) = content.read(cx).history_anchor(&flight.route, input.edge)
                && self.chat.history().is_some_and(|h| h.physical_position(&entry_id).is_some())
            {
                flight.placement = HistoryPlacement::Preserve { entry_id, relative_y };
            }
            self.placement = Some(flight);
        }
    }

    /// Restore, refresh or fill the visible tail before loading the side rail.
    /// Actual read failures remain latched; no polling retry.
    pub(super) fn prefetch_history_index(&mut self, allowed: bool, content: &Entity<MainView>, cx: &App) -> bool {
        let selection = self.chat.selection_revision();
        if !allowed || self.history_navigation.selection != Some(selection) || self.history_navigation.index_read.is_some()
            || self.placement.is_some() || self.reading.restore_pending() { return false; }
        if self.refresh_history_source(content, cx) { return true; }
        let Some(browser) = self.chat.history().filter(|b| !b.is_complete_mode() && !b.needs_source_refresh()
            && !b.pending() && b.error().is_none()) else { return false; };
        // Cold/reselected tails have no previous visible SDK row. Extend
        // only a measured short tail, one adjacent page at a time.
        if browser.can_older() && !browser.can_newer()
            && let (Some(root), Some(route)) = (browser.completed_read_ticket(), self.chat.route())
            && content.read(cx).short_history_tail(route, root)
        {
            return self.chat.read_history(HistoryAction::Older, None).is_ok();
        }
        if !browser.needs_index() { return false; }
        let Some(source) = browser.source_revision() else { return false; };
        let attempt = (selection, browser.completed_read_ticket().unwrap_or(0), source.to_owned());
        if self.history_navigation.index_attempt.as_ref() == Some(&attempt) && !browser.index_continuation() { return false; }
        let Some(gesture) = self.chat.route().and_then(|route| content.read(cx).history_reading_gesture(route)) else { return false; };
        let Ok(ticket) = self.chat.read_history(HistoryAction::Index, None) else { return false; };
        self.history_navigation.index_attempt = Some(attempt);
        self.history_navigation.index_read = Some((ticket, selection, gesture));
        true
    }

    /// Resolve the measured SDK row against the fresh branch. Keep the
    /// accepted page visible until the new window is ready.
    fn refresh_history_source(&mut self, content: &Entity<MainView>, cx: &App) -> bool {
        if !self.chat.history().is_some_and(|b| b.loaded() && !b.pending()) { return false; }
        let source_refresh = self.chat.history().is_some_and(|b| b.needs_source_refresh());
        if !source_refresh && !self.chat.has_display_history_refresh() { return false; }
        let Some(route) = self.chat.route().map(str::to_owned) else { return false; };
        let view = content.read(cx);
        let (Some(gesture), Some(viewport)) = (
            view.history_reading_gesture(&route), view.history_viewport(&route),
        ) else { return false; };
        // Following needs both the new end and the visible text above a
        // potentially long sequence of tool calls. Manual reading keeps its Y.
        let following = self.chat.history().is_some_and(|b| !b.is_complete_mode() && !b.can_newer())
            && view.history_reading_measurement(&route).is_some_and(|sample| sample.following);
        let anchor = view.history_anchor(&route, HistoryEdge::Top);
        if anchor.is_none() && !view.history_layout_measured(&route) {
            // A stale layout/scroll sample is distinct from a measured viewport
            // without an anchor. Wait for measurement when SDK rows exist.
            let has_sdk_rows = self.chat.history().is_some_and(|history| history.entries().iter().any(|entry|
                matches!(&entry.id, EntryId::Sdk(_)) && (entry.role == Role::User
                    || !entry.text.is_empty() || history.thinking_summary(&entry.id).is_some()
                    || history.assistant_error(&entry.id).is_some()
                    || history.tool_activity_groups().iter().any(|group| group.assistant_id == entry.id))));
            if has_sdk_rows { return false; }
        }
        // Consume the display hint only after the pending slot and layout are ready.
        let display_refresh = self.chat.take_display_history_refresh();
        if !source_refresh && !display_refresh { return false; }
        let ticket = match anchor {
            Some((entry_id, relative_y)) if !following => {
                let selection = self.chat.selection_revision();
                let action = match view.history_anchor(&route, HistoryEdge::Bottom) {
                    Some((through, _)) if through != entry_id && self.chat.history().is_some_and(|b| !b.is_complete_mode()) =>
                        HistoryAction::RefreshSpan { entry_id: entry_id.clone(), through },
                    _ => HistoryAction::Refresh { entry_id: entry_id.clone() },
                };
                let Ok(ticket) = self.chat.read_history(action, Some(&entry_id)) else { return false; };
                self.page.insert(ticket, PageFlight { route, selection, viewport: Some(viewport),
                    placement: HistoryPlacement::Preserve { entry_id, relative_y }, guard: PageGuard::Jump(gesture) });
                ticket
            }
            top => {
                let action = top.map_or(HistoryAction::Latest, |(entry_id, _)| HistoryAction::RefreshTail { entry_id });
                let Ok(ticket) = self.chat.read_history(action, None) else { return false; };
                ticket
            }
        };
        self.bind_unread_history(ticket);
        self.history_navigation.index_attempt = None;
        true
    }

    pub(super) fn bind_unread_history(&mut self, ticket: u64) {
        // If scrolling superseded a measured refresh, its replacement owns
        // the same captured prefix until this selection's first real commit.
        if let Some((selection, _, pending)) = self.unread_selection.as_mut()
            && self.chat.selection() == Some(selection)
            && self.chat.history().is_some_and(|h| h.completed_read_ticket().is_none())
        {
            *pending = Some(ticket);
        }
    }

    fn jump_from_rail(&mut self, intent: history_rail::Jump, view: &MainView) -> Result<bool, &'static str> {
        let selection = self.chat.selection_revision();
        let route = self.chat.route().ok_or("no history route")?.to_owned();
        let browser = self.chat.history().filter(|b| b.loaded() || b.is_context_preview()).ok_or("no history page")?;
        if self.history_navigation.selection != Some(selection)
            || intent.selection != selection || browser.navigation_index_ticket() != Some(intent.ticket)
            || (browser.pending() && !browser.is_complete_mode())
            || self.placement.as_ref().is_some_and(|flight| !flight.guard.accepts_jump(browser.is_complete_mode()))
            || view.history_reading_gesture(&route) != Some(intent.gesture)
            || !browser.navigation_index().is_some_and(|i| i.landmarks.iter().any(|mark| mark.entry_id == intent.entry_id)) {
            return Err("retired index controls");
        }
        let complete = browser.is_complete_mode();
        let viewport = view.history_viewport(&route);
        if !complete && viewport.is_none() { return Err("history viewport missing"); }
        let wait_for_body = complete && !browser.loaded() && !browser.context_user_anchor(&intent.entry_id);
        let local = !complete && browser.entries().iter().any(|entry| entry.role == Role::User
            && matches!(&entry.id, EntryId::Sdk(id) if id == &intent.entry_id));
        self.reading.cancel_restore(&mut self.chat);
        self.history_navigation.deferred_jump = None;
        if wait_for_body {
            // The complete index is ready before the body. Keep only the last
            // explicit click, under its original ticket and reading gesture.
            self.placement = None;
            self.history_navigation.deferred_jump = Some(intent);
            return Ok(false);
        }
        let entry_id = intent.entry_id;
        if complete || local {
            let guard = if complete { PageGuard::CompleteJump { gesture: intent.gesture, ticket: intent.ticket } }
                else { PageGuard::Jump(intent.gesture) };
            self.placement = Some(PageFlight { route, selection, viewport,
                placement: HistoryPlacement::Jump { entry_id }, guard });
            return Ok(true);
        }
        let ticket = self.chat.read_history(HistoryAction::Jump { entry_id: entry_id.clone() }, Some(&entry_id))?;
        self.page.insert(ticket, PageFlight { route, selection, viewport,
            placement: HistoryPlacement::Jump { entry_id }, guard: PageGuard::Jump(intent.gesture) });
        Ok(true)
    }

    /// Called by the existing owner pump. Only a consumed user event can
    /// request an adjacent page or a jump here.
    pub(super) fn poll_history_input(&mut self, allowed: bool, content: &Entity<MainView>, window: &gpui::Window, cx: &App) -> bool {
        let view = content.read(cx);
        let edge = view.take_history_edge();
        let selection = self.chat.selection_revision();
        let deliverable = self.active && allowed && window.is_visible() && window.is_window_active();
        let mut changed = self.history_navigation.synchronize(selection, self.active && allowed);
        let (jump_changed, jump) = self.history_navigation.take_rail_jump(self.chat.history().map(|browser| &**browser), selection,
            self.chat.route().and_then(|route| view.history_reading_gesture(route)), deliverable, &mut self.placement);
        changed |= jump_changed;
        if changed && let Some((ticket, captured, _)) = self.history_navigation.index_read
            && (!allowed || !self.active || captured != selection) {
            self.chat.retire_history(ticket);
        }
        if let Some(jump) = jump && deliverable
            && let Ok(placed) = self.jump_from_rail(jump, view) {
            return changed || placed;
        }
        let route = self.chat.route();
        let browser = self.chat.history();
        let active = if allowed {
            route.zip(browser).and_then(|(route, browser)| {
                let ticket = browser.navigation_index_ticket()?;
                (self.history_navigation.cache.borrow().as_ref()?.ticket == ticket)
                    .then(|| (ticket, view.history_active_entry(route, !browser.can_newer())))
            })
        } else { None };
        changed |= self.history_navigation.active != active;
        self.history_navigation.active = active;
        let (Some(input), Some(route), Some(browser)) = (edge, route, browser) else { return changed; };
        if browser.is_complete_mode() { return changed; }
        if !allowed || !self.active || !window.is_window_active() || self.placement.is_some() || input.selection != selection
            || browser.pending() || browser.needs_source_refresh() || browser.error().is_some() || !view.history_edge_current(route, &input) { return changed; }
        let (overlap, adjacent) = match input.edge {
            HistoryEdge::Top if browser.can_older() =>
                (HistoryAction::ExtendOlder, HistoryAction::Older),
            HistoryEdge::Bottom if browser.can_newer() =>
                (HistoryAction::ExtendNewer, HistoryAction::Newer),
            _ => return changed,
        };
        // HistoryBrowser certifies the physical cursor and source revision for
        // adjacent reads as well. A tool-only/unanchored window advances once
        // per consumed physical input; its response never arms another read.
        let (action, placement) = match input.anchor.as_ref()
            .filter(|(entry, _)| self.chat.can_overlap_history(&overlap, entry)) {
            Some((entry_id, relative_y)) => (overlap,
                HistoryPlacement::Preserve { entry_id: entry_id.clone(), relative_y: *relative_y }),
            None => (adjacent, input.unanchored_placement()),
        };
        if input.prefetch_only() {
            self.chat.prefetch_history(action);
            return changed;
        }
        let anchor = match &placement {
            HistoryPlacement::Preserve { entry_id, .. } => Some(entry_id.as_str()),
            _ => None,
        };
        let Some(from) = browser.cursor().cloned() else { return changed; };
        let step = PageStep { edge: input.edge, from };
        let route = route.to_owned();
        let viewport = view.history_viewport(&route);
        self.reading.cancel_restore(&mut self.chat);
        match self.chat.read_history(action, anchor) {
            Ok(ticket) => {
                self.page.insert(ticket, PageFlight { route, selection, viewport,
                    placement, guard: PageGuard::Edge(input, step) });
            }
            Err(_) => { self.notice = Some("历史读取未发出 · 保留原页"); }
        }
        true
    }

    pub(super) fn guard_history_index(&mut self, ticket: u64, allowed: bool, content: &Entity<MainView>, cx: &App) {
        let Some((_, selection, gesture)) = self.history_navigation.index_read.filter(|(t, _, _)| *t == ticket) else { return; };
        if !allowed || self.chat.selection_revision() != selection
            || self.chat.route().and_then(|route| content.read(cx).history_reading_gesture(route))
                .is_none_or(|current| current.scope != gesture.scope)
        {
            self.chat.retire_history(ticket);
        }
    }

    pub(super) fn finish_history_index(&mut self, ticket: u64, accepted: bool, _content: &Entity<MainView>, _cx: &App) {
        if self.history_navigation.index_read.is_some_and(|(t, _, _)| t == ticket) {
            self.history_navigation.index_read = None;
            // A visibility change may retire a page without changing the
            // selection. Resume the rail on return; real errors stay latched.
            if !accepted { self.history_navigation.index_attempt = None; }
        }
        // The next measured frame under the published index supplies its lamp.
    }

    pub(super) fn reset_history_navigation(&mut self) { self.history_navigation = HistoryNavigation::default(); }
}

#[cfg(test)]
#[path = "history_tests.rs"]
mod history_tests;

#[cfg(test)]
#[path = "display_history_recovery_tests.rs"]
mod display_history_recovery_tests;

