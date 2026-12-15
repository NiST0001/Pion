//! Cold interactive project/session metadata. The workspace owns the owner pump
//! and any subsequent user-initiated navigation.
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
    pub sessions: Vec<CatalogSession>,
    pub unavailable: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct CatalogSession {
    pub target: ConversationTarget,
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

struct Published {
    generation: u64,
    catalog: ProjectCatalog,
    // One global path index for uniqueness and exact navigation. Store indices
    // instead of duplicating every complete target.
    sessions: HashMap<String, (BranchIndex, usize)>,
    partial: bool,
}

impl Published {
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
    branches: HashMap<String, BranchIndex>,
    seen_projects: HashSet<String>,
    seen_branches: HashSet<String>,
    seen_sessions: HashSet<String>,
}

impl Scan {
    fn new(generation: u64, previous: Option<Published>) -> Self {
        let mut result = previous.unwrap_or_else(|| Published {
            generation, catalog: ProjectCatalog::default(), sessions: HashMap::new(), partial: false,
        });
        result.generation = generation;
        result.partial = false;
        let mut scan = Self { offset: 0, dirty: CatalogDiff::default(), result, projects: HashMap::new(), branches: HashMap::new(),
            seen_projects: HashSet::new(), seen_branches: HashSet::new(), seen_sessions: HashSet::new() };
        scan.reindex();
        scan
    }

    fn reindex(&mut self) {
        self.projects.clear();
        self.branches.clear();
        self.result.sessions.clear();
        for (p, project) in self.result.catalog.projects.iter().enumerate() {
            self.projects.insert(project.cwd.clone(), p);
            for (b, branch) in project.branches.iter().enumerate() {
                let index = BranchIndex(p, b);
                self.branches.insert(branch.cwd.clone(), index);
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
                self.branches.insert(branch.cwd.clone(), index);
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
                if let Some(&BranchIndex(parent, b)) = self.branches.get(cwd) {
                    let b = if parent != p {
                        // Old published ownership can change after a topology
                        // fallback. Keep the existing same-generation conflict rule.
                        if self.seen_branches.contains(cwd) { return None; }
                        self.move_branch(parent, b, p)
                    } else { b };
                    let branch = &mut self.result.catalog.projects[p].branches[b];
                    if branch.name != name || branch.unavailable {
                        branch.name = name.into();
                        branch.unavailable = false;
                        self.dirty.branches.entry((p, b)).or_default();
                    }
                } else {
                    let branches = &mut self.result.catalog.projects[p].branches;
                    self.dirty.added_cwds.insert(cwd.into());
                    self.dirty.branches.entry((p, branches.len())).or_default();
                    self.branches.insert(cwd.into(), BranchIndex(p, branches.len()));
                    branches.push(CatalogBranch { cwd: cwd.into(), name: name.into(),
                        sessions: Vec::new(), unavailable: false });
                }
                self.seen_branches.insert(cwd.into());
            }
            "session" => {
                let index @ BranchIndex(p, b) = *self.branches.get(cwd)?;
                let path = absolute_path(&item["path"])?;
                let target = ConversationTarget { cwd: cwd.into(), session_path: Some(path.into()),
                    session_id: Some(text(&item["id"])?.into()) };
                let label = text(&item["label"])?.into();
                let mtime = match item.get("mtime") {
                    None => None,
                    Some(value) => Some(value.as_f64().filter(|n| n.is_finite())?),
                };
                let tokens = match item.get("totalTokens") {
                    None => None,
                    Some(value) => Some(value.as_u64().filter(|n| *n <= SAFE_INTEGER)?),
                };
                let session = CatalogSession { target, label, mtime, tokens };
                if let Some(&(BranchIndex(old_p, old_b), r)) = self.result.sessions.get(path) {
                    if (old_p, old_b) != (p, b) { return None; }
                    let old = &mut self.result.catalog.projects[p].branches[b].sessions[r];
                    if *old != session {
                        *old = session;
                        self.dirty.branches.entry((p, b)).or_default().insert(r);
                    }
                } else {
                    let rows = &mut self.result.catalog.projects[p].branches[b].sessions;
                    self.result.sessions.insert(path.into(), (index, rows.len()));
                    self.dirty.branches.entry((p, b)).or_default().insert(rows.len());
                    rows.push(session);
                }
                self.seen_sessions.insert(path.into());
            }
            "unavailable" => {
                let BranchIndex(p, b) = *self.branches.get(cwd)?;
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
        if accepted.is_some() { self.dirty.merge(std::mem::take(&mut scan.dirty)); }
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
        self.publication().filter(|published| !published.catalog.projects.is_empty()
            || matches!(self.state, State::Current)).map(|published| &published.catalog)
    }

    /// The displayed exact rows remain usable while a refresh is queued,
    /// loading, or has failed. Only owner retirement revokes the snapshot.
    pub fn contains(&self, target: &ConversationTarget) -> bool {
        self.current_publication().is_some_and(|published| published.contains(target))
    }

    // Positive exact rows can open even without topology. Keep the organizer's
    // existing source checks separate, including its registered-row authority.
    pub(crate) fn organizer_generation(&self, target: &ConversationTarget) -> Option<u64> {
        let published = self.current_publication()?;
        let (project, branch) = published.exact_branch(target)?;
        (!branch.unavailable && (!project.topology_unavailable || project.cwd == branch.cwd)).then_some(published.generation)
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
mod tests {
    use super::*;
    use pion_native_dev::agent_wire::Response;

    fn project(cwd: &str) -> Value { json!({"kind":"project","cwd":cwd,"name":"同名"}) }
    fn tree(project_cwd: &str, cwd: &str) -> Value {
        json!({"kind":"worktree","projectCwd":project_cwd,"cwd":cwd,"name":"main"})
    }
    fn row(cwd: &str, n: u64) -> Value {
        json!({"kind":"session","cwd":cwd,"path":format!("/opaque/log.{n}.jsonl"),"id":"sdk-exact-id","label":"同名会话"})
    }
    fn reply(epoch: u64, ticket: u64, generation: u64, offset: u64, next: Option<u64>, items: Vec<Value>) -> OwnerEvent {
        OwnerEvent::Response(Response { connection_epoch: epoch, ticket, id: 1, method: AgentMethod::ProjectCatalog,
            result: Ok(json!({"generation":generation,"offset":offset,"nextOffset":next,"items":items})) })
    }
    fn start() -> (CatalogReader, Cell<u64>) {
        (CatalogReader { epoch: Some(7), enabled: true, ..Default::default() }, Cell::new(18))
    }
    fn send(reader: &mut CatalogReader, tickets: &Cell<u64>, generation: u64, offset: u64) {
        let expected_ticket = tickets.get() + 1;
        let admitted = Cell::new(false);
        reader.submit(tickets, |params, ticket| {
            assert_eq!(ticket, expected_ticket);
            assert_eq!(params, json!({"generation":generation,"offset":offset}));
            admitted.set(true);
            Ok(())
        });
        assert!(admitted.get());
    }

    #[test]
    fn adopted_pages_journal_only_real_changes_including_old_rows_and_terminal() {
        let (mut reader, tickets) = start();
        let mut offset = 0;
        let mut touched = 0;
        for p in 0..1000 {
            let cwd = format!("/fixture/source-{p}");
            let mut items = vec![project(&cwd), tree(&cwd, &cwd)];
            let mut session = row(&cwd, p);
            session["label"] = json!(format!("row {p}"));
            items.push(session);
            for item in items {
                send(&mut reader, &tickets, 19, offset);
                assert!(reader.observe(&reply(7, tickets.get(), 19, offset, Some(offset + 1), vec![item])));
                offset += 1;
            }
            let diff = reader.take_diff();
            assert_eq!(diff.projects, [p as usize].into());
            assert_eq!(diff.added_cwds, [cwd].into());
            assert_eq!(diff.branches, [((p as usize, 0), [0].into())].into());
            touched += diff.branches.values().map(HashSet::len).sum::<usize>();
        }
        assert_eq!(touched, 1000);
        send(&mut reader, &tickets, 19, offset);
        let mut changed = row("/fixture/source-0", 0);
        changed["label"] = json!("changed old row");
        assert!(reader.observe(&reply(7, tickets.get(), 19, offset, Some(offset + 2),
            vec![changed, row("/fixture/source-0", 1000)])));
        offset += 2;
        assert_eq!(reader.take_diff().branches, [((0, 0), [0, 1].into())].into());
        send(&mut reader, &tickets, 19, offset);
        assert!(reader.observe(&reply(7, tickets.get(), 19, offset, None, vec![])));
        assert!(reader.take_diff().reconcile);
        assert_eq!(reader.snapshot().unwrap().projects.len(), 1000);
    }

    #[test]
    fn startup_catalog_keeps_order_empty_directories_and_foreign_sessions_across_many_pages() {
        let (mut reader, tickets) = start();
        assert_eq!(reader.notice(), None);
        send(&mut reader, &tickets, 19, 0);
        assert_eq!(reader.notice(), None);
        let mut first = vec![project("/startup"), tree("/startup", "/startup")];
        first.extend((0..19).map(|n| row("/startup", n)));
        first.extend([project("/other"), tree("/other", "/other"),
            tree("/other", "/external-tree"), project("/empty"), tree("/empty", "/empty")]);
        let start = first.len() as u64;
        assert!(reader.observe(&reply(7, 19, 19, 0, Some(start), first)));
        assert_eq!(reader.notice(), None);
        assert_eq!(reader.snapshot().unwrap().projects.len(), 3);
        for i in 0..140 {
            let offset = start + i;
            send(&mut reader, &tickets, 19, offset);
            assert!(reader.observe(&reply(7, tickets.get(), 19, offset,
                Some(offset + 1), vec![row("/external-tree", 100 + i)])));
        }
        send(&mut reader, &tickets, 19, start + 140);
        assert!(reader.observe(&reply(7, tickets.get(), 19, start + 140, None, vec![])));
        let projects = &reader.snapshot().unwrap().projects;
        assert_eq!(projects.iter().map(|p| p.cwd.as_str()).collect::<Vec<_>>(), ["/startup", "/other", "/empty"]);
        assert_eq!(projects[0].branches[0].sessions.len(), 19);
        assert_eq!(projects[1].branches[1].sessions.len(), 140);
        assert!(projects[2].branches[0].sessions.is_empty());
        let target = &projects[1].branches[1].sessions[139].target;
        assert!(reader.contains(target));
        assert!(!reader.contains(&ConversationTarget { cwd: "/startup".into(), ..target.clone() }));
        assert_eq!(reader.revision(), 142);
        assert_eq!(reader.generation(), 19);
    }

    #[test]
    fn refresh_waits_for_original_settlement_and_retire_gates_navigation() {
        let (mut reader, tickets) = start();
        send(&mut reader, &tickets, 19, 0);
        reader.refresh();
        let page = |epoch, ticket| reply(epoch, ticket, 19, 0, None, vec![project("/old")]);
        assert!(!reader.observe(&page(6, 19)));
        assert!(!reader.observe(&page(7, 18)));
        assert!(!reader.observe(&OwnerEvent::Response(Response { connection_epoch: 7, ticket: 19,
            id: 1, method: AgentMethod::Sessions, result: Ok(Value::Null) })));
        assert!(!reader.submit(&tickets, |_, _| panic!("original page still in flight")));
        assert!(!reader.observe(&page(7, 19)));
        send(&mut reader, &tickets, 20, 0);
        assert!(reader.observe(&reply(7, 20, 20, 0, None, vec![project("/p"), tree("/p", "/p"), row("/p", 4)])));
        let good = reader.snapshot().unwrap().clone();
        let target = &good.projects[0].branches[0].sessions[0].target;
        assert!(reader.contains(target));
        let rename = |connection_epoch| OwnerEvent::Domain(Incoming::Event {
            connection_epoch, sequence: 5, channel: "pion:agent-event".into(),
            value: json!({"type":"session_info_changed","name":"自动标题"}),
        });
        reader.observe(&rename(6));
        assert!(!reader.submit(&tickets, |_, _| panic!("foreign connection")));
        reader.observe(&rename(7));
        assert_eq!(reader.notice(), None);
        assert_eq!(reader.snapshot(), Some(&good));
        assert!(reader.contains(target) && !reader.disproves(target, 20));
        send(&mut reader, &tickets, 21, 0);
        assert_eq!(reader.notice(), None);
        assert_eq!(reader.snapshot(), Some(&good));
        assert!(reader.contains(target) && !reader.disproves(target, 20));
        reader.retire();
        assert!(!reader.contains(target));
        assert_eq!(reader.notice(), Some(RETIRED));
        assert!(!reader.observe(&OwnerEvent::Closed { epoch: 6 }));
        assert!(reader.pending.is_some());
        assert!(!reader.observe(&reply(7, 21, 21, 0, None, vec![])));
        assert!(reader.pending.is_none());
        assert_eq!(reader.revision(), 1);
    }

    #[test]
    fn first_read_failure_keeps_its_notice_until_explicit_refresh() {
        let (mut reader, tickets) = start();
        send(&mut reader, &tickets, 19, 0);
        assert!(reader.observe(&OwnerEvent::Rejected { ticket: 19 }));
        assert!(reader.snapshot().is_none());
        assert_eq!(reader.notice(), Some(FAILED));
        assert!(!reader.submit(&tickets, |_, _| panic!("failed read must await refresh")));
        reader.refresh();
        assert_eq!(reader.notice(), None);
        send(&mut reader, &tickets, 20, 0);
    }

    #[test]
    fn malformed_or_wrong_ownership_never_replaces_last_good_but_local_failure_is_marked() {
        let (mut reader, tickets) = start();
        send(&mut reader, &tickets, 19, 0);
        let items = || vec![project("/p"), tree("/p", "/p"), row("/p", 4), project("/q"), tree("/q", "/q")];
        assert!(reader.observe(&reply(7, 19, 19, 0, None, items())));
        let good = reader.snapshot().unwrap().clone();
        let target = &good.projects[0].branches[0].sessions[0].target;
        for (generation_delta, offset, next, bad) in [
            (1, 0, None, items()),
            (0, 1, None, items()),
            (0, 0, Some(1), vec![]),
            (0, 0, Some(1), items()),
            (0, 0, None, vec![row("/foreign", 5)]),
        ] {
            reader.refresh();
            let generation = tickets.get() + 1;
            send(&mut reader, &tickets, generation, 0);
            assert!(reader.observe(&reply(7, generation, generation + generation_delta, offset, next, bad)));
            assert_eq!(reader.snapshot(), Some(&good));
            assert_eq!(reader.notice(), Some(STALE));
            assert!(reader.contains(target) && !reader.disproves(target, 19));
            assert_eq!(reader.revision(), 1);
        }
        reader.refresh();
        let generation = tickets.get() + 1;
        send(&mut reader, &tickets, generation, 0);
        let partial = [items(), vec![json!({"kind":"unavailable","cwd":"/p"}),
            json!({"kind":"topologyUnavailable","cwd":"/q"}), row("/q", 9), tree("/q", "/foreign"), row("/foreign", 10)]].concat();
        assert!(reader.observe(&reply(7, generation, generation, 0, None, partial)));
        assert_eq!(reader.revision(), 2);
        assert_eq!(reader.notice(), Some(PARTIAL));
        assert!(reader.contains(target) && !reader.disproves(target, 19));
        assert_eq!(reader.organizer_generation(target), None);
        let snapshot = reader.snapshot().unwrap();
        assert!(snapshot.projects[0].branches[0].unavailable);
        assert!(snapshot.projects[1].topology_unavailable);
        assert!(reader.contains(&snapshot.projects[1].branches[0].sessions[0].target));
        let foreign = &snapshot.projects[1].branches[1].sessions[0].target;
        assert!(reader.contains(foreign));
        assert_eq!(reader.organizer_generation(foreign), None);
    }

    #[test]
    fn byte_packed_pages_update_exact_rows_and_finalize_recent_order() {
        let (mut reader, tickets) = start();
        send(&mut reader, &tickets, 19, 0);
        let mut items = vec![project("/p"), tree("/p", "/p")];
        items.extend((0..700).map(|n| row("/p", n)));
        items[2]["extraMetadata"] = json!(true);
        let next = items.len() as u64;
        assert!(reader.observe(&reply(7, 19, 19, 0, Some(next), items)));
        let target = reader.snapshot().unwrap().projects[0].branches[0].sessions[0].target.clone();
        assert!(reader.contains(&target));
        reader.enabled = false;
        assert!(reader.contains(&target));
        send(&mut reader, &tickets, 19, next);
        let mut updated = row("/p", 0);
        updated["label"] = json!("final label");
        updated["mtime"] = json!(20.);
        updated["totalTokens"] = json!(70);
        let mut newer = row("/p", 1);
        newer["mtime"] = json!(30.);
        assert!(reader.observe(&reply(7, tickets.get(), 19, next, None, vec![updated, newer])));
        let rows = &reader.snapshot().unwrap().projects[0].branches[0].sessions;
        assert_eq!(rows.len(), 700);
        assert_eq!(rows[0].target.session_path, Some("/opaque/log.1.jsonl".into()));
        assert_eq!(rows[1].label, "final label");
        assert_eq!(rows[1].tokens, Some(70));
        assert!(reader.contains(&target));
        assert_eq!(reader.revision(), 2);
    }

    #[test]
    fn progressive_refresh_keeps_unseen_rows_until_done_and_retires_real_replacements() {
        let (mut reader, tickets) = start();
        send(&mut reader, &tickets, 19, 0);
        assert!(reader.observe(&reply(7, 19, 19, 0, None,
            vec![project("/p"), tree("/p", "/p"), row("/p", 1), row("/p", 2)])));
        let target = reader.snapshot().unwrap().projects[0].branches[0].sessions[0].target.clone();
        reader.refresh();
        send(&mut reader, &tickets, 20, 0);
        assert!(reader.observe(&reply(7, 20, 20, 0, Some(2), vec![project("/p"), tree("/p", "/p")])));
        assert!(reader.contains(&target));
        assert!(!reader.disproves(&target, 19));
        send(&mut reader, &tickets, 20, 2);
        let mut replacement = row("/p", 1);
        replacement["id"] = json!("new-id");
        assert!(reader.observe(&reply(7, tickets.get(), 20, 2, Some(3), vec![replacement])));
        assert!(!reader.contains(&target));
        assert!(reader.disproves(&target, 19));
        send(&mut reader, &tickets, 20, 3);
        assert!(reader.observe(&reply(7, tickets.get(), 20, 3, None, vec![])));
        assert!(reader.disproves(&target, 19));
        assert_eq!(reader.snapshot().unwrap().projects[0].branches[0].sessions.len(), 1);
    }

    #[test]
    fn worktree_owner_handoff_survives_fallback_recovery_and_session_changes() {
        let (mut reader, tickets) = start();
        send(&mut reader, &tickets, 19, 0);
        assert!(reader.observe(&reply(7, 19, 19, 0, None, vec![
            project("/main"), tree("/main", "/main"), tree("/main", "/linked"),
            row("/linked", 1), row("/linked", 2), tree("/main", "/sibling"), row("/sibling", 3),
        ])));
        let target = reader.snapshot().unwrap().projects[0].branches[1].sessions[0].target.clone();
        let sibling = reader.snapshot().unwrap().projects[0].branches[2].sessions[0].target.clone();
        reader.take_diff();
        reader.refresh();
        send(&mut reader, &tickets, 20, 0);
        assert!(reader.observe(&reply(7, 20, 20, 0, Some(5), vec![
            project("/main"), tree("/main", "/main"), project("/linked"), tree("/linked", "/linked"),
            json!({"kind":"unavailable","cwd":"/linked"}),
        ])));
        assert_eq!(reader.notice(), None);
        let snapshot = reader.snapshot().unwrap();
        assert_eq!(snapshot.projects[0].branches.iter().map(|b| b.cwd.as_str()).collect::<Vec<_>>(), ["/main", "/sibling"]);
        assert_eq!(snapshot.projects[1].branches[0].sessions.len(), 2);
        assert!(reader.contains(&target) && !reader.disproves(&target, 19));
        assert!(reader.contains(&sibling));
        assert!(reader.take_diff().reconcile);
        send(&mut reader, &tickets, 20, 5);
        assert!(reader.observe(&reply(7, tickets.get(), 20, 5, None, vec![
            tree("/main", "/sibling"), row("/sibling", 3),
        ])));
        assert_eq!(reader.notice(), Some(PARTIAL));
        assert!(reader.contains(&target) && reader.contains(&sibling));
        reader.take_diff();

        reader.refresh();
        let generation = tickets.get() + 1;
        send(&mut reader, &tickets, generation, 0);
        let mut updated = row("/linked", 1);
        updated["label"] = json!("updated after recovery");
        assert!(reader.observe(&reply(7, tickets.get(), generation, 0, Some(5), vec![
            project("/main"), tree("/main", "/main"), tree("/main", "/linked"), updated, row("/linked", 4),
        ])));
        assert_eq!(reader.notice(), None);
        assert!(reader.contains(&target) && !reader.disproves(&target, 19));
        assert_eq!(reader.snapshot().unwrap().projects[0].branches[2].sessions[0].label, "updated after recovery");
        assert!(reader.take_diff().reconcile);
        send(&mut reader, &tickets, generation, 5);
        assert!(reader.observe(&reply(7, tickets.get(), generation, 5, None, vec![
            tree("/main", "/sibling"), row("/sibling", 3),
        ])));
        assert_eq!(reader.notice(), None);
        assert_eq!(reader.snapshot().unwrap().projects.len(), 1);
        assert!(reader.contains(&target) && reader.contains(&sibling));
        assert!(!reader.contains(&ConversationTarget { session_path: Some("/opaque/log.2.jsonl".into()), ..target.clone() }));
        assert!(reader.disproves(&ConversationTarget { session_path: Some("/opaque/log.2.jsonl".into()), ..target.clone() }, 19));
        reader.take_diff();

        // The next unchanged generation uses the ordinary incremental journal.
        reader.refresh();
        let generation = tickets.get() + 1;
        send(&mut reader, &tickets, generation, 0);
        let mut updated = row("/linked", 1);
        updated["label"] = json!("updated after recovery");
        assert!(reader.observe(&reply(7, tickets.get(), generation, 0, Some(7), vec![
            project("/main"), tree("/main", "/main"), tree("/main", "/linked"), updated, row("/linked", 4),
            tree("/main", "/sibling"), row("/sibling", 3),
        ])));
        let diff = reader.take_diff();
        assert!(diff.projects.is_empty() && diff.branches.is_empty() && diff.added_cwds.is_empty() && !diff.reconcile);
        send(&mut reader, &tickets, generation, 7);
        assert!(reader.observe(&reply(7, tickets.get(), generation, 7, None, vec![])));
        assert_eq!(reader.notice(), None);
        assert!(reader.contains(&target));
    }

    #[test]
    fn paths_are_opaque_absolute_strings_without_a_second_canonicalizer() {
        let path = format!("/opaque/../{}//log.jsonl", "x".repeat(5000));
        assert_eq!(absolute_path(&json!(path)), Some(path.as_str()));
        assert_eq!(absolute_path(&json!("relative")), None);
    }

    #[test]
    fn only_a_complete_changed_identity_disproves_the_admitted_row() {
        let (mut reader, tickets) = start();
        let original = || vec![project("/p"), tree("/p", "/p"), row("/p", 4)];
        let publish = |reader: &mut CatalogReader, items| {
            reader.refresh();
            let generation = tickets.get() + 1;
            send(reader, &tickets, generation, 0);
            assert!(reader.observe(&reply(7, generation, generation, 0, None, items)));
        };
        publish(&mut reader, original());
        let target = reader.snapshot().unwrap().projects[0].branches[0].sessions[0].target.clone();
        let mut renamed = original();
        renamed[2]["label"] = json!("new label");
        publish(&mut reader, renamed);
        assert!(reader.contains(&target) && !reader.disproves(&target, 19));
        publish(&mut reader, vec![project("/p"), tree("/p", "/p"), json!({"kind":"unavailable","cwd":"/p"})]);
        assert!(!reader.disproves(&target, 19));
        let mut replacement = original();
        replacement[2]["id"] = json!("replacement");
        publish(&mut reader, replacement);
        assert!(reader.disproves(&target, 19));
    }
}
