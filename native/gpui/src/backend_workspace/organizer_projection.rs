//! Display-only bridge between the organizer Store, resident Sessions and sidebar.
use std::{cell::Cell, collections::{BTreeMap, BTreeSet}, fs::OpenOptions, io::Read, os::unix::fs::OpenOptionsExt, path::Path};

use gpui::{App, Entity};
use serde::{Deserialize, Deserializer};

use crate::{p4_sessions::OrganizerProjection, sidebar::{SidebarView, organizer::{OrganizerFolder, OrganizerIntent,
    OrganizerLayout, OrganizerPage, OrganizerPlacement, SidebarOrganizerProjection}}};
use super::{OwnerState, Workspace};

const FILE: &str = "pion-session-organization.json";
const MAX_BYTES: u64 = 2 * 1024 * 1024;
const SAFE: u64 = 9_007_199_254_740_991;

#[derive(Default)]
pub(super) struct SidebarOrganizer {
    pub(super) catalog_cwd: String,
    pub(super) routes_published: Cell<Option<(u64, u64)>>,
    initial: Option<InitialOrganization>,
}
impl SidebarOrganizer {
    pub(super) fn catalog_layouts(&self, epoch: u64, catalog: &crate::project_catalog::ProjectCatalog)
        -> BTreeMap<String, SidebarOrganizerProjection>
    {
        let Some(initial) = &self.initial else { return BTreeMap::new(); };
        catalog.projects.iter().flat_map(|project| &project.branches)
            .filter(|branch| initial.worktrees.contains_key(&branch.cwd))
            .map(|branch| (branch.cwd.clone(), initial.projection(epoch, &branch.cwd))).collect()
    }

    pub(super) fn load(profile: &Path, cwd: &str) -> Self {
        Self { catalog_cwd: cwd.into(), routes_published: Cell::new(None), initial: InitialOrganization::read(profile) }
    }
}

#[derive(Default)]
struct Worktree {
    archive: BTreeSet<String>,
    layout: OrganizerLayout,
}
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
    #[serde(default)]
    archived: bool,
    #[serde(default, deserialize_with = "present")]
    title: Option<String>,
    #[serde(default, deserialize_with = "present")]
    order: Option<u64>,
}

fn text(value: &str) -> bool { !value.trim().is_empty() && !value.contains('\0') }

impl InitialOrganization {
    fn read(profile: &Path) -> Option<Self> {
        if !profile.is_absolute() { return None; }
        let file = OpenOptions::new().read(true).custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(profile.join(FILE)).ok()?;
        let metadata = file.metadata().ok()?;
        if !metadata.is_file() || metadata.len() > MAX_BYTES { return None; }
        let mut bytes = Vec::new();
        file.take(MAX_BYTES + 1).read_to_end(&mut bytes).ok()?;
        if bytes.len() as u64 > MAX_BYTES { return None; }
        Self::parse(&bytes)
    }

    fn parse(bytes: &[u8]) -> Option<Self> {
        let data: StoreSnapshot = serde_json::from_slice(bytes).ok()?;
        if data.version != 1 || data.revision > SAFE { return None; }
        let mut folders = BTreeMap::new();
        for f in &data.folders {
            if !text(&f.id) || !text(&f.cwd) || !text(&f.name) || f.order.is_some_and(|n| n > SAFE)
                || folders.insert(f.id.as_str(), f).is_some() { return None; }
        }
        let mut checked = BTreeSet::new();
        for f in &data.folders {
            let mut visiting = BTreeSet::new();
            let mut current = Some(f.id.as_str());
            while let Some(id) = current {
                let node = folders.get(id).filter(|node| node.cwd == f.cwd)?;
                if checked.contains(id) { break; }
                if !visiting.insert(id) { return None; }
                current = node.parent_id.as_deref();
            }
            checked.extend(visiting);
        }
        let mut worktrees = BTreeMap::<String, Worktree>::new();
        for p in data.sessions {
            if !text(&p.cwd) || !text(&p.path) || p.title.is_some_and(|s| s.contains('\0'))
                || p.order.is_some_and(|n| n > SAFE)
                || p.folder_id.as_deref().is_some_and(|id| folders.get(id).is_none_or(|f| f.cwd != p.cwd)) { return None; }
            let worktree = worktrees.entry(p.cwd).or_default();
            if p.archived { worktree.archive.insert(p.path.clone()); }
            if worktree.layout.placements.insert(p.path, OrganizerPlacement { folder: p.folder_id, order: p.order }).is_some() {
                return None;
            }
        }
        for f in data.folders {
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
    fn organizer_startup_reads_only_bounded_metadata_and_restores_exact_worktree() {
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
            {"id":"child","cwd":"/work","name":"Child","parentId":"parent","order":3}],
            "sessions":[{"cwd":"/work","path":"/example.jsonl","folderId":"child","archived":true,"order":7},
                        {"cwd":"/work-other","path":"/example.jsonl","archived":false}]}"#;
        fs::write(&path, json).unwrap();
        let org = InitialOrganization::read(&root).unwrap();
        let restored = org.projection(2, "/work");
        assert_eq!((restored.epoch, restored.revision), (2, 4));
        assert!(restored.archived_paths.contains("/example.jsonl"));
        assert!(restored.layout.folders[0].collapsed);
        assert_eq!(restored.layout.folders[1].parent.as_deref(), Some("parent"));
        assert_eq!(restored.layout.placements["/example.jsonl"].order, Some(7));
        assert!(org.projection(2, "/work-other").archived_paths.is_empty());
        assert_eq!(fs::read(&path).unwrap(), json);
        fs::rename(&path, root.join("elsewhere.json")).unwrap();
        symlink(root.join("elsewhere.json"), &path).unwrap();
        assert!(InitialOrganization::read(&root).is_none());
        fs::remove_file(&path).unwrap();
        fs::File::create(&path).unwrap().set_len(MAX_BYTES + 1).unwrap();
        assert!(InitialOrganization::read(&root).is_none());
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

fn live_projection(projection: &OrganizerProjection) -> SidebarOrganizerProjection {
    SidebarOrganizerProjection { epoch: projection.epoch, cwd: projection.cwd.clone(), revision: projection.revision,
        archived_paths: projection.archived_paths.clone(), layout: projection.layout.clone() }
}

impl Workspace {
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

    pub(crate) fn project_sidebar_organizer(&self, sidebar: &Entity<SidebarView>, projection: &OrganizerProjection, cx: &mut App) {
        if projection.epoch != self.chat.epoch() || projection.cwd != self.chat.cwd() || !self.organizer_ready() { return; }
        // If the catalog is still on the previous cwd, the normal sync will pick
        // up this snapshot from the resident pane after installing the catalog.
        if self.sidebar_organizer.catalog_cwd != projection.cwd { return; }
        self.sync_sidebar_organizer(sidebar, cx);
        sidebar.update(cx, |view, cx| {
            if view.project_organizer(live_projection(projection)) { cx.notify(); }
        });
    }
}
