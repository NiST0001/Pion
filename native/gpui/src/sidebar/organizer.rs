//! Sidebar organizer display state. Paths are joined through exact catalog
//! receipts, independently of favorites and of the current chat selection.
use std::collections::{BTreeMap, BTreeSet};

use gpui::EventEmitter;
use pion_native_dev::conversation_state::ConversationTarget;

use super::SidebarView;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ArchiveIntent {
    pub epoch: u64,
    pub cwd: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RowOrganizerAction { Move, Rename, Copy, Fork, Rewind, Delete }

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum FolderAction { Create, Rename, Move, Delete }

pub(crate) struct FolderIntent {
    pub cwd: String,
    pub id: String,
    pub action: FolderAction,
}
impl EventEmitter<FolderIntent> for SidebarView {}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct FolderTarget {
    pub id: Option<String>,
    pub label: String,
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

/// Menu clicks and folder drops carry the same row and source view lease.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SessionMenuOperation { Favorite(bool), Archive, Organize(RowOrganizerAction), DiscardLocalDraft }

impl SessionMenuOperation {
    pub(crate) fn in_place(self) -> bool { matches!(self, Self::Archive | Self::Favorite(_)) }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct SessionMenuIntent {
    pub epoch: u64,
    pub cwd: String,
    pub selection: Option<(u64, ConversationTarget)>,
    pub route: String,
    pub target: ConversationTarget,
    pub label: String,
    pub operation: SessionMenuOperation,
    pub drop_target: Option<FolderTarget>,
}

impl EventEmitter<ArchiveIntent> for SidebarView {}
impl EventEmitter<SessionMenuIntent> for SidebarView {}

#[derive(Clone)]
pub(crate) struct SidebarPatch {
    pub cwd: String,
    pub change: serde_json::Value,
}
impl EventEmitter<SidebarPatch> for SidebarView {}

impl SidebarView {
    /// Set this after `set_backend_scope` and before applying organizer data.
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

    pub(super) fn archive_intent(&self) -> Option<ArchiveIntent> {
        let (epoch, cwd) = self.tree.organizer_owner()?;
        Some(ArchiveIntent { epoch, cwd: cwd.to_owned() })
    }
}
