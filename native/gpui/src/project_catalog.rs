//! Cold interactive project/session metadata. The workspace owns the owner pump
//! and any subsequent user-initiated navigation.
use std::{cell::Cell, collections::HashMap};

use pion_native_dev::{
    agent_wire::{AgentMethod, AgentMode},
    conversation_state::ConversationTarget,
    read_only_owner::{OwnerEvent, OwnerState, ReadOnlyOwner},
};
use serde_json::{Value, json};

const SAFE_INTEGER: u64 = 9_007_199_254_740_991;
const PAGE_ITEMS: usize = 512;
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
    result: Published,
    projects: HashMap<String, usize>,
    branches: HashMap<String, BranchIndex>,
}

impl Scan {
    fn new(generation: u64) -> Self {
        Self { offset: 0, result: Published {
            generation, catalog: ProjectCatalog::default(), sessions: HashMap::new(), partial: false,
        }, projects: HashMap::new(), branches: HashMap::new() }
    }

    /// Keep stable producer order. Index lookups incrementally validate each
    /// item, including parents on previous pages; publication moves the result.
    fn accept(&mut self, value: &Value) -> Option<bool> {
        if !exact(value, &["generation", "offset", "nextOffset", "items"])
            || value["generation"].as_u64() != Some(self.result.generation)
            || value["offset"].as_u64() != Some(self.offset)
        { return None; }
        let items = value["items"].as_array()?;
        if items.len() > PAGE_ITEMS { return None; }
        let end = self.offset.checked_add(items.len() as u64)?;
        if end > SAFE_INTEGER { return None; }
        let last = value["nextOffset"].is_null();
        // The producer can end on a source boundary and deliver a terminal
        // empty page; an empty continuation cannot advance a frozen list.
        if !last && (items.is_empty() || value["nextOffset"].as_u64() != Some(end)) { return None; }
        for item in items { self.accept_item(item)?; }
        // Even a non-Git or unreadable project has an explicit main branch;
        // a terminal reply cannot turn omitted branches into known emptiness.
        if last && self.result.catalog.projects.iter().any(|project| project.branches.is_empty()) { return None; }
        self.offset = end;
        Some(last)
    }

    fn accept_item(&mut self, item: &Value) -> Option<()> {
        let cwd = absolute_path(&item["cwd"])?;
        match item["kind"].as_str()? {
            "project" if exact(item, &["kind", "cwd", "name"]) => {
                if self.projects.contains_key(cwd) || self.branches.contains_key(cwd) { return None; }
                let name = text(&item["name"])?;
                let projects = &mut self.result.catalog.projects;
                self.projects.insert(cwd.into(), projects.len());
                projects.push(CatalogProject { cwd: cwd.into(), name: name.into(),
                    branches: Vec::new(), topology_unavailable: false });
            }
            "worktree" if exact(item, &["kind", "projectCwd", "cwd", "name"]) => {
                let p = *self.projects.get(item["projectCwd"].as_str()?)?;
                // A main worktree can reuse its own project cwd, never another project's.
                if self.branches.contains_key(cwd)
                    || self.projects.get(cwd).is_some_and(|root| *root != p) { return None; }
                let name = text(&item["name"])?;
                let branches = &mut self.result.catalog.projects[p].branches;
                self.branches.insert(cwd.into(), BranchIndex(p, branches.len()));
                branches.push(CatalogBranch { cwd: cwd.into(), name: name.into(),
                    sessions: Vec::new(), unavailable: false });
            }
            "session" => {
                if !item.as_object()?.keys().all(|key| matches!(key.as_str(),
                    "kind" | "cwd" | "path" | "id" | "label" | "mtime" | "totalTokens")) { return None; }
                let index @ BranchIndex(p, b) = *self.branches.get(cwd)?;
                let path = absolute_path(&item["path"])?;
                if self.result.sessions.contains_key(path) { return None; }
                let target = ConversationTarget { cwd: cwd.into(), session_path: Some(path.into()),
                    session_id: Some(text(&item["id"])?.into()) };
                if !target.valid() { return None; }
                let label = text(&item["label"])?.into();
                let mtime = match item.get("mtime") {
                    None => None,
                    Some(value) => Some(value.as_f64().filter(|n| n.is_finite())?),
                };
                let tokens = match item.get("totalTokens") {
                    None => None,
                    Some(value) => Some(value.as_u64().filter(|n| *n <= SAFE_INTEGER)?),
                };
                let rows = &mut self.result.catalog.projects[p].branches[b].sessions;
                self.result.sessions.insert(path.into(), (index, rows.len()));
                rows.push(CatalogSession { target, label, mtime, tokens });
            }
            "unavailable" if exact(item, &["kind", "cwd"]) => {
                let BranchIndex(p, b) = *self.branches.get(cwd)?;
                let flag = &mut self.result.catalog.projects[p].branches[b].unavailable;
                if *flag { return None; }
                *flag = true;
                self.result.partial = true;
            }
            "topologyUnavailable" if exact(item, &["kind", "cwd"]) => {
                let flag = &mut self.result.catalog.projects[*self.projects.get(cwd)?].topology_unavailable;
                if *flag { return None; }
                *flag = true;
                self.result.partial = true;
            }
            _ => return None,
        }
        Some(())
    }
}

