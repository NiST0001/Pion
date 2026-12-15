//! Shared organizer projections and serialized sidebar writes.
use std::{cell::Cell, collections::{BTreeMap, BTreeSet}, fs, path::Path};

use gpui::{App, Entity};
use serde::{Deserialize, Deserializer};

use crate::{p4_sessions::OrganizerProjection, sidebar::{SidebarView, organizer::{OrganizerFolder, OrganizerIntent,
    OrganizerLayout, OrganizerPage, OrganizerPlacement, SidebarOrganizerProjection}}};
use super::{Method, OwnerEvent, OwnerState, Workspace, workbench_host::session_payload};
use crate::{business_wire::BusinessRequest, sidebar::organizer::SidebarPatch};
use serde_json::json;
use std::collections::VecDeque;

const FILE: &str = "pion-session-organization.json";
use crate::agent_wire::SAFE_INTEGER as SAFE;

#[derive(Default)]
pub(super) struct SidebarOrganizer {
    pub(super) catalog_cwd: String,
    pub(super) routes_published: Cell<Option<(u64, u64)>>,
    initial: Option<InitialOrganization>,
    flight: Option<BusinessRequest>,
    queue: VecDeque<SidebarPatch>,
    changed: BTreeSet<String>,
}
impl SidebarOrganizer {
    // Check at dispatch, after any earlier write has established the new baseline.
    fn fold_unchanged(&self, cwd: &str, change: &serde_json::Value) -> bool {
        change["type"] == "setFolderCollapsed" && self.initial.as_ref()
            .and_then(|cache| cache.worktrees.get(cwd))
            .and_then(|tree| tree.layout.folders.iter().find(|folder| change["id"] == folder.id))
            .is_some_and(|folder| change["collapsed"] == folder.collapsed)
    }

    fn remember(&mut self, projection: &OrganizerProjection) {
        let cache = self.initial.get_or_insert_with(Default::default);
        if projection.revision < cache.revision { return; }
        cache.revision = projection.revision;
        cache.worktrees.insert(projection.cwd.clone(), Worktree {
            archive: projection.archived_paths.clone(), layout: projection.layout.clone(),
        });
    }

    pub(super) fn catalog_layouts(&self, epoch: u64, catalog: &crate::project_catalog::ProjectCatalog)
        -> BTreeMap<String, SidebarOrganizerProjection>
    {
        let Some(initial) = &self.initial else { return BTreeMap::new(); };
        catalog.projects.iter().flat_map(|project| &project.branches)
            .filter(|branch| initial.worktrees.contains_key(&branch.cwd))
            .map(|branch| (branch.cwd.clone(), initial.projection(epoch, &branch.cwd))).collect()
    }

    pub(super) fn load(profile: &Path, cwd: &str) -> Self {
        Self { catalog_cwd: cwd.into(), routes_published: Cell::new(None), initial: InitialOrganization::read(profile), ..Default::default() }
    }
}

