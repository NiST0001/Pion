//! Read-only project/worktree directory. Active host state overlays its exact cwd.
use std::{collections::{BTreeMap, HashMap, HashSet}, path::Path, rc::Rc};

use pion_native_dev::conversation_state::ConversationTarget;
use pion_ui::animation::Disclosure;

use crate::project_catalog::{CatalogBranch, ProjectCatalog};

use super::{DisplayRow, NodeKey, Session, SessionFacts, SessionKey, SidebarOrganizerProjection, Tree};
#[cfg(test)]
use super::Row;

struct CatalogRoot {
    cwd: Rc<str>,
    name: String,
    branches: Vec<Rc<str>>,
}

pub(super) struct CatalogWorktree {
    pub(super) root: Rc<str>,
    name: String,
    unavailable: bool,
    pub(super) sessions: Vec<Session>,
    pub(super) entries: HashMap<Rc<str>, CatalogEntry>,
}

pub(super) struct CatalogEntry {
    index: usize,
    target: ConversationTarget,
    pub(super) facts: SessionFacts,
}

impl CatalogWorktree {
    fn new(root: Rc<str>, cwd: &Rc<str>, branch: &CatalogBranch) -> Self {
        let mut tree = Self { root, name: branch.name.clone(), unavailable: branch.unavailable,
            sessions: Vec::with_capacity(branch.sessions.len()), entries: HashMap::with_capacity(branch.sessions.len()) };
        let mut paths = HashSet::new();
        for item in &branch.sessions {
            let target = &item.target;
            let (Some(path), Some(id)) = (target.session_path.as_deref(), target.session_id.as_deref()) else { continue; };
            if target.cwd != cwd.as_ref() || !target.valid() || !Path::new(path).is_absolute() || !paths.insert(path) { continue; }
            // Same route encoding as the active host. The key also carries the
            // exact worktree; navigation returns the stored target, never parses the key.
            let route = Rc::<str>::from(format!("session:{path}\0{id}"));
            tree.entries.insert(route.clone(), CatalogEntry { index: tree.sessions.len(), target: target.clone(),
                facts: SessionFacts { running: None, updated: item.mtime.filter(|n| n.is_finite()),
                    tokens: item.tokens.filter(|n| *n <= 9_007_199_254_740_991) } });
            tree.sessions.push(Session { key: SessionKey::Backend { project: cwd.clone(), route }, name: item.label.clone().into() });
        }
        tree
    }
}

pub(super) struct CatalogTree {
    roots: Vec<CatalogRoot>,
    pub(super) worktrees: HashMap<Rc<str>, CatalogWorktree>,
}

impl CatalogTree {
    fn matches(&self, catalog: &ProjectCatalog) -> bool {
        // CatalogReader has already validated exact identities and order. Walk
        // that order before allocating/indexing another complete display tree.
        self.roots.len() == catalog.projects.len() && self.roots.iter().zip(&catalog.projects).all(|(root, project)| {
            root.cwd.as_ref() == project.cwd.as_str()
                && root.name == with_availability(&project.name, "分支目录暂不可用", project.topology_unavailable)
                && root.branches.len() == project.branches.len()
                && root.branches.iter().zip(&project.branches).all(|(cwd, branch)| {
                    let tree = &self.worktrees[cwd];
                    cwd.as_ref() == branch.cwd.as_str() && tree.name == branch.name && tree.unavailable == branch.unavailable
                        && tree.sessions.len() == branch.sessions.len()
                        && tree.sessions.iter().zip(&branch.sessions).all(|(session, item)| {
                            let SessionKey::Backend { route, .. } = &session.key else { return false; };
                            let entry = &tree.entries[route];
                            entry.target == item.target && session.name.as_ref() == item.label.as_str()
                                && entry.facts.updated == item.mtime && entry.facts.tokens == item.tokens
                        })
                })
        })
    }

