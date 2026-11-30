//! Reading intent and layout receipts for the glass chat. Reading I/O remains
//! in the existing owner; this adapter never opens a session runtime.
use std::{cell::{Cell, RefCell}, collections::BTreeSet, rc::Rc, time::{Duration, Instant}};

use gpui::{App, Bounds, Entity, Pixels, Point, px};
use pion_native_dev::{agent_wire::AgentMode, history_browser::HistoryAction, history_projection::HistoryCursor,
    read_only_owner::{OwnerEvent, OwnerState, ReadOnlyOwner}};

use crate::{backend_chat::BackendChat,
    backend_reading::{BackendReading, ReadGate, ReadingOutcome, ReadingPosition, ReadingReference, ReadingScope, ReadingTarget},
    chat_view::{HistoryEdge, HistoryPlacement, HistoryReadingGesture, HistoryReadingMeasurement,
        HistoryReadingPlacementResult, ReadingRelay, ReadingRestore, ReadingRestoreAnchor},
    composer_view::MainView};

const SAVE_DELAY: Duration = Duration::from_millis(280);

type Identity = (String, String, String); // exact cwd, path and persisted session ID
type Viewport = (Bounds<Pixels>, Point<Pixels>);

#[derive(Clone, PartialEq, Eq)]
struct Branch {
    source: String,
    total: u64,
    leaf: Option<String>,
}

impl Branch {
    fn current(chat: &BackendChat) -> Option<Self> {
        let history = chat.history().filter(|b| b.loaded())?;
        let cursor = history.cursor()?;
        Some(Self { source: history.source_revision()?.to_owned(), total: cursor.total, leaf: cursor.leaf_id.clone() })
    }
}

struct ViewScope {
    route: String,
    id: Identity,
    selection: u64,
    branch: Branch,
    receipt: ReadingScope,
    gesture: HistoryReadingGesture,
    restore_live: Rc<Cell<bool>>,
    relay: Option<ReadingRelay>,
    edge: Option<HistoryEdge>,
    attempted_index: bool,
    attempted_jump: bool,
    touched: bool,
    stage: Stage,
    position: Option<ReadingPosition>,
    last_sample: Option<ReadingPosition>,
    saved_or_captured: Option<ReadingPosition>,
    pending_placement: Option<HistoryPlacement>,
    save_at: Option<Instant>,
}
enum Stage {
    Unread, Getting, Locate, Index(u64),
    Page { ticket: u64, viewport: Option<Viewport>, step: Option<PageStep> },
    Place, Paint(u64), Idle, Failed,
}

struct PageStep { edge: HistoryEdge, from: HistoryCursor }
impl PageStep {
    fn advanced(&self, to: &HistoryCursor) -> bool {
        let from = &self.from;
        from.total == to.total && from.leaf_id == to.leaf_id && match self.edge {
            HistoryEdge::Top => to.start < from.start && to.end < from.end && from.start < to.end,
            HistoryEdge::Bottom => to.start > from.start && to.end > from.end && to.start < from.end,
        }
    }
}

impl Stage {
    fn history_ticket(&self) -> Option<u64> {
        match self { Self::Index(ticket) | Self::Page { ticket, .. } => Some(*ticket), _ => None }
    }
}

impl ViewScope {
    fn owns_selection(&self, chat: &BackendChat) -> bool {
        chat.panel_active() && chat.selection().is_some_and(|s| s.route == self.route && s.revision == self.selection
            && s.target.cwd == self.id.0 && s.target.session_path.as_ref() == Some(&self.id.1)
            && s.target.session_id.as_ref() == Some(&self.id.2))
    }

    fn owns(&self, chat: &BackendChat) -> bool {
        self.owns_selection(chat) && Branch::current(chat).as_ref() == Some(&self.branch)
    }