#[derive(Default)]
struct Worktree {
    archive: BTreeSet<String>,
    layout: OrganizerLayout,
}
#[derive(Default)]
struct InitialOrganization {
    revision: u64,
    worktrees: BTreeMap<String, Worktree>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct StoreSnapshot { version: u64, revision: u64, folders: Vec<StoreFolder>, sessions: Vec<StorePlacement> }

// Store optional fields are omitted, never null.
fn present<'de, D: Deserializer<'de>, T: Deserialize<'de>>(d: D) -> Result<Option<T>, D::Error> {
    T::deserialize(d).map(Some)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct StoreFolder {
    id: String,
    cwd: String,
    name: String,
    #[serde(default, deserialize_with = "present")]
    parent_id: Option<String>,
    #[serde(default)]
    collapsed: bool,
    #[serde(default)]
    archive_only: bool,
    #[serde(default, deserialize_with = "present")]
    order: Option<u64>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct StorePlacement {
    cwd: String,
    path: String,
    #[serde(default, deserialize_with = "present")]
    folder_id: Option<String>,
    #[serde(default, deserialize_with = "present")]
    archive_folder_id: Option<String>,
    #[serde(default)]
    archived: bool,
    #[serde(default, rename = "title", deserialize_with = "present")]
    _title: Option<String>,
    #[serde(default, deserialize_with = "present")]
    order: Option<u64>,
}

fn text(value: &str) -> bool { !value.trim().is_empty() }

impl InitialOrganization {
    fn read(profile: &Path) -> Option<Self> {
        if !profile.is_absolute() { return None; }
        let bytes = fs::read(profile.join(FILE)).ok()?;
        Self::parse(&bytes)
    }

    fn parse(bytes: &[u8]) -> Option<Self> {
        let data: StoreSnapshot = serde_json::from_slice(bytes).ok()?;
        if data.version != 1 || data.revision > SAFE { return None; }
        let mut folders = BTreeMap::new();
        for f in &data.folders {
            if !text(&f.id) || !text(&f.cwd) || f.cwd.contains('\0') || !text(&f.name) || f.order.is_some_and(|n| n > SAFE)
                || folders.insert(f.id.as_str(), f).is_some() { return None; }
        }
        let mut checked = BTreeSet::new();
        for f in &data.folders {
            let mut visiting = BTreeSet::new();
            let mut current = Some(f.id.as_str());
            while let Some(id) = current {
                let node = folders.get(id).filter(|node| node.cwd == f.cwd && node.archive_only == f.archive_only)?;
                if checked.contains(id) { break; }
                if !visiting.insert(id) { return None; }
                current = node.parent_id.as_deref();
            }
            checked.extend(visiting);
        }
        let mut worktrees = BTreeMap::<String, Worktree>::new();
        for p in data.sessions {
            if !text(&p.cwd) || !text(&p.path) || p.cwd.contains('\0') || p.path.contains('\0')
                || p.order.is_some_and(|n| n > SAFE)
                || p.folder_id.as_deref().is_some_and(|id| folders.get(id).is_none_or(|f| f.cwd != p.cwd || f.archive_only))
                || p.archive_folder_id.as_deref().is_some_and(|id| !p.archived || folders.get(id).is_none_or(|f| f.cwd != p.cwd || !f.archive_only))
            { return None; }
            let worktree = worktrees.entry(p.cwd).or_default();
            if p.archived { worktree.archive.insert(p.path.clone()); }
            if worktree.layout.placements.insert(p.path, OrganizerPlacement { folder: p.folder_id, order: p.order }).is_some() {
                return None;
            }
        }
        for f in data.folders.into_iter().filter(|f| !f.archive_only) {
            worktrees.entry(f.cwd).or_default().layout.folders.push(OrganizerFolder {
                id: f.id, name: f.name, parent: f.parent_id, order: f.order, collapsed: f.collapsed,
            });
        }
        Some(Self { revision: data.revision, worktrees })
    }

    fn projection(&self, epoch: u64, cwd: &str) -> SidebarOrganizerProjection {
        let entry = self.worktrees.get(cwd);
        SidebarOrganizerProjection { epoch, cwd: cwd.into(), revision: self.revision,
            archived_paths: entry.map(|tree| tree.archive.clone()).unwrap_or_default(),
            layout: entry.map(|tree| tree.layout.clone()).unwrap_or_default() }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, os::unix::fs::symlink, time::{SystemTime, UNIX_EPOCH}};

    #[test]
    fn organizer_startup_reads_complete_metadata_and_restores_exact_worktree() {
        let root = std::env::temp_dir().join(format!("pion-organizer-{}-{}", std::process::id(),
            SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos()));
        fs::create_dir(&root).unwrap();
        struct Remove(std::path::PathBuf);
        impl Drop for Remove { fn drop(&mut self) { let _ = fs::remove_dir_all(&self.0); } }
        let _cleanup = Remove(root.clone());
        let path = root.join(FILE);
        assert!(InitialOrganization::read(&root).is_none());
        let json = br#"{"version":1,"revision":4,"folders":[
            {"id":"parent","cwd":"/work","name":"Parent","collapsed":true},
            {"id":"child","cwd":"/work","name":"Child","parentId":"parent","order":3},
            {"id":"archive","cwd":"/work","name":"Archive","archiveOnly":true}],
            "sessions":[{"cwd":"/work","path":"/example.jsonl","folderId":"child","archiveFolderId":"archive","archived":true,"order":7},
                        {"cwd":"/work-other","path":"/example.jsonl","archived":false}]}"#;
        fs::write(&path, json).unwrap();
        let org = InitialOrganization::read(&root).unwrap();
        let restored = org.projection(2, "/work");
        assert_eq!((restored.epoch, restored.revision), (2, 4));
        assert!(restored.archived_paths.contains("/example.jsonl"));
        assert_eq!(restored.layout.folders.len(), 2);
        assert!(restored.layout.folders[0].collapsed);
        assert_eq!(restored.layout.folders[1].parent.as_deref(), Some("parent"));
        assert_eq!(restored.layout.placements["/example.jsonl"].order, Some(7));
        assert!(org.projection(2, "/work-other").archived_paths.is_empty());
        assert_eq!(fs::read(&path).unwrap(), json);
        fs::rename(&path, root.join("elsewhere.json")).unwrap();
        symlink(root.join("elsewhere.json"), &path).unwrap();
        assert!(InitialOrganization::read(&root).is_some());
        let mut large = json.to_vec();
        large.extend(std::iter::repeat_n(b' ', 2 * 1024 * 1024));
        fs::write(&path, &large).unwrap();
        assert!(InitialOrganization::read(&root).is_some());
        fs::write(&path, b"{broken-json").unwrap();
        assert!(InitialOrganization::read(&root).is_none());
        assert_eq!(fs::read(&path).unwrap(), b"{broken-json");
    }

