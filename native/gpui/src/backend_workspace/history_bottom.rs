//! Explicit return to the conversation tail. Complete caches place locally;
//! legacy windows retain their actual page slot until its receipt.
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
        let needs_latest = self.chat.history().is_some_and(|b| !b.is_complete_mode() && b.can_newer());
        if self.notice == Some(BOTTOM_DISPATCH_FAILED) { self.notice = None; }
        if !needs_latest {
            self.reading.cancel_restore(&mut self.chat);
            content.update(cx, |view, cx| view.queue_history_placement(&offer.route, HistoryPlacement::FollowBottom, cx));
            return;
        }
        let Some(viewport) = view.history_viewport(&offer.route) else { return; };
        self.reading.cancel_restore(&mut self.chat);
        match self.chat.read_history(HistoryAction::Latest, None) {
            Ok(ticket) => {
                self.page.insert(ticket, PageFlight { route: offer.route.clone(), selection: offer.selection,
                    viewport: Some(viewport), placement: HistoryPlacement::FollowBottom,
                    guard: PageGuard::Bottom(offer.gesture) });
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
