//! Preorder rows for the shared layout, search, hit testing and drag targets.
use std::{borrow::Cow, collections::{HashMap, HashSet}, rc::Rc};

use crate::sidebar::organizer::{OrganizerFolder, OrganizerLayout};
use super::{
    catalog::CatalogWorktree, DisplayRow, Folder, NodeKey, Row, RowPlan, Session, SessionFilter,
    SessionKey, SessionSort, SiblingOrder, Tree, DRAFT_PREFIX,
};

impl Tree {
    #[cfg(test)]
    pub fn rows(&self) -> Vec<Row> {
        self.display_rows().into_iter().filter(|r| r.in_target).map(|r| r.row).collect()
    }

    #[cfg(test)]
    pub(in crate::sidebar) fn display_rows(&self) -> Vec<DisplayRow> { self.row_plan("", 1.).rows().to_vec() }

    pub(in crate::sidebar) fn invalidate_rows(&mut self) {
        self.row_plan.get_mut().take();
    }

    pub(in crate::sidebar) fn target_contains(&self, row: &Row, query: &str) -> bool {
        if let Some((_, _, plan)) = self.row_plan.borrow().as_ref().filter(|entry| entry.0 == query) {
            return plan.rows().iter().any(|r| r.in_target && r.row.same_target(row));
        }
        self.project_rows(query).iter().any(|r| r.in_target && r.row.same_target(row))
    }

    pub(in crate::sidebar) fn row_count(&self, query: &str) -> usize {
        self.row_plan.borrow().as_ref().filter(|entry| entry.0 == query)
            .map_or_else(|| self.project_rows(query).len(), |(_, _, plan)| plan.rows().len())
    }

    pub(in crate::sidebar) fn row_plan(&self, query: &str, scale: f32) -> Rc<RowPlan> {
        let mut cache = self.row_plan.borrow_mut();
        if let Some((_, _, plan)) = cache.as_ref().filter(|entry| entry.0 == query && entry.1 == scale) {
            return plan.clone();
        }
        let plan = Rc::new(RowPlan::new(self.project_rows(query), scale));
        *cache = Some((query.to_owned(), scale, plan.clone()));
        plan
    }

    pub(super) fn project_rows(&self, query: &str) -> Vec<DisplayRow> {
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

    fn group_pose(&self, key: &NodeKey, reveal: bool) -> (bool, f32) {
        if reveal { return (true, 1.); }
        let open = Self::group_default_open(key);
        self.disclosures.get(key).map_or((open, if open { 1. } else { 0. }), |d| (d.open, d.amount))
    }

    pub(super) fn append_group(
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

    pub(super) fn append_backend_children(&self, rows: &mut Vec<DisplayRow>, cwd: &Rc<str>, branch: Option<&CatalogWorktree>,
        depth: usize, in_target: bool, query: &str,
    ) {
        let active = self.backend.as_ref().filter(|b| &b.project == cwd);
        let sessions = branch.into_iter().flat_map(|b| &b.sessions)
            .chain(active.into_iter().flat_map(|b| b.pending.iter().chain(&b.drafts)));
        let slots = self.draft_slots.get(cwd);
        let layout = self.display_organizers.get(cwd.as_ref()).map(|p| &p.layout);
        if slots.is_none() && layout.is_none_or(|l| l.folders.is_empty() && l.placements.is_empty()) {
            if self.sort == SessionSort::Manual {
                self.append_sessions(rows, sessions, depth, in_target, query);
            } else {
                let (mut saved, drafts): (Vec<_>, Vec<_>) = sessions.partition(|session| self.saved_session(&session.key));
                saved.sort_by(|a, b| self.compare_sessions(a, b));
                self.append_sessions(rows, saved.into_iter().chain(drafts), depth, in_target, query);
            }
            return;
        }
        let empty = OrganizerLayout::default();
        let layout = layout.unwrap_or(&empty);
        enum Child<'a> { Session(&'a Session), Folder(&'a OrganizerFolder) }
        enum Walk<'a> { Child(&'a Child<'a>, usize, bool), Finish(usize) }
        let ids: HashSet<_> = layout.folders.iter().map(|folder| folder.id.as_str()).collect();
        let mut groups: HashMap<Option<&str>, Vec<(SiblingOrder, Child<'_>)>> = HashMap::new();
        for session in sessions {
            let placement = self.display_path(&session.key).and_then(|path| layout.placements.get(path));
            let parent = placement.and_then(|p| p.folder.as_deref()).filter(|id| ids.contains(id));
            let order = match (&session.key, parent, placement.and_then(|p| p.order)) {
                (_, _, Some(rank)) => SiblingOrder::Ranked(rank),
                (SessionKey::Backend { route, .. }, None, None) if route.starts_with(DRAFT_PREFIX) =>
                    slots.and_then(|s| s.routes.get(route)).copied().unwrap_or(SiblingOrder::Natural),
                _ => SiblingOrder::Natural,
            };
            groups.entry(parent).or_default().push((order, Child::Session(session)));
        }
        for folder in &layout.folders {
            let order = folder.order.map_or(SiblingOrder::Natural, SiblingOrder::Ranked);
            groups.entry(folder.parent.as_deref()).or_default().push((order, Child::Folder(folder)));
        }
        for siblings in groups.values_mut() {
            siblings.sort_by_key(|(order, _)| *order);
            if self.sort == SessionSort::Manual { continue; }
            // Sort saved siblings into their existing session slots. Folder and
            // draft placement, including mixed rank layouts, stays untouched.
            let mut saved: Vec<_> = siblings.iter().filter_map(|(_, child)| match child {
                Child::Session(session) if self.saved_session(&session.key) => Some(*session),
                _ => None,
            }).collect();
            saved.sort_by(|a, b| self.compare_sessions(a, b));
            let mut sorted = saved.into_iter();
            for (_, child) in siblings {
                if let Child::Session(session) = child {
                    if self.saved_session(&session.key) {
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
            let parent = rows.len();
            rows.push(DisplayRow {
                row: Row::Session { key: session.key.clone(), name: session.name.clone(), depth },
                disclosure: None, end: parent + 1, in_target,
            });
            if !self.children.is_empty() && let Some(target) = self.catalog_target(&session.key)
                && let Some(children) = self.children.get(target) {
                let key = NodeKey::Subagents(Rc::new(children[0].key.parent.clone()));
                self.append_group(rows, key, format!("子代理 · {}", children.len()).into(), depth + 1, in_target, "",
                    |rows, in_target| {
                        for label in children {
                            rows.push(DisplayRow { row: Row::Child { label: label.clone(), depth: depth + 2 },
                                disclosure: None, end: rows.len() + 1, in_target });
                        }
                    });
                // Drag and organization operate on the whole parent subtree.
                rows[parent].end = rows.len();
            }
        }
    }
}
