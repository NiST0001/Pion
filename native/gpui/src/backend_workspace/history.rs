//! Glass history intents. The original owner and HistoryBrowser retain the
//! actual read slot and validate the selected branch, page, and SDK identities.
use super::{App, Entity, HistoryAction, HistoryEdge, HistoryPlacement, MainView, PageFlight, Workspace};
use crate::chat_view::{HistoryEdgeInput, HistoryReadingGesture, history_rail};
use pion_native_dev::{chat_state::{EntryId, Role}, history_browser::HistoryBrowser, history_index::HistoryIndex};
use std::{cell::RefCell, rc::Rc, sync::Arc};

#[derive(Default)]
pub(super) struct HistoryNavigation {
    selection: Option<u64>,
    index_attempt: Option<String>,
    active: history_rail::ActiveEntry,
    cache: RefCell<Option<(u64, Arc<HistoryIndex>)>>,
    jump: Rc<RefCell<Option<history_rail::Jump>>>,
    index_read: Option<(u64, u64, HistoryReadingGesture)>,
}

#[derive(Default)]
pub(super) enum PageGuard {
    #[default]
    Explicit,
    Edge(HistoryEdgeInput),
    Jump(HistoryReadingGesture),
    Bottom(HistoryReadingGesture),
}

impl PageGuard {
    pub(super) fn is_bottom(&self) -> bool { matches!(self, Self::Bottom(_)) }

    pub(super) fn current(&self, view: &MainView, route: &str) -> bool {
        match self {
            Self::Explicit => true,
            Self::Edge(input) => view.history_edge_current(route, input),
            Self::Jump(gesture) | Self::Bottom(gesture) => view.history_reading_gesture(route) == Some(*gesture),
        }
    }
}

impl HistoryNavigation {
    fn synchronize(&mut self, selection: u64, active: bool) -> bool {
        let next = active.then_some(selection);
        if self.selection == next { return false; }
        self.selection = next;
        self.index_attempt = None;
        self.active = history_rail::ActiveEntry::Retired;
        self.cache.get_mut().take();
        self.jump.borrow_mut().take();
        // Keep the in-flight ticket until its real completion; no late adoption.
        true
    }

    pub(super) fn rail(&self, browser: &HistoryBrowser, selection: u64) -> Option<history_rail::Projection> {
        if self.selection != Some(selection) || !browser.loaded() { return None; }
        let (index, ticket) = (browser.index()?, browser.index_ticket()?);
        if index.landmarks.len() < 2 { return None; }
        let mut cache = self.cache.borrow_mut();
        if cache.as_ref().is_none_or(|(current, _)| *current != ticket) {
            *cache = Some((ticket, Arc::new(index.clone())));
        }
        Some(history_rail::Projection { selection, ticket, index: cache.as_ref()?.1.clone(),
            active: self.active.clone(), busy: browser.pending() && !browser.is_complete_mode(), jump: self.jump.clone() })
    }
}

impl Workspace {
    /// Load the side rail after an optional one-shot source rebase and reading
    /// restoration. Actual read failures remain latched; no polling retry.
    pub(super) fn prefetch_history_index(&mut self, allowed: bool, content: &Entity<MainView>, cx: &App) -> bool {
        let selection = self.chat.selection_revision();
        if !allowed || self.history_navigation.selection != Some(selection) || self.history_navigation.index_read.is_some()
            || self.placement.is_some() || self.reading.restore_pending() { return false; }
        if self.refresh_history_source(content, cx) { return true; }
        if self.chat.history().is_some_and(|browser| browser.is_complete_mode()) { return false; }
        let Some(browser) = self.chat.history().filter(|b| b.needs_index() && !b.needs_source_refresh() && !b.pending() && b.error().is_none()) else { return false; };
        let Some(source) = browser.source_revision() else { return false; };
        if self.history_navigation.index_attempt.as_deref() == Some(source) && !browser.index_continuation() { return false; }
        let Some(gesture) = self.chat.route().and_then(|route| content.read(cx).history_reading_gesture(route)) else { return false; };
        self.history_navigation.index_attempt = Some(source.to_owned());
        let Ok(ticket) = self.chat.read_history(HistoryAction::Index, None) else { return false; };
        self.history_navigation.index_read = Some((ticket, selection, gesture));
        true
    }

