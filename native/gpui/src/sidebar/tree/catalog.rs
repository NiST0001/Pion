//! Read-only project/worktree directory. Active host state overlays its exact cwd.
use std::{collections::{BTreeMap, HashMap, HashSet}, rc::Rc};

use pion_native_dev::conversation_state::ConversationTarget;
use pion_ui::animation::Disclosure;

use crate::project_catalog::{CatalogBranch, CatalogDiff, ProjectCatalog};

use super::{DisplayRow, NodeKey, Session, SessionFacts, SessionKey, SidebarOrganizerProjection, Tree};
#[cfg(test)]
use super::Row;

#[cfg(test)]
thread_local! {
    static ADOPTION_WORK: std::cell::Cell<(usize, usize, usize)> = const { std::cell::Cell::new((0, 0, 0)) };
}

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
    paths: HashMap<String, Rc<str>>,
}

pub(super) struct CatalogEntry {
    index: usize,
    target: ConversationTarget,
    pub(super) facts: SessionFacts,
}

impl CatalogWorktree {
    fn new(root: Rc<str>, cwd: &Rc<str>, branch: &CatalogBranch) -> Self {
        let mut tree = Self { root, name: branch.name.clone(), unavailable: branch.unavailable,
            sessions: Vec::with_capacity(branch.sessions.len()), entries: HashMap::with_capacity(branch.sessions.len()),
            paths: HashMap::with_capacity(branch.sessions.len()) };
        tree.update(cwd, branch);
        tree
    }

    fn update(&mut self, cwd: &Rc<str>, branch: &CatalogBranch) -> bool {
        self.update_rows(cwd, branch, None)
    }

    fn update_rows(&mut self, cwd: &Rc<str>, branch: &CatalogBranch, rows: Option<&HashSet<usize>>) -> bool {
        #[cfg(test)]
        ADOPTION_WORK.with(|work| { let (branches, rows, routes) = work.get(); work.set((branches + 1, rows, routes)); });
        let mut changed = self.name != branch.name || self.unavailable != branch.unavailable
            || self.sessions.len() != branch.sessions.len();
        if self.name != branch.name { self.name.clone_from(&branch.name); }
        self.unavailable = branch.unavailable;
        let mut indices: Vec<_> = match rows {
            Some(rows) => rows.iter().copied().collect(),
            None => (0..branch.sessions.len()).collect(),
        };
        indices.sort_unstable();
        for index in indices {
            let item = &branch.sessions[index];
            #[cfg(test)]
            ADOPTION_WORK.with(|work| { let (branches, rows, routes) = work.get(); work.set((branches, rows + 1, routes)); });
            // CatalogReader already adopted these exact targets. Keep the host's
            // route encoding while reusing the existing key and title storage.
            let path = item.target.session_path.as_ref().unwrap();
            let route = self.paths.get(path).filter(|route| self.entries[*route].target == item.target).cloned();
            let route = route.unwrap_or_else(|| {
                changed = true;
                let id = item.target.session_id.as_deref().unwrap();
                #[cfg(test)]
                ADOPTION_WORK.with(|work| { let (branches, rows, routes) = work.get(); work.set((branches, rows, routes + 1)); });
                let route = Rc::<str>::from(format!("session:{path}\0{id}"));
                self.entries.insert(route.clone(), CatalogEntry { index: self.sessions.len(), target: item.target.clone(), facts: SessionFacts::default() });
                self.sessions.push(Session { key: SessionKey::Backend { project: cwd.clone(), route: route.clone() }, name: item.label.clone().into() });
                self.paths.insert(path.clone(), route.clone());
                route
            });
            let old = self.entries[&route].index;
            if old != index {
                self.sessions.swap(old, index);
                for position in [old, index] {
                    let SessionKey::Backend { route, .. } = &self.sessions[position].key else { unreachable!() };
                    self.entries.get_mut(route).unwrap().index = position;
                }
                changed = true;
            }
            let session = &mut self.sessions[index];
            if session.name.as_ref() != item.label { session.name = item.label.clone().into(); changed = true; }
            let facts = SessionFacts { running: None, updated: item.mtime, tokens: item.tokens };
            let entry = self.entries.get_mut(&route).unwrap();
            if entry.facts != facts { entry.facts = facts; changed = true; }
        }
        for session in self.sessions.drain(branch.sessions.len()..) {
            let SessionKey::Backend { route, .. } = session.key else { unreachable!() };
            let entry = self.entries.remove(&route).unwrap();
            let path = entry.target.session_path.unwrap();
            if self.paths.get(&path) == Some(&route) { self.paths.remove(&path); }
        }
        changed
    }
}

