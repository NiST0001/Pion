//! Bounded display projection of the existing local commit-tree service.
use super::{Source, text};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

const PAGE_SIZE: usize = 200;
const MAX_OFFSET: u64 = 0x7fff_ffff - PAGE_SIZE as u64;
pub(super) const PAGE_BYTES: usize = 192 * 1024;
const LANES: usize = 8;
const COLORS: usize = 6;

#[derive(Deserialize)]
pub(super) struct History {
    pub page: HistoryPage,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct HistoryPage {
    pub root: String,
    pub revision: String,
    pub head: Option<String>,
    pub current_branch: Option<String>,
    pub commits: Vec<Commit>,
    pub refs: Vec<Reference>,
    pub next_cursor: Option<Cursor>,
}

#[derive(Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(super) struct Cursor {
    revision: String,
    pub offset: u64,
}

#[derive(Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub(super) struct Commit {
    pub hash: String,
    pub parents: Vec<String>,
    pub subject: String,
    pub author: String,
    pub authored_at: String,
}

#[derive(Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub(super) struct Reference {
    pub name: String,
    pub full_name: String,
    pub hash: String,
    pub kind: RefKind,
}

#[derive(Clone, Copy, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub(super) enum RefKind {
    Branch,
    Remote,
    Tag,
}
impl RefKind {
    pub const ALL: [Self; 3] = [Self::Branch, Self::Remote, Self::Tag];
    pub fn label(self) -> &'static str {
        match self { Self::Branch => "本地分支", Self::Remote => "远程跟踪分支", Self::Tag => "标签" }
    }
    fn prefix(self) -> &'static str {
        match self { Self::Branch => "refs/heads/", Self::Remote => "refs/remotes/", Self::Tag => "refs/tags/" }
    }
}

