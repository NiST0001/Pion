//! In-memory preview tree and host-supplied session projection.
use std::{borrow::Cow, cell::RefCell, cmp::{Ordering, Reverse}, collections::{HashMap, HashSet}, rc::Rc};
use super::{organizer::SidebarOrganizerProjection, session_list::row_band::RowPlan};

mod catalog;
mod layout;
mod projection;
#[cfg(test)]
mod tests;

use catalog::CatalogTree;
pub(crate) use layout::SidebarLayout;
pub(super) use layout::{Reorder, Siblings};

use gpui::SharedString;
use crate::child_sessions::{ChildSessions, Key as ChildKey, Label as ChildLabel};
use pion_native_dev::conversation_state::ConversationTarget;
use pion_native_dev::draft_persistence::{new_local_id, uuid_v4};
use pion_native_dev::p7_display::NewSessionPosition;
use pion_ui::animation::Disclosure;

#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub enum SessionKey {
    Local { cwd: &'static str, path: Cow<'static, str> },
    Backend { project: Rc<str>, route: Rc<str> },
}

impl SessionKey {
    pub(super) fn source(&self) -> &'static str {
        match self {
            Self::Local { path, .. } if path.starts_with(DRAFT_PREFIX) => "内存草稿",
            Self::Local { .. } => "本地样本",
            Self::Backend { .. } => "后端会话",
        }
    }

    fn matches(&self, query: &str) -> bool {
        let (scope, route) = match self {
            Self::Local { cwd, path } => (*cwd, path.as_ref()),
            Self::Backend { project, route } => (project.as_ref(), route.as_ref()),
        };
        scope.to_lowercase().contains(query) || route.to_lowercase().contains(query)
            || self.source().contains(query)
    }
}

pub(super) const DRAFT_PREFIX: &str = "local-draft:";
const MAIN_CWD: &str = "/demo/pion";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Session {
    pub key: SessionKey,
    // Short titles stay inline; heap-backed titles share storage across rows and callbacks.
    pub name: SharedString,
}

impl Session {
    pub(super) fn matches(&self, query: &str) -> bool {
        query.is_empty() || self.name.to_lowercase().contains(query)
            || self.key.matches(query)
    }
}

#[derive(Clone, Debug)]
pub struct Folder {
    pub id: &'static str,
    pub name: &'static str,
    pub folders: Vec<Folder>,
    pub sessions: Vec<Session>,
}

#[derive(Clone, Debug)]
pub struct Branch {
    pub cwd: &'static str,
    pub name: &'static str,
    pub folders: Vec<Folder>,
    pub sessions: Vec<Session>,
}

#[derive(Clone, Debug)]
pub struct Project {
    pub path: &'static str,
    pub name: &'static str,
    pub branches: Vec<Branch>,
}

#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub enum NodeKey {
    Project(&'static str),
    BackendProject(Rc<str>),
    BackendBranch(Rc<str>),
    Subagents(Rc<ConversationTarget>),
    BackendFolder { cwd: Rc<str>, id: Rc<str> },
    Branch(&'static str),
    Folder { cwd: &'static str, id: &'static str },
}

#[derive(Clone, Debug)]
pub enum Row {
    Group { key: NodeKey, name: Cow<'static, str>, depth: usize, expanded: bool },
    Session { key: SessionKey, name: SharedString, depth: usize },
    Child { label: ChildLabel, depth: usize },
}

impl Row {
    pub(super) fn same_target(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Group { key: a, .. }, Self::Group { key: b, .. }) => a == b,
            (Self::Session { key: a, .. }, Self::Session { key: b, .. }) => a == b,
            (Self::Child { label: a, .. }, Self::Child { label: b, .. }) => a.key == b.key,
            _ => false,
        }
    }
}

