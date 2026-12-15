//! One explicit sidebar menu click, attached to the existing selection owners.
//! Dropping it retires only the follow-up; wire slots drain in their owners.
use super::{App, Entity, MainView, Selection, Window, Workspace};
use crate::sidebar::{favorites::{FavoriteIntent, FavoriteStatus}, organizer::{OrganizerIntent, OrganizerPage,
    RowOrganizerIntent, SessionMenuIntent, SessionMenuOperation, SidebarPatch}};

const NOT_SENT: &str = "目标会话未核验或已变更；操作未提交，请从侧栏重新选择。";
const FAVORITE_NOT_SENT: &str = "目标会话的收藏状态暂不可用；操作未提交，请重试。";

pub(super) struct Followup {
    intent: SessionMenuIntent,
    catalog_generation: Option<u64>,
    // Catalog opens supply this only from the original, correlated ACK.
    // Ordinary opens capture the exact local incarnation and wait for its ACK.
    selected: Option<Selection>,
}

impl Followup {
    fn owns(&self, epoch: u64, current: Option<&Selection>, revision: u64) -> bool {
        self.intent.epoch == epoch && self.selected.as_ref().is_some_and(|expected|
            expected.target == self.intent.target && expected.revision == revision && current == Some(expected))
    }
}

impl Workspace {
    pub(crate) fn session_menu_pending(&self) -> bool { self.session_menu.is_some() }

    pub(crate) fn retire_session_menu(&mut self) {
        if let Some(followup) = self.session_menu.take() {
            if followup.selected.is_none() { self.chat.retire_catalog_open(false); }
            self.workbench_notice(NOT_SENT);
        }
    }

    pub(crate) fn start_session_menu(&mut self, intent: &SessionMenuIntent, exposed: bool,
        content: &Entity<MainView>, window: &mut Window, cx: &mut App,
    ) {
        if intent.operation == SessionMenuOperation::DiscardLocalDraft {
            self.start_local_draft_discard(intent, exposed, content, window, cx);
            return;
        }
        self.retire_session_menu();
        let (source, epoch, revision, active) = self.workbench_scope_parts(true);
        if !exposed || !active
            || self.pending_jump.is_some() || self.project_picker.selecting() || self.catalog_navigation_pending()
            || intent.epoch != epoch || intent.cwd != self.chat.cwd()
            || intent.target.history_target().is_none()
            || intent.selection.as_ref().map(|(revision, target)| (*revision, target)) != source.map(|target| (revision, target))
            || self.chat.selection().is_some_and(|s| s.revision != self.chat.selection_revision())
        {
            self.workbench_notice(NOT_SENT);
            return;
        }
        let generation = self.catalog_generation_for(&intent.target);
        let listed = self.chat.registered_session_targets().find(|(route, target)|
            (*route == intent.route.as_str() || generation.is_some()) && *target == &intent.target).map(|(route, _)| route.to_owned());
        // Archive is a sidebar edit. Keep the active conversation and its editor in place.
        if intent.operation == SessionMenuOperation::Archive {
            if listed.is_none() && generation.is_none() {
                self.workbench_notice(NOT_SENT);
                return;
            }
            self.notice = None;
            self.save_sidebar_patch(SidebarPatch { cwd: intent.target.cwd.clone(),
                change: serde_json::json!({"type":"archiveSession","path":intent.target.session_path,"sessionId":intent.target.session_id}) });
            return;
        }
        let current = self.chat.selection();
        let same_selection = current.is_some_and(|s| s.target == intent.target);
        let mut followup = Followup { intent: intent.clone(), selected: None, catalog_generation: None };
        if (listed.is_some() || generation.is_some()) && same_selection && self.chat.draft_selection_ready() {
            followup.selected = current.cloned();
            if listed.is_none() { followup.catalog_generation = generation; }
        } else if let Some(route) = listed {
            // Existing exact same-tree selection, without the left-click resume intent.
            // Keep the source editor/IME gate and its actual draft receipt.
            if let Err(notice) = self.catalog_editor(current, exposed, content, window, cx) {
                self.workbench_notice(notice);
                return;
            }
            if !self.select_intent(Some(&route), false, false, cx) {
                self.workbench_notice(NOT_SENT);
                return;
            }
            let Some(selected) = self.chat.selection().filter(|s| s.target == intent.target && s.route == route) else {
                self.workbench_notice(NOT_SENT);
                return;
            };
            followup.selected = Some(selected.clone());
        } else {
            let Some(generation) = generation else {
                self.workbench_notice(NOT_SENT);
                return;
            };
            if let Err(notice) = self.begin_sidebar_catalog_open(&intent.target, &intent.label, generation, false, exposed, content, window, cx) {
                self.workbench_notice(notice);
                return;
            }
            followup.catalog_generation = Some(generation);
        }
        self.session_menu = Some(followup);
        self.notice = None;
        self.dirty = true;
    }