    /// The host locates the measured SDK ID in its newly verified branch. The
    /// old page remains visible until both the source and exact row are proven.
    fn refresh_history_source(&mut self, content: &Entity<MainView>, cx: &App) -> bool {
        if !self.chat.history().is_some_and(|b| b.loaded() && !b.pending() && b.needs_source_refresh()) { return false; }
        let Some(route) = self.chat.route().map(str::to_owned) else { return false; };
        let view = content.read(cx);
        let (Some(gesture), Some(viewport)) = (
            view.history_reading_gesture(&route), view.history_viewport(&route),
        ) else { return false; };
        let Some((entry_id, relative_y)) = view.history_anchor(&route, HistoryEdge::Top) else {
            // A stale layout/scroll sample is distinct from a measured viewport
            // without an anchor. Wait for measurement when SDK rows exist.
            let has_sdk_rows = self.chat.history().is_some_and(|history| history.entries().iter().any(|entry|
                matches!(&entry.id, EntryId::Sdk(_)) && (matches!(entry.role, Role::User | Role::Compaction)
                    || !entry.text.is_empty() || history.thinking_summary(&entry.id).is_some()
                    || history.assistant_error(&entry.id).is_some()
                    || history.tool_activity_groups().iter().any(|group| group.assistant_id == entry.id))));
            if has_sdk_rows && view.history_reading_measurement(&route).is_none() { return false; }
            // An empty/status-only measured viewport has no SDK row to preserve.
            // Spend the same one-shot source refresh on Latest without inventing
            // a user anchor or a bottom-follow intent. Keep its existing offset.
            let started = self.chat.read_history(HistoryAction::Latest, None).is_ok();
            if started { self.history_navigation.index_attempt = None; }
            return started;
        };
        let selection = self.chat.selection_revision();
        let Ok(ticket) = self.chat.read_history(HistoryAction::Refresh { entry_id: entry_id.clone() }, Some(&entry_id)) else { return false; };
        self.history_navigation.index_attempt = None;
        self.page.insert(ticket, PageFlight { route, selection, viewport: Some(viewport),
            placement: HistoryPlacement::Preserve { entry_id, relative_y }, guard: PageGuard::Jump(gesture) });
        true
    }