#[cfg_attr(test, derive(Clone))]
pub(super) struct DisplayRow {
    pub row: Row,
    pub disclosure: Option<f32>,
    /// End of the group's descendant range in preorder (exclusive).
    pub end: usize,
    /// Every ancestor still wants this row present.
    pub in_target: bool,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum SessionFilter { #[default] All, Running, Idle }

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum SessionSort { #[default] Manual, Recent, Oldest, RunningFirst, MostTokens, FewestTokens }

#[derive(Clone, Copy, Default, PartialEq)]
struct SessionFacts {
    running: Option<bool>,
    updated: Option<f64>,
    tokens: Option<u64>,
}

fn compare_known<T: PartialOrd>(a: Option<T>, b: Option<T>, ascending: bool) -> Ordering {
    match (a, b) {
        (Some(a), Some(b)) => {
            let order = a.partial_cmp(&b).unwrap_or(Ordering::Equal);
            if ascending { order } else { order.reverse() }
        }
        (Some(_), None) => Ordering::Less,
        (None, Some(_)) => Ordering::Greater,
        (None, None) => Ordering::Equal,
    }
}

struct BackendProject {
    project: Rc<str>,
    pending: Option<Session>,
    drafts: Vec<Session>,
    next_draft: u64,
    organizer_epoch: Option<u64>,
    organizer_ready: bool,
    organizer: Option<SidebarOrganizerProjection>,
}

// The UUID survives first send, even when discovery replaces the entire list.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum SiblingOrder {
    Top(Reverse<u64>),
    Ranked(u64),
    Natural,
    Bottom(u64),
}

#[derive(Default)]
struct DraftSlots {
    next: u64,
    routes: HashMap<Rc<str>, SiblingOrder>,
}

pub struct Tree {
    layout: SidebarLayout,
    folds: layout::PendingFolds,
    projects: Vec<Project>,
    backend: Option<BackendProject>,
    pub(super) new_session_position: NewSessionPosition,
    draft_slots: HashMap<Rc<str>, DraftSlots>,
    catalog: Option<CatalogTree>,
    display_organizers: HashMap<String, Rc<SidebarOrganizerProjection>>,
    backend_interactive: bool,
    disclosures: HashMap<NodeKey, Disclosure>,
    selected: Option<SessionKey>,
    child_labels: Rc<Vec<ChildLabel>>,
    children: HashMap<ConversationTarget, Vec<ChildLabel>>,
    pub(super) selected_child: Option<Rc<ChildKey>>,
    // Shift collection is visual only. `selected` remains the sole chat target.
    multi: HashSet<SessionKey>,
    next_draft: u64,
    favorites: HashSet<SessionKey>,
    archived: HashSet<SessionKey>,
    filter: SessionFilter,
    sort: SessionSort,
    running_paths: Option<Rc<std::collections::BTreeSet<String>>>,
    // One display snapshot; catalog edits invalidate it, while scroll and paint do not.
    row_plan: RefCell<Option<(String, f32, Rc<RowPlan>)>>,
}

impl Tree {
    pub fn demo() -> Self {
        let cwd = MAIN_CWD;
        let session = |path, name| Session { key: SessionKey::Local { cwd, path: Cow::Borrowed(path) }, name: SharedString::new_static(name) };
        let projects = vec![Project {
            path: "/demo/pion", name: "旅行手账", branches: vec![
                Branch { cwd, name: "main", sessions: vec![session("/demo/sessions/welcome", "欢迎使用")], folders: vec![
                    Folder { id: "design", name: "设计", sessions: vec![session("/demo/sessions/glass", "玻璃界面")], folders: vec![
                        Folder { id: "motion", name: "动效", sessions: vec![session("/demo/sessions/motion", "侧栏动效")], folders: vec![] },
                    ] },
                ] },
                Branch { cwd: "/demo/pion-feature", name: "feature/sidebar", folders: vec![], sessions: vec![Session {
                    key: SessionKey::Local { cwd: "/demo/pion-feature", path: "/demo/sessions/sidebar".into() }, name: SharedString::new_static("侧栏探索"),
                }] },
            ],
        }];
        let disclosures = [NodeKey::Project("/demo/pion"), NodeKey::Branch(cwd)]
            .into_iter().map(|key| (key, Disclosure::new(true))).collect();
        Self { layout: SidebarLayout::default(), folds: Default::default(), projects, backend: None, catalog: None, display_organizers: HashMap::new(),
            new_session_position: Default::default(), draft_slots: HashMap::new(),
            child_labels: Rc::default(), children: HashMap::new(), selected_child: None,
            backend_interactive: true, disclosures, selected: None, multi: HashSet::new(), next_draft: 0,
            favorites: HashSet::new(), archived: HashSet::new(), filter: Default::default(), sort: Default::default(), running_paths: None,
            row_plan: Default::default() }
    }

    pub(super) fn is_backend(&self) -> bool { self.backend.is_some() || self.catalog.is_some() }

    pub(super) fn backend_project(&self) -> Option<&str> {
        self.backend.as_ref().map(|backend| backend.project.as_ref())
    }

    /// A scope change only moves the active editor and its unsaved rows.
    /// All saved rows remain owned by their existing worktree.
    pub(super) fn set_backend_scope(&mut self, project: &str) -> bool {
        if self.backend_project() == Some(project) { return false; }
        let attached = |cwd: &str| self.catalog.as_ref().is_some_and(|catalog| catalog.attached(cwd));
        let same_geometry = attached(project) && self.backend.as_ref().is_some_and(|b|
            attached(&b.project) && b.drafts.is_empty() && b.pending.is_none());
        self.projects.clear();
        self.favorites.clear();
        self.archived.clear();
        self.selected = None;
        self.multi.clear();
        self.disclosures.retain(|key, _| matches!(key,
            NodeKey::BackendProject(_) | NodeKey::BackendBranch(_) | NodeKey::BackendFolder { .. } | NodeKey::Subagents(_)));
        self.backend = Some(BackendProject { project: Rc::from(project), drafts: Vec::new(), pending: None,
            next_draft: 0, organizer_epoch: None, organizer_ready: false, organizer: None });
        if !same_geometry { self.invalidate_rows(); }
        true
    }

    pub(super) fn set_pending_alias(&mut self, alias: Option<(&str, &str)>) -> bool {
        let Some(active) = self.backend.as_mut() else { return false; };
        if active.pending.as_ref().and_then(|row| match &row.key {
            SessionKey::Backend { route, .. } => Some(route.as_ref()), _ => None,
        }) == alias.map(|(route, _)| route) { return false; }
        active.pending = alias.map(|(route, cwd)| Session {
            key: SessionKey::Backend { project: active.project.clone(), route: route.into() },
            name: format!("只读 · {cwd}").into(),
        });
        self.retire_missing_selection();
        self.invalidate_rows();
        true
    }

    fn retire_missing_selection(&mut self) {
        if !self.multi.is_empty() {
            let mut multi = std::mem::take(&mut self.multi);
            multi.retain(|key| self.session(key).is_some());
            self.multi = multi;
        }
        if self.selected.as_ref().is_some_and(|key| self.session(key).is_none()) {
            self.selected = None;
        }
    }

    pub(super) fn set_running_paths(&mut self, paths: Option<Rc<std::collections::BTreeSet<String>>>) -> bool {
        if self.running_paths == paths { return false; }
        self.running_paths = paths;
        if self.status_filter_active() || self.sort == SessionSort::RunningFirst { self.invalidate_rows(); }
        true
    }

    pub(super) fn is_running(&self, key: &SessionKey) -> bool { self.facts(key).running == Some(true) }

    fn facts(&self, key: &SessionKey) -> SessionFacts {
        let mut facts = self.catalog_session(key).map(|(_, entry)| entry.facts).unwrap_or_default();
        if let Some(paths) = &self.running_paths && let Some(path) = self.display_path(key) {
            facts.running = Some(paths.contains(path));
        }
        facts
    }

    fn saved_session(&self, key: &SessionKey) -> bool {
        self.catalog_session(key).is_some()
    }

    fn compare_sessions(&self, a: &Session, b: &Session) -> Ordering {
        let (a, b) = (self.facts(&a.key), self.facts(&b.key));
        match self.sort {
            SessionSort::Manual => Ordering::Equal,
            SessionSort::Recent | SessionSort::Oldest => compare_known(a.updated, b.updated, self.sort == SessionSort::Oldest),
            SessionSort::RunningFirst => compare_known(a.running, b.running, false),
            SessionSort::MostTokens | SessionSort::FewestTokens => compare_known(a.tokens, b.tokens, self.sort == SessionSort::FewestTokens),
        }
    }

    pub(super) fn filter(&self) -> SessionFilter { self.filter }
    pub(super) fn sort(&self) -> SessionSort { self.sort }

    pub(super) fn set_filter(&mut self, value: SessionFilter) {
        if self.filter != value { self.filter = value; self.invalidate_rows(); }
    }

    pub(super) fn set_sort(&mut self, value: SessionSort) {
        if self.sort != value { self.sort = value; self.invalidate_rows(); }
    }

    pub(super) fn status_filter_active(&self) -> bool { self.filter != SessionFilter::All }

    fn passes_filter(&self, key: &SessionKey) -> bool {
        // Drafts and diagnostic samples are outside the backend status filter.
        if !self.saved_session(key) { return true; }
        match self.filter {
            SessionFilter::All => true,
            SessionFilter::Running => self.facts(key).running == Some(true),
            SessionFilter::Idle => self.facts(key).running == Some(false),
        }
    }

    pub(super) fn select_backend_route(&mut self, route: Option<&str>) -> bool {
        let Some(backend) = &self.backend else { return false; };
        let Some(route) = route else {
            let changed = self.selected.take().is_some() || !self.multi.is_empty();
            self.multi.clear();
            return changed;
        };
        let key = SessionKey::Backend { project: backend.project.clone(), route: route.into() };
        if self.session(&key).is_none() { return false; }
        if self.selected.as_ref() == Some(&key) { return false; }
        if !self.multi.contains(&key) { self.multi.clear(); }
        self.selected = Some(key);
        true
    }

    pub(super) fn set_backend_interactive(&mut self, interactive: bool) {
        self.backend_interactive = interactive;
    }

    pub(super) fn can_new_draft(&self) -> bool {
        !self.is_backend() || (self.backend_interactive && self.backend_project().is_some_and(|cwd| !cwd.is_empty()))
    }

    fn local_draft(&mut self, route: &str) -> Option<SessionKey> {
        if !route.strip_prefix(DRAFT_PREFIX).is_some_and(uuid_v4) { return None; }
        let backend = self.backend.as_mut()?;
        let project = backend.project.clone();
        let route: Rc<str> = route.into();
        let key = SessionKey::Backend { project: project.clone(), route: route.clone() };
        if backend.drafts.iter().any(|draft| draft.key == key) { return Some(key); }
        backend.next_draft = backend.next_draft.checked_add(1)?;
        let name = format!("新会话 {}", backend.next_draft).into();
        backend.drafts.push(Session { key: key.clone(), name });
        let slots = self.draft_slots.entry(project).or_default();
        slots.routes.entry(route).or_insert_with(|| {
            slots.next += 1;
            match self.new_session_position {
                NewSessionPosition::Top => SiblingOrder::Top(Reverse(slots.next)),
                NewSessionPosition::Bottom => SiblingOrder::Bottom(slots.next),
            }
        });
        self.invalidate_rows();
        Some(key)
    }

    pub(super) fn new_draft(&mut self) -> Option<SessionKey> {
        if !self.can_new_draft() { return None; }
        if let Some(backend) = &self.backend {
            let cwd = backend.project.clone();
            let key = self.local_draft(&format!("{DRAFT_PREFIX}{}", new_local_id()?))?;
            let registered_root = self.catalog.as_ref().and_then(|catalog| catalog.worktrees.get(&cwd)).map(|branch| branch.root.clone());
            let root = NodeKey::BackendProject(registered_root.clone().unwrap_or_else(|| cwd.clone()));
            self.disclosures.entry(root).or_insert_with(|| Disclosure::new(true)).set_open(true, true);
            if self.catalog.is_some() {
                self.disclosures.entry(NodeKey::BackendBranch(cwd)).or_insert_with(|| Disclosure::new(true)).set_open(true, true);
            }
            return Some(key);
        }

        let id = self.next_draft.checked_add(1)?;
        let key = SessionKey::Local { cwd: MAIN_CWD, path: format!("{DRAFT_PREFIX}{id}").into() };
        let session = Session { key: key.clone(), name: format!("新会话 {id}").into() };
        let main = self.projects.iter_mut().flat_map(|project| &mut project.branches)
            .find(|branch| branch.cwd == MAIN_CWD)?;
        match self.new_session_position {
            NewSessionPosition::Top => main.sessions.insert(0, session),
            NewSessionPosition::Bottom => main.sessions.push(session),
        }
        // Explicit creation reveals the main branch; ordinary search never edits folds.
        for group in [NodeKey::Project(MAIN_CWD), NodeKey::Branch(MAIN_CWD)] {
            self.disclosures.entry(group).or_insert_with(|| Disclosure::new(false)).set_open(true, true);
        }
        self.next_draft = id;
        self.invalidate_rows();
        Some(key)
    }

    pub(super) fn session_row_identity<'a>(&self, key: &'a SessionKey) -> Option<(&'a str, &'a str)> {
        let SessionKey::Backend { project, route } = key else { return None; };
        self.session(key).map(|_| (project.as_ref(), route.as_ref()))
    }

    pub(super) fn remove_backend_local_drafts(&mut self, cwd: &str, routes: &std::collections::BTreeSet<String>) -> bool {
        let Some(backend) = self.backend.as_mut().filter(|b| b.project.as_ref() == cwd) else { return false; };
        let before = backend.drafts.len();
        backend.drafts.retain(|draft| !matches!(&draft.key, SessionKey::Backend { route, .. } if routes.contains(route.as_ref())));
        if let Some(slots) = self.draft_slots.get_mut(cwd) {
            for route in routes { slots.routes.remove(route.as_str()); }
        }
        if backend.drafts.len() == before { return false; }
        self.retire_missing_selection();
        self.invalidate_rows();
        true
    }

    pub(super) fn merge_backend_local_drafts(&mut self, routes: &[String]) {
        let Some(cwd) = self.backend.as_ref().map(|b| b.project.clone()) else { return; };
        for route in routes {
            let saved = self.catalog.as_ref().and_then(|catalog| catalog.worktrees.get(&cwd));
            if saved.is_none_or(|b| !b.entries.contains_key(route.as_str())) { self.local_draft(route); }
        }
    }

    pub(super) fn recent(&self) -> Vec<&Session> {
        // Fixed display budget; actual update times take precedence over the
        // source order. Ties and unknown timestamps retain that order.
        if self.backend.is_none() {
            return self.sessions().into_iter().filter(|row| !self.is_archived(&row.key))
                .take(3).collect();
        };
        let mut newest: Vec<&Session> = Vec::with_capacity(3);
        for row in self.active_sessions().iter().filter(|row| !self.is_archived(&row.key)) {
            let updated = self.facts(&row.key).updated;
            let slot = newest.iter().position(|other|
                compare_known(updated, self.facts(&other.key).updated, false).is_lt())
                .unwrap_or(newest.len());
            if slot < 3 {
                if newest.len() == 3 { newest.pop(); }
                newest.insert(slot, row);
            }
        }
        newest
    }

    pub(super) fn sessions(&self) -> Vec<&Session> {
        if let Some(backend) = &self.backend {
            return self.active_sessions().iter().chain(&backend.pending).chain(&backend.drafts).collect();
        }
        fn collect<'a>(folders: &'a [Folder], out: &mut Vec<&'a Session>) {
            for folder in folders {
                collect(&folder.folders, out);
                out.extend(&folder.sessions);
            }
        }
        let mut out = Vec::new();
        for branch in self.projects.iter().flat_map(|project| &project.branches) {
            collect(&branch.folders, &mut out);
            out.extend(&branch.sessions);
        }
        out
    }