    fn refresh(&mut self, branch: Branch, receipt: ReadingScope, gate: ReadGate) {
        self.finish(false);
        self.branch = branch;
        self.receipt = receipt;
        self.touched = true;
        self.edge = None;
        self.attempted_index = false;
        self.attempted_jump = false;
        self.saved_or_captured = None;
        self.save_at = None;
        self.stage = match gate {
            ReadGate::Unread => Stage::Unread,
            ReadGate::Ready => Stage::Idle,
            ReadGate::Failed => Stage::Failed,
        };
    }

    fn finish(&mut self, failed: bool) {
        self.restore_live.set(false);
        self.position = None;
        self.pending_placement = None;
        self.relay = None;
        self.stage = if failed { Stage::Failed } else { Stage::Idle };
        self.last_sample = None;
    }
}

pub struct ReadingSession {
    rpc: BackendReading,
    owner: Rc<RefCell<ReadOnlyOwner>>,
    tickets: Rc<Cell<u64>>,
    view: Option<ViewScope>,
    visited: BTreeSet<Identity>,
}

impl ReadingSession {
    pub fn new(epoch: u64, owner: Rc<RefCell<ReadOnlyOwner>>, tickets: Rc<Cell<u64>>) -> Self {
        Self { rpc: BackendReading::new(epoch), owner, tickets, view: None, visited: BTreeSet::new() }
    }

    /// Route/visibility changes flush only the old scope's admitted capture.
    /// Actual in-flight write receipts continue to drain on the shared pump.
    pub fn retire(&mut self, chat: &mut BackendChat) {
        self.flush(chat);
        self.retire_view(chat);
    }

    fn retire_view(&mut self, chat: &mut BackendChat) {
        if let Some(v) = self.view.take() {
            v.restore_live.set(false);
            if let Some(ticket) = v.stage.history_ticket() { chat.retire_history(ticket); }
        }
        let _ = self.rpc.set_scope(None);
    }

    pub fn cancel_restore(&mut self, chat: &mut BackendChat) {
        if let Some(s) = chat.selection()
            && let (Some(path), Some(id)) = (&s.target.session_path, &s.target.session_id)
        {
            self.visited.insert((s.target.cwd.clone(), path.clone(), id.clone()));
        }
        if let Some(view) = &mut self.view {
            view.touched = true;
            self.visited.insert(view.id.clone());
            // Reject publication; HistoryBrowser and G1 still hold their slots.
            if let Some(ticket) = view.stage.history_ticket() { chat.retire_history(ticket); }
            if !matches!(view.stage, Stage::Unread | Stage::Getting | Stage::Idle | Stage::Failed) {
                view.finish(false);
            }
        }
    }

    pub fn wire_event(&mut self, epoch: u64, event: &OwnerEvent) {
        if let Some(event) = self.rpc.handle_event(epoch, event)
            && let Some(view) = self.view.as_mut().filter(|v| v.receipt == event.scope)
        {
            match event.outcome {
                ReadingOutcome::Loaded(position) => {
                    view.saved_or_captured = position.clone();
                    // One restoration per session per run. Revisiting a cached
                    // page keeps its own native scroll handle.
                    view.position = if !self.visited.contains(&view.id) && !view.touched { position } else { None };
                    view.stage = if view.position.is_some() { Stage::Locate } else {
                        self.visited.insert(view.id.clone());
                        Stage::Idle
                    };
                }
                ReadingOutcome::Saved => {},
                ReadingOutcome::Failed(_) => {
                    view.finish(true);
                    view.save_at = None;
                    self.visited.insert(view.id.clone());
                }
            }
        }
    }

    pub fn guard_history_reply(&mut self, chat: &mut BackendChat, ticket: u64,
        content: &Entity<MainView>, visible: bool, cx: &App)
    {
        let Some(v) = self.view.as_ref().filter(|v| v.stage.history_ticket() == Some(ticket)) else { return; };
        let view = content.read(cx);
        let gesture = view.history_reading_gesture(&v.route);
        if !visible || !v.owns_selection(chat) || gesture.is_none_or(|g| g.scope != v.gesture.scope) {
            self.retire_view(chat);
        } else if !v.owns(chat) || gesture != Some(v.gesture)
            || matches!(&v.stage, Stage::Page { viewport, .. } if *viewport != view.history_viewport(&v.route))
        {
            self.cancel_restore(chat);
        }
    }

