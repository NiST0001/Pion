//! In-memory preview tree and host-supplied session projection.
use std::{borrow::Cow, cell::RefCell, cmp::Ordering, collections::{HashMap, HashSet}, rc::Rc};
use super::{organizer::SidebarOrganizerProjection, session_list::row_band::RowPlan};

mod catalog;
mod layout;
pub(crate) use layout::SidebarLayout;
pub(super) use layout::{Reorder, Siblings};
use catalog::{CatalogTree, CatalogWorktree};

use gpui::SharedString;
use pion_native_dev::draft_persistence::{new_local_id, uuid_v4};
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
    BackendFolder { cwd: Rc<str>, id: Rc<str> },
    Branch(&'static str),
    Folder { cwd: &'static str, id: &'static str },
}

#[derive(Clone, Debug)]
pub enum Row {
    Group { key: NodeKey, name: Cow<'static, str>, depth: usize, expanded: bool },
    Session { key: SessionKey, name: SharedString, depth: usize },
}

impl Row {
    pub(super) fn same_target(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Group { key: a, .. }, Self::Group { key: b, .. }) => a == b,
            (Self::Session { key: a, .. }, Self::Session { key: b, .. }) => a == b,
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
    sessions: Vec<Session>,
    routes: HashMap<Rc<str>, usize>,
    listed: bool,
    drafts: Vec<Session>,
    next_draft: u64,
    organizer_epoch: Option<u64>,
    organizer_ready: bool,
    organizer: Option<SidebarOrganizerProjection>,
    organizer_paths: HashMap<String, String>,
    facts: HashMap<Rc<str>, SessionFacts>,
}

impl BackendProject {
    fn local_draft(&mut self, route: &str) -> Option<&mut Session> {
        if !route.strip_prefix(DRAFT_PREFIX).is_some_and(uuid_v4) { return None; }
        let key = SessionKey::Local { cwd: MAIN_CWD, path: route.to_owned().into() };
        if let Some(i) = self.drafts.iter().position(|draft| draft.key == key) {
            return Some(&mut self.drafts[i]);
        }
        self.next_draft = self.next_draft.checked_add(1)?;
        let name = format!("新会话 {}", self.next_draft).into();
        self.drafts.push(Session { key, name });
        self.drafts.last_mut()
    }
}

pub struct Tree {
    layout: SidebarLayout,
    folds: layout::PendingFolds,
    projects: Vec<Project>,
    backend: Option<BackendProject>,
    catalog: Option<CatalogTree>,
    display_organizers: HashMap<String, Rc<SidebarOrganizerProjection>>,
    backend_interactive: bool,
    disclosures: HashMap<NodeKey, Disclosure>,
    selected: Option<SessionKey>,
    // Shift collection is visual only. `selected` remains the sole chat target.
    multi: HashSet<SessionKey>,
    next_draft: u64,
    favorites: HashSet<SessionKey>,
    archived: HashSet<SessionKey>,
    filter: SessionFilter,
    sort: SessionSort,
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
            backend_interactive: true, disclosures, selected: None, multi: HashSet::new(), next_draft: 0,
            favorites: HashSet::new(), archived: HashSet::new(), filter: Default::default(), sort: Default::default(),
            row_plan: Default::default() }
    }

    pub(super) fn is_backend(&self) -> bool { self.backend.is_some() || self.catalog.is_some() }

    pub(super) fn backend_project(&self) -> Option<&str> {
        self.backend.as_ref().map(|backend| backend.project.as_ref())
    }

    pub(super) fn set_backend_sessions(&mut self, project: &str, sessions: Vec<(String, String)>) {
        let scope_changed = self.backend_project() != Some(project);
        if scope_changed {
            let project = Rc::<str>::from(project);
            self.projects.clear();
            self.favorites.clear();
            self.archived.clear();
            self.selected = None;
            self.disclosures.retain(|key, _| matches!(key,
                NodeKey::BackendProject(_) | NodeKey::BackendBranch(_) | NodeKey::BackendFolder { .. }));
            self.backend = Some(BackendProject { project, sessions: Vec::new(), routes: HashMap::new(),
                listed: false, drafts: Vec::new(), next_draft: 0, organizer_epoch: None, organizer_ready: false,
                organizer: None, organizer_paths: HashMap::new(), facts: HashMap::new() });
        }
        let backend = self.backend.as_mut().expect("backend projection initialized");
        let mut next = Vec::with_capacity(sessions.len());
        let mut routes = HashMap::with_capacity(sessions.len());
        let draft_count = backend.drafts.len();
        let mut draft_changed = false;
        for (route, label) in sessions {
            if route.is_empty() { continue; }
            if route.starts_with(DRAFT_PREFIX) {
                // Publish the saved title on the original draft card. Returning
                // to this worktree can also restore an already allocated UUID.
                if let Some(draft) = backend.local_draft(&route) && draft.name.as_ref() != label {
                    draft.name = label.into();
                    draft_changed = true;
                }
                continue;
            }
            let route = Rc::<str>::from(route);
            if routes.contains_key(&route) { continue; }
            routes.insert(route.clone(), next.len());
            next.push(Session { key: SessionKey::Backend { project: backend.project.clone(), route }, name: label.into() });
        }
        if !scope_changed && !draft_changed && backend.drafts.len() == draft_count && backend.sessions == next { return; }
        backend.sessions = next;
        backend.routes = routes;
        // Labels/order do not retire a surviving route's facts. The host
        // replaces the full facts snapshot after publishing these rows, in
        // the same turn. Retire missing identities now, including changed IDs.
        backend.facts.retain(|route, _| backend.routes.contains_key(route) || route.starts_with(DRAFT_PREFIX));
        self.retire_missing_selection();
        self.invalidate_rows();
    }

    pub(super) fn set_backend_sessions_listed(&mut self, cwd: &str, listed: bool) -> bool {
        let Some(backend) = self.backend.as_mut().filter(|b| b.project.as_ref() == cwd) else { return false; };
        if backend.listed == listed { return false; }
        backend.listed = listed;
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

    pub(super) fn set_session_facts(&mut self, project: &str,
        facts: impl IntoIterator<Item = (String, Option<bool>, Option<f64>, Option<u64>)>,
    ) -> bool {
        let Some(backend) = self.backend.as_mut().filter(|b| b.project.as_ref() == project) else { return false; };
        let mut next: HashMap<_, _> = facts.into_iter().map(|(route, running, updated, tokens)|
            (Rc::<str>::from(route), SessionFacts { running, updated: updated.filter(|n| n.is_finite()),
                tokens: tokens.filter(|n| *n <= crate::agent_wire::SAFE_INTEGER) })).collect();
        let listed: HashSet<_> = backend.sessions.iter().chain(&backend.drafts).map(|row| match &row.key {
            SessionKey::Backend { route, .. } => route.as_ref(),
            SessionKey::Local { path, .. } => path.as_ref(),
        }).collect();
        next.retain(|route, _| listed.contains(route.as_ref()));
        if backend.facts == next { return false; }
        backend.facts = next;
        if self.status_filter_active() || self.sort != SessionSort::Manual { self.invalidate_rows(); }
        true
    }

    pub(super) fn is_running(&self, key: &SessionKey) -> bool { self.facts(key).running == Some(true) }

    fn facts(&self, key: &SessionKey) -> SessionFacts {
        if let Some(facts) = self.active_facts(key) { return *facts; }
        if matches!(key, SessionKey::Backend { project, .. }
            if self.backend.as_ref().is_some_and(|b| b.listed && &b.project == project)) {
            return SessionFacts::default();
        }
        self.catalog_session(key).map_or_else(SessionFacts::default, |(_, entry)| entry.facts)
    }

    fn active_facts(&self, key: &SessionKey) -> Option<&SessionFacts> {
        let backend = self.backend.as_ref()?;
        let route: &str = match key {
            SessionKey::Backend { project, route } if project == &backend.project => route.as_ref(),
            SessionKey::Local { path, .. } if path.starts_with(DRAFT_PREFIX) => path.as_ref(),
            _ => return None,
        };
        backend.facts.get(route)
    }

    #[cfg(test)]
    pub(super) fn registered_session<'a>(&'a self, key: &'a SessionKey) -> Option<(&'a str, &'a str)> {
        // Only the active host's verified facts grant row actions.
        self.active_facts(key)?;
        let route: &str = match key {
            SessionKey::Backend { route, .. } => route.as_ref(),
            SessionKey::Local { path, .. } => path.as_ref(),
        };
        Some((self.backend_project()?, route))
    }

    fn sortable(&self, session: &Session) -> bool {
        matches!(&session.key, SessionKey::Backend { .. }) || self.active_facts(&session.key).is_some()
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
        if !matches!(key, SessionKey::Backend { .. }) && self.active_facts(key).is_none() { return true; }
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
        let key = if route.starts_with(DRAFT_PREFIX) {
            backend.drafts.iter().find(|session| matches!(&session.key,
                SessionKey::Local { path, .. } if path.as_ref() == route)).map(|s| s.key.clone())
        } else {
            let key = SessionKey::Backend { project: backend.project.clone(), route: Rc::from(route) };
            self.session(&key).map(|s| s.key.clone())
        };
        let Some(key) = key else { return false; };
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

    pub(super) fn new_draft(&mut self) -> Option<SessionKey> {
        if !self.can_new_draft() { return None; }
        if let Some(backend) = self.backend.as_mut() {
            let id = new_local_id()?;
            let key = backend.local_draft(&format!("{DRAFT_PREFIX}{id}"))?.key.clone();
            let cwd = backend.project.clone();
            let registered_root = self.catalog.as_ref().and_then(|catalog| catalog.worktrees.get(&cwd)).map(|branch| branch.root.clone());
            let root = NodeKey::BackendProject(registered_root.clone().unwrap_or_else(|| cwd.clone()));
            self.disclosures.entry(root).or_insert_with(|| Disclosure::new(true)).set_open(true, true);
            if self.catalog.is_some() {
                self.disclosures.entry(NodeKey::BackendBranch(cwd)).or_insert_with(|| Disclosure::new(true)).set_open(true, true);
            }
            self.invalidate_rows();
            return Some(key);
        }

        let id = self.next_draft.checked_add(1)?;
        let key = SessionKey::Local { cwd: MAIN_CWD, path: format!("{DRAFT_PREFIX}{id}").into() };
        let session = Session { key: key.clone(), name: format!("新会话 {id}").into() };
        let main = self.projects.iter_mut().flat_map(|project| &mut project.branches)
            .find(|branch| branch.cwd == MAIN_CWD)?;
        main.sessions.push(session);
        // Explicit creation reveals the main branch; ordinary search never edits folds.
        for group in [NodeKey::Project(MAIN_CWD), NodeKey::Branch(MAIN_CWD)] {
            self.disclosures.entry(group).or_insert_with(|| Disclosure::new(false)).set_open(true, true);
        }
        self.next_draft = id;
        self.invalidate_rows();
        Some(key)
    }

    /// A saved session can keep its original UUID card after the first send.
    pub(super) fn session_row_identity<'a>(&'a self, key: &'a SessionKey) -> Option<(&'a str, &'a str)> {
        match key {
            SessionKey::Backend { project, route } => Some((project, route)),
            SessionKey::Local { path, .. } => {
                let backend = self.backend.as_ref()?;
                (path.strip_prefix(DRAFT_PREFIX).is_some_and(uuid_v4)
                    && backend.drafts.iter().any(|draft| &draft.key == key)).then_some((&backend.project, path))
            }
        }
    }

    pub(super) fn remove_backend_local_drafts(&mut self, cwd: &str, routes: &std::collections::BTreeSet<String>) -> bool {
        let Some(backend) = self.backend.as_mut().filter(|b| b.project.as_ref() == cwd) else { return false; };
        let before = backend.drafts.len();
        backend.drafts.retain(|draft| !matches!(&draft.key, SessionKey::Local { path, .. } if routes.contains(path.as_ref())));
        if backend.drafts.len() == before { return false; }
        backend.facts.retain(|route, _| !routes.contains(route.as_ref()));
        self.retire_missing_selection();
        self.invalidate_rows();
        true
    }

    pub(super) fn merge_backend_local_drafts(&mut self, routes: &[String]) {
        let Some(backend) = &mut self.backend else { return; };
        let before = backend.drafts.len();
        for route in routes { backend.local_draft(route); }
        if backend.drafts.len() != before { self.invalidate_rows(); }
    }

    pub(super) fn recent(&self) -> Vec<&Session> {
        // Fixed display budget; actual update times take precedence over the
        // source order. Ties and unknown timestamps retain that order.
        let Some(backend) = &self.backend else {
            return self.sessions().into_iter().filter(|row| !self.is_archived(&row.key))
                .take(3).collect();
        };
        let mut newest: Vec<&Session> = Vec::with_capacity(3);
        for row in backend.sessions.iter().filter(|row| !self.is_archived(&row.key)) {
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
            return backend.sessions.iter().chain(&backend.drafts).collect();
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

    pub(super) fn session(&self, key: &SessionKey) -> Option<&Session> {
        if let SessionKey::Backend { project, route } = key {
            if let Some(active) = self.backend.as_ref().filter(|b| &b.project == project) {
                if let Some(&index) = active.routes.get(route) { return active.sessions.get(index); }
                if active.listed { return None; }
            }
            return self.catalog_session(key).map(|(row, _)| row);
        }
        if let Some(active) = &self.backend {
            return active.drafts.iter().find(|session| &session.key == key);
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

    pub(super) fn organizer_path(&self, key: &SessionKey) -> Option<&str> {
        let backend = self.backend.as_ref()?;
        let route = match key {
            SessionKey::Backend { project, route } if project == &backend.project => route.as_ref(),
            SessionKey::Local { path, .. } if path.starts_with(DRAFT_PREFIX) => path.as_ref(),
            _ => return None,
        };
        backend.organizer_paths.get(route).map(String::as_str)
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
        backend.organizer_paths.clear();
        self.invalidate_rows();
        true
    }

    pub(super) fn set_organizer_routes(&mut self, cwd: &str, receipts: impl IntoIterator<Item = (String, String)>) -> bool {
        let Some(backend) = self.backend.as_mut().filter(|b| b.project.as_ref() == cwd) else { return false; };
        let paths = receipts.into_iter().collect();
        if backend.organizer_paths == paths { return false; }
        backend.organizer_paths = paths;
        self.invalidate_rows();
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

    pub(super) fn target_contains(&self, row: &Row, query: &str) -> bool {
        if let Some((_, _, plan)) = self.row_plan.borrow().as_ref().filter(|entry| entry.0 == query) {
            return plan.rows().iter().any(|r| r.in_target && r.row.same_target(row));
        }
        self.project_rows(query).iter().any(|r| r.in_target && r.row.same_target(row))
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

    #[cfg(test)]
    pub fn rows(&self) -> Vec<Row> {
        self.display_rows().into_iter().filter(|r| r.in_target).map(|r| r.row).collect()
    }

    #[cfg(test)]
    pub(super) fn display_rows(&self) -> Vec<DisplayRow> { self.row_plan("", 1.).rows().to_vec() }

    pub(super) fn invalidate_rows(&mut self) {
        self.row_plan.get_mut().take();
    }

    pub(super) fn row_count(&self, query: &str) -> usize {
        self.row_plan.borrow().as_ref().filter(|entry| entry.0 == query)
            .map_or_else(|| self.project_rows(query).len(), |(_, _, plan)| plan.rows().len())
    }

    pub(super) fn row_plan(&self, query: &str, scale: f32) -> Rc<RowPlan> {
        let mut cache = self.row_plan.borrow_mut();
        if let Some((_, _, plan)) = cache.as_ref().filter(|entry| entry.0 == query && entry.1 == scale) {
            return plan.clone();
        }
        let plan = Rc::new(RowPlan::new(self.project_rows(query), scale));
        *cache = Some((query.to_owned(), scale, plan.clone()));
        plan
    }

    fn project_rows(&self, query: &str) -> Vec<DisplayRow> {
        let mut rows = Vec::new();
        if self.is_backend() {
            self.append_catalog(&mut rows, query);
            return rows;
        }
        for project in &self.projects {
            self.append_group(&mut rows, NodeKey::Project(project.path), project.name.into(), 0, true, query,
                |rows, in_target| {
                    for branch in &project.branches {
                        self.append_group(rows, NodeKey::Branch(branch.cwd), branch.name.into(), 1, in_target, query,
                            |rows, in_target| {
                                self.append_children(rows, branch.cwd, &branch.folders, &branch.sessions, 2, in_target, query);
                            });
                    }
                });
        }
        rows
    }

    fn group_default_open(key: &NodeKey) -> bool {
        matches!(key, NodeKey::BackendProject(_) | NodeKey::BackendBranch(_))
    }

    fn group_pose(&self, key: &NodeKey, reveal: bool) -> (bool, f32) {
        if reveal { return (true, 1.); }
        let open = Self::group_default_open(key);
        self.disclosures.get(key).map_or((open, if open { 1. } else { 0. }), |d| (d.open, d.amount))
    }

    fn append_group(
        &self, rows: &mut Vec<DisplayRow>, key: NodeKey, name: Cow<'static, str>, depth: usize,
        in_target: bool, query: &str, children: impl FnOnce(&mut Vec<DisplayRow>, bool),
    ) {
        let browsing = !query.is_empty() || (self.status_filter_active() && matches!(&key,
            NodeKey::BackendProject(_) | NodeKey::BackendBranch(_)));
        let (expanded, amount) = self.group_pose(&key, browsing);
        let index = rows.len();
        rows.push(DisplayRow {
            row: Row::Group { key, name, depth, expanded },
            disclosure: Some(amount), end: index + 1, in_target,
        });
        // Arriving rows enter at zero extent; retiring rows follow their pose to zero.
        if expanded || amount > 0. {
            children(rows, in_target && expanded);
            if browsing && rows.len() == index + 1 {
                rows.pop();
            } else {
                rows[index].end = rows.len();
            }
        }
    }

    fn append_backend_children(&self, rows: &mut Vec<DisplayRow>, cwd: &Rc<str>, branch: Option<&CatalogWorktree>,
        depth: usize, in_target: bool, query: &str,
    ) {
        let active = self.backend.as_ref().filter(|b| &b.project == cwd);
        let discovered = branch.filter(|_| active.is_none_or(|b| !b.listed));
        let allocated_drafts: HashSet<_> = active.into_iter().flat_map(|b| &b.drafts)
            .filter_map(|s| self.organizer_path(&s.key)).collect();
        // Before GET establishes active-list authority, the selected catalog
        // row already has its display slot. Overlay its exact route in place.
        let sessions = discovered.into_iter().flat_map(|b| &b.sessions).filter_map(|s| {
                let SessionKey::Backend { route, .. } = &s.key else { return None; };
                if let Some(row) = active.and_then(|b| b.routes.get(route).map(|&index| &b.sessions[index])) {
                    return Some(row);
                }
                (allocated_drafts.is_empty() || !self.display_path(&s.key).is_some_and(|path| allocated_drafts.contains(path)))
                    .then_some(s)
            })
            .chain(active.into_iter().flat_map(|b| &b.sessions).filter(|s| {
                let SessionKey::Backend { route, .. } = &s.key else { return true; };
                discovered.is_none_or(|b| !b.entries.contains_key(route))
            }))
            .chain(active.into_iter().flat_map(|b| &b.drafts));
        let Some(layout) = self.display_organizers.get(cwd.as_ref()).map(|p| &p.layout)
            .filter(|l| !l.folders.is_empty() || !l.placements.is_empty()) else {
            if self.sort == SessionSort::Manual {
                self.append_sessions(rows, sessions, depth, in_target, query);
            } else {
                let (mut saved, drafts): (Vec<_>, Vec<_>) = sessions.partition(|session| self.sortable(session));
                saved.sort_by(|a, b| self.compare_sessions(a, b));
                self.append_sessions(rows, saved.into_iter().chain(drafts), depth, in_target, query);
            }
            return;
        };
        use super::organizer::OrganizerFolder;
        enum Child<'a> { Session(&'a Session), Folder(&'a OrganizerFolder) }
        enum Walk<'a> { Child(&'a Child<'a>, usize, bool), Finish(usize) }
        let ids: HashSet<_> = layout.folders.iter().map(|folder| folder.id.as_str()).collect();
        let mut groups: HashMap<Option<&str>, Vec<(Option<u64>, Child<'_>)>> = HashMap::new();
        for session in sessions {
            let placement = self.display_path(&session.key).and_then(|path| layout.placements.get(path));
            let parent = placement.and_then(|p| p.folder.as_deref()).filter(|id| ids.contains(id));
            groups.entry(parent).or_default().push((placement.and_then(|p| p.order), Child::Session(session)));
        }
        for folder in &layout.folders {
            groups.entry(folder.parent.as_deref()).or_default().push((folder.order, Child::Folder(folder)));
        }
        for siblings in groups.values_mut() {
            siblings.sort_by_key(|(rank, _)| rank.unwrap_or(u64::MAX));
            if self.sort == SessionSort::Manual { continue; }
            // Sort saved siblings into their existing session slots. Folder and
            // draft placement, including mixed rank layouts, stays untouched.
            let mut saved: Vec<_> = siblings.iter().filter_map(|(_, child)| match child {
                Child::Session(session) if self.sortable(session) => Some(*session),
                _ => None,
            }).collect();
            saved.sort_by(|a, b| self.compare_sessions(a, b));
            let mut sorted = saved.into_iter();
            for (_, child) in siblings {
                if let Child::Session(session) = child {
                    if self.sortable(session) {
                        *session = sorted.next().expect("one saved session per slot");
                    }
                }
            }
        }
        let mut stack: Vec<_> = groups.get(&None).into_iter().flatten().rev()
            .map(|(_, child)| Walk::Child(child, depth, in_target)).collect();
        let browsing = !query.is_empty() || self.filter != SessionFilter::All;
        while let Some(item) = stack.pop() {
            match item {
                Walk::Finish(index) => {
                    if browsing && rows.len() == index + 1 { rows.pop(); }
                    else { rows[index].end = rows.len(); }
                }
                Walk::Child(Child::Session(session), depth, target) => {
                    self.append_sessions(rows, [*session], depth, target, query);
                }
                Walk::Child(Child::Folder(folder), depth, target) => {
                    let key = NodeKey::BackendFolder { cwd: cwd.clone(), id: Rc::from(folder.id.as_str()) };
                    let (expanded, amount) = self.group_pose(&key, browsing);
                    let index = rows.len();
                    rows.push(DisplayRow { row: Row::Group { key, name: folder.name.clone().into(), depth, expanded },
                        disclosure: Some(amount), end: index + 1, in_target: target });
                    if expanded || amount > 0. {
                        stack.push(Walk::Finish(index));
                        stack.extend(groups.get(&Some(folder.id.as_str())).into_iter().flatten().rev()
                            .map(|(_, child)| Walk::Child(child, depth + 1, target && expanded)));
                    }
                }
            }
        }
    }

    fn append_children(
        &self, rows: &mut Vec<DisplayRow>, cwd: &'static str, folders: &[Folder],
        sessions: &[Session], depth: usize, in_target: bool, query: &str,
    ) {
        for folder in folders {
            self.append_group(rows, NodeKey::Folder { cwd, id: folder.id }, folder.name.into(), depth, in_target, query,
                |rows, in_target| {
                    self.append_children(rows, cwd, &folder.folders, &folder.sessions, depth + 1, in_target, query);
                });
        }
        self.append_sessions(rows, sessions, depth, in_target, query);
    }

    fn append_sessions<'a>(
        &self, rows: &mut Vec<DisplayRow>, sessions: impl IntoIterator<Item = &'a Session>,
        depth: usize, in_target: bool, query: &str,
    ) {
        for session in sessions {
            if self.is_archived(&session.key) || !self.passes_filter(&session.key) || !session.matches(query) { continue; }
            rows.push(DisplayRow {
                row: Row::Session { key: session.key.clone(), name: session.name.clone(), depth },
                disclosure: None, end: rows.len() + 1, in_target,
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn oneiron_recent_rows_keep_exact_routes_and_actual_time_order() {
        let mut tree = Tree::demo();
        tree.set_backend_sessions("/work", ["unknown", "old", "new", "tied"].into_iter()
            .map(|route| (route.to_owned(), "Same title".to_owned())).collect());
        tree.set_session_facts("/work", [
            ("old".into(), None, Some(1.), None),
            ("new".into(), None, Some(2.), None),
            ("tied".into(), None, Some(2.), None),
        ]);
        tree.sort = SessionSort::Oldest;
        tree.merge_backend_local_drafts(&["local-draft:temporary".to_owned()]);
        let recent = tree.recent();
        let routes: Vec<_> = recent.iter().map(|row| match &row.key {
            SessionKey::Backend { project, route } if project.as_ref() == "/work" => route.as_ref(),
            _ => panic!("recent must contain only registered sessions from the current catalog"),
        }).collect();
        assert_eq!(routes, ["new", "tied", "old"]);
        assert!(tree.selected().is_none());
    }

    #[test]
    fn projected_session_shares_long_catalog_title() {
        let mut tree = Tree::demo();
        // Exercise the heap-backed case, not SharedString's small inline representation.
        tree.set_backend_sessions("/work", vec![("route".into(), "项目讨论".repeat(24))]);
        let sessions = tree.sessions();
        let rows = tree.rows();
        let [_, Row::Session { name, .. }] = rows.as_slice() else { panic!("expected project and session"); };
        assert_eq!(name.as_ptr(), sessions[0].name.as_ptr());
    }

    #[test]
    fn shift_selection_tracks_exact_keys_across_refresh_and_host_adoption() {
        let mut tree = Tree::demo();
        let rows = |names: &[&str]| names.iter().map(|name| (name.to_string(), "Same title".into())).collect();
        tree.set_backend_sessions("/work", rows(&["a", "b", "c"]));
        let keys: Vec<_> = tree.sessions().iter().map(|s| s.key.clone()).collect();
        tree.select_backend_route(Some("a"));
        tree.select_row(keys[2].clone(), true);
        assert!(!tree.is_selected(&keys[1]));
        tree.select_backend_route(Some("a"));
        tree.set_backend_sessions("/work", rows(&["c", "b", "a"]));
        tree.select_backend_route(Some("c"));
        assert_eq!(tree.selected(), Some(&keys[2]));
        assert!(tree.is_selected(&keys[0]));
        tree.set_backend_sessions("/work", rows(&["c", "b", "replacement"]));
        assert!(!tree.is_selected(&keys[0]));
        assert_eq!(tree.sessions().iter().filter(|s| tree.is_selected(&s.key)).count(), 1);
    }

    #[test]
    fn backend_list_modes_keep_unknown_distinct_and_preserve_selection() {
        let mut tree = Tree::demo();
        tree.set_backend_sessions("/work", ["Unknown", "Idle", "Running"].into_iter()
            .map(|name| (name.to_owned(), name.to_owned())).collect());
        tree.select_backend_route(Some("Unknown"));
        tree.set_session_facts("/work", [
            ("Idle".into(), Some(false), Some(1.), Some(0)),
            ("Running".into(), Some(true), Some(2.), Some(32)),
            ("Unknown".into(), None, Some(f64::NAN), Some(u64::MAX)),
        ]);
        let names = |tree: &Tree, query: &str| tree.row_plan(query, 1.).rows().iter().filter_map(|row| match &row.row {
            Row::Session { name, .. } => Some(name.to_string()), _ => None,
        }).collect::<Vec<_>>();
        for (sort, expected) in [
            (SessionSort::Recent, ["Running", "Idle", "Unknown"]),
            (SessionSort::Oldest, ["Idle", "Running", "Unknown"]),
            (SessionSort::RunningFirst, ["Running", "Idle", "Unknown"]),
            (SessionSort::MostTokens, ["Running", "Idle", "Unknown"]),
            (SessionSort::FewestTokens, ["Idle", "Running", "Unknown"]),
            (SessionSort::Manual, ["Unknown", "Idle", "Running"]),
        ] {
            tree.set_sort(sort);
            assert_eq!(names(&tree, ""), expected.map(str::to_owned).to_vec());
        }
        tree.set_filter(SessionFilter::Idle);
        assert_eq!(names(&tree, ""), vec!["Idle".to_owned()]);
        assert!(names(&tree, "running").is_empty());
        tree.set_filter(SessionFilter::Running);
        assert_eq!(names(&tree, "running"), vec!["Running".to_owned()]);
        assert!(tree.set_session_facts("/work", [("Running".into(), None, None, None)]));
        assert!(names(&tree, "running").is_empty());
        assert!(matches!(tree.selected(), Some(SessionKey::Backend { route, .. }) if route.as_ref() == "Unknown"));
        assert_eq!(tree.sessions().len(), 3);
    }

    #[test]
    fn backend_archive_hides_routes_without_retiring_selection_or_discovery() {
        let mut tree = Tree::demo();
        let draft = "local-draft:12345678-1234-4abc-8def-1234567890ab";
        tree.set_backend_sessions("/work", vec![("opaque-route".into(), "Saved".into()), ("other".into(), "Other".into())]);
        tree.merge_backend_local_drafts(&[draft.to_owned()]);
        tree.select_backend_route(Some("opaque-route"));
        let active = tree.selected().unwrap().clone();
        let draft_key = tree.sessions()[2].key.clone();
        let project = |epoch, cwd: &str, revision, archived| SidebarOrganizerProjection {
            epoch, cwd: cwd.into(), revision, layout: Default::default(),
            archived_paths: if archived { ["/saved".into(), "/allocated".into()].into() } else { Default::default() },
        };
        tree.set_organizer_owner(7, "/work", true);
        assert!(!tree.set_organizer_routes("/other", [("other".into(), "/saved".into())]));
        tree.set_organizer_routes("/work", [("opaque-route".into(), "/saved".into()), (draft.into(), "/allocated".into())]);
        assert!(!tree.project_organizer(project(6, "/work", 8, true)));
        assert!(!tree.project_organizer(project(7, "/other", 8, true)));
        assert!(tree.project_organizer(project(7, "/work", 8, true)));
        assert!(tree.is_archived(&active) && tree.is_archived(&draft_key));
        assert!(tree.backend_path_archived("/work", "/saved"));
        assert!(!tree.backend_path_archived("/other", "/saved"));
        assert_eq!(tree.archive_count(), Some(2));
        assert_eq!(tree.sessions().len(), 3);
        assert_eq!(tree.selected(), Some(&active));
        assert_eq!(tree.rows().len(), 2);
        assert!(!tree.project_organizer(project(7, "/work", 7, false)));
        assert!(tree.project_organizer(project(7, "/work", 9, false)));
        assert_eq!(tree.rows().len(), 4);
        assert_eq!(tree.selected(), Some(&active));
        assert!(tree.set_organizer_owner(8, "/work", true));
        assert_eq!(tree.archive_count(), None);
        assert!(!tree.project_organizer(project(7, "/work", 10, true)));
    }

    #[test]
    fn backend_folder_ranks_and_search_use_the_same_rows() {
        use super::super::organizer::{OrganizerFolder, OrganizerLayout, OrganizerPlacement};
        let mut tree = Tree::demo();
        tree.set_backend_sessions("/work", vec![("a".into(), "Alpha".into()), ("b".into(), "Beta".into())]);
        tree.set_organizer_owner(1, "/work", true);
        tree.set_organizer_routes("/work", [("a".into(), "/a".into()), ("b".into(), "/b".into())]);
        let mut projection = SidebarOrganizerProjection { epoch: 1, cwd: "/work".into(), revision: 4,
            archived_paths: Default::default(), layout: OrganizerLayout {
                folders: vec![OrganizerFolder { id: "f".into(), name: "Folder".into(), parent: None, collapsed: true, order: Some(0) }],
                placements: [("/a".into(), OrganizerPlacement { folder: Some("f".into()), order: None })].into(),
            },
        };
        assert!(tree.project_organizer(projection.clone()));
        assert!(matches!(tree.rows().as_slice(), [_, Row::Group { expanded: false, .. }, Row::Session { name, .. }] if &**name == "Beta"));
        let search = tree.row_plan("alpha", 1.);
        assert!(matches!(&search.rows()[2].row, Row::Session { name, depth: 2, .. } if &**name == "Alpha"));
        assert_eq!(search.rows()[1].end, 3);
        assert_eq!(tree.rows().len(), 3);
        projection.revision += 1;
        projection.layout.folders[0].order = Some(2);
        projection.layout.placements.insert("/b".into(), OrganizerPlacement { folder: None, order: Some(1) });
        assert!(tree.project_organizer(projection.clone()));
        assert!(matches!(tree.rows().as_slice(), [_, Row::Session { name, .. }, Row::Group { expanded: false, .. }] if &**name == "Beta"));
        assert!(tree.row_plan("alpha", 1.).rows().len() == 3);
        projection.revision += 1;
        projection.archived_paths.insert("/a".into());
        assert!(tree.project_organizer(projection));
        assert!(tree.row_plan("alpha", 1.).rows().is_empty());
    }

    #[test]
    fn allocated_draft_keeps_its_card_and_selection_when_the_title_arrives() {
        let mut tree = Tree::demo();
        let route = "local-draft:12345678-1234-4abc-8def-1234567890ab";
        tree.set_backend_sessions("/work", vec![]);
        tree.merge_backend_local_drafts(&[route.into()]);
        assert!(tree.select_backend_route(Some(route)));
        let selected = tree.selected().unwrap().clone();
        for name in ["首条消息", "自动标题", "手动改名"] {
            tree.set_backend_sessions("/work", vec![(route.into(), name.into())]);
            assert_eq!(tree.sessions().len(), 1);
            assert_eq!(tree.selected(), Some(&selected));
            assert_eq!(tree.session(&selected).unwrap().name.as_ref(), name);
        }
        tree.set_backend_sessions("/other", vec![]);
        tree.set_backend_sessions("/work", vec![(route.into(), "手动改名".into())]);
        assert_eq!(tree.session(&selected).unwrap().name.as_ref(), "手动改名");
    }

    #[test]
    fn recovered_drafts_append_only_and_preserve_selection_and_fold() {
        let first = "local-draft:12345678-1234-4abc-8def-1234567890ab";
        let second = "local-draft:12345678-1234-4abc-9def-1234567890ab";
        let mut tree = Tree::demo();
        tree.set_backend_sessions("workspace", vec![]);
        let key = tree.backend.as_mut().unwrap().local_draft(first).unwrap().key.clone();
        tree.select(key.clone());
        tree.toggle(NodeKey::BackendProject(Rc::from("workspace")));

        tree.merge_backend_local_drafts(&[
            second.into(), "local-draft:1".into(), first.into(), second.into(),
            "local-draft:12345678-1234-1abc-9def-1234567890ab".into(),
            "/private/journal.json".into(),
        ]);

        let rows = tree.sessions();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].key, key);
        assert_eq!(&*rows[0].name, "新会话 1");
        assert_eq!(&*rows[1].name, "新会话 2");
        assert_eq!(tree.selected(), Some(&key));
        assert!(matches!(tree.rows().as_slice(), [Row::Group { expanded: false, .. }]));
        assert!(tree.select_backend_route(Some(second)));

        let removed = std::collections::BTreeSet::from([first.to_owned()]);
        assert!(!tree.remove_backend_local_drafts("other", &removed));
        assert!(tree.remove_backend_local_drafts("workspace", &removed));
        assert!(tree.session_row_identity(&key).is_none());
        assert!(!tree.select_backend_route(Some(first)));
        let selected = tree.selected().unwrap();
        assert_eq!(tree.session_row_identity(selected), Some(("workspace", second)));
        assert_eq!(&*tree.sessions()[0].name, "新会话 2");
        assert!(matches!(tree.rows().as_slice(), [Row::Group { expanded: false, .. }]));
    }

    #[test]
    fn project_folds_without_resetting_worktree_expansion() {
        let mut tree = Tree::demo();
        let project = NodeKey::Project("/demo/pion");
        assert!(matches!(tree.rows().as_slice(), [
            Row::Group { key: NodeKey::Project("/demo/pion"), name: Cow::Borrowed("旅行手账"), depth: 0, expanded: true },
            Row::Group { key: NodeKey::Branch("/demo/pion"), name: Cow::Borrowed("main"), depth: 1, expanded: true },
            Row::Group { key: NodeKey::Folder { cwd: "/demo/pion", id: "design" }, depth: 2, .. },
            Row::Session { key: SessionKey::Local { cwd: "/demo/pion", path }, depth: 2, .. },
            Row::Group { key: NodeKey::Branch("/demo/pion-feature"), name: Cow::Borrowed("feature/sidebar"), depth: 1, expanded: false },
        ] if path.as_ref() == "/demo/sessions/welcome"));

        tree.toggle(NodeKey::Branch("/demo/pion"));
        tree.toggle(NodeKey::Branch("/demo/pion-feature"));
        tree.toggle(project.clone());
        assert!(matches!(tree.rows().as_slice(), [Row::Group { key, expanded: false, .. }] if key == &project));
        tree.toggle(project);
        assert!(matches!(tree.rows().as_slice(), [
            Row::Group { key: NodeKey::Project("/demo/pion"), expanded: true, .. },
            Row::Group { key: NodeKey::Branch("/demo/pion"), expanded: false, .. },
            Row::Group { key: NodeKey::Branch("/demo/pion-feature"), expanded: true, .. },
            Row::Session { key: SessionKey::Local { cwd: "/demo/pion-feature", path }, depth: 2, .. },
        ] if path.as_ref() == "/demo/sessions/sidebar"));
    }

    #[test]
    fn nesting_and_selection_survive_independent_collapses() {
        let mut tree = Tree::demo();
        let design = NodeKey::Folder { cwd: "/demo/pion", id: "design" };
        let motion = NodeKey::Folder { cwd: "/demo/pion", id: "motion" };
        tree.toggle(design.clone()); tree.toggle(motion.clone());
        let key = SessionKey::Local { cwd: "/demo/pion", path: "/demo/sessions/motion".into() };
        tree.select(key.clone());
        assert_eq!(tree.selected(), Some(&key));
        assert!(tree.rows().iter().any(|r| matches!(r, Row::Session { key: k, depth: 4, .. } if k == &key)));
        tree.toggle(design.clone());
        assert!(!tree.rows().iter().any(|r| matches!(r, Row::Session { key: k, .. } if k == &key)));
        tree.toggle(design);
        assert_eq!(tree.selected(), Some(&key));
        assert!(tree.rows().iter().any(|r| matches!(r, Row::Session { key: k, .. } if k == &key)));
    }
    #[test]
    fn search_reveals_matching_ancestors_without_changing_folds() {
        let mut tree = Tree::demo();
        let has_motion = |rows: Vec<DisplayRow>| rows.iter().any(|r| matches!(&r.row,
            Row::Session { name, depth: 4, .. } if &**name == "侧栏动效"));
        assert!(!has_motion(tree.project_rows("")));
        assert!(has_motion(tree.project_rows("侧栏动效")));
        assert!(!has_motion(tree.project_rows("")));
        let key = tree.sessions().into_iter().find(|s| &*s.name == "侧栏动效").unwrap().key.clone();
        tree.toggle_favorite(&key);
        tree.set_archived(&key, true);
        assert_eq!(tree.archived.len(), 1);
        assert!(tree.is_favorite(&key));
        assert!(!has_motion(tree.project_rows("侧栏动效")));
        tree.set_archived(&key, false);
        assert_eq!(tree.archived.len(), 0);
        assert!(has_motion(tree.project_rows("侧栏动效")));
    }

    #[test]
    fn unknown_selection_does_not_replace_existing_selection() {
        let mut tree = Tree::demo();
        let good = SessionKey::Local { cwd: "/demo/pion", path: "/demo/sessions/welcome".into() };
        tree.select(good.clone());
        tree.select(SessionKey::Local { cwd: "/demo/pion", path: "/unknown".into() });
        tree.select(SessionKey::Local { cwd: "/demo/pion-feature", path: "/demo/sessions/welcome".into() });
        assert_eq!(tree.selected(), Some(&good));
        assert!(tree.rows().iter().any(|r| matches!(r, Row::Session { key, .. } if key == &good)));
    }
}
