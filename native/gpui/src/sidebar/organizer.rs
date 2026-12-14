//! Sidebar organizer display state. Paths are joined through exact catalog
//! receipts, independently of favorites and of the current chat selection.
use std::collections::{BTreeMap, BTreeSet};

use gpui::{Context, EventEmitter};
use pion_native_dev::conversation_state::ConversationTarget;

use super::SidebarView;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum OrganizerPage { Archive, NewFolder, SelectedSession }

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct OrganizerIntent {
    pub epoch: u64,
    pub cwd: String,
    pub page: OrganizerPage,
    /// Exact saved-session path for SelectedSession, never a draft or a route guess.
    pub path: Option<String>,
    pub row: Option<RowOrganizerIntent>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RowOrganizerAction { Archive, Move, Rename, Copy, Fork, Delete }

impl RowOrganizerAction {
    pub(crate) fn needs_selection(self) -> bool { !matches!(self, Self::Archive | Self::Move) }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct RowOrganizerIntent {
    pub route: String,
    pub target: ConversationTarget,
    pub action: RowOrganizerAction,
    pub selection: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct OrganizerFolder {
    pub id: String,
    pub name: String,
    pub parent: Option<String>,
    pub collapsed: bool,
    pub order: Option<u64>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct OrganizerPlacement {
    pub folder: Option<String>,
    pub order: Option<u64>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct OrganizerLayout {
    pub folders: Vec<OrganizerFolder>,
    pub placements: BTreeMap<String, OrganizerPlacement>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct SidebarOrganizerProjection {
    pub epoch: u64,
    pub cwd: String,
    pub revision: u64,
    pub archived_paths: BTreeSet<String>,
    pub layout: OrganizerLayout,
}

/// A right-click action carries both the captured row and the source view
/// lease. The display label is only used by the ordinary catalog open UI.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SessionMenuOperation { Favorite(Option<bool>), Organize(RowOrganizerAction), DiscardLocalDraft }

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct SessionMenuIntent {
    pub epoch: u64,
    pub cwd: String,
    pub selection: Option<(u64, ConversationTarget)>,
    pub route: String,
    pub target: ConversationTarget,
    pub label: String,
    pub operation: SessionMenuOperation,
}

impl EventEmitter<OrganizerIntent> for SidebarView {}
impl EventEmitter<SessionMenuIntent> for SidebarView {}

#[derive(Clone)]
pub(crate) struct SidebarPatch {
    pub cwd: String,
    pub change: serde_json::Value,
}
impl EventEmitter<SidebarPatch> for SidebarView {}

impl SidebarView {
    /// Set this after `set_backend_sessions` and before applying organizer data.
    /// Readiness gates new UI intents separately from the last valid display.
    pub(crate) fn set_organizer_owner(&mut self, epoch: u64, cwd: &str, ready: bool) -> bool {
        let previous_epoch = self.tree.organizer_epoch();
        let changed = self.tree.set_organizer_owner(epoch, cwd, ready);
        if changed && previous_epoch != Some(epoch) { self.project.retire_press(); }
        changed
    }

    pub(crate) fn needs_organizer_projection(&self) -> bool {
        self.tree.archive_count().is_none()
    }

    /// Exact-cwd catalog receipts, including allocated drafts with retained route
    /// keys. The ordinary sidebar rows and pending-request inputs stay unfiltered.
    pub(crate) fn set_organizer_routes(&mut self, cwd: &str, routes: impl IntoIterator<Item = (String, String)>) -> bool {
        self.tree.set_organizer_routes(cwd, routes)
    }

    pub(crate) fn apply_sidebar_patch(&mut self, projection: SidebarOrganizerProjection) -> bool {
        if self.tree.backend_project() == Some(&projection.cwd) && self.tree.organizer_epoch() == Some(projection.epoch) {
            return self.project_organizer(projection);
        }
        let changed = self.tree.set_display_organizer(&projection);
        if changed {
            self.tree.invalidate_rows();
            self.retire_invalid_row_press();
        }
        changed
    }

    pub(crate) fn project_organizer(&mut self, projection: SidebarOrganizerProjection) -> bool {
        let (changed, layout_changed) = self.tree.project_organizer_update(projection);
        if layout_changed {
            self.project.retire_press();
            // Consume a hidden target even if a newer layout reveals it
            // before the next prepaint. Other rows keep their own press.
            self.retire_invalid_row_press();
            self.session_scroll.cancel();
        }
        changed
    }

    pub(super) fn organizer_intent(&self, page: OrganizerPage) -> Option<OrganizerIntent> {
        let (epoch, cwd) = self.tree.organizer_owner()?;
        let path = if page == OrganizerPage::SelectedSession {
            Some(self.tree.organizer_path(self.tree.selected()?)?.to_owned())
        } else { None };
        Some(OrganizerIntent { epoch, cwd: cwd.to_owned(), page, path, row: None })
    }

    pub(super) fn emit_organizer(&self, intent: &OrganizerIntent, cx: &mut Context<Self>) {
        if self.organizer_intent(intent.page).as_ref() == Some(intent) { cx.emit(intent.clone()); }
    }
}