    fn active_sessions(&self) -> &[Session] {
        self.backend.as_ref().and_then(|b| self.catalog.as_ref()?.worktrees.get(&b.project))
            .map_or(&[], |branch| branch.sessions.as_slice())
    }

    pub(super) fn session(&self, key: &SessionKey) -> Option<&Session> {
        if let SessionKey::Backend { project, .. } = key {
            return self.catalog_session(key).map(|(row, _)| row).or_else(|| {
                let active = self.backend.as_ref().filter(|b| &b.project == project)?;
                active.pending.iter().chain(&active.drafts).find(|s| &s.key == key)
            });
        }
        self.sessions().into_iter().find(|session| &session.key == key)
    }

    pub(super) fn is_favorite(&self, key: &SessionKey) -> bool { self.favorites.contains(key) }
    pub(super) fn is_archived(&self, key: &SessionKey) -> bool {
        if !self.is_backend() { return self.archived.contains(key); }
        let scope = match key {
            SessionKey::Backend { project, .. } => Some(project.as_ref()),
            SessionKey::Local { .. } => self.backend_project(),
        };
        scope.zip(self.display_path(key)).is_some_and(|(cwd, path)| self.backend_path_archived(cwd, path))
    }

    pub(super) fn demo_archive_count(&self) -> usize { self.archived.len() }