    pub(super) fn session_menu_catalog_result(&mut self, result: Result<&Selection, &'static str>) {
        if let Some(followup) = &mut self.session_menu && followup.selected.is_none() {
            if let Ok(selection) = result && followup.intent.target == selection.target {
                followup.selected = Some(selection.clone());
            } else {
                self.retire_session_menu();
            }
        }
    }

    // Recheck after each owner event, including several arrivals within one
    // pump. A later callback for B must never reattach after B→A→B.
    pub(super) fn recheck_session_menu_selection(&mut self) {
        let Some(followup) = self.session_menu.as_ref() else { return; };
        if (followup.selected.is_none() && followup.catalog_generation.is_some_and(|generation|
            self.catalog_generation_for(&followup.intent.target) != Some(generation)))
            || if followup.selected.is_some() {
                !followup.owns(self.chat.epoch(), self.chat.selection(), self.chat.selection_revision())
                    || (!self.chat.draft_selection_ready() && !self.chat.session_selection_pending())
            } else { !self.catalog_navigation_pending() }
        {
            self.retire_session_menu();
        }
    }

    /// Called by Root in the input/pump turn only. Recheck before exchanging
    /// view ownership with P4 or entering the existing writable favorite lane.
    pub(crate) fn take_session_menu_organizer(&mut self, exposed: bool) -> Option<OrganizerIntent> {
        if !exposed || self.pending_jump.is_some() || self.project_picker.selecting() {
            self.retire_session_menu();
            return None;
        }
        self.recheck_session_menu_selection();
        let followup = self.session_menu.as_ref()?;
        let selected = followup.selected.as_ref().filter(|_| self.chat.draft_selection_ready())?;
        if !self.chat.registered_session_targets().any(|(route, target)| route == selected.route.as_str() && target == &selected.target) {
            self.retire_session_menu();
            return None;
        }
        let epoch = followup.intent.epoch;
        let selected = selected.clone();
        let path = selected.target.session_path.as_ref()?;
        match followup.intent.operation {
            SessionMenuOperation::Archive | SessionMenuOperation::DiscardLocalDraft => None,
            SessionMenuOperation::Organize(action) => {
                let row = RowOrganizerIntent { route: selected.route, target: selected.target.clone(), action, selection: selected.revision };
                let intent = OrganizerIntent { epoch, cwd: selected.target.cwd.clone(),
                    page: OrganizerPage::SelectedSession, path: Some(path.clone()), row: Some(row) };
                self.session_menu = None;
                Some(intent)
            }
            SessionMenuOperation::Favorite(desired) => {
                let view = self.favorites.project();
                if view.cwd != selected.target.cwd || view.status == FavoriteStatus::Loading {
                    self.favorites.sync(&mut self.owner.borrow_mut(), &self.chat.tickets(), self.chat.cwd(), None);
                    return None;
                }
                let favorite = desired.unwrap_or_else(|| !view.paths.contains(path));
                let intent = view.writable_snapshot.filter(|_| view.status == FavoriteStatus::Ready
                    && view.paths.contains(path) != favorite).map(|snapshot| FavoriteIntent::Set {
                    cwd: selected.target.cwd.clone(), path: path.clone(), snapshot, favorite,
                });
                self.session_menu = None;
                if let Some(intent) = intent {
                    self.favorites.sync(&mut self.owner.borrow_mut(), &self.chat.tickets(), self.chat.cwd(), Some(intent));
                    if self.favorites.project().status != FavoriteStatus::Saving { self.workbench_notice(FAVORITE_NOT_SENT); }
                } else if view.status != FavoriteStatus::Ready || view.paths.contains(path) != favorite {
                    self.workbench_notice(FAVORITE_NOT_SENT);
                }
                self.dirty = true;
                None
            }
        }
    }

