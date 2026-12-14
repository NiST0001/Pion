//! Index a published organizer snapshot lazily. Positions never leave the snapshot.
use super::*;
use std::collections::HashMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Member { Session(usize), Folder(usize) }

pub(super) struct Tree {
    folders: HashMap<String, usize>,
    sessions: HashMap<String, usize>,
    // Slot 0 is the root; the other slots follow folder source order.
    children: Vec<Vec<Member>>,
    pub(super) visible: Vec<(Member, usize)>,
}

impl Tree {
    fn build(snapshot: &Snapshot) -> Self {
        let folders: HashMap<_, _> = snapshot.folders.iter().enumerate().map(|(i, f)| (f.id.clone(), i)).collect();
        let mut sessions = HashMap::with_capacity(snapshot.sessions.len());
        let slot = |parent: Option<&str>| parent.map_or(0, |id| folders[id] + 1);
        let mut children = vec![Vec::new(); folders.len() + 1];
        // Equal ranks retain session-first, then folder source order.
        for (i, row) in snapshot.sessions.iter().enumerate() {
            sessions.insert(row.path.clone(), i);
            if !row.archived { children[slot(row.folder.as_deref())].push(Member::Session(i)); }
        }
        for (i, row) in snapshot.folders.iter().enumerate() {
            children[slot(row.parent.as_deref())].push(Member::Folder(i));
        }
        for rows in &mut children {
            rows.sort_by_key(|&row| match row {
                Member::Session(i) => snapshot.sessions[i].order,
                Member::Folder(i) => snapshot.folders[i].order,
            }.unwrap_or(u64::MAX));
        }
        let mut visible = Vec::new();
        let mut stack: Vec<_> = children[0].iter().rev().map(|&row| (row, 0)).collect();
        while let Some((row, depth)) = stack.pop() {
            visible.push((row, depth));
            if let Member::Folder(i) = row && !snapshot.folders[i].collapsed {
                stack.extend(children[i + 1].iter().rev().map(|&child| (child, depth + 1)));
            }
        }
        Self { folders, sessions, children, visible }
    }
}

impl Snapshot {
    pub(super) fn tree(&self) -> &Tree { self.tree.get_or_init(|| Tree::build(self)) }

    pub(super) fn folder(&self, id: &str) -> Option<&Folder> {
        self.tree().folders.get(id).map(|&i| &self.folders[i])
    }

    pub(super) fn session(&self, path: &str) -> Option<&Session> {
        self.tree().sessions.get(path).map(|&i| &self.sessions[i])
    }

    pub(super) fn item(&self, member: Member) -> Item {
        match member {
            Member::Folder(i) => Item::Folder(self.folders[i].id.clone()),
            Member::Session(i) => Item::Session(self.sessions[i].path.clone()),
        }
    }

    pub(super) fn siblings(&self, parent: Option<&str>) -> Vec<Item> {
        let tree = self.tree();
        let slot = parent.map_or(0, |id| tree.folders[id] + 1);
        tree.children[slot].iter().map(|&member| self.item(member)).collect()
    }

    pub(super) fn parent(&self, item: &Item) -> Option<Option<String>> {
        Some(match item {
            Item::Folder(id) => self.folder(id)?.parent.clone(),
            Item::Session(path) => self.session(path)?.folder.clone(),
        })
    }
}
