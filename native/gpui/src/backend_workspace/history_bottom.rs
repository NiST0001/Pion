//! Explicit return to the conversation tail. Complete caches place locally;
//! interactive windows request Latest only when newer rows are off-page.
use super::{App, Entity, HistoryAction, HistoryPlacement, MainView, PageFlight, Workspace};
use super::history::PageGuard;
use crate::chat_view::HistoryReadingGesture;
use gpui::{Bounds, Pixels};

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct BottomOffer {
    pub route: String,
    pub selection: u64,
    pub clip: Bounds<Pixels>,
    pub gesture: HistoryReadingGesture,
    pub disabled: bool,
}

const BOTTOM_DISPATCH_FAILED: &str = "回到底部读取未发出 · 保留原页";

impl Workspace {
    pub(crate) fn history_bottom_offer(&self, view: &MainView) -> Option<BottomOffer> {
        if !self.active { return None; }
        let route = self.chat.route()?;
        let browser = self.chat.history().filter(|b| b.loaded() || b.is_context_preview())?;
        let (clip, gesture) = view.history_bottom_clip(route, browser.can_newer())?;
        Some(BottomOffer { route: route.into(), selection: self.chat.selection_revision(), clip, gesture,
            disabled: browser.navigation_pending() || self.placement.is_some() })
    }

    pub(crate) fn return_to_history_bottom(&mut self, offer: &BottomOffer, content: &Entity<MainView>, cx: &mut App) {
        let view = content.read(cx);
        let Some(current) = self.history_bottom_offer(view) else { return; };
        if current.disabled || current != *offer { return; }
        self.seek_bottom(&offer.route, offer.gesture, content, cx);
    }

    pub(crate) fn set_footer_jump(&mut self, target: Option<pion_native_dev::conversation_state::ConversationTarget>) {
        self.footer_latest = target.map(|target| (target, None));
    }

    pub(super) fn advance_footer_jump(&mut self, visible: bool, content: &Entity<MainView>, cx: &mut App) -> bool {
        if self.sidebar_open_needs_handoff() { return false; }
        let Some((target, first)) = self.footer_latest.as_mut() else { return false; };
        let Some(selected) = self.chat.selection().filter(|s| s.target == *target) else {
            self.footer_latest = None;
            return false;
        };
        if !visible { return false; }
        let view = content.read(cx);
        let Some(gesture) = view.history_reading_gesture(&selected.route) else { return false; };
        if *first.get_or_insert(gesture) != gesture || self.chat.history().is_some_and(|h| h.error().is_some()) {
            self.footer_latest = None;
            return false;
        }
        if !self.chat.history().is_some_and(|h| h.loaded() && !h.navigation_pending())
            || view.history_viewport(&selected.route).is_none() { return false; }
        self.footer_latest = None;
        self.placement = None;
        self.seek_bottom(&selected.route.clone(), gesture, content, cx);
        true
    }

    fn seek_bottom(&mut self, route: &str, gesture: HistoryReadingGesture, content: &Entity<MainView>, cx: &mut App) {
        let needs_latest = self.chat.history().is_some_and(|b| !b.is_complete_mode() && b.can_newer());
        if self.notice == Some(BOTTOM_DISPATCH_FAILED) { self.notice = None; }
        if !needs_latest {
            self.reading.cancel_restore(&mut self.chat);
            content.update(cx, |view, cx| view.queue_history_placement(route, HistoryPlacement::FollowBottom, cx));
            return;
        }
        let Some(viewport) = content.read(cx).history_viewport(route) else { return; };
        self.reading.cancel_restore(&mut self.chat);
        match self.chat.read_history(HistoryAction::Latest, None) {
            Ok(ticket) => {
                self.bind_unread_history(ticket);
                self.page.insert(ticket, PageFlight { route: route.to_owned(), selection: self.chat.selection_revision(),
                    viewport: Some(viewport), placement: HistoryPlacement::FollowBottom,
                    guard: PageGuard::Bottom(gesture) });
            }
            Err(_) => self.notice = Some(BOTTOM_DISPATCH_FAILED),
        }
        self.dirty = true;
    }

    pub(crate) fn retire_history_bottom(&mut self, allowed: bool, content: &Entity<MainView>, cx: &App) {
        let view = content.read(cx);
        let current = |flight: &PageFlight| {
            allowed && self.active && self.chat.route() == Some(flight.route.as_str())
                && self.chat.selection_revision() == flight.selection
                && flight.guard.current(view, &flight.route)
                && view.history_viewport(&flight.route) == flight.viewport
        };
        // The browser serializes pages. Leave the flight in the map until
        // the real matching event; retiring just drops publication authority.
        let retired: Vec<_> = self.page.iter().filter(|(_, f)| f.guard.is_bottom() && !current(f))
            .map(|(ticket, _)| *ticket).collect();
        if self.placement.as_ref().is_some_and(|f| f.guard.is_bottom() && !current(f)) {
            self.placement = None;
        }
        for ticket in retired { self.chat.retire_history_page(ticket); }
    }
}