    pub(super) fn backend_path_archived(&self, cwd: &str, path: &str) -> bool {
        self.display_organizers.get(cwd).is_some_and(|p| p.archived_paths.contains(path))
    }

    pub(super) fn archive_count(&self) -> Option<usize> {
        self.backend.as_ref()?.organizer.as_ref().map(|p| p.archived_paths.len())
    }

    pub(super) fn organizer_owner(&self) -> Option<(u64, &str)> {
        let backend = self.backend.as_ref().filter(|b| b.organizer_ready)?;
        Some((backend.organizer_epoch?, &backend.project))
    }

    pub(super) fn organizer_epoch(&self) -> Option<u64> {
        self.backend.as_ref()?.organizer_epoch
    }

    pub(super) fn set_organizer_owner(&mut self, epoch: u64, cwd: &str, ready: bool) -> bool {
        let Some(backend) = self.backend.as_mut().filter(|b| b.project.as_ref() == cwd) else { return false; };
        if backend.organizer_epoch == Some(epoch) {
            return std::mem::replace(&mut backend.organizer_ready, ready) != ready;
        }
        backend.organizer_epoch = Some(epoch);
        backend.organizer_ready = ready;
        backend.organizer = None;
        true
    }

    #[cfg(test)]
    fn project_organizer(&mut self, projection: SidebarOrganizerProjection) -> bool {
        self.project_organizer_update(projection).0
    }

