//! Explicit return to the conversation tail. Complete caches place locally;
//! legacy windows retain their actual page slot until its receipt.
use super::{App, Entity, HistoryAction, HistoryPlacement, MainView, PageFlight, Workspace};
use super::history::PageGuard;
use crate::chat_view::HistoryReadingMeasurement;
use gpui::{Bounds, Pixels};

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct BottomOffer {
    pub route: String,
    pub selection: u64,
    pub sample: HistoryReadingMeasurement,
    pub disabled: bool,
}

impl BottomOffer {
    pub(crate) fn clip(&self) -> Bounds<Pixels> { self.sample.clip }
}

const BOTTOM_DISPATCH_FAILED: &str = "回到底部读取未发出 · 保留原页";

fn show_bottom(has_newer: bool, sample: &HistoryReadingMeasurement) -> bool {
    has_newer || !sample.at_bottom || !sample.following
}

impl Workspace {
    pub(crate) fn history_bottom_offer(&self, view: &MainView) -> Option<BottomOffer> {
        if !self.active { return None; }
        let route = self.chat.route()?;
        let browser = self.chat.history().filter(|b| b.loaded() && !b.entries().is_empty())?;
        let sample = view.history_reading_measurement(route)?;
        if !show_bottom(browser.can_newer(), &sample) { return None; }
        Some(BottomOffer { route: route.into(), selection: self.chat.selection_revision(), sample,
            disabled: browser.pending() || self.placement.is_some() })
    }

    pub(crate) fn return_to_history_bottom(&mut self, offer: &BottomOffer, content: &Entity<MainView>, cx: &mut App) {
        let view = content.read(cx);
        let Some(current) = self.history_bottom_offer(view) else { return; };
        if current.disabled || current != *offer { return; }
        let Some(viewport) = view.history_viewport(&offer.route) else { return; };
        let needs_latest = self.chat.history().is_some_and(|b| !b.is_complete_mode() && b.can_newer());
        self.reading.cancel_restore(&mut self.chat);
        if !needs_latest {
            content.update(cx, |view, cx| view.queue_history_placement(&offer.route, HistoryPlacement::FollowBottom, cx));
            return;
        }
        if self.notice == Some(BOTTOM_DISPATCH_FAILED) { self.notice = None; }
        match self.chat.read_history(HistoryAction::Latest, None) {
            Ok(ticket) => {
                self.page.insert(ticket, PageFlight { route: offer.route.clone(), selection: offer.selection,
                    viewport: Some(viewport), placement: HistoryPlacement::FollowBottom,
                    guard: PageGuard::Bottom(offer.sample.gesture) });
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_following_the_measured_latest_tail_hides_the_control() {
        let mut sample = HistoryReadingMeasurement { anchor: None, at_bottom: true, following: true,
            clip: Bounds::default(), gesture: Default::default() };
        assert!(!show_bottom(false, &sample));
        assert!(show_bottom(true, &sample));
        sample.at_bottom = false;
        assert!(show_bottom(false, &sample));
        sample.at_bottom = true;
        sample.following = false;
        assert!(show_bottom(false, &sample));
    }
}
