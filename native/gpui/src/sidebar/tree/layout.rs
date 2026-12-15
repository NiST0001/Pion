//! Window layout preferences. Folder state and mixed item order stay in the organizer Store.
use std::{collections::{BTreeMap, BTreeSet}, time::{Duration, Instant}};
use gpui::{Context, EventEmitter};
use serde::{Deserialize, Serialize};
use serde_json::json;
use super::{Disclosure, NodeKey, Rc, Row, RowPlan, Tree};
use crate::p4_sessions::Item;
use crate::sidebar::{SidebarView, organizer::{FolderTarget, SidebarPatch}};

#[derive(Clone, Default, Deserialize, PartialEq, Serialize)]
#[serde(default)]
pub(crate) struct SidebarLayout {
    pub(super) projects: BTreeMap<String, usize>,
    pub(super) branches: BTreeMap<String, BTreeMap<String, usize>>,
    closed_projects: BTreeSet<String>,
    closed_branches: BTreeSet<String>,
    favorites_closed: bool,
}

impl EventEmitter<SidebarLayout> for SidebarView {}

#[test]
fn legacy_tools_fold_is_ignored_without_losing_tree_or_favorites() {
    let layout: SidebarLayout = serde_json::from_value(json!({
        "tools_closed": true, "favorites_closed": true, "closed_projects": ["/work"]
    })).unwrap();
    let saved = json!(layout);
    assert!(saved.get("tools_closed").is_none());
    assert_eq!(saved["favorites_closed"], true);
    assert_eq!(saved["closed_projects"], json!(["/work"]));
}

const FOLD_DELAY: Duration = Duration::from_secs(3);

#[derive(Default)]
pub(super) struct PendingFolds {
    last: Option<Instant>,
    layout: bool,
    pub(super) folders: BTreeMap<(Rc<str>, Rc<str>), bool>,
}

impl PendingFolds {
    fn due(&self, now: Instant) -> bool {
        self.last.is_some_and(|last| now.duration_since(last) >= FOLD_DELAY)
    }
}

impl Tree {
    pub(in crate::sidebar) fn restore_layout(&mut self, layout: SidebarLayout) {
        for cwd in &layout.closed_projects {
            self.disclosures.insert(NodeKey::BackendProject(Rc::from(cwd.as_str())), Disclosure::new(false));
        }
        for cwd in &layout.closed_branches {
            self.disclosures.insert(NodeKey::BackendBranch(Rc::from(cwd.as_str())), Disclosure::new(false));
        }
        self.layout = layout;
        self.invalidate_rows();
    }
}

pub(in crate::sidebar) enum Reorder {
    Layout,
    Organizer(SidebarPatch),
}

// Subtree end indices skip expanded descendants; only direct siblings move.
pub(in crate::sidebar) struct Siblings {
    parent: Option<NodeKey>,
    rows: Vec<Row>,
    from: usize,
}

impl Siblings {
    pub(in crate::sidebar) fn capture(tree: &Tree, plan: &RowPlan, source: &Row) -> Option<Self> {
        let rows = plan.rows();
        let index = rows.iter().position(|r| r.in_target && r.row.same_target(source))?;
        let ancestor = rows[..index].iter().enumerate().rev().find(|(_, r)| r.end > index);
        let (parent, mut i, end) = match ancestor {
            Some((i, r)) => {
                let Row::Group { key, .. } = &r.row else { return None; };
                (Some(key.clone()), i + 1, r.end)
            }
            None => (None, 0, rows.len()),
        };
        let mut siblings = Vec::new();
        while i < end {
            let r = &rows[i];
            if r.in_target && tree.draggable(&r.row) {
                siblings.push(r.row.clone());
            }
            i = r.end;
        }
        let from = siblings.iter().position(|r| r.same_target(source))?;
        // The sole session in a folder can still be moved back to the root.
        (siblings.len() > 1 || matches!(source, Row::Session { .. })).then_some(Self { parent, rows: siblings, from })
    }

    pub(in crate::sidebar) fn folder_destination(&self, target: &Row) -> Option<FolderTarget> {
        let Row::Session { key: super::SessionKey::Backend { project, .. }, .. } = &self.rows[self.from] else { return None; };
        let Row::Group { key, name, .. } = target else { return None; };
        match key {
            NodeKey::BackendFolder { cwd, id } if cwd == project && self.parent.as_ref() != Some(key) =>
                Some(FolderTarget { id: Some(id.to_string()), label: name.to_string() }),
            NodeKey::BackendBranch(cwd) | NodeKey::BackendProject(cwd)
                if cwd == project && matches!(self.parent, Some(NodeKey::BackendFolder { .. })) =>
                Some(FolderTarget { id: None, label: "根目录".into() }),
            _ => None,
        }
    }

    pub(in crate::sidebar) fn destination(&self, target: &Row, after: bool) -> Option<usize> {
        let at = self.rows.iter().position(|r| r.same_target(target))?;
        let to = at + usize::from(after) - usize::from(at > self.from);
        (at != self.from && to != self.from).then_some(to)
    }

    pub(in crate::sidebar) fn current(&self, tree: &Tree, plan: &RowPlan) -> bool {
        Self::capture(tree, plan, &self.rows[self.from]).is_some_and(|latest|
            latest.parent == self.parent && latest.rows.len() == self.rows.len()
                && latest.rows.iter().zip(&self.rows).all(|(a, b)| a.same_target(b)))
    }
}