    #[test]
    fn sidebar_reply_preserves_other_worktree_and_advances_the_shared_revision() {
        let mut state = SidebarOrganizer::default();
        for (revision, cwd) in [(4, "/first"), (5, "/other")] {
            let value = json!({"cwd":cwd,"sessions":[],
                "unsupported":["copy","fork","revert","rename","delete","migrate"],
                "organization":{"version":1,"revision":revision,
                    "folders":[{"cwd":cwd,"id":cwd,"name":"Folder","collapsed":true,"order":1}],
                    "sessions":[{"cwd":cwd,"path":"/saved.jsonl","order":0}]}});
            let projection = OrganizerProjection::from_sidebar_reply(&value, cwd, 7).unwrap();
            state.remember(&projection);
        }
        let cache = state.initial.unwrap();
        for cwd in ["/first", "/other"] {
            let saved = cache.projection(7, cwd);
            assert_eq!(saved.revision, 5);
            assert_eq!(saved.layout.placements["/saved.jsonl"].order, Some(0));
            assert!(saved.layout.folders[0].collapsed);
        }
    }

    #[test]
    fn organizer_startup_rejects_invalid_store_without_partial_projection() {
        for value in [
            r#"{"version":1,"revision":4,"folders":[{"cwd":"/a","id":"a","name":"A","parentId":"a"}],"sessions":[]}"#,
            r#"{"version":1,"revision":4,"folders":[{"cwd":"/a","id":"a","name":"A"}],"sessions":[{"cwd":"/b","path":"/x","folderId":"a"}]}"#,
            r#"{"version":1,"revision":4,"folders":[],"sessions":[{"cwd":"/a","path":"/x","archived":true},{"cwd":"/a","path":"/x"}]}"#,
            r#"{"version":1,"revision":4,"folders":[],"sessions":[{"cwd":"/a","path":"/x","order":null}]}"#,
        ] {
            assert!(InitialOrganization::parse(value.as_bytes()).is_none(), "{value}");
        }
    }
}

fn sidebar_save_error(request: &BusinessRequest) -> &'static str {
    if request.params["args"]["change"]["type"] == "archiveSession" {
        "会话归档失败，请刷新后重试。"
    } else {
        "侧栏布局保存失败，请重新整理"
    }
}

fn live_projection(projection: &OrganizerProjection) -> SidebarOrganizerProjection {
    SidebarOrganizerProjection { epoch: projection.epoch, cwd: projection.cwd.clone(), revision: projection.revision,
        archived_paths: projection.archived_paths.clone(), layout: projection.layout.clone() }
}