    fn from_catalog(catalog: &ProjectCatalog) -> Self {
        let mut roots = Vec::with_capacity(catalog.projects.len());
        let mut worktrees = HashMap::new();
        let mut seen = HashSet::new();
        for project in &catalog.projects {
            if project.cwd.is_empty() || !seen.insert(project.cwd.as_str()) { continue; }
            let cwd = Rc::<str>::from(project.cwd.as_str());
            let name = with_availability(&project.name, "分支目录暂不可用", project.topology_unavailable);
            let mut branches = Vec::with_capacity(project.branches.len());
            for branch in &project.branches {
                if branch.cwd.is_empty() || worktrees.contains_key(branch.cwd.as_str()) { continue; }
                let scope = if branch.cwd == project.cwd { cwd.clone() } else { Rc::from(branch.cwd.as_str()) };
                worktrees.insert(scope.clone(), CatalogWorktree::new(cwd.clone(), &scope, branch));
                branches.push(scope);
            }
            roots.push(CatalogRoot { cwd, name, branches });
        }
        Self { roots, worktrees }
    }
}

fn with_availability(name: &str, status: &str, unavailable: bool) -> String {
    if unavailable { format!("{name} · {status}") } else { name.to_owned() }
}

impl Tree {
    pub(in crate::sidebar) fn session_preview_details(&self, key: &SessionKey, density: Option<&str>) -> Option<String> {
        let facts = self.facts(key);
        let mut details = Vec::new();
        if let Some(tokens) = facts.tokens { details.push(format!("{tokens} tokens")); }
        if let Some(updated) = facts.updated.filter(|n| n.is_finite() && *n > 0.)
            && (density == Some("detailed") || details.is_empty()) {
            details.push(format!("文件更新 {}", pion_native_dev::conversation_time::absolute(updated)));
        }
        (!details.is_empty()).then(|| details.join(" · "))
    }

    pub(in crate::sidebar) fn set_project_catalog(&mut self, catalog: &ProjectCatalog,
        organizations: &BTreeMap<String, SidebarOrganizerProjection>,
    ) -> bool {
        // The transport generation is a navigation proof. Only differences in
        // the directory or organizer projection invalidate this display tree.
        let mut changed = self.catalog.as_ref().is_none_or(|tree| !tree.matches(catalog));
        if changed {
            if !self.is_backend() { self.selected = None; }
            self.projects.clear();
            self.catalog = Some(CatalogTree::from_catalog(catalog));
        }
        for (cwd, organization) in organizations {
            if cwd == &organization.cwd { changed |= self.set_display_organizer(organization); }
        }
        if changed {
            self.retire_missing_selection();
            self.invalidate_rows();
        }
        changed
    }

    pub(super) fn set_display_organizer(&mut self, projection: &SidebarOrganizerProjection) -> bool {
        let old = self.display_organizers.get(&projection.cwd);
        // Store revisions are profile-wide; the epoch gates active writes only.
        if old.is_some_and(|old| old.revision >= projection.revision) { return false; }
        if old.is_some_and(|old| old.archived_paths == projection.archived_paths && old.layout == projection.layout) {
            self.display_organizers.insert(projection.cwd.clone(), Rc::new(projection.clone()));
            return false;
        }
        let previous: HashMap<_, _> = old.into_iter().flat_map(|p| &p.layout.folders)
            .map(|folder| (folder.id.as_str(), folder.collapsed)).collect();
        let next: HashSet<_> = projection.layout.folders.iter().map(|folder| folder.id.as_str()).collect();
        let cwd = projection.cwd.as_str();
        self.disclosures.retain(|key, _| !matches!(key, NodeKey::BackendFolder { cwd: scope, id }
            if scope.as_ref() == cwd && !next.contains(id.as_ref())));
        let cwd = Rc::from(cwd);
        for folder in &projection.layout.folders {
            let key = NodeKey::BackendFolder { cwd: Rc::clone(&cwd), id: Rc::from(folder.id.as_str()) };
            let open = !folder.collapsed;
            let disclosure = self.disclosures.entry(key).or_insert_with(|| Disclosure::new(open));
            if previous.get(folder.id.as_str()).is_some_and(|old| *old != folder.collapsed) {
                disclosure.set_open(open, true);
            }
        }
        self.display_organizers.insert(projection.cwd.clone(), Rc::new(projection.clone()));
        true
    }

    pub(super) fn catalog_session(&self, key: &SessionKey) -> Option<(&Session, &CatalogEntry)> {
        let SessionKey::Backend { project, route } = key else { return None; };
        let branch = self.catalog.as_ref()?.worktrees.get(project)?;
        let entry = branch.entries.get(route)?;
        Some((&branch.sessions[entry.index], entry))
    }