pub(super) struct CatalogTree {
    roots: Vec<CatalogRoot>,
    pub(super) worktrees: HashMap<Rc<str>, CatalogWorktree>,
}

impl CatalogTree {
    fn update_diff(&mut self, catalog: &ProjectCatalog, diff: &CatalogDiff) -> bool {
        if diff.reconcile { return self.update(catalog); }
        let mut changed = false;
        let mut projects: Vec<_> = diff.projects.iter().copied().collect();
        projects.sort_unstable();
        for p in projects {
            let project = &catalog.projects[p];
            if p == self.roots.len() {
                self.roots.push(CatalogRoot { cwd: Rc::from(project.cwd.as_str()), name: String::new(), branches: Vec::new() });
                changed = true;
            }
            let root = &mut self.roots[p];
            let name = with_availability(&project.name, "分支目录暂不可用", project.topology_unavailable);
            if root.name != name { root.name = name; changed = true; }
        }
        let mut branches: Vec<_> = diff.branches.iter().collect();
        branches.sort_unstable_by_key(|(index, _)| **index);
        for (&(p, b), rows) in branches {
            let branch = &catalog.projects[p].branches[b];
            let root = &mut self.roots[p];
            if let Some((cwd, _)) = self.worktrees.get_key_value(branch.cwd.as_str()) {
                let cwd = cwd.clone();
                changed |= self.worktrees.get_mut(&cwd).unwrap().update_rows(&cwd, branch, Some(rows));
            } else {
                let cwd = if branch.cwd == root.cwd.as_ref() { root.cwd.clone() } else { Rc::from(branch.cwd.as_str()) };
                self.worktrees.insert(cwd.clone(), CatalogWorktree::new(root.cwd.clone(), &cwd, branch));
                root.branches.push(cwd);
                changed = true;
            }
        }
        changed
    }