impl Workspace {
    pub(crate) fn save_sidebar_patch(&mut self, patch: SidebarPatch) {
        if !self.organizer_ready() { return; }
        self.sidebar_organizer.queue.push_back(patch);
        self.dispatch_sidebar_patch();
    }

    fn dispatch_sidebar_patch(&mut self) {
        if self.sidebar_organizer.flight.is_some() { return; }
        while let Some(SidebarPatch { cwd, mut change }) = self.sidebar_organizer.queue.pop_front() {
            if self.sidebar_organizer.fold_unchanged(&cwd, &change) { continue; }
            let Some(ticket) = self.workbench_ticket() else { return; };
            // Each local edit starts from the previous committed profile revision.
            let revision = self.sidebar_organizer.initial.as_ref().map_or(0, |cache| cache.revision);
            if change["type"] == "reorderItems" { change["expectedRevision"] = json!(revision); }
            let request = BusinessRequest { ticket, method: Method::BusinessRequest, params: json!({
                "domain":"sessions", "operation":"sidebar.patch", "intentRevision":ticket, "target":null,
                "args":{"cwd":cwd, "expectedRevision":revision, "change":change},
            }) };
            if self.owner.borrow_mut().request(request.method, request.params.clone(), ticket).is_ok() {
                self.sidebar_organizer.flight = Some(request);
                break;
            }
            self.workbench_notice(sidebar_save_error(&request));
        }
    }

    /// The regular pump stops when the window retires. Finish only submitted
    /// sidebar edits and the original command acknowledgements before shutdown.
    pub(crate) fn poll_sidebar_close(&mut self, cx: &mut App) -> bool {
        if self.sidebar_organizer.flight.is_some() {
            let events = self.owner.borrow_mut().poll();
            for event in events {
                self.sidebar_patch_event(&event);
                for &ticket in self.command_intents.keys() {
                    self.commands.owner_event_for(ticket, &event, None, false, cx);
                }
            }
            if self.sidebar_organizer.flight.is_some() && self.owner.borrow().state() == OwnerState::Ready {
                return false;
            }
        }
        self.chat.close();
        true
    }

    pub(super) fn sidebar_patch_event(&mut self, event: &OwnerEvent) {
        let state = &mut self.sidebar_organizer;
        let Some(request) = &state.flight else { return; };
        let epoch = self.chat.epoch();
        let result = match event {
            OwnerEvent::Response(r) if r.ticket == request.ticket && r.connection_epoch == epoch && r.method == request.method =>
                session_payload(request, r).and_then(|payload| OrganizerProjection::from_sidebar_reply(
                    payload, request.params["args"]["cwd"].as_str()?, epoch)),
            OwnerEvent::Rejected { ticket } if *ticket == request.ticket => None,
            OwnerEvent::Closed { epoch: closed } if *closed == epoch => {
                state.flight = None;
                state.queue.clear();
                return;
            }
            _ => return,
        };
        let error = sidebar_save_error(request);
        state.flight = None;
        if let Some(projection) = result {
            state.remember(&projection);
            state.changed.insert(projection.cwd);
        } else {
            self.workbench_notice(error);
        }
        self.dispatch_sidebar_patch();
    }

    pub(super) fn publish_sidebar_patches(&mut self, sidebar: &Entity<SidebarView>, cx: &mut App) {
        let state = &mut self.sidebar_organizer;
        // Avoid flipping an animated folder back to an intermediate saved value.
        if state.flight.is_some() || state.changed.is_empty() { return; }
        let Some(cache) = &state.initial else { return; };
        let refresh_archive = state.changed.contains(self.chat.cwd());
        for cwd in std::mem::take(&mut state.changed) {
            let projection = cache.projection(self.chat.epoch(), &cwd);
            sidebar.update(cx, |view, cx| {
                if view.apply_sidebar_patch(projection) { cx.notify(); }
            });
        }
        if refresh_archive && let Some(view) = self.workbench() {
            view.update(cx, |view, cx| view.refresh_visible_archive(cx));
        }
    }