    pub(super) fn project_organizer_update(&mut self, projection: SidebarOrganizerProjection) -> (bool, bool) {
        let Some(backend) = self.backend.as_mut().filter(|b| b.project.as_ref() == projection.cwd
            && b.organizer_epoch == Some(projection.epoch)) else { return (false, false); };
        // Keep command authority and archive badges current even when the same
        // layout is already displayed from an independent catalog publication.
        if backend.organizer.as_ref().is_some_and(|old| old.revision >= projection.revision) { return (false, false); }
        let layout_changed = self.set_display_organizer(&projection);
        self.backend.as_mut().unwrap().organizer = Some(projection);
        if layout_changed { self.invalidate_rows(); }
        (true, layout_changed)
    }

    pub(super) fn toggle_favorite(&mut self, key: &SessionKey) {
        if !self.is_backend() && !self.is_archived(key) && self.session(key).is_some() && !self.favorites.remove(key) {
            self.favorites.insert(key.clone());
        }
    }

    pub(super) fn set_archived(&mut self, key: &SessionKey, archived: bool) {
        if self.is_backend() { return; }
        let changed = if archived {
            self.session(key).is_some() && self.archived.insert(key.clone())
        } else {
            self.archived.remove(key)
        };
        if changed { self.invalidate_rows(); }
    }