    pub fn history_event(&mut self, chat: &BackendChat, ticket: u64, index: bool, accepted: bool, current: bool) {
        let Some(view) = &mut self.view else { return; };
        let advanced = match &view.stage {
            Stage::Index(t) if index && *t == ticket => true,
            Stage::Page { ticket: t, step, .. } if !index && *t == ticket => {
                step.as_ref().is_none_or(|step| chat.history().and_then(|b| b.cursor()).is_some_and(|to| step.advanced(to)))
            }
            _ => return,
        };
        if accepted && current && advanced && view.owns(chat) {
            view.stage = Stage::Locate;
        } else {
            view.finish(true);
            self.visited.insert(view.id.clone());
        }
    }

    pub fn restore_pending(&self) -> bool {
        self.view.as_ref().is_some_and(|v| !matches!(v.stage, Stage::Idle | Stage::Failed))
    }

    pub fn tick(&mut self, chat: &mut BackendChat, content: &Entity<MainView>, visible: bool, cx: &mut App) -> bool {
        if self.observe_owner_close() {
            self.retire_view(chat);
            return false;
        }
        let interactive = {
            let owner = self.owner.borrow();
            owner.mode() == AgentMode::Interactive && owner.state() == OwnerState::Ready && owner.connection_epoch() == chat.epoch()
        };
        let target = (visible && interactive).then(|| {
            if !chat.panel_active() { return None; }
            let selection = chat.selection()?;
            let id = (selection.target.cwd.clone(), selection.target.session_path.clone()?, selection.target.session_id.clone()?);
            let gesture = content.read(cx).history_reading_gesture(&selection.route)?;
            Some((selection.route.clone(), id, selection.revision, Branch::current(chat)?, gesture))
        }).flatten();
        let Some((route, id, selection, branch, gesture)) = target else {
            if self.view.is_some() { self.retire(chat); }
            return false;
        };
        if self.view.as_ref().is_some_and(|v| v.selection != selection || v.id != id || v.route != route || v.gesture.scope != gesture.scope) {
            self.retire(chat);
        }
        if self.view.is_none() {
            let target = ReadingTarget { cwd: id.0.clone(), session_path: id.1.clone(), selection_revision: selection };
            let Ok(Some(receipt)) = self.rpc.set_scope(Some(target)) else { return false; };
            let last_sample = content.read(cx).history_reading_measurement(&route)
                .and_then(|sample| sample_position(sample, chat.history().is_some_and(|b| !b.can_newer())));
            self.view = Some(ViewScope { route, id, selection, branch: branch.clone(), receipt, gesture,
                restore_live: Rc::new(Cell::new(true)), relay: None, edge: None, attempted_index: false, attempted_jump: false,
                touched: gesture.generation != 0, stage: Stage::Unread, position: None,
                last_sample, saved_or_captured: None, pending_placement: None, save_at: None });
        }
        if self.view.as_ref().is_some_and(|v| v.branch != branch) {
            self.cancel_restore(chat);
            let v = self.view.as_mut().unwrap();
            let Ok(Some((receipt, gate))) = self.rpc.refresh_scope(v.receipt) else {
                v.finish(true);
                v.save_at = None;
                return false;
            };
            // Keep the native viewport; the next successful measurement seeds
            // the new snapshot. Only subsequent user movement admits a save.
            v.refresh(branch, receipt, gate);
        }
        let changed_gesture = self.view.as_ref().is_some_and(|v| v.gesture != gesture);
        if changed_gesture { self.cancel_restore(chat); }
        let v = self.view.as_mut().unwrap();
        match &v.stage {
            Stage::Unread => match self.rpc.request_get(&mut self.owner.borrow_mut(), &self.tickets, v.receipt) {
                Ok(Some(_)) => v.stage = Stage::Getting,
                Ok(None) => {},
                Err(_) => { v.finish(true); self.visited.insert(v.id.clone()); },
            },
            Stage::Locate => {
                let Some(browser) = chat.history().filter(|b| !b.pending()) else { return false; };
                if browser.error().is_some() {
                    self.visited.insert(v.id.clone());
                    v.finish(true);
                    return false;
                }
                let Some(position) = &v.position else { v.finish(false); return false; };
                let anchor = if position.follow {
                    if browser.can_newer() {
                        self.visited.insert(v.id.clone());
                        v.finish(false);
                        return false;
                    }
                    None
                } else if let Some(id) = position.entry_id.clone() {
                    use pion_native_dev::chat_state::{EntryId, Role};
                    let present = browser.entries().iter().any(|entry| entry.role == Role::User
                        && matches!(&entry.id, EntryId::Sdk(entry_id) if entry_id == &id));
                    if !present && v.relay.is_none() {
                        // The production browser publishes the whole branch
                        // atomically. A missing user stays missing in that
                        // snapshot; only legacy window mode probes remote pages.
                        if browser.is_complete_mode() {
                            self.visited.insert(v.id.clone());
                            v.finish(false);
                            return false;
                        }
                        if (browser.index().is_none() && !v.attempted_index) || browser.index_continuation() {
                            v.attempted_index = true;
                            match chat.read_history(HistoryAction::Index, None) {
                                Ok(ticket) => v.stage = Stage::Index(ticket),
                                Err(_) => v.finish(true),
                            }
                            return false;
                        }
                        if !v.attempted_jump && browser.index().is_some_and(|index|
                            index.landmarks.iter().any(|mark| mark.entry_id == id))
                        {
                            v.attempted_jump = true;
                            let viewport = content.read(cx).history_viewport(&v.route);
                            match chat.read_history(HistoryAction::Jump { entry_id: id.clone() }, Some(&id)) {
                                Ok(ticket) => {
                                    v.stage = Stage::Page { ticket, viewport, step: None };
                                    return true;
                                }
                                Err(_) => v.finish(true),
                            }
                            return false;
                        }
                        self.visited.insert(v.id.clone());
                        v.finish(false);
                        return false;
                    }
                    Some(ReadingRestoreAnchor { user: id, relative_y: px(position.offset as f32),
                        legacy: position.reference == Some(ReadingReference::LegacyUserAnchorV1), relay: v.relay.clone() })
                } else {
                    v.finish(false);
                    return false;
                };
                // Root queues the token only after projecting the Ready page.
                v.pending_placement = Some(HistoryPlacement::Restore(ReadingRestore { anchor, live: v.restore_live.clone() }));
                v.stage = Stage::Place;
                return true;
            }
            Stage::Paint(token) => {
                let result = content.update(cx, |view, _| view.take_history_reading_placement(&v.route, *token));
                match result {
                    HistoryReadingPlacementResult::Pending => {},
                    HistoryReadingPlacementResult::Extend(edge, candidates) => {
                        if v.edge.is_none_or(|previous| previous == edge)
                            && let Some(browser) = chat.history().filter(|b| !b.is_complete_mode() && !b.pending() && b.error().is_none())
                            && let Some(from) = browser.cursor().cloned()
                        {
                            let action = match edge { HistoryEdge::Top => HistoryAction::ScrollOlder, HistoryEdge::Bottom => HistoryAction::ScrollNewer };
                            if let Some(relay) = candidates.into_iter().find(|row| chat.can_overlap_history(&action, &row.entry)) {
                                let viewport = content.read(cx).history_viewport(&v.route);
                                match chat.read_history(action, Some(&relay.entry)) {
                                    Ok(ticket) => {
                                        v.relay = Some(relay);
                                        v.edge = Some(edge);
                                        v.stage = Stage::Page { ticket, viewport, step: Some(PageStep { edge, from }) };
                                        return true;
                                    }
                                    Err(_) => { v.finish(true); return false; }
                                }
                            }
                        }
                        self.visited.insert(v.id.clone());
                        v.finish(false);
                    }
                    HistoryReadingPlacementResult::Applied => {
                        self.visited.insert(v.id.clone());
                        v.finish(false);
                        v.last_sample = content.read(cx).history_reading_measurement(&v.route)
                            .and_then(|sample| sample_position(sample, chat.history().is_some_and(|b| !b.can_newer())));
                    }
                    HistoryReadingPlacementResult::Unattainable | HistoryReadingPlacementResult::Retired => {
                        self.visited.insert(v.id.clone());
                        v.finish(false);
                    }
                }
            }
            Stage::Idle if (changed_gesture || v.last_sample.is_none())
                && chat.history().is_some_and(|b| !b.pending() && b.error().is_none()) => {
                let latest = chat.history().is_some_and(|b| !b.can_newer());
                if let Some(sample) = content.read(cx).history_reading_measurement(&v.route) {
                    v.gesture = gesture;
                    if let Some(position) = sample_position(sample, latest) {
                        let moved = changed_gesture && v.last_sample.as_ref().is_some_and(|before| before != &position);
                        v.last_sample = Some(position.clone());
                        if moved && v.saved_or_captured.as_ref() != Some(&position) && self.rpc.capture(v.receipt, position.clone()) {
                            v.saved_or_captured = Some(position);
                            v.save_at = Some(Instant::now() + SAVE_DELAY);
                        }
                    }
                }
            }
            _ => {}
        }
        if self.view.as_ref().and_then(|v| v.save_at).is_some_and(|at| Instant::now() >= at) { self.flush(chat); }
        false
    }