    pub(super) fn organizer_ready(&self) -> bool {
        let owner = self.owner.borrow();
        self.chat.interactive() && owner.state() == OwnerState::Ready && owner.connection_epoch() == self.chat.epoch()
    }

    /// Run after the catalog, including unchanged labels: exact route receipts
    /// (especially allocated drafts) and owner's display readiness can change.
    pub(super) fn sync_sidebar_organizer(&self, sidebar: &Entity<SidebarView>, cx: &mut App) {
        let cwd = self.chat.cwd();
        let epoch = self.chat.epoch();
        let ready = self.organizer_ready();
        let (target, _, _, active) = self.workbench_scope_parts(true);
        let can_open = ready && active && target.is_some_and(|target| target.cwd == cwd);
        let revision = self.chat.route_catalog_revision();
        let published = &self.sidebar_organizer.routes_published;
        let needs_projection = sidebar.update(cx, |view, cx| {
            let owner_changed = view.set_organizer_owner(epoch, cwd, can_open);
            let routes_changed = if self.sidebar_organizer.catalog_cwd == cwd
                && (revision == u64::MAX || published.get() != Some((epoch, revision)))
            {
                let changed = view.set_organizer_routes(cwd, self.chat.pending_routes()
                    .filter(|(scope, _, _, _)| *scope == cwd)
                    .map(|(_, path, route, _)| (route.into(), path.into())));
                published.set(Some((epoch, revision)));
                changed
            } else { false };
            if owner_changed || routes_changed { cx.notify(); }
            // A click temporarily revokes organizer commands while select is
            // pending. That command gate is independent of the loaded layout.
            owner_changed && view.needs_organizer_projection()
        });
        if needs_projection {
            let initial = self.sidebar_organizer.initial.as_ref();
            let live = self.workbench().and_then(|view| view.read(cx).organizer_projection(epoch, cwd, cx));
            let projection = match live {
                Some(live) if initial.is_none_or(|disk| live.revision >= disk.revision) => Some(live_projection(live)),
                _ => initial.map(|disk| disk.projection(epoch, cwd)),
            };
            if let Some(projection) = projection {
                sidebar.update(cx, |view, cx| { if view.project_organizer(projection) { cx.notify(); } });
            }
        }
    }

    pub(crate) fn admits_sidebar_organizer(&self, intent: &OrganizerIntent) -> bool {
        if intent.epoch != self.chat.epoch() || intent.cwd != self.chat.cwd() || !self.organizer_ready()
            || self.workbench_destination_pending() { return false; }
        let scope = self.workbench_scope(true);
        let Some(target) = scope.target.filter(|target| scope.active && target.cwd == intent.cwd) else { return false; };
        if let Some(row) = &intent.row {
            return intent.page == OrganizerPage::SelectedSession && intent.path == row.target.session_path
                && self.chat.draft_selection_ready() && row.selection == scope.selection && row.target == target
                && self.chat.registered_session_targets().any(|(route, current)| route == row.route && current == &row.target);
        }
        match (intent.page, intent.path.as_deref()) {
            (OrganizerPage::SelectedSession, Some(path)) => target.session_path.as_deref() == Some(path) && target.session_id.is_some(),
            (OrganizerPage::Archive | OrganizerPage::NewFolder, None) => true,
            _ => false,
        }
    }

    pub(crate) fn project_sidebar_organizer(&mut self, sidebar: &Entity<SidebarView>, projection: &OrganizerProjection, cx: &mut App) {
        if projection.epoch != self.chat.epoch() || projection.cwd != self.chat.cwd() || !self.organizer_ready() { return; }
        self.sidebar_organizer.remember(projection);
        // If the catalog is still on the previous cwd, the normal sync will pick
        // up this snapshot from the resident pane after installing the catalog.
        if self.sidebar_organizer.catalog_cwd != projection.cwd { return; }
        self.sync_sidebar_organizer(sidebar, cx);
        sidebar.update(cx, |view, cx| {
            if view.project_organizer(live_projection(projection)) { cx.notify(); }
        });
    }
}