    fn jump_from_rail(&mut self, intent: history_rail::Jump, view: &MainView) -> Result<u64, &'static str> {
        let selection = self.chat.selection_revision();
        let route = self.chat.route().ok_or("no history route")?.to_owned();
        let browser = self.chat.history().filter(|b| b.loaded()).ok_or("no history page")?;
        if self.history_navigation.selection != Some(selection)
            || intent.selection != selection || browser.index_ticket() != Some(intent.ticket)
            || (browser.pending() && !browser.is_complete_mode()) || self.placement.is_some()
            || view.history_reading_gesture(&route) != Some(intent.gesture)
            || !browser.index().is_some_and(|i| i.landmarks.iter().any(|mark| mark.entry_id == intent.entry_id)) {
            return Err("retired index controls");
        }
        let viewport = view.history_viewport(&route).ok_or("history viewport missing")?;
        let complete = browser.is_complete_mode();
        let entry_id = intent.entry_id;
        self.reading.cancel_restore(&mut self.chat);
        if complete {
            self.placement = Some(PageFlight { route, selection, viewport: Some(viewport),
                placement: HistoryPlacement::Jump { entry_id }, guard: PageGuard::Jump(intent.gesture) });
            return Ok(intent.ticket);
        }
        let ticket = self.chat.read_history(HistoryAction::Jump { entry_id: entry_id.clone() }, Some(&entry_id))?;
        self.page.insert(ticket, PageFlight { route, selection, viewport: Some(viewport),
            placement: HistoryPlacement::Jump { entry_id }, guard: PageGuard::Jump(intent.gesture) });
        Ok(ticket)
    }

    /// Called by the existing owner pump. Only a consumed user event can
    /// request an adjacent page or a jump here.
    pub(super) fn poll_history_input(&mut self, allowed: bool, content: &Entity<MainView>, window: &gpui::Window, cx: &App) -> bool {
        let view = content.read(cx);
        let edge = view.take_history_edge();
        let selection = self.chat.selection_revision();
        let mut changed = self.history_navigation.synchronize(selection, self.active && allowed);
        if changed && let Some((ticket, captured, _)) = self.history_navigation.index_read
            && (!allowed || !self.active || captured != selection) {
            self.chat.retire_history(ticket);
        }
        let jump = self.history_navigation.jump.borrow_mut().take();
        if let Some(jump) = jump && allowed && self.active && window.is_window_active()
            && self.jump_from_rail(jump, view).is_ok() {
            return true;
        }
        let route = self.chat.route();
        let browser = self.chat.history();
        let active = if allowed {
            route.zip(browser).filter(|(_, browser)| browser.index().is_some())
                .map(|(route, browser)| view.history_active_entry(route, !browser.can_newer())).unwrap_or_default()
        } else { history_rail::ActiveEntry::Retired };
        changed |= self.history_navigation.active != active;
        self.history_navigation.active = active;
        let (Some(input), Some(route), Some(browser)) = (edge, route, browser) else { return changed; };
        if browser.is_complete_mode() { return changed; }
        if !allowed || !self.active || !window.is_window_active() || self.placement.is_some() || input.selection != selection
            || browser.pending() || browser.needs_source_refresh() || browser.error().is_some() || !view.history_edge_current(route, &input) { return changed; }
        let (overlap, adjacent, boundary) = match input.edge {
            HistoryEdge::Top if browser.can_older() =>
                (HistoryAction::ScrollOlder, HistoryAction::Older, HistoryPlacement::Bottom),
            HistoryEdge::Bottom if browser.can_newer() =>
                (HistoryAction::ScrollNewer, HistoryAction::Newer, HistoryPlacement::Top),
            _ => return changed,
        };
        // HistoryBrowser certifies the physical cursor and source revision for
        // adjacent reads as well. A tool-only/unanchored window advances once
        // per consumed physical input; its response never arms another read.
        let (action, placement) = match input.anchor.as_ref()
            .filter(|(entry, _)| self.chat.can_overlap_history(&overlap, entry)) {
            Some((entry_id, relative_y)) => (overlap,
                HistoryPlacement::Preserve { entry_id: entry_id.clone(), relative_y: *relative_y }),
            None => (adjacent, boundary),
        };
        let anchor = match &placement {
            HistoryPlacement::Preserve { entry_id, .. } => Some(entry_id.as_str()),
            _ => None,
        };
        let route = route.to_owned();
        let viewport = view.history_viewport(&route);
        self.reading.cancel_restore(&mut self.chat);
        match self.chat.read_history(action, anchor) {
            Ok(ticket) => {
                self.page.insert(ticket, PageFlight { route, selection, viewport,
                    placement, guard: PageGuard::Edge(input) });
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

    pub(super) fn finish_history_index(&mut self, ticket: u64, accepted: bool, content: &Entity<MainView>, cx: &App) {
        if self.history_navigation.index_read.is_none_or(|(t, _, _)| t != ticket) { return; }
        self.history_navigation.index_read = None;
        if !accepted { return; }
        let (Some(route), Some(browser)) = (self.chat.route(), self.chat.history()) else { return; };
        self.history_navigation.active = content.read(cx).history_active_entry(route, !browser.can_newer());
    }

    pub(super) fn reset_history_navigation(&mut self) { self.history_navigation = HistoryNavigation::default(); }
}