fn hex(value: &str) -> bool {
    value.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

impl HistoryPage {
    pub(super) fn valid(&self, source: &Source, cursor: Option<&Cursor>) -> bool {
        let offset = cursor.map_or(0, |c| c.offset);
        let sample = self.head.as_deref()
            .or_else(|| self.refs.first().map(|r| r.hash.as_str()))
            .or_else(|| self.commits.first().map(|c| c.hash.as_str()));
        let hash = |s: &str| sample.is_some_and(|h| matches!(h.len(), 40 | 64) && s.len() == h.len() && hex(s));
        let mut seen = BTreeSet::new();
        let mut refs = BTreeSet::new();
        self.root == source.root
            && self.revision.len() == 64 && hex(&self.revision)
            && offset <= MAX_OFFSET
            && cursor.is_none_or(|c| c.revision == self.revision && !self.commits.is_empty())
            && self.commits.len() <= PAGE_SIZE
            && (offset != 0 || self.commits.is_empty() == sample.is_none())
            && self.head.as_deref().is_none_or(hash)
            && self.current_branch.as_deref().is_none_or(|b| text(b, PAGE_BYTES))
            && self.refs.iter().all(|r| {
                text(&r.name, PAGE_BYTES) && hash(&r.hash)
                    && r.full_name.strip_prefix(r.kind.prefix()) == Some(r.name.as_str())
                    && refs.insert(r.full_name.as_str())
            })
            && self.commits.iter().all(|c| {
                let mut parents = BTreeSet::new();
                hash(&c.hash) && seen.insert(c.hash.as_str())
                    && !c.subject.contains('\0') && !c.author.contains('\0')
                    && matches!(c.authored_at.len(), 20 | 25)
                    && chrono::DateTime::parse_from_rfc3339(&c.authored_at).is_ok()
                    && c.parents.iter().all(|p| hash(p) && !seen.contains(p.as_str()) && parents.insert(p))
            })
            && self.next_cursor.as_ref().is_none_or(|next| {
                next.revision == self.revision && self.commits.len() == PAGE_SIZE
                    && next.offset <= MAX_OFFSET && next.offset == offset + PAGE_SIZE as u64
            })
    }
    pub(super) fn continues(&self, previous: &Self, requested: &Cursor) -> bool {
        previous.next_cursor.as_ref() == Some(requested)
            && self.root == previous.root && self.revision == previous.revision
            && self.head == previous.head && self.current_branch == previous.current_branch
            && self.refs == previous.refs
            && !previous.commits.iter().any(|old| self.commits.iter().any(|new| old.hash == new.hash))
    }
}

#[derive(Default)]
pub(super) struct ViewedHistory {
    pub page: Option<HistoryPage>,
    pub offset: u64,
    pub graph: Graph,
    selected: Option<usize>,
}
impl ViewedHistory {
    pub fn publish(&mut self, page: HistoryPage, cursor: Option<&Cursor>) {
        // Keep only the current page. Carry the bounded lane frontier, never the older rows.
        let frontier = if cursor.is_some() { std::mem::take(&mut self.graph.frontier) } else { Frontier::default() };
        let graph = layout(&page, frontier);
        self.selected = self.selected().and_then(|old| page.commits.iter().position(|new| new == old));
        self.page = Some(page);
        self.offset = cursor.map_or(0, |c| c.offset);
        self.graph = graph;
    }
    pub fn select(&mut self, hash: &str) -> Option<usize> {
        let index = self.page.as_ref()?.commits.iter().position(|c| c.hash == hash)?;
        self.selected = Some(index);
        Some(index)
    }
    pub fn selected(&self) -> Option<&Commit> {
        self.page.as_ref()?.commits.get(self.selected?)
    }
}

#[derive(Default)]
pub(super) struct Graph {
    pub rows: Vec<GraphRow>,
    pub columns: usize,
    pub clipped: bool,
    frontier: Frontier,
}

#[derive(Default)]
struct Frontier {
    lanes: [Option<Lane>; LANES],
    next_color: usize,
}
impl Frontier {
    fn lane_for(&self, hash: &str) -> Option<usize> {
        self.lanes.iter().position(|lane| lane.as_ref().is_some_and(|lane| lane.hash == hash))
    }
    fn vacant(&self) -> Option<usize> { self.lanes.iter().position(Option::is_none) }
    fn color(&mut self) -> usize {
        let color = self.next_color;
        self.next_color = (color + 1) % COLORS;
        color
    }
}
struct Lane { hash: String, color: usize }

#[derive(Clone)]
pub(super) struct GraphRow {
    pub lane: usize,
    pub color: usize,
    pub edges: Vec<Edge>,
}
#[derive(Clone, Copy)]
pub(super) enum Edge {
    Through(usize, usize),
    Incoming(usize, usize),
    Parent { from: usize, to: usize, color: usize },
}

fn layout(page: &HistoryPage, mut frontier: Frontier) -> Graph {
    let mut graph = Graph::default();
    let indices: BTreeMap<_, _> = page.commits.iter().enumerate().map(|(i, c)| (c.hash.as_str(), i)).collect();
    let has_more = page.next_cursor.is_some();
    if !has_more {
        for slot in &mut frontier.lanes {
            if slot.as_ref().is_some_and(|lane| !indices.contains_key(lane.hash.as_str())) { *slot = None; }
        }
    }
    for (index, commit) in page.commits.iter().enumerate() {
        let incoming = frontier.lane_for(&commit.hash);
        let lane = incoming.or_else(|| frontier.vacant()).unwrap_or(LANES);
        // The extra column is only for an untracked node; it never aliases a live lane.
        graph.clipped |= lane == LANES;
        let color = incoming.map(|i| frontier.lanes[i].as_ref().unwrap().color).unwrap_or_else(|| frontier.color());
        let mut edges = Vec::new();
        for (i, pending) in frontier.lanes.iter().enumerate() {
            if let Some(pending) = pending {
                edges.push(if Some(i) == incoming { Edge::Incoming(i, pending.color) } else { Edge::Through(i, pending.color) });
                graph.columns = graph.columns.max(i + 1);
            }
        }
        if let Some(i) = incoming { frontier.lanes[i] = None; }
        // Keep holes: pending lanes retain their column and color across page boundaries.
        for (parent_index, parent) in commit.parents.iter().enumerate() {
            if indices.get(parent.as_str()).map_or(!has_more, |&i| i <= index) { continue; }
            let target = if let Some(i) = frontier.lane_for(parent) {
                i
            } else {
                let free = if parent_index == 0 && lane < LANES { Some(lane) } else { frontier.vacant() };
                let Some(i) = free else { graph.clipped = true; continue; };
                let color = if parent_index == 0 { color } else { frontier.color() };
                frontier.lanes[i] = Some(Lane { hash: parent.clone(), color });
                i
            };
            let color = frontier.lanes[target].as_ref().unwrap().color;
            edges.push(Edge::Parent { from: lane, to: target, color });
            graph.columns = graph.columns.max(target + 1);
        }
        graph.columns = graph.columns.max(lane + 1);
        graph.rows.push(GraphRow { lane, color, edges });
    }
    graph.frontier = frontier;
    graph
}

#[cfg(test)]
mod tests {
    use super::*;

    fn commit(id: &str, parents: &[&str]) -> Commit {
        Commit { hash: id.repeat(40), parents: parents.iter().map(|p| p.repeat(40)).collect(),
            subject: String::new(), author: String::new(), authored_at: "2026-01-01T00:00:00Z".into() }
    }
    fn page(commits: Vec<Commit>, next_cursor: Option<Cursor>) -> HistoryPage {
        HistoryPage { root: "/repo".into(), revision: "e".repeat(64), head: Some("a".repeat(40)),
            current_branch: Some("main".into()), commits, refs: vec![], next_cursor }
    }

    #[test]
    fn merge_lanes_continue_across_pages_without_retaining_old_detail() {
        let cursor = || Cursor { revision: "e".repeat(64), offset: PAGE_SIZE as u64 };
        let mut newer = vec![commit("a", &["b", "c"])];
        newer.extend((0..PAGE_SIZE - 1).map(|i| Commit { hash: format!("d{i:039x}"), ..commit("d", &[]) }));
        let mut view = ViewedHistory::default();
        view.publish(page(newer, Some(cursor())), None);
        assert_eq!(view.select(&"a".repeat(40)), Some(0));
        let older = page(vec![commit("b", &["d"]), commit("c", &["d"]), commit("d", &[])], None);
        assert!(older.continues(view.page.as_ref().unwrap(), &cursor()));
        view.publish(older, Some(&cursor()));
        assert!(view.selected().is_none());
        assert_eq!(view.graph.rows.iter().map(|r| r.lane).collect::<Vec<_>>(), vec![0, 1, 0]);
        assert!(view.graph.rows[1].edges.iter().any(|e| matches!(e, Edge::Parent { from: 1, to: 0, .. })));
        assert!(view.graph.rows[2].edges.iter().all(|e| !matches!(e, Edge::Parent { .. })));
    }

    #[test]
    fn pagination_rejects_a_changed_ref_snapshot() {
        let next = Cursor { revision: "e".repeat(64), offset: PAGE_SIZE as u64 };
        let first = page(vec![commit("a", &["b"])], Some(next));
        let cursor = first.next_cursor.as_ref().unwrap();
        let mut second = page(vec![commit("b", &[])], None);
        assert!(second.continues(&first, cursor));
        second.refs.push(Reference { name: "v1".into(), full_name: "refs/tags/v1".into(),
            hash: "b".repeat(40), kind: RefKind::Tag });
        assert!(!second.continues(&first, cursor));
    }
}
