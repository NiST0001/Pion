//! Sidebar organizer display state. Paths are joined through exact catalog
//! receipts, independently of favorites and of the current chat selection.
use std::collections::{BTreeMap, BTreeSet};

use gpui::{Context, EventEmitter};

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

impl EventEmitter<OrganizerIntent> for SidebarView {}

impl SidebarView {
    /// Set this after `set_backend_sessions` and before applying organizer data.
    /// Readiness gates new UI intents separately from the last valid display.
    pub(crate) fn set_organizer_owner(&mut self, epoch: u64, cwd: &str, ready: bool) -> bool {
        let changed = self.tree.set_organizer_owner(epoch, cwd, ready);
        if changed { self.project.retire_press(); }
        changed
    }

    /// Exact-cwd catalog receipts, including allocated drafts with retained route
    /// keys. The ordinary sidebar rows and pending-request inputs stay unfiltered.
    pub(crate) fn set_organizer_routes(&mut self, cwd: &str, routes: impl IntoIterator<Item = (String, String)>) -> bool {
        self.tree.set_organizer_routes(cwd, routes)
    }

    pub(crate) fn project_organizer(&mut self, projection: SidebarOrganizerProjection) -> bool {
        let changed = self.tree.project_organizer(projection);
        if changed {
            self.project.retire_press();
            self.session_scroll.cancel();
        }
        changed
    }

    pub(super) fn organizer_intent(&self, page: OrganizerPage) -> Option<OrganizerIntent> {
        let (epoch, cwd) = self.tree.organizer_owner()?;
        let path = if page == OrganizerPage::SelectedSession {
            Some(self.tree.organizer_path(self.tree.selected()?)?.to_owned())
        } else { None };
        Some(OrganizerIntent { epoch, cwd: cwd.to_owned(), page, path })
    }

    pub(super) fn emit_organizer(&self, intent: &OrganizerIntent, cx: &mut Context<Self>) {
        if self.organizer_intent(intent.page).as_ref() == Some(intent) { cx.emit(intent.clone()); }
    }
}