    pub(in crate::sidebar) fn display_path(&self, key: &SessionKey) -> Option<&str> {
        self.organizer_path(key).or_else(|| self.catalog_session(key)?.1.target.session_path.as_deref())
    }

    pub(in crate::sidebar) fn catalog_target(&self, key: &SessionKey) -> Option<&ConversationTarget> {
        // Probe failures annotate the directory; an exact retained row still
        // names the saved target that the ordinary open path will resolve.
        self.catalog_session(key).map(|(_, entry)| &entry.target)
    }

    pub(in crate::sidebar) fn session_activation_enabled(&self, key: &SessionKey) -> bool {
        match key {
            SessionKey::Local { .. } => true,
            SessionKey::Backend { project, route } => self.has_legacy_route(project, route) || self.catalog_target(key).is_some(),
        }
    }

    pub(in crate::sidebar) fn has_legacy_route(&self, cwd: &Rc<str>, route: &Rc<str>) -> bool {
        self.backend.as_ref().is_some_and(|b| &b.project == cwd && b.routes.contains_key(route))
    }

    #[cfg(test)]
    pub(in crate::sidebar) fn selected_catalog_target(&self, query: &str) -> Option<(ConversationTarget, String)> {
        let key = self.selected()?;
        let target = self.catalog_target(key)?;
        let row = self.session(key)?;
        if self.is_archived(key) || !self.passes_filter(key) || !row.matches(query) { return None; }
        // A filtered or folded row cannot publish a catalog target. Reuse the
        // current RowBand projection even if the next prepare has not run yet.
        if !self.target_contains(&Row::Session { key: key.clone(), name: row.name.clone(), depth: 0 }, query) {
            return None;
        }
        Some((target.clone(), row.name.to_string()))
    }

    pub(super) fn append_catalog(&self, rows: &mut Vec<DisplayRow>, query: &str) {
        if let Some(catalog) = &self.catalog {
            for root in &catalog.roots {
                self.append_group(rows, NodeKey::BackendProject(root.cwd.clone()), root.name.clone().into(), 0, true, query,
                    |rows, in_target| {
                        for cwd in &root.branches {
                            let branch = &catalog.worktrees[cwd];
                            let listed = self.backend.as_ref().is_some_and(|b| b.project == *cwd && b.listed);
                            let name = with_availability(&branch.name, "会话暂不可用", branch.unavailable && !listed);
                            self.append_catalog_worktree(rows, cwd, name, Some(branch), in_target, query);
                        }
                        // Topology may be unavailable, or the producer may omit
                        // an empty main worktree. Its registered cwd is still exact.
                        if !catalog.worktrees.contains_key(&root.cwd) {
                            self.append_catalog_worktree(rows, &root.cwd, "main".into(), None, in_target, query);
                        }
                    });
            }
        }
        let Some(active) = self.backend.as_ref().filter(|b| !b.project.is_empty()) else { return; };
        if self.catalog.as_ref().is_some_and(|catalog| catalog.worktrees.contains_key(&active.project)
            || catalog.roots.iter().any(|root| root.cwd == active.project)) { return; }
        let cwd = &active.project;
        self.append_group(rows, NodeKey::BackendProject(cwd.clone()), cwd.to_string().into(), 0, true, query,
            |rows, in_target| {
                if self.catalog.is_some() {
                    self.append_catalog_worktree(rows, cwd, "当前工作区".into(), None, in_target, query);
                } else {
                    // Preserve the legacy standalone workspace projection.
                    self.append_backend_children(rows, cwd, None, 1, in_target, query);
                }
            });
    }

    fn append_catalog_worktree(&self, rows: &mut Vec<DisplayRow>, cwd: &Rc<str>, name: String,
        branch: Option<&CatalogWorktree>, in_target: bool, query: &str,
    ) {
        self.append_group(rows, NodeKey::BackendBranch(cwd.clone()), name.into(), 1, in_target, query,
            |rows, in_target| self.append_backend_children(rows, cwd, branch, 2, in_target, query));
    }
}

#[cfg(test)]
mod tests;