fn exact(item: &Value, fields: &[&str]) -> bool {
    item.as_object().is_some_and(|object| object.len() == fields.len()
        && fields.iter().all(|field| object.contains_key(*field)))
}

fn text(value: &Value) -> Option<&str> {
    value.as_str().filter(|s| !s.is_empty() && !s.contains('\0'))
}

fn absolute_path(value: &Value) -> Option<&str> {
    let path = text(value)?;
    let tail = path.strip_prefix('/')?;
    (path.encode_utf16().count() <= 4096 && (tail.is_empty() || tail.split('/')
        .all(|part| !matches!(part, "" | "." | "..")))).then_some(path)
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
        if !enabled {
            if matches!(self.state, State::Loading(_)) { self.refresh(); }
            return changed;
        }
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
        if matches!(self.state, State::Queued) { self.state = State::Loading(Scan::new(ticket)); }
        let State::Loading(scan) = &self.state else { unreachable!() };
        let receipt = PageReceipt { ticket, generation: scan.result.generation, offset: scan.offset };
        if request(json!({"generation":receipt.generation,"offset":receipt.offset}), ticket).is_err() {
            self.state = State::Failed;
            return true;
        }
        self.pending = Some(receipt);
        false
    }

    /// Forward only events from the bound owner. The transport checks the
    /// request id; Rejected is epochless and uses the shared unique ticket.
    pub fn observe(&mut self, event: &OwnerEvent) -> bool {
        match event {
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
            self.state = State::Failed;
            return true;
        }
        match value.and_then(|value| scan.accept(value)) {
            Some(false) => false,
            Some(true) if self.revision < u64::MAX => {
                let State::Loading(scan) = std::mem::replace(&mut self.state, State::Current) else { unreachable!() };
                self.published = Some(scan.result);
                self.revision += 1;
                true
            }
            _ => {
                self.state = State::Failed;
                true
            }
        }
    }

    pub fn snapshot(&self) -> Option<&ProjectCatalog> {
        self.published.as_ref().map(|published| &published.catalog)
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
        self.published.as_ref().filter(|_| self.enabled && !matches!(self.state, State::Retired))
    }

    /// Only a complete publication superseding the captured one can prove
    /// absence or replacement. An unreadable directory is not an empty one.
    pub fn disproves(&self, target: &ConversationTarget, generation: u64) -> bool {
        self.published.as_ref().is_some_and(|published| published.generation > generation
            && !published.partial && !published.contains(target))
    }

    pub fn revision(&self) -> u64 { self.revision }

    /// Published wire generation for comparing later negative evidence.
    /// A queued or failed refresh alone never disproves a clicked row.
    pub fn generation(&self) -> u64 {
        self.published.as_ref().map_or(0, |published| published.generation)
    }

    /// Coalesce invalidations. The original transport receipt still owns its
    /// sole slot until an exact response/rejection or clean owner close.
    pub fn refresh(&mut self) {
        if !matches!(self.state, State::Retired) { self.state = State::Queued; }
    }

    pub fn notice(&self) -> Option<&'static str> {
        match &self.state {
            State::Failed if self.published.is_some() => Some(STALE),
            State::Failed => Some(FAILED),
            State::Retired if self.epoch.is_some() => Some(RETIRED),
            State::Current if self.published.as_ref().is_some_and(|result| result.partial) => Some(PARTIAL),
            _ => None,
        }
    }

    /// Retire before shutdown so even an already-dequeued reply stays stale.
    pub fn retire(&mut self) { self.state = State::Retired; }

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
        assert!(!reader.observe(&reply(7, 19, 19, 0, Some(start), first)));
        assert_eq!(reader.notice(), None);
        assert!(reader.snapshot().is_none());
        for i in 0..140 {
            let offset = start + i;
            send(&mut reader, &tickets, 19, offset);
            assert!(!reader.observe(&reply(7, tickets.get(), 19, offset,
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
        assert_eq!(reader.revision(), 1);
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
        reader.refresh();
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
            (0, 0, None, vec![project("/p")]),
            (0, 0, None, vec![row("/foreign", 5)]),
            (0, 0, None, vec![project("/p"), row("/p", 5), tree("/p", "/p")]),
            (0, 0, None, vec![project("/p"), project("/q"), tree("/p", "/q")]),
            (0, 0, None, [items(), vec![row("/q", 4)]].concat()),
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