    pub(crate) fn session_menu_not_sent(&mut self) { self.workbench_notice(NOT_SENT); }

    pub(crate) fn is_background_draft_discard(&self, intent: &SessionMenuIntent) -> bool {
        self.chat.route() != Some(intent.route.as_str())
    }

    fn start_local_draft_discard(&mut self, intent: &SessionMenuIntent, exposed: bool,
        content: &Entity<MainView>, window: &mut Window, cx: &mut App,
    ) {
        let SessionMenuIntent { epoch, cwd, route, target, selection, .. } = intent;
        let (source, owner_epoch, revision, active) = self.workbench_scope_parts(true);
        let current = self.chat.route() == Some(route.as_str());
        if !exposed || !active || *epoch != owner_epoch || cwd != self.chat.cwd()
            || &target.cwd != cwd || target.session_path.is_some() || target.session_id.is_some()
            || selection.as_ref().map(|(revision, target)| (*revision, target)) != source.map(|target| (revision, target))
            || self.local_draft_discarded(cwd, route) || !self.chat.can_discard_local_draft(cwd, route)
            || (current && (self.pending_jump.is_some() || self.project_picker.selecting()
                || self.media_active(cx) || self.reference_preparing() || self.removed.is_some()))
            || (content.read(cx).backend_draft_entity(route, cx).is_some()
                && content.update(cx, |view, cx| view.completed_backend_draft_receipt(route, window, cx)).is_none())
        {
            self.workbench_notice("草稿状态已变更或仍在编辑，删除未提交。");
            return;
        }
        let cas = self.draft_catalog.revision(cwd, route);
        let result = self.drafts.discard_local(&mut self.owner.borrow_mut(), &self.chat.tickets(), cwd, route, cas);
        if result.is_ok() {
            if current { content.update(cx, |view, cx| view.set_backend_draft_frozen(true, cx)); }
            self.dirty = true;
        } else {
            self.workbench_notice("草稿删除未提交，请重试。");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sidebar::organizer::RowOrganizerAction;
    use pion_native_dev::conversation_state::ConversationTarget;

    #[test]
    fn target_requires_exact_worktree_path_id_epoch_and_selection_incarnation() {
        let target = ConversationTarget { cwd: "/work-b".into(), session_path: Some("/sdk/b.jsonl".into()), session_id: Some("b".into()) };
        let selected = Selection { route: "row-b".into(), target: target.clone(), revision: 5 };
        let mut followup = Followup { selected: None, catalog_generation: Some(9), intent: SessionMenuIntent {
            epoch: 2, cwd: "/work-a".into(), selection: None, route: "catalog-b".into(), label: "同名".into(),
            target, operation: SessionMenuOperation::Organize(RowOrganizerAction::Delete),
        }};
        assert!(!followup.owns(2, Some(&selected), 5), "a catalog row is not the select ACK");
        followup.selected = Some(selected.clone());
        assert!(followup.owns(2, Some(&selected), 5));
        assert!(!followup.owns(3, Some(&selected), 5));
        assert!(!followup.owns(2, Some(&selected), 6));
        for replacement in [
            ConversationTarget { cwd: "/work-a".into(), ..selected.target.clone() },
            ConversationTarget { session_path: Some("/sdk/a.jsonl".into()), ..selected.target.clone() },
            ConversationTarget { session_id: Some("replacement".into()), ..selected.target.clone() },
        ] {
            assert!(!followup.owns(2, Some(&Selection { target: replacement, ..selected.clone() }), 5));
        }
        assert!(!followup.owns(2, Some(&Selection { revision: 7, ..selected }), 7));
    }
}
