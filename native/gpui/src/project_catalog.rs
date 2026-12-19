//! One session index for discovery, scoped lists and individual editor updates.
//! The workspace owns the connection pump and user-initiated navigation.
use std::{cell::Cell, collections::{HashMap, HashSet}};

use pion_native_dev::{
    agent_wire::{AgentMethod, AgentMode, Incoming},
    conversation_state::ConversationTarget,
    read_only_owner::{OwnerEvent, OwnerState, ReadOnlyOwner},
};
use serde_json::{Value, json};

use crate::agent_wire::SAFE_INTEGER;
const FAILED: &str = "项目与会话目录读取失败 · 可重新加载";
const STALE: &str = "项目与会话目录读取失败 · 已保留上次结果，可重新加载";
const PARTIAL: &str = "部分目录暂不可用 · 可重新加载";
const RETIRED: &str = "项目与会话目录连接已结束";

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ProjectCatalog {
    pub projects: Vec<CatalogProject>,
    // A scoped list can precede its Git topology. Move the branch on
    // discovery; explicitly standalone workspaces remain here.
    pub standalone: HashMap<String, CatalogBranch>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct CatalogProject {
    pub cwd: String,
    pub name: String,
    pub branches: Vec<CatalogBranch>,
    pub topology_unavailable: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct CatalogBranch {
    pub cwd: String,
    pub name: String,
    pub git_branch: bool,
    pub sessions: Vec<CatalogSession>,
    pub unavailable: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct CatalogSession {
    pub target: ConversationTarget,
    /// First send preserves the original editor route.
    pub route: String,
    /// Only a scoped list grants row-action authority.
    pub registered: bool,
    pub label: String,
    pub mtime: Option<f64>,
    pub tokens: Option<u64>,
}

/// Local adoption journal; indices address the reader's current snapshot.
#[derive(Default, Debug)]
pub(crate) struct CatalogDiff {
    pub projects: HashSet<usize>,
    pub branches: HashMap<(usize, usize), HashSet<usize>>,
    pub added_cwds: HashSet<String>,
    pub reconcile: bool,
}

impl CatalogDiff {
    fn merge(&mut self, other: Self) {
        self.projects.extend(other.projects);
        for (branch, rows) in other.branches { self.branches.entry(branch).or_default().extend(rows); }
        self.added_cwds.extend(other.added_cwds);
        self.reconcile |= other.reconcile;
    }
}

#[derive(Clone, Copy)]
struct BranchIndex(usize, usize);

#[derive(Default)]
struct Published {
    generation: u64,
    branches: HashMap<String, BranchIndex>,
    catalog: ProjectCatalog,
    // One global path index for uniqueness and exact navigation. Store indices
    // instead of duplicating every complete target.
    sessions: HashMap<String, (BranchIndex, usize)>,
    partial: bool,
}

impl Published {
    fn branch(&self, cwd: &str) -> Option<&CatalogBranch> {
        match self.branches.get(cwd) {
            Some(&BranchIndex(p, b)) => Some(&self.catalog.projects[p].branches[b]),
            None => self.catalog.standalone.get(cwd),
        }
    }

    fn exact_branch(&self, target: &ConversationTarget) -> Option<(&CatalogProject, &CatalogBranch)> {
        let (BranchIndex(p, b), r) = *self.sessions.get(target.session_path.as_deref()?)?;
        let project = &self.catalog.projects[p];
        let branch = &project.branches[b];
        (branch.sessions[r].target == *target).then_some((project, branch))
    }

    fn contains(&self, target: &ConversationTarget) -> bool { self.exact_branch(target).is_some() }
}

struct Scan {
    offset: u64,
    dirty: CatalogDiff,
    result: Published,
    projects: HashMap<String, usize>,
    seen_projects: HashSet<String>,
    seen_branches: HashSet<String>,
    seen_sessions: HashSet<String>,
    // A newer scoped listing supersedes this scan's remaining rows for that cwd.
    listed: HashSet<String>,
    // A rename or a first send only supersedes the touched path.
    updated: HashSet<String>,
}

impl Scan {
    fn new(generation: u64, previous: Option<Published>) -> Self {
        let mut result = previous.unwrap_or_default();
        result.generation = generation;
        result.partial = false;
        let mut scan = Self { offset: 0, dirty: CatalogDiff::default(), result, projects: HashMap::new(),
            seen_projects: HashSet::new(), seen_branches: HashSet::new(), seen_sessions: HashSet::new(), listed: HashSet::new(),
            updated: HashSet::new() };
        scan.reindex();
        scan
    }

    fn reindex(&mut self) {
        self.projects.clear();
        self.result.branches.clear();
        self.result.sessions.clear();
        for (p, project) in self.result.catalog.projects.iter().enumerate() {
            self.projects.insert(project.cwd.clone(), p);
            for (b, branch) in project.branches.iter().enumerate() {
                let index = BranchIndex(p, b);
                self.result.branches.insert(branch.cwd.clone(), index);
                for (r, session) in branch.sessions.iter().enumerate() {
                    self.result.sessions.insert(session.target.session_path.clone().unwrap(), (index, r));
                }
            }
        }
    }

    fn move_branch(&mut self, parent: usize, b: usize, project: usize) -> usize {
        let branch = self.result.catalog.projects[parent].branches.remove(b);
        let destination = self.result.catalog.projects[project].branches.len();
        self.result.catalog.projects[project].branches.push(branch);
        // Removal shifts the remaining siblings. Reindex just those branches
        // and the moved rows; unchanged generations keep their incremental path.
        for (p, start) in [(parent, b), (project, destination)] {
            for (b, branch) in self.result.catalog.projects[p].branches.iter().enumerate().skip(start) {
                let index = BranchIndex(p, b);
                self.result.branches.insert(branch.cwd.clone(), index);
                for (r, session) in branch.sessions.iter().enumerate() {
                    self.result.sessions.insert(session.target.session_path.clone().unwrap(), (index, r));
                }
            }
        }
        self.dirty.projects.extend([parent, project]);
        // Previously collected branch indices can shift too. Reconcile through
        // the existing tree update, which reuses cwd/session keys and Rc storage.
        self.dirty.reconcile = true;
        destination
    }

    fn finish(&mut self) {
        self.dirty.reconcile = true;
        self.result.catalog.projects.retain_mut(|project| {
            if !self.seen_projects.contains(&project.cwd) { return false; }
            project.branches.retain_mut(|branch| {
                if !self.seen_branches.contains(&branch.cwd) { return project.topology_unavailable; }
                if self.listed.contains(&branch.cwd) { return true; }
                if !branch.unavailable {
                    branch.sessions.retain(|session| self.seen_sessions.contains(session.target.session_path.as_ref().unwrap()));
                }
                branch.sessions.sort_by(|a, b| match (a.mtime, b.mtime) {
                    (Some(a), Some(b)) => b.total_cmp(&a),
                    (Some(_), None) => std::cmp::Ordering::Less,
                    (None, Some(_)) => std::cmp::Ordering::Greater,
                    _ => std::cmp::Ordering::Equal,
                });
                true
            });
            true
        });
        self.reindex();
    }

    /// Keep stable producer order. Index lookups incrementally validate each
    /// item, including parents on previous pages; publication moves the result.
    fn accept(&mut self, value: &Value) -> Option<bool> {
        if value["generation"].as_u64() != Some(self.result.generation)
            || value["offset"].as_u64() != Some(self.offset)
        { return None; }
        let items = value["items"].as_array()?;
        let end = self.offset.checked_add(items.len() as u64)?;
        if end > SAFE_INTEGER { return None; }
        let last = value["nextOffset"].is_null();
        // The producer can end on a source boundary and deliver a terminal
        // empty page; an empty continuation cannot advance a frozen list.
        if !last && (items.is_empty() || value["nextOffset"].as_u64() != Some(end)) { return None; }
        for item in items { self.accept_item(item)?; }
        if last { self.finish(); }
        self.offset = end;
        Some(last)
    }

    fn accept_item(&mut self, item: &Value) -> Option<()> {
        let cwd = absolute_path(&item["cwd"])?;
        match item["kind"].as_str()? {
            "project" => {
                let name = text(&item["name"])?;
                if let Some(&p) = self.projects.get(cwd) {
                    let project = &mut self.result.catalog.projects[p];
                    if project.name != name || project.topology_unavailable {
                        project.name = name.into();
                        project.topology_unavailable = false;
                        self.dirty.projects.insert(p);
                    }
                } else {
                    let projects = &mut self.result.catalog.projects;
                    self.projects.insert(cwd.into(), projects.len());
                    self.dirty.projects.insert(projects.len());
                    projects.push(CatalogProject { cwd: cwd.into(), name: name.into(),
                        branches: Vec::new(), topology_unavailable: false });
                }
                self.seen_projects.insert(cwd.into());
            }
            "worktree" => {
                let p = *self.projects.get(item["projectCwd"].as_str()?)?;
                let name = text(&item["name"])?;
                let git_branch = item["gitBranch"].as_str() == Some(name);
                if let Some(&BranchIndex(parent, b)) = self.result.branches.get(cwd) {
                    let b = if parent != p {
                        // Old published ownership can change after a topology
                        // fallback. Keep the existing same-generation conflict rule.
                        if self.seen_branches.contains(cwd) { return None; }
                        self.move_branch(parent, b, p)
                    } else { b };
                    let branch = &mut self.result.catalog.projects[p].branches[b];
                    if branch.name != name || branch.git_branch != git_branch || branch.unavailable {
                        branch.git_branch = git_branch;
                        branch.name = name.into();
                        branch.unavailable = false;
                        self.dirty.branches.entry((p, b)).or_default();
                    }
                } else {
                    let branches = &mut self.result.catalog.projects[p].branches;
                    self.dirty.added_cwds.insert(cwd.into());
                    self.dirty.branches.entry((p, branches.len())).or_default();
                    self.result.branches.insert(cwd.into(), BranchIndex(p, branches.len()));
                    let sessions = self.result.catalog.standalone.remove(cwd).map_or_else(Vec::new, |branch| {
                        self.dirty.reconcile = true;
                        let index = BranchIndex(p, branches.len());
                        for (r, row) in branch.sessions.iter().enumerate() {
                            self.result.sessions.insert(row.target.session_path.clone().unwrap(), (index, r));
                        }
                        branch.sessions
                    });
                    branches.push(CatalogBranch { cwd: cwd.into(), name: name.into(), git_branch, sessions, unavailable: false });
                }
                self.seen_branches.insert(cwd.into());
            }
            "session" => {
                if self.listed.contains(cwd) { return Some(()); }
                let index @ BranchIndex(p, b) = *self.result.branches.get(cwd)?;
                let path = absolute_path(&item["path"])?;
                if self.updated.contains(path) { return Some(()); }
                let target = ConversationTarget { cwd: cwd.into(), session_path: Some(path.into()),
                    session_id: Some(text(&item["id"])?.into()) };
                let label = text(&item["label"])?;
                let mtime = match item.get("mtime") {
                    None => None,
                    Some(value) => Some(value.as_f64().filter(|n| n.is_finite())?),
                };
                let tokens = match item.get("totalTokens") {
                    None => None,
                    Some(value) => Some(value.as_u64().filter(|n| *n <= SAFE_INTEGER)?),
                };
                self.seen_sessions.insert(path.into());
                let position = self.result.sessions.get(path).copied();
                let rows = &mut self.result.catalog.projects[p].branches[b].sessions;
                let row = if let Some((BranchIndex(old_p, old_b), r)) = position {
                    if (old_p, old_b) != (p, b) { return None; }
                    if rows[r].target == target {
                        let old = &mut rows[r];
                        if old.label == label && old.mtime == mtime && old.tokens == tokens { return Some(()); }
                        old.label = label.into();
                        old.mtime = mtime;
                        old.tokens = tokens;
                        self.dirty.branches.entry((p, b)).or_default().insert(r);
                        return Some(());
                    }
                    r
                } else {
                    self.result.sessions.insert(path.into(), (index, rows.len()));
                    rows.len()
                };
                let route = crate::backend_chat::session_route(path, target.session_id.as_deref().unwrap());
                let session = CatalogSession { target, route, registered: false, label: label.into(), mtime, tokens };
                if row == rows.len() { rows.push(session); } else { rows[row] = session; }
                self.dirty.branches.entry((p, b)).or_default().insert(row);
            }
            "unavailable" => {
                let BranchIndex(p, b) = *self.result.branches.get(cwd)?;
                let flag = &mut self.result.catalog.projects[p].branches[b].unavailable;
                *flag = true;
                self.dirty.branches.entry((p, b)).or_default();
                self.result.partial = true;
            }
            "topologyUnavailable" => {
                let flag = &mut self.result.catalog.projects[*self.projects.get(cwd)?].topology_unavailable;
                *flag = true;
                self.dirty.projects.insert(self.projects[cwd]);
                self.result.partial = true;
            }
            _ => return None,
        }
        Some(())
    }
}

fn text(value: &Value) -> Option<&str> {
    value.as_str().filter(|s| !s.is_empty() && !s.contains('\0'))
}

fn absolute_path(value: &Value) -> Option<&str> {
    text(value).filter(|path| std::path::Path::new(path).is_absolute())
}

#[derive(Default)]
enum State {
    #[default]
    Queued,
    Loading(Scan),
    Current,
    Failed,
    Retired,
}

struct PageReceipt {
    ticket: u64,
    generation: u64,
    offset: u64,
}

/// One reader per actual connection, with the same shared ticket allocator
/// used by the workspace's other lanes. A new owner gets a fresh reader.
#[derive(Default)]
pub struct CatalogReader {
    epoch: Option<u64>,
    enabled: bool,
    state: State,
    pending: Option<PageReceipt>,
    published: Option<Published>,
    revision: u64,
    dirty: CatalogDiff,
}

impl CatalogReader {
    /// Call after forwarding this connection's owner events. Returns whether
    /// the public view changed (snapshot, navigation eligibility or notice).
    pub fn tick(&mut self, owner: &mut ReadOnlyOwner, tickets: &Cell<u64>, enabled: bool) -> bool {
        if owner.mode() != AgentMode::Interactive || self.epoch.is_some_and(|e| e != owner.connection_epoch()) {
            return self.retire_if_bound();
        }
        if !enabled && self.epoch.is_none() { return false; }
        self.epoch = Some(owner.connection_epoch());
        match owner.state() {
            OwnerState::Dormant | OwnerState::Connecting | OwnerState::Ready => (),
            _ => return self.retire_if_bound(),
        }
        if matches!(self.state, State::Retired) { return false; }
        let changed = self.enabled != enabled;
        self.enabled = enabled;
        if owner.state() == OwnerState::Ready {
            return self.submit(tickets, |params, ticket| owner.request(AgentMethod::ProjectCatalog, params, ticket)) || changed;
        }
        changed
    }

    fn submit(&mut self, tickets: &Cell<u64>, request: impl FnOnce(Value, u64) -> Result<(), &'static str>) -> bool {
        if self.pending.is_some() || !matches!(self.state, State::Queued | State::Loading(_)) { return false; }
        let Some(ticket) = tickets.get().checked_add(1).filter(|n| *n <= SAFE_INTEGER) else {
            self.state = State::Failed;
            return true;
        };
        tickets.set(ticket);
        if matches!(self.state, State::Queued) { self.state = State::Loading(Scan::new(ticket, self.published.take())); }
        let State::Loading(scan) = &self.state else { unreachable!() };
        let receipt = PageReceipt { ticket, generation: scan.result.generation, offset: scan.offset };
        if request(json!({"generation":receipt.generation,"offset":receipt.offset}), ticket).is_err() {
            self.finish_loading(State::Failed);
            return true;
        }
        self.pending = Some(receipt);
        false
    }

    /// Forward only events from the bound owner. The transport checks the
    /// request id; Rejected is epochless and uses the shared unique ticket.
    pub fn observe(&mut self, event: &OwnerEvent) -> bool {
        match event {
            // A newly named session may have been created since the last
            // scan. Keep its catalog row available across worktree switches.
            OwnerEvent::Domain(Incoming::Event { connection_epoch, channel, value, .. })
                if self.epoch == Some(*connection_epoch) && channel == "pion:agent-event"
                    && value["type"] == "session_info_changed" => {
                self.refresh();
                false
            }
            OwnerEvent::Fault { epoch, .. } if self.epoch == Some(*epoch) => self.retire_if_bound(),
            OwnerEvent::Closed { epoch } if self.epoch == Some(*epoch) => {
                self.pending = None;
                self.retire_if_bound()
            }
            OwnerEvent::Response(reply) if self.epoch == Some(reply.connection_epoch)
                && reply.method == AgentMethod::ProjectCatalog && self.has_ticket(reply.ticket) => {
                self.settle(reply.result.as_ref().ok())
            }
            OwnerEvent::Rejected { ticket } if self.has_ticket(*ticket) => self.settle(None),
            _ => false,
        }
    }

    fn has_ticket(&self, ticket: u64) -> bool {
        self.pending.as_ref().is_some_and(|receipt| receipt.ticket == ticket)
    }

    fn settle(&mut self, value: Option<&Value>) -> bool {
        let Some(receipt) = self.pending.take() else { return false; };
        let State::Loading(scan) = &mut self.state else { return false; };
        if (receipt.generation, receipt.offset) != (scan.result.generation, scan.offset) {
            self.finish_loading(State::Failed);
            return true;
        }
        let accepted = value.and_then(|value| scan.accept(value));
        if accepted.is_some() {
            self.dirty.merge(std::mem::take(&mut scan.dirty));
        }
        match accepted {
            Some(false) => {
                self.revision += 1;
                true
            },
            Some(true) if self.revision < u64::MAX => {
                let State::Loading(scan) = std::mem::replace(&mut self.state, State::Current) else { unreachable!() };
                self.published = Some(scan.result);
                self.revision += 1;
                true
            }
            _ => {
                self.finish_loading(State::Failed);
                true
            }
        }
    }

    fn finish_loading(&mut self, next: State) {
        if let State::Loading(scan) = std::mem::replace(&mut self.state, next) {
            self.published = Some(scan.result);
        }
    }

    fn publication(&self) -> Option<&Published> {
        match &self.state {
            State::Loading(scan) => Some(&scan.result),
            _ => self.published.as_ref(),
        }
    }

    pub fn snapshot(&self) -> Option<&ProjectCatalog> {
        self.publication().filter(|published| !published.catalog.projects.is_empty() || !published.catalog.standalone.is_empty()
            || matches!(self.state, State::Current)).map(|published| &published.catalog)
    }

    /// The displayed exact rows remain usable while a refresh is queued,
    /// loading, or has failed. Only owner retirement revokes the snapshot.
    pub fn contains(&self, target: &ConversationTarget) -> bool {
        self.current_publication().is_some_and(|published| published.contains(target))
    }

    fn current_publication(&self) -> Option<&Published> {
        self.publication().filter(|_| !matches!(self.state, State::Retired))
    }

    /// A newly observed identity at the same path retires the old row at once.
    /// Missing rows require a complete, readable scan.
    pub fn disproves(&self, target: &ConversationTarget, generation: u64) -> bool {
        let Some(published) = self.current_publication().filter(|p| p.generation >= generation) else { return false; };
        if published.contains(target) { return false; }
        target.session_path.as_ref().is_some_and(|path| published.sessions.contains_key(path))
            || (matches!(self.state, State::Current) && !published.partial)
    }

    pub(crate) fn rows(&self, cwd: &str) -> &[CatalogSession] {
        self.publication().and_then(|p| p.branch(cwd)).map_or(&[], |b| b.sessions.as_slice())
    }

    pub(crate) fn by_path(&self, cwd: &str, path: &str) -> Option<&CatalogSession> {
        let published = self.publication()?;
        if let Some(&(BranchIndex(p, b), i)) = published.sessions.get(path) {
            let row = &published.catalog.projects[p].branches[b].sessions[i];
            return (row.target.cwd == cwd).then_some(row);
        }
        published.catalog.standalone.get(cwd)?.sessions.iter().find(|s| s.target.session_path.as_deref() == Some(path))
    }

    pub(crate) fn session(&self, target: &ConversationTarget) -> Option<&CatalogSession> {
        self.by_path(&target.cwd, target.session_path.as_deref()?).filter(|row| row.target == *target)
    }

    /// A list, a bound editor and a rename all write the same branch. A
    /// complete list can remove rows; a single-row change leaves its peers alone.
    pub(crate) fn replace_sessions(&mut self, cwd: &str, next: Vec<CatalogSession>) {
        self.publish_sessions(cwd, next, None);
    }

    pub(crate) fn put_session(&mut self, row: CatalogSession) {
        let cwd = row.target.cwd.clone();
        let path = row.target.session_path.clone().unwrap();
        self.publish_sessions(&cwd, vec![row], Some(path));
    }

    fn publish_sessions(&mut self, cwd: &str, mut next: Vec<CatalogSession>, path: Option<String>) {
        let published = match &mut self.state {
            State::Loading(scan) => {
                if let Some(path) = &path {
                    scan.seen_sessions.insert(path.clone());
                    scan.updated.insert(path.clone());
                } else {
                    scan.listed.insert(cwd.to_owned());
                }
                &mut scan.result
            }
            State::Retired => return,
            _ => self.published.get_or_insert_with(Published::default),
        };
        let index = published.branches.get(cwd).copied();
        let branch = match index {
            Some(BranchIndex(p, b)) => &mut published.catalog.projects[p].branches[b],
            None => published.catalog.standalone.entry(cwd.to_owned()).or_insert_with(|| CatalogBranch {
                cwd: cwd.into(), name: "当前工作区".into(), git_branch: false, sessions: Vec::new(), unavailable: false,
            }),
        };
        let rows = &mut branch.sessions;
        let changed = if let Some(path) = path {
            let row = next.pop().unwrap();
            let position = match index {
                Some(_) => published.sessions.get(&path).map(|&(_, i)| i),
                None => rows.iter().position(|r| r.target.session_path.as_ref() == Some(&path)),
            };
            if let Some(i) = position {
                if rows[i] == row { return; }
                rows[i] = row;
                i..i + 1
            } else {
                rows.insert(0, row);
                0..rows.len()
            }
        } else {
            if *rows == next && !branch.unavailable { return; }
            branch.unavailable = false;
            if index.is_some() {
                for row in rows.iter() { published.sessions.remove(row.target.session_path.as_deref().unwrap()); }
            }
            *rows = next;
            0..rows.len()
        };
        if let Some(index @ BranchIndex(p, b)) = index {
            let dirty = self.dirty.branches.entry((p, b)).or_default();
            dirty.retain(|i| *i < rows.len());
            for i in changed {
                published.sessions.insert(rows[i].target.session_path.clone().unwrap(), (index, i));
                dirty.insert(i);
            }
        } else {
            self.dirty.reconcile = true;
        }
        self.revision += 1;
    }

    pub(crate) fn take_diff(&mut self) -> CatalogDiff { std::mem::take(&mut self.dirty) }

    pub fn revision(&self) -> u64 { self.revision }

    /// Published wire generation for comparing later negative evidence.
    /// A queued or failed refresh alone never disproves a clicked row.
    pub fn generation(&self) -> u64 {
        self.publication().map_or(0, |published| published.generation)
    }

    /// Coalesce invalidations. The original transport receipt still owns its
    /// sole slot until an exact response/rejection or clean owner close.
    pub fn refresh(&mut self) {
        if !matches!(self.state, State::Retired) { self.finish_loading(State::Queued); }
    }

    pub fn notice(&self) -> Option<&'static str> {
        match &self.state {
            State::Failed if self.snapshot().is_some() => Some(STALE),
            State::Failed => Some(FAILED),
            State::Retired if self.epoch.is_some() => Some(RETIRED),
            State::Current if self.published.as_ref().is_some_and(|result| result.partial) => Some(PARTIAL),
            _ => None,
        }
    }

    /// Retire before shutdown so even an already-dequeued reply stays stale.
    pub fn retire(&mut self) { self.finish_loading(State::Retired); }

    fn retire_if_bound(&mut self) -> bool {
        if self.epoch.is_none() || matches!(self.state, State::Retired) { return false; }
        self.retire();
        true
    }
}

#[cfg(test)]
mod tests;