impl Tree {
    pub(in crate::sidebar) fn draggable(&self, row: &Row) -> bool {
        match row {
            Row::Group { key: NodeKey::BackendProject(_) | NodeKey::BackendBranch(_), .. } => true,
            Row::Group { key: NodeKey::BackendFolder { .. }, .. } => self.backend_interactive,
            Row::Session { key, .. } =>
                self.backend_interactive && self.display_path(key).is_some(),
            _ => false,
        }
    }

    // None means the sibling list no longer represents a complete saved group.
    pub(in crate::sidebar) fn reorder(&mut self, mut group: Siblings, to: usize) -> Option<Reorder> {
        let source = group.rows.remove(group.from);
        group.rows.insert(to, source);
        let order = match &group.parent {
            None => &mut self.layout.projects,
            Some(NodeKey::BackendProject(root)) if matches!(group.rows[0],
                Row::Group { key: NodeKey::BackendBranch(_), .. }) =>
                    self.layout.branches.entry(root.to_string()).or_default(),
            Some(parent) => {
                let (cwd, folder) = match parent {
                    NodeKey::BackendBranch(cwd) | NodeKey::BackendProject(cwd) => (cwd, None),
                    NodeKey::BackendFolder { cwd, id } => (cwd, Some(id.as_ref())),
                    _ => return None,
                };
                let items = group.rows.iter().map(|r| match r {
                    Row::Group { key: NodeKey::BackendFolder { id, .. }, .. } => Some(Item::Folder(id.to_string())),
                    Row::Session { key, .. } => Some(Item::Session(self.display_path(key)?.to_owned())),
                    _ => None,
                }).collect::<Option<Vec<_>>>()?;
                return Some(Reorder::Organizer(SidebarPatch { cwd: cwd.to_string(), change: Item::reorder(cwd, folder, &items) }));
            }
        };
        *order = group.rows.iter().enumerate().filter_map(|(i, row)| match row {
            Row::Group { key: NodeKey::BackendProject(cwd) | NodeKey::BackendBranch(cwd), .. } => Some((cwd.to_string(), i)),
            _ => None,
        }).collect();
        self.invalidate_rows();
        Some(Reorder::Layout)
    }
}

impl SidebarView {
    pub(crate) fn restore_layout(&mut self, layout: SidebarLayout) {
        self.project.favorites_open = !layout.favorites_closed;
        self.tree.restore_layout(layout);
    }

    pub(in crate::sidebar) fn save_sidebar_layout(&mut self, cx: &mut Context<Self>) {
        if !self.tree.is_backend() { return; }
        // An explicit reorder already includes the current folds.
        self.tree.folds.layout = false;
        cx.emit(self.tree.layout.clone());
    }

    pub(crate) fn rename_layout(&mut self, moved: &BTreeMap<String, String>, cx: &mut Context<Self>) {
        let mut layout = self.tree.layout.clone();
        for (from, to) in moved {
            if let Some(rank) = layout.projects.remove(from) { layout.projects.insert(to.clone(), rank); }
            if let Some(order) = layout.branches.remove(from) { layout.branches.insert(to.clone(), order); }
            for order in layout.branches.values_mut() {
                if let Some(rank) = order.remove(from) { order.insert(to.clone(), rank); }
            }
            if layout.closed_projects.remove(from) { layout.closed_projects.insert(to.clone()); }
            if layout.closed_branches.remove(from) { layout.closed_branches.insert(to.clone()); }
        }
        if layout != self.tree.layout {
            self.restore_layout(layout);
            self.save_sidebar_layout(cx);
        }
    }

    pub(in crate::sidebar) fn defer_layout_fold(&mut self) {
        if !self.tree.is_backend() { return; }
        self.tree.layout.favorites_closed = !self.project.favorites_open;
        self.tree.folds.layout = true;
        self.tree.folds.last = Some(Instant::now());
    }

    pub(in crate::sidebar) fn persist_fold(&mut self, key: &NodeKey) {
        let collapsed = !self.tree.disclosures[key].open;
        let (closed, cwd) = match key {
            NodeKey::BackendProject(cwd) => (&mut self.tree.layout.closed_projects, cwd),
            NodeKey::BackendBranch(cwd) => (&mut self.tree.layout.closed_branches, cwd),
            NodeKey::BackendFolder { cwd, id } if self.tree.backend_interactive => {
                self.tree.folds.folders.insert((cwd.clone(), id.clone()), collapsed);
                self.tree.folds.last = Some(Instant::now());
                return;
            }
            _ => return,
        };
        if collapsed { closed.insert(cwd.to_string()); } else { closed.remove(cwd.as_ref()); }
        self.defer_layout_fold();
    }

    pub(crate) fn folds_due(&self, now: Instant) -> bool { self.tree.folds.due(now) }

    pub(crate) fn take_folds(&mut self) -> (Option<SidebarLayout>, Vec<SidebarPatch>) {
        let folds = std::mem::take(&mut self.tree.folds);
        let patches = folds.folders.into_iter().map(|((cwd, id), collapsed)| SidebarPatch {
            cwd: cwd.to_string(),
            change: json!({"type":"setFolderCollapsed", "id":id.as_ref(), "collapsed":collapsed}),
        }).collect();
        (folds.layout.then(|| self.tree.layout.clone()), patches)
    }
}