    fn update(&mut self, catalog: &ProjectCatalog) -> bool {
        let mut changed = self.roots.len() != catalog.projects.len()
            || self.roots.iter().zip(&catalog.projects).any(|(root, project)| root.cwd.as_ref() != project.cwd);
        let mut old_roots: HashMap<_, _> = std::mem::take(&mut self.roots).into_iter()
            .map(|root| (root.cwd.clone(), root)).collect();
        let mut live = HashSet::new();
        for project in &catalog.projects {
            let mut root = if let Some(root) = old_roots.remove(project.cwd.as_str()) {
                root
            } else {
                changed = true;
                CatalogRoot { cwd: Rc::from(project.cwd.as_str()), name: String::new(), branches: Vec::new() }
            };
            let name = with_availability(&project.name, "分支目录暂不可用", project.topology_unavailable);
            if root.name != name { root.name = name; changed = true; }
            let same_branches = root.branches.len() == project.branches.len()
                && root.branches.iter().zip(&project.branches).all(|(cwd, branch)| cwd.as_ref() == branch.cwd);
            let mut branches = (!same_branches).then(|| Vec::with_capacity(project.branches.len()));
            for branch in &project.branches {
                live.insert(branch.cwd.as_str());
                let scope = if let Some((scope, tree)) = self.worktrees.get_key_value(branch.cwd.as_str()) {
                    let scope = scope.clone();
                    if tree.root != root.cwd {
                        self.worktrees.get_mut(&scope).unwrap().root = root.cwd.clone();
                        changed = true;
                    }
                    changed |= self.worktrees.get_mut(&scope).unwrap().update(&scope, branch);
                    scope
                } else {
                    let scope = if branch.cwd == project.cwd { root.cwd.clone() } else { Rc::from(branch.cwd.as_str()) };
                    self.worktrees.insert(scope.clone(), CatalogWorktree::new(root.cwd.clone(), &scope, branch));
                    changed = true;
                    scope
                };
                if let Some(branches) = &mut branches { branches.push(scope); }
            }
            if let Some(branches) = branches { root.branches = branches; changed = true; }
            self.roots.push(root);
        }
        self.worktrees.retain(|cwd, _| live.contains(cwd.as_ref()));
        changed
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

    #[cfg(test)]
    pub(in crate::sidebar) fn set_project_catalog(&mut self, catalog: &ProjectCatalog,
        organizations: &BTreeMap<String, SidebarOrganizerProjection>,
    ) -> bool {
        self.apply_project_catalog(catalog, organizations, None)
    }

    pub(in crate::sidebar) fn apply_project_catalog(&mut self, catalog: &ProjectCatalog,
        organizations: &BTreeMap<String, SidebarOrganizerProjection>, diff: Option<&CatalogDiff>,
    ) -> bool {
        // The transport generation is a navigation proof. Only differences in
        // the directory or organizer projection invalidate this display tree.
        let first = self.catalog.is_none();
        if first {
            if !self.is_backend() { self.selected = None; }
            self.projects.clear();
        }
        let tree = self.catalog.get_or_insert_with(|| CatalogTree { roots: Vec::new(), worktrees: HashMap::new() });
        let mut changed = match diff {
            Some(diff) => tree.update_diff(catalog, diff),
            _ => tree.update(catalog),
        } || first;
        for (cwd, organization) in organizations {
            if cwd == &organization.cwd { changed |= self.set_display_organizer(organization); }
        }
        if changed {
            self.retire_missing_selection();
            self.invalidate_rows();
        }
        changed
    }

    pub(in crate::sidebar) fn set_display_organizer(&mut self, projection: &SidebarOrganizerProjection) -> bool {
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
        self.folds.folders.retain(|(scope, id), _| scope.as_ref() != cwd || next.contains(id.as_ref()));
        let cwd = Rc::from(cwd);
        for folder in &projection.layout.folders {
            let identity = (Rc::clone(&cwd), Rc::from(folder.id.as_str()));
            // A previous save may settle during the next debounce interval.
            let open = !self.folds.folders.get(&identity).copied().unwrap_or(folder.collapsed);
            let key = NodeKey::BackendFolder { cwd: identity.0, id: identity.1 };
            let disclosure = self.disclosures.entry(key).or_insert_with(|| Disclosure::new(open));
            if disclosure.open != open && previous.get(folder.id.as_str()).is_some_and(|old| *old != folder.collapsed) {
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

    pub(in crate::sidebar) fn catalog_path_key(&self, cwd: &str, path: &str) -> Option<SessionKey> {
        let branch = self.catalog.as_ref()?.worktrees.get(cwd)?;
        let entry = branch.entries.get(branch.paths.get(path)?)?;
        Some(branch.sessions[entry.index].key.clone())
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
            let mut roots: Vec<_> = catalog.roots.iter().collect();
            if !self.layout.projects.is_empty() {
                roots.sort_by_key(|root| self.layout.projects.get(root.cwd.as_ref()).copied().unwrap_or(usize::MAX));
            }
            for root in roots {
                self.append_group(rows, NodeKey::BackendProject(root.cwd.clone()), root.name.clone().into(), 0, true, query,
                    |rows, in_target| {
                        let mut branches: Vec<_> = root.branches.iter().collect();
                        if !catalog.worktrees.contains_key(&root.cwd) { branches.push(&root.cwd); }
                        if let Some(order) = self.layout.branches.get(root.cwd.as_ref()) {
                            branches.sort_by_key(|cwd| order.get(cwd.as_ref()).copied().unwrap_or(usize::MAX));
                        }
                        for cwd in branches {
                            let Some(branch) = catalog.worktrees.get(cwd) else {
                                self.append_catalog_worktree(rows, cwd, "main".into(), None, in_target, query);
                                continue;
                            };
                            let listed = self.backend.as_ref().is_some_and(|b| b.project == *cwd && b.listed);
                            let name = with_availability(&branch.name, "会话暂不可用", branch.unavailable && !listed);
                            self.append_catalog_worktree(rows, cwd, name, Some(branch), in_target, query);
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