    fn group_default_open(key: &NodeKey) -> bool {
        matches!(key, NodeKey::BackendProject(_) | NodeKey::BackendBranch(_) | NodeKey::Subagents(_))
    }

    #[cfg(test)]
    pub fn toggle(&mut self, key: NodeKey) {
        self.toggle_disclosure(key, true);
    }

    pub(super) fn toggle_disclosure(&mut self, key: NodeKey, immediate: bool) {
        let default = Self::group_default_open(&key);
        let disclosure = self.disclosures.entry(key).or_insert_with(|| Disclosure::new(default));
        disclosure.set_open(!disclosure.open, immediate);
        self.invalidate_rows();
    }

    pub fn advance_disclosures(&mut self, dt: f64, immediate: bool) -> bool {
        let mut changed = false;
        for disclosure in self.disclosures.values_mut() {
            changed |= disclosure.advance(dt, immediate);
        }
        if changed { self.invalidate_rows(); }
        changed
    }

    pub fn disclosures_moving(&self) -> bool {
        self.disclosures.values().any(Disclosure::moving)
    }

    pub(super) fn set_children(&mut self, source: &ChildSessions) -> bool {
        let changed = self.selected_child != source.selected;
        self.selected_child = source.selected.clone();
        if Rc::ptr_eq(&self.child_labels, &source.labels) { return changed; }
        self.child_labels = source.labels.clone();
        self.children.clear();
        for label in self.child_labels.iter() {
            self.children.entry(label.key.parent.clone()).or_default().push(label.clone());
        }
        self.disclosures.retain(|key, _| !matches!(key, NodeKey::Subagents(parent)
            if !self.children.contains_key(parent.as_ref())));
        self.invalidate_rows();
        true
    }

    pub fn select(&mut self, key: SessionKey) {
        self.select_row(key, false);
    }

    pub(super) fn select_row(&mut self, key: SessionKey, extend: bool) {
        if self.session(&key).is_none() { return; }
        if extend {
            self.multi.extend(self.selected.iter().cloned());
            self.multi.insert(key.clone());
        } else {
            self.multi.clear();
        }
        self.selected = Some(key);
    }

    pub(super) fn is_selected(&self, key: &SessionKey) -> bool {
        self.selected() == Some(key) || self.multi.contains(key)
    }

    pub(super) fn selected(&self) -> Option<&SessionKey> { self.selected.as_ref() }
}