    pub fn apply(&mut self, chat: &BackendChat, route: &str, content: &Entity<MainView>, cx: &mut App) {
        let Some(v) = self.view.as_mut().filter(|v| matches!(v.stage, Stage::Place)) else { return; };
        if v.route != route || !v.owns(chat) || self.owner.borrow().state() != OwnerState::Ready {
            v.finish(false);
            return;
        }
        if !chat.history().is_some_and(|b| !b.pending() && b.error().is_none()) {
            v.finish(true);
            return;
        }
        let Some(placement) = v.pending_placement.take() else { return; };
        let Some(token) = self.tickets.get().checked_add(1).filter(|token| *token <= 9_007_199_254_740_991)
            else { v.finish(false); return; };
        self.tickets.set(token);
        let accepted = content.update(cx, |view, cx| view.queue_history_reading_placement(route, token, v.gesture, placement, cx));
        if accepted { v.stage = Stage::Paint(token); } else { v.finish(false); }
    }

    fn flush(&mut self, chat: &BackendChat) {
        let Some(v) = &mut self.view else { return; };
        if v.save_at.is_none() { return; }
        if matches!(v.stage, Stage::Failed) || !v.owns(chat) || !chat.history().is_some_and(|b| b.error().is_none()) {
            v.save_at = None;
            self.rpc.discard_capture(v.receipt);
            return;
        }
        if self.rpc.is_pending() { return; }
        v.save_at = None;
        if self.rpc.flush(&mut self.owner.borrow_mut(), &self.tickets, v.receipt).is_err() { v.finish(true); }
    }

