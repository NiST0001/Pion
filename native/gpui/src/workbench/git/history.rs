//! Display projection of the existing local commit-tree service.
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{collections::{BTreeMap, BTreeSet}, rc::Rc};

const PAGE_SIZE: usize = 200;
const MAX_OFFSET: u64 = 0x7fff_ffff - PAGE_SIZE as u64;
const LANES: usize = 8;
const COLORS: usize = 6;
pub(super) const ROW: f32 = 56.;

#[derive(Deserialize)]
struct History {
    page: HistoryPage,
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
    pub(super) fn parse_reply(value: Value, args: &Value, root: &str) -> Option<(Self, Option<Cursor>)> {
        let cursor: Option<Cursor> = serde_json::from_value(args.get("cursor")?.clone()).ok()?;
        // The surrounding compatibility fields carry no review or pagination authority.
        let History { page } = serde_json::from_value(value).ok()?;
        page.valid(root, cursor.as_ref()).then_some((page, cursor))
    }

    fn valid(&self, root: &str, cursor: Option<&Cursor>) -> bool {
        let offset = cursor.map_or(0, |c| c.offset);
        let sample = self.head.as_deref()
            .or_else(|| self.refs.first().map(|r| r.hash.as_str()))
            .or_else(|| self.commits.first().map(|c| c.hash.as_str()));
        let hash = |s: &str| sample.is_some_and(|h| matches!(h.len(), 40 | 64) && s.len() == h.len() && hex(s));
        let mut seen = BTreeSet::new();
        let mut refs = BTreeSet::new();
        self.root == root
            && self.revision.len() == 64 && hex(&self.revision)
            && offset <= MAX_OFFSET
            && cursor.is_none_or(|c| c.revision == self.revision && !self.commits.is_empty())
            && self.commits.len() <= PAGE_SIZE
            && (offset != 0 || self.commits.is_empty() == sample.is_none())
            && self.head.as_deref().is_none_or(hash)
            && self.current_branch.as_deref().is_none_or(|b| !b.is_empty() && !b.contains('\0'))
            && self.refs.iter().all(|r| {
                !r.name.is_empty() && !r.name.contains('\0') && hash(&r.hash)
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

    fn same_snapshot(&self, other: &Self) -> bool {
        self.root == other.root && self.revision == other.revision && self.head == other.head
            && self.current_branch == other.current_branch && self.refs == other.refs
    }
}

#[derive(Default)]
pub(super) struct ViewedHistory {
    // One set of refs/HEAD plus a contiguous prefix; next_cursor belongs to its tail.
    pub page: Option<HistoryPage>,
    pub graph: Graph,
    pub scroll: gpui::UniformListScrollHandle,
    pub focus: std::cell::RefCell<Option<gpui::FocusHandle>>,
    pub detail_scroll: crate::scroll::SmoothScrollHandle,
    pub refs_scroll: crate::scroll::SmoothScrollHandle,
    indices: BTreeMap<Rc<str>, usize>,
    refs_by_hash: BTreeMap<String, Vec<usize>>,
    selected: Option<usize>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Target {
    Loaded(usize),
    PendingPage,
    OutsideView,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Publication { KeepPosition, Replace }

impl ViewedHistory {
    /// Incoming pages have already passed wire/shape validation. No partially accepted prefix.
    pub fn publish(&mut self, mut page: HistoryPage, cursor: Option<&Cursor>) -> Option<Publication> {
        if let Some(cursor) = cursor {
            let previous = self.page.as_mut()?;
            if !page.same_snapshot(previous) || previous.next_cursor.as_ref() != Some(cursor)
                || cursor.offset != previous.commits.len() as u64
                || page.commits.iter().any(|commit| {
                    self.indices.contains_key(commit.hash.as_str())
                        || commit.parents.iter().any(|parent| self.indices.contains_key(parent.as_str()))
                })
            { return None; }
            self.graph.extend(&mut self.indices, &page);
            previous.commits.append(&mut page.commits);
            previous.next_cursor = page.next_cursor;
            return Some(Publication::KeepPosition);
        }
        if let Some(previous) = &self.page {
            if previous.root == page.root && previous.revision == page.revision {
                let expected_more = previous.commits.len() > PAGE_SIZE || previous.next_cursor.is_some();
                return (page.same_snapshot(previous)
                    && page.commits == previous.commits[..previous.commits.len().min(PAGE_SIZE)]
                    && page.next_cursor.is_some() == expected_more).then_some(Publication::KeepPosition);
            }
        }
        let selected = self.selected().map(|c| c.hash.clone());
        self.indices.clear();
        self.refs_by_hash.clear();
        for (index, reference) in page.refs.iter().enumerate() {
            self.refs_by_hash.entry(reference.hash.clone()).or_default().push(index);
        }
        self.graph = Graph::default();
        self.graph.extend(&mut self.indices, &page);
        self.selected = selected.as_deref().and_then(|hash| self.index(hash));
        self.page = Some(page);
        Some(Publication::Replace)
    }

    pub fn index(&self, hash: &str) -> Option<usize> { self.indices.get(hash).copied() }
    pub fn commit(&self, index: usize) -> Option<&Commit> { self.page.as_ref()?.commits.get(index) }
    pub fn select(&mut self, index: usize) -> bool {
        if self.commit(index).is_none() || self.selected == Some(index) { return false; }
        self.selected = Some(index);
        true
    }
    pub fn selected_index(&self) -> Option<usize> { self.selected }
    pub fn selected(&self) -> Option<&Commit> { self.commit(self.selected?) }
    pub fn target(&self, hash: &str) -> Target {
        self.index(hash).map(Target::Loaded).unwrap_or_else(|| {
            if self.page.as_ref().is_some_and(|p| p.next_cursor.is_some()) { Target::PendingPage }
            else { Target::OutsideView }
        })
    }
    pub fn refs_at(&self, hash: &str) -> impl Iterator<Item = &Reference> + ExactSizeIterator + Clone {
        self.refs_by_hash.get(hash).map_or(&[][..], Vec::as_slice).iter()
            .map(|&i| &self.page.as_ref().unwrap().refs[i])
    }
}

#[derive(Clone, Copy)]
pub(super) enum HistoryKey { Up, Down, Home, End, Enter }
impl HistoryKey {
    pub fn parse(key: &str) -> Option<Self> {
        Some(match key {
            "up" => Self::Up,
            "down" => Self::Down,
            "home" => Self::Home,
            "end" => Self::End,
            "enter" | "space" => Self::Enter,
            _ => return None,
        })
    }
    pub fn target(self, selected: Option<usize>, count: usize) -> Option<usize> {
        let last = count.checked_sub(1)?;
        Some(match self {
            Self::Up => selected.map_or(last, |i| i.saturating_sub(1)),
            Self::Down => selected.map_or(0, |i| (i + 1).min(last)),
            Self::Home => 0,
            Self::End => last,
            Self::Enter => selected.unwrap_or(0),
        })
    }
}

pub(super) fn reading_row(scroll_y: f32, count: usize) -> Option<(usize, f32)> {
    if !scroll_y.is_finite() { return None; }
    let distance = (-scroll_y).max(0.);
    let index = (distance / ROW).floor() as usize;
    (index < count).then(|| (index, distance - index as f32 * ROW))
}

#[derive(Default)]
pub(super) struct Graph {
    pub rows: Vec<GraphRow>,
    pub last_lane: usize,
    pub clipped: bool,
    frontier: Frontier,
}

#[derive(Default)]
struct Frontier {
    lanes: [Option<Lane>; LANES],
    next_color: usize,
    branch_next: Option<String>,
}
impl Frontier {
    fn lane_for(&self, hash: &str) -> Option<usize> {
        self.lanes.iter().position(|lane| lane.as_ref().is_some_and(|lane| &*lane.hash == hash))
    }
    fn vacant(&self) -> Option<usize> { self.lanes.iter().position(Option::is_none) }
    fn color(&mut self) -> usize {
        let color = self.next_color;
        self.next_color = (color + 1) % COLORS;
        color
    }
}
struct Lane { hash: Rc<str>, color: usize }

#[derive(Clone)]
pub(super) struct GraphRow {
    pub lane: usize,
    pub color: usize,
    pub edges: Vec<Edge>,
    pub on_branch: bool,
    pub branch_target: Option<Rc<str>>,
    pub clipped: bool,
}
#[derive(Clone)]
pub(super) enum Edge {
    Through { lane: usize, color: usize, target: Rc<str> },
    Incoming(usize, usize),
    Parent { from: usize, to: usize, color: usize, target: Rc<str> },
    Boundary,
}

impl Graph {
    fn extend(&mut self, indices: &mut BTreeMap<Rc<str>, usize>, page: &HistoryPage) {
        let frontier = &mut self.frontier;
        let has_more = page.next_cursor.is_some();
        let start = self.rows.len();
        if start == 0 && page.current_branch.is_some() { frontier.branch_next = page.head.clone(); }
        for (i, commit) in page.commits.iter().enumerate() {
            indices.insert(Rc::from(commit.hash.as_str()), start + i);
        }
        if !has_more {
            for slot in &mut frontier.lanes {
                if slot.as_ref().is_some_and(|lane| !indices.contains_key(&*lane.hash)) { *slot = None; }
            }
        }
        for commit in &page.commits {
            let incoming = frontier.lane_for(&commit.hash);
            // Overflow never uses a column that carries a different commit.
            let lane = incoming.or_else(|| frontier.vacant()).unwrap_or(LANES);
            let mut clipped = lane == LANES;
            let color = incoming.map(|i| frontier.lanes[i].as_ref().unwrap().color).unwrap_or_else(|| frontier.color());
            let mut edges = Vec::new();
            for (i, pending) in frontier.lanes.iter().enumerate() {
                if let Some(pending) = pending {
                    edges.push(if Some(i) == incoming { Edge::Incoming(i, pending.color) } else {
                        Edge::Through { lane: i, color: pending.color, target: pending.hash.clone() }
                    });
                }
            }
            if let Some(i) = incoming { frontier.lanes[i] = None; }
            for (parent_index, parent) in commit.parents.iter().enumerate() {
                if !has_more && !indices.contains_key(parent.as_str()) {
                    edges.push(Edge::Boundary);
                    continue;
                }
                let target = if let Some(i) = frontier.lane_for(parent) { i } else {
                    let free = if parent_index == 0 && lane < LANES { Some(lane) } else { frontier.vacant() };
                    let Some(i) = free else { clipped = true; continue; };
                    let color = if parent_index == 0 { color } else { frontier.color() };
                    frontier.lanes[i] = Some(Lane { hash: Rc::from(parent.as_str()), color });
                    i
                };
                self.last_lane = self.last_lane.max(target);
                let target_lane = frontier.lanes[target].as_ref().unwrap();
                edges.push(Edge::Parent { from: lane, to: target, color: target_lane.color, target: target_lane.hash.clone() });
            }
            self.last_lane = self.last_lane.max(lane);
            self.clipped |= clipped;
            // Follow HEAD's first parent across merges and page boundaries.
            // Lane indices and colors can be reused by unrelated commits.
            let on_branch = frontier.branch_next.as_ref() == Some(&commit.hash);
            if on_branch { frontier.branch_next = commit.parents.first().cloned(); }
            let branch_target = frontier.branch_next.as_deref().and_then(|hash| frontier.lane_for(hash))
                .and_then(|i| frontier.lanes[i].as_ref()).map(|target| target.hash.clone());
            self.rows.push(GraphRow { lane, color, edges, clipped, on_branch, branch_target });
        }
    }
}

#[cfg(test)]
#[path = "history_tests.rs"]
mod tests;