    fn observe_owner_close(&mut self) -> bool {
        if !self.rpc.observe_owner_close(&self.owner.borrow()) { return false; }
        if let Some(view) = &mut self.view { view.save_at = None; }
        true
    }

}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snapshot_refresh_cancels_restore_and_resumes_measured_capture() {
        let mut rpc = BackendReading::new(7);
        let receipt = rpc.set_scope(Some(ReadingTarget {
            cwd: "/work".into(), session_path: "/sdk/session".into(), selection_revision: 1,
        })).unwrap().unwrap();
        let position = ReadingPosition { entry_id: Some("sdk-user".into()), offset: -12., follow: false, reference: None };
        let mut view = ViewScope {
            route: "route".into(), id: ("/work".into(), "/sdk/session".into(), "session".into()), selection: 1,
            branch: Branch { source: "old".into(), total: 10, leaf: Some("old-leaf".into()) }, receipt,
            gesture: HistoryReadingGesture { scope: 1, generation: 2 }, restore_live: Rc::new(Cell::new(true)),
            relay: None, edge: Some(HistoryEdge::Bottom), attempted_index: true, attempted_jump: true, touched: false,
            stage: Stage::Paint(12), position: Some(position.clone()), last_sample: Some(position.clone()),
            saved_or_captured: Some(position), pending_placement: None, save_at: Some(Instant::now()),
        };
        let restore_live = view.restore_live.clone();
        let branch = Branch { source: "fresh".into(), total: 11, leaf: Some("new-sdk-leaf".into()) };
        let (fresh, _) = rpc.refresh_scope(receipt).unwrap().unwrap();
        view.refresh(branch.clone(), fresh, ReadGate::Ready);
        assert!(!restore_live.get());
        assert!(view.branch == branch);
        assert_eq!(view.receipt, fresh);
        assert!(matches!(view.stage, Stage::Idle));
        assert!(view.touched);
        assert!(view.position.is_none() && view.last_sample.is_none() && view.save_at.is_none());
        assert!(view.saved_or_captured.is_none() && view.pending_placement.is_none());
        assert_eq!(view.gesture, HistoryReadingGesture { scope: 1, generation: 2 });
        view.refresh(branch.clone(), fresh, ReadGate::Failed);
        assert!(matches!(view.stage, Stage::Failed));
        view.refresh(branch, fresh, ReadGate::Unread);
        assert!(matches!(view.stage, Stage::Unread));
    }

    #[test]
    fn bottom_geometry_alone_keeps_user_reading_anchor() {
        let sample = HistoryReadingMeasurement {
            anchor: Some(("actual-sdk-user".into(), px(-14.))), at_bottom: true, following: false,
            clip: Bounds::default(), gesture: HistoryReadingGesture::default(),
        };
        let position = sample_position(sample.clone(), true).unwrap();
        assert_eq!(position.entry_id.as_deref(), Some("actual-sdk-user"));
        assert_eq!(position.offset, -14.);
        assert!(!position.follow);
        assert!(!sample_position(HistoryReadingMeasurement { following: true, ..sample.clone() }, false).unwrap().follow);
        assert!(sample_position(HistoryReadingMeasurement { following: true, ..sample }, true).unwrap().follow);
    }

    #[test]
    fn relay_requires_monotonic_overlap_on_exact_branch() {
        let cursor = |start, end| HistoryCursor { start, end, total: 205, leaf_id: Some("leaf".into()) };
        let forward = PageStep { edge: HistoryEdge::Bottom, from: cursor(0, 80) };
        assert!(forward.advanced(&cursor(40, 120)));
        assert!(!forward.advanced(&cursor(0, 80)));
        assert!(!forward.advanced(&cursor(80, 160)));
        assert!(!forward.advanced(&HistoryCursor { leaf_id: Some("other".into()), ..cursor(40, 120) }));
        let last = PageStep { edge: HistoryEdge::Bottom, from: cursor(120, 200) };
        assert!(last.advanced(&cursor(125, 205)));
        let reverse = PageStep { edge: HistoryEdge::Top, from: cursor(25, 105) };
        assert!(reverse.advanced(&cursor(0, 65)));
        assert!(!reverse.advanced(&cursor(55, 135)));
    }
}

fn sample_position(sample: HistoryReadingMeasurement, latest: bool) -> Option<ReadingPosition> {
    if latest && sample.at_bottom && sample.following {
        return Some(ReadingPosition { entry_id: None, offset: 0., follow: true, reference: None });
    }
    let (entry_id, offset) = sample.anchor?;
    let offset = f64::from(f32::from(offset));
    Some(ReadingPosition { entry_id: Some(entry_id), offset: if offset == 0. { 0. } else { offset }, follow: false, reference: None })
}
