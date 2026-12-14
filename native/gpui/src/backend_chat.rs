//! G1 workspace coordination, with no GPUI or process startup. The parent owns
//! the shared owner, its pump cadence, draft/IME and the final close barrier.
use std::{cell::{Cell, RefCell}, collections::{BTreeMap, BTreeSet}, future::Future, path::Path, pin::Pin, rc::Rc,
    sync::{Arc, atomic::{AtomicBool, Ordering}, mpsc}};

use pion_native_dev::{
    agent_wire::{AgentMethod as Method, AgentMode, Incoming, Response},
    business_wire::BusinessRequest,
    conversation_state::{desktop_command, Admission, AllocationFact, ConversationMode,
        ConversationTarget, DraftReceipt, SendOutcome, SendReceipt},
    history_browser::HistoryAction,
    read_only_owner::{OwnerEvent, OwnerState, ReadOnlyOwner},
};
use serde_json::{json, Value};

#[path = "backend_chat/queue_projection.rs"]
mod queue_projection;
use queue_projection::QueueProjection;
#[path = "backend_chat/queue_remove.rs"]
mod queue_remove;
pub use queue_remove::QueueRemoveTarget;
use queue_remove::QueueMutation;
#[path = "backend_chat/queue_edit.rs"]
mod queue_edit;
pub use queue_edit::QueueEditRecovery;

#[path = "backend_chat/history_live.rs"]
mod history_live;
#[path = "backend_chat/history_transport.rs"]
mod history_transport;
pub use history_live::{HistoryLive, HistoryUserImages};
#[path = "backend_chat/tool_images.rs"]
mod tool_images;
mod tool_outputs;
pub(crate) use tool_outputs::{OutputDetail, ToolOutputSource};
mod status;
#[path = "backend_chat/runtime_state.rs"]
mod runtime_state;
mod display_recovery;
mod draft_start;
mod catalog_navigation;
pub(crate) use catalog_navigation::CatalogOpen;
use status::RuntimeStatus;
pub use tool_images::ToolImageSource;
use tool_images::ToolImages;

const SAFE_INTEGER: u64 = 9_007_199_254_740_991;
const STATE_READ_FAILED: &str = "session state read failed";

#[derive(Clone, Debug, PartialEq)]
pub struct SessionRow {
    /// Stable UI/draft key; can be a parent-owned `local-draft:*` after allocation.
    pub route: String,
    pub label: String,
    pub target: ConversationTarget,
    registered: bool,
    mtime: Option<f64>,
    total_tokens: Option<u64>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Selection {
    pub route: String,
    pub target: ConversationTarget,
    pub revision: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StopOutcome { Accepted, NotSent, Unknown }

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PreDispatchRejection { Busy }

impl PreDispatchRejection {
    /// Call only after the owner epoch, method and original ticket have matched.
    fn from_correlated_response(response: &Response) -> Option<Self> {
        match (response.method, response.result.as_ref().err().map(String::as_str)) {
            // agent-pipe.ts emits this before invoking service.request and maps
            // service failures to operation-failed. All other RPC errors stay ambiguous.
            (Method::ConversationSend | Method::ConversationResume | Method::ConversationAbort
                | Method::ConversationSelect | Method::ConversationStart | Method::QueueRemove | Method::QueueMove | Method::QueueSend, Some("operation-busy")) => Some(Self::Busy),
            _ => None,
        }
    }
}

/// A proven pre-dispatch rejection of an ordinary send.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SendFailure {
    ClientRejected,
    PreparationFailed,
    ProjectUntrusted,
    StaleSelection,
    OperationPending,
    EmptyMessage,
    ScopeUnverified,
    Cancelled,
    OwnerRetired,
    BackendQuarantined,
    ModelUnavailable,
    SdkHostPatchRequired,
}

impl SendFailure {
    pub fn notice(self) -> &'static str {
        match self {
            Self::ClientRejected => "发送请求未提交 · 草稿已保留",
            Self::PreparationFailed => "发送准备失败 · 草稿已保留",
            Self::ProjectUntrusted => "项目尚未获得信任 · 草稿已保留",
            Self::StaleSelection => "会话选择已变更 · 草稿已保留",
            Self::OperationPending => "另有会话操作进行中 · 草稿已保留",
            Self::EmptyMessage => "消息为空 · 草稿已保留",
            Self::ScopeUnverified => "会话或草稿归属未确认 · 草稿已保留",
            Self::Cancelled => "发送已取消 · 草稿已保留",
            Self::OwnerRetired => "后端连接已停用 · 草稿已保留",
            Self::BackendQuarantined => "后端有未确认的操作 · 草稿已保留",
            Self::ModelUnavailable => "当前开发配置未选模型 · 草稿已保留",
            Self::SdkHostPatchRequired => "开发依赖缺少 Pi SDK 宿主补丁 · 草稿已保留",
        }
    }

    fn from_not_sent(receipt: &SendReceipt, value: &Value) -> Option<Self> {
        // Ordinary Send's negative envelope contains only phase, target and code.
        // A command receipt or an unrecognized code cannot settle this send.
        if value.as_object()?.len() != 3 || value["phase"] != "not-sent"
            || !receipt.target.valid() || !Path::new(&receipt.target.cwd).is_absolute()
            || receipt.target.session_path.as_ref().is_some_and(|path| !Path::new(path).is_absolute())
            || !(1..=SAFE_INTEGER).contains(&receipt.selection)
            || value["target"] != receipt.target.wire(receipt.selection) { return None; }
        match value["errorCode"].as_str()? {
            "preparation-failed" => Some(Self::PreparationFailed),
            "project-untrusted" => Some(Self::ProjectUntrusted),
            "stale-selection" => Some(Self::StaleSelection),
            "operation-pending" => Some(Self::OperationPending),
            "empty-message" => Some(Self::EmptyMessage),
            "scope-unverified" => Some(Self::ScopeUnverified),
            "cancelled" => Some(Self::Cancelled),
            "owner-retired" => Some(Self::OwnerRetired),
            "backend-quarantined" => Some(Self::BackendQuarantined),
            // Only if Node explicitly certifies this as a pre-dispatch rejection.
            "model-unavailable" => Some(Self::ModelUnavailable),
            "sdk-host-patch-required" => Some(Self::SdkHostPatchRequired),
            _ => None,
        }
    }
}

pub enum BackendEvent {
    QueueEditFinished { ticket: u64, publish: bool },
    /// Forward in order to sibling consumers (including permission/question).
    Owner(OwnerEvent),
    /// Re-read list, history, admission and panel scope getters.
    Changed,
    /// `allocated_backend` identifies the SDK that this receipt actually bound to the current draft.
    /// `failure` is present only with a confirmed `NotSent` outcome.
    SendFinished { route: String, receipt: SendReceipt, outcome: SendOutcome, failure: Option<SendFailure>, current: bool,
        allocated_backend: Option<String> },
    /// Notice for an already-correlated stop; the pending lane owns its ticket.
    StopFinished { outcome: StopOutcome, current: bool },
    /// Explicit page receipt; only a current, accepted page may drive placement.
    HistoryFinished { ticket: u64, accepted: bool, current: bool },
    /// Explicit index receipt; only a current, accepted index may drive a jump.
    HistoryIndexFinished { ticket: u64, accepted: bool, current: bool },
}
#[cfg(test)]
impl BackendEvent {
    /// The parent compares the original route's *current* complete draft at the
    /// moment of clearing, after its own IME gate. Hidden acceptance is still a fact.
    fn accepts_draft(&self, route: &str, draft: &DraftReceipt) -> bool {
        matches!(self, Self::SendFinished { route: original, receipt, outcome: SendOutcome::Accepted(_), .. }
            if original == route && &receipt.draft == draft)
    }
}

struct Pending {
    method: Method,
    scope: Option<Selection>,
    visibility: u64,
    anchor: Option<String>,
    explicit_history: bool,
    history_retired: bool,
    runtime_changed: bool,
}
// One speculative wire slot. The current page owns display and reading
// authority until a measured edge actually claims this exact request.
struct ReadAhead { ticket: u64, params: Value, ready: Option<Response> }

impl Pending {
    fn history_finished(&self, ticket: u64, accepted: bool, current: bool) -> Option<BackendEvent> {
        if !self.explicit_history { return None; }
        match self.method {
            Method::HistoryPage => Some(BackendEvent::HistoryFinished { ticket, accepted, current }),
            Method::HistoryIndex => Some(BackendEvent::HistoryIndexFinished { ticket, accepted, current }),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrustStatus { Unavailable, Untrusted, Trusted }

struct LiveSource { backend: String, revision: u64, lifecycle: Option<bool>, active: bool }

struct PlanMutation { scope: Selection, backend: String, params: Value, retired: bool }

#[derive(Clone, Copy, PartialEq, Eq)]
enum TurnHistoryRefresh { Current, Needed, Reading(u64), Failed }

type HistoryJob = Box<dyn FnOnce() + Send>;
type HistoryExecutor = Rc<dyn Fn(HistoryJob)>;
type HistoryTask = Pin<Box<dyn Future<Output = ()> + Send>>;
type HistoryAsyncExecutor = Rc<dyn Fn(HistoryTask)>;

struct HistoryCancel(Arc<AtomicBool>);
impl Drop for HistoryCancel {
    fn drop(&mut self) { self.0.store(true, Ordering::Release); }
}
enum HistoryWorkMessage {
    Context(HistoryLive),
    Index(pion_native_dev::history_browser::EarlyHistoryIndex),
    Done(HistoryWorkDone),
}
struct HistoryWork {
    root: u64,
    pending: Pending,
    result: mpsc::Receiver<HistoryWorkMessage>,
    cancel: Option<HistoryCancel>,
}
struct HistoryWorkDone {
    browser: HistoryLive,
    accepted: bool,
    commit: Option<history_live::HistoryPageCommit>,
}
struct LiveHistoryWork {
    // A catalog reservation can roll back to the same revision. Retire its
    // result explicitly even if that Selection becomes current again.
    scope: Option<Selection>,
    result: mpsc::Receiver<HistoryLive>,
}

pub struct BackendChat {
    owner: Rc<RefCell<ReadOnlyOwner>>,
    #[cfg(test)]
    history_test_wire: Option<history_load_tests::TestWire>,
    tickets: Rc<Cell<u64>>,
    epoch: u64,
    cwd: String,
    interactive: bool,
    active: bool,
    startup_project: bool,
    explicit_open: Option<u64>,
    catalog_open: Option<CatalogOpen>,
    catalog_only: Option<ConversationTarget>,
    closing: bool,
    visibility: u64,
    revision: u64,
    selected: Option<Selection>,
    hold_host_selection: bool,
    deferred_host_selection: bool,
    rows: Vec<SessionRow>,
    // Exact catalog route receipts; running/token-only updates do not change them.
    route_catalog_revision: u64,
    listed: bool,
    list_failed: bool,
    list_revision: Option<u64>,
    running_paths: Option<std::rc::Rc<BTreeSet<String>>>,
    drafts: BTreeMap<String, ConversationTarget>,
    draft_modes: BTreeMap<String, ConversationMode>,
    draft_starts: BTreeMap<String, draft_start::DraftStart>,
    undiscovered: BTreeSet<String>,
    history: BTreeMap<String, HistoryLive>,
    read_ahead: Option<ReadAhead>,
    history_executor: Option<HistoryExecutor>,
    history_async_executor: Option<HistoryAsyncExecutor>,
    history_work: BTreeMap<u64, HistoryWork>,
    live_history_work: Option<LiveHistoryWork>,
    tool_images: ToolImages,
    outputs: tool_outputs::ToolOutputs,
    pending: BTreeMap<u64, Pending>,
    /// Actual wire slots map to the original logical page ticket.
    history_roots: BTreeMap<u64, u64>,
    /// Accepted nonterminal chunks park their original placement/selection intent.
    history_continuations: BTreeMap<u64, Pending>,
    admission: Admission,
    sending_route: Option<String>,
    parked_sends: BTreeMap<u64, (String, SendReceipt)>,
    trust: TrustStatus,
    live: Option<LiveSource>,
    queue: QueueProjection,
    queue_remove: QueueMutation,
    queue_edit: queue_edit::QueueEdits,
    early_lifecycle: Option<(String, LiveSource, bool)>,
    state_ticket: Option<u64>,
    status_dirty: bool,
    display_dirty_again: bool,
    display_history_dirty: bool,
    display_state_ticket: Option<u64>,
    runtime_absent: bool,
    expected_resume_backend: Option<String>,
    mode_ticket: Option<(u64, String)>,
    runtime_mode: Option<ConversationMode>,
    runtime_status: Option<RuntimeStatus>,
    metrics: Option<Value>,
    runtime_yolo: Option<bool>,
    workbench_plan: BTreeMap<u64, PlanMutation>,
    idle_confirmed: bool,
    turn_history_refresh: TurnHistoryRefresh,
    streaming: Option<bool>,
    last_reply_at: Option<std::time::Instant>,
    error: Option<&'static str>,
}

impl BackendChat {
    /// Metadata only. Use a single coordinator/ticket allocator per owner,
    /// including for project discovery and parent requests.
    pub fn new(owner: Rc<RefCell<ReadOnlyOwner>>, cwd: String) -> Result<Self, &'static str> {
        let target = ConversationTarget::new_session(cwd.clone());
        if !target.valid() || !Path::new(&cwd).is_absolute() { return Err("invalid workspace cwd"); }
        let (epoch, interactive) = {
            let owner = owner.borrow();
            (owner.connection_epoch(), owner.mode() == AgentMode::Interactive)
        };
        if epoch == 0 || (interactive && epoch > SAFE_INTEGER) { return Err("invalid workspace epoch"); }
        Ok(Self { owner, #[cfg(test)] history_test_wire: None,
            tickets: Rc::new(Cell::new(0)), epoch, cwd, interactive,
            active: true, startup_project: false, explicit_open: None, catalog_open: None, catalog_only: None,
            closing: false, visibility: 0, revision: 0, selected: None,
            hold_host_selection: false, deferred_host_selection: false, route_catalog_revision: 0,
            rows: Vec::new(), listed: false, list_failed: false, list_revision: None,
            running_paths: None, drafts: BTreeMap::new(),
            draft_modes: BTreeMap::new(), draft_starts: BTreeMap::new(), undiscovered: BTreeSet::new(), history: BTreeMap::new(), read_ahead: None, history_executor: None, history_async_executor: None, history_work: BTreeMap::new(), live_history_work: None, tool_images: ToolImages::default(), outputs: Default::default(),
            pending: BTreeMap::new(), history_roots: BTreeMap::new(),
            history_continuations: BTreeMap::new(), admission: Admission::default(), sending_route: None, parked_sends: BTreeMap::new(),
            trust: TrustStatus::Unavailable, live: None, queue: QueueProjection::default(), queue_remove: QueueMutation::default(), queue_edit: queue_edit::QueueEdits::default(),
            early_lifecycle: None, state_ticket: None, status_dirty: false, display_dirty_again: false, display_history_dirty: false, display_state_ticket: None, runtime_absent: false, expected_resume_backend: None,
            mode_ticket: None, runtime_mode: None, runtime_status: None, metrics: None, runtime_yolo: None,
            workbench_plan: BTreeMap::new(),
            idle_confirmed: false, turn_history_refresh: TurnHistoryRefresh::Current, streaming: None, last_reply_at: None, error: None })
    }

    /// Shared last-issued counter; all consumers use checked increment before admission.
    pub fn tickets(&self) -> Rc<Cell<u64>> { self.tickets.clone() }
    pub fn epoch(&self) -> u64 { self.epoch }
    pub fn cwd(&self) -> &str { &self.cwd }
    pub fn discover_startup_project(&mut self) { self.startup_project = true; }
    pub fn has_workspace(&self) -> bool { !self.startup_project }
    pub fn selection_revision(&self) -> u64 { self.revision }
    pub fn selection(&self) -> Option<&Selection> { self.selected.as_ref() }
    pub fn route(&self) -> Option<&str> { self.selection().map(|s| s.route.as_str()) }
    pub fn session_path(&self) -> Option<&str> { self.selection()?.target.session_path.as_deref() }
    #[cfg(test)]
    fn rows(&self) -> &[SessionRow] { &self.rows }
    /// Local draft rows stay in the sidebar under their original key.
    pub fn sidebar_rows(&self) -> impl Iterator<Item = (&str, &str)> {
        self.rows.iter().filter(|row| !row.route.starts_with("local-draft:")
            && (row.target.cwd == self.cwd || self.route() == Some(row.route.as_str())))
            .map(|row| (row.route.as_str(), row.label.as_str()))
    }
    pub(crate) fn sidebar_running(&self) -> Option<std::rc::Rc<BTreeSet<String>>> {
        self.running_paths.clone().filter(|_| self.ready())
    }

    pub(crate) fn sidebar_session_facts(&self) -> impl Iterator<Item = (&str, Option<bool>, Option<f64>, Option<u64>)> {
        let running = self.running_paths.as_ref().filter(|_| self.ready());
        self.rows.iter().filter(move |row| self.listed && row.registered && row.target.cwd == self.cwd)
            .map(move |row| (row.route.as_str(), running.zip(row.target.session_path.as_ref())
                .map(|(paths, path)| paths.contains(path)), row.mtime, row.total_tokens))
    }

    pub(crate) fn registered_session_targets(&self) -> impl Iterator<Item = (&str, &ConversationTarget)> {
        self.rows.iter().filter(|row| self.listed && row.registered && row.target.cwd == self.cwd
            && row.target.history_target().is_some())
            .map(|row| (row.route.as_str(), &row.target))
    }

    // A first Send promotes the original UUID route before the server list
    // re-registers it. Only its real saved target may supply a menu then.
    pub(crate) fn allocated_local_draft_targets(&self) -> impl Iterator<Item = (&str, &ConversationTarget)> {
        self.drafts.iter().filter(|(_, target)| target.cwd == self.cwd && target.history_target().is_some())
            .map(|(route, target)| (route.as_str(), target))
    }

    pub(crate) fn row_history_available(&self) -> bool {
        self.listed && self.selected_on_host() && self.trusted()
            && self.selection().is_some_and(|selection| selection.target.cwd == self.cwd)
    }

    pub(crate) fn row_history_source(&self, cwd: &str, route: &str) -> Option<(&ConversationTarget, &str)> {
        if cwd != self.cwd || !self.row_history_available() { return None; }
        let mut rows = self.rows.iter().filter(|row| row.route == route && row.target.cwd == cwd && row.registered);
        let row = rows.next()?;
        (rows.next().is_none() && row.target.history_target().is_some()).then_some((&row.target, row.label.as_str()))
    }

    pub(crate) fn row_history_current(&self, target: &ConversationTarget) -> bool {
        self.row_history_available() && target.cwd == self.cwd
            && self.rows.iter().any(|row| row.registered && row.target == *target)
    }

    pub(crate) fn route_catalog_revision(&self) -> u64 { self.route_catalog_revision }

    /// Exact route receipts, including allocated drafts that keep their original key.
    pub(crate) fn pending_routes(&self) -> impl Iterator<Item = (&str, &str, &str, &str)> {
        self.rows.iter().filter_map(|row| Some((row.target.cwd.as_str(), row.target.session_path.as_deref()?,
            row.route.as_str(), row.label.as_str())))
    }

    pub(crate) fn unread_history_ticket(&mut self, after: u64) -> Result<u64, &'static str> {
        if let Some(root) = self.pending.iter().filter(|(_, p)| p.method == Method::HistoryPage
            && self.history_current(p) && !p.history_retired).find_map(|(wire, _)| {
                let root = self.history_roots.get(wire).copied().unwrap_or(*wire);
                (root > after).then_some(root)
            }).or_else(|| self.history_continuations.iter().find_map(|(root, p)|
                (*root > after && self.history_current(p) && !p.history_retired).then_some(*root)))
            .or_else(|| self.history_work.values().find_map(|work| (work.root > after
                && self.history_current(&work.pending) && !work.pending.history_retired
                && work.pending.method == Method::HistoryPage).then_some(work.root))) {
            return Ok(root);
        }
        self.request_history(HistoryAction::Latest, None, false)
    }

    pub(crate) fn select_pending_target(&mut self, cwd: &str, path: &str, value: &Value) -> Result<(), &'static str> {
        if self.catalog_open.is_some() || !self.available()
            || value["cwd"].as_str() != Some(cwd) || value["sessionPath"].as_str() != Some(path) {
            return Err("pending target scope mismatch");
        }
        let id = value["sessionId"].as_str().ok_or("missing pending session identity")?;
        self.select_scoped_target(cwd, path, id, "待处理会话", "pending")
    }

    fn select_scoped_target(&mut self, cwd: &str, path: &str, id: &str, label: &str, prefix: &str) -> Result<(), &'static str> {
        if !self.available() { return Err("workspace inactive"); }
        let target = ConversationTarget { cwd: cwd.into(), session_path: Some(path.into()), session_id: Some(id.into()) };
        if !target.valid() || !Path::new(path).is_absolute() { return Err("invalid pending target identity"); }
        if let Some(row) = self.rows.iter().find(|row| row.target == target) {
            let route = row.route.clone();
            return self.activate(Some((route, target)));
        }
        // The scoped receipt contributes just one row, not B's entire catalog.
        // Foreign rows are read-only and never register mutation authority.
        let route = if cwd == self.cwd { session_route(path, id) } else { format!("{prefix}:{cwd}\0{path}\0{id}") };
        if cwd == self.cwd { self.undiscovered.insert(route.clone()); }
        self.rows.retain(|row| row.target.cwd == self.cwd && row.route != route);
        let label = if cwd == self.cwd { label.into() } else { format!("只读 · {cwd}") };
        self.rows.push(SessionRow { route: route.clone(), label, target: target.clone(), registered: false, mtime: None, total_tokens: None });
        self.route_catalog_revision = self.route_catalog_revision.saturating_add(1);
        self.activate(Some((route, target)))
    }
    pub fn listed(&self) -> bool { self.listed }
    pub fn history(&self) -> Option<&HistoryLive> {
        let scope = self.selection()?;
        let browser = self.history.get(&scope.route)?;
        (scope.target.history_target().as_ref() == Some(browser.target())).then_some(browser)
    }
    /// Read the explicit public summary for a published assistant row. Use its
    /// existing HistoryLive render key to retain disclosure state across joins.
    pub fn thinking_summary(&self, id: &pion_native_dev::chat_state::EntryId) -> Option<&pion_native_dev::chat_state::ThinkingSummary> {
        self.history()?.thinking_summary(id)
    }
    /// Read current persisted user thumbnails only. An activation should look
    /// these up again and compare the captured page ticket and part index.
    pub fn history_user_images(&self, id: &pion_native_dev::chat_state::EntryId) -> Option<&HistoryUserImages> {
        if !self.available() { return None; }
        self.history()?.history_user_images(id)
    }
    /// Ordinary inline previews come exclusively from the accepted history page.
    pub(crate) fn history_tool_images(&self, group: &pion_native_dev::tool_activity::ToolActivityGroup,
        call: &pion_native_dev::tool_activity::ToolActivityCall) -> Option<&HistoryUserImages> {
        if !self.panel_active() { return None; }
        let initial = self.history()?.history_tool_images(group, call)?;
        Some(self.disclosed_images(group, call).unwrap_or(initial))
    }
    fn turn_runtime_settled(&self) -> bool {
        !self.interactive || ((self.idle_confirmed || self.runtime_absent)
            && !self.busy() && !self.waiting_send() && !self.resume_pending()
            && !self.pending.values().any(|p| p.method == Method::ConversationAbort && p.scope == self.selected))
    }
    /// Current transcript groups, placed after the actual assistant render key.
    /// Reading this projection has no side effects or execution authority.
    pub fn tool_activity_groups(&self) -> &[pion_native_dev::tool_activity::ToolActivityGroup] {
        self.history().map_or(&[], HistoryLive::tool_activity_groups)
    }
    pub(crate) fn turn_file_changes_settled(&self) -> bool {
        self.turn_history_refresh == TurnHistoryRefresh::Current && self.turn_runtime_settled()
    }
    pub fn error(&self) -> Option<&'static str> { self.error }
    pub fn interactive(&self) -> bool { self.interactive }
    pub fn trust_status(&self) -> TrustStatus { self.trust }
    pub fn trusted(&self) -> bool { self.admission.trusted }
    /// A positive scoped policy read, independent of trust and individual rules.
    pub fn policy_ready(&self) -> bool { self.admission.policy_ready }
    pub fn can_approve_trust(&self) -> bool {
        self.selected_on_host() && self.trust == TrustStatus::Untrusted && !self.trust_pending_for_project()
    }
    /// Exact current path/epoch/revision from the getters above, plus this gate,
    /// belong in InteractionPanel::set_scope before processing the next event.
    pub fn panel_active(&self) -> bool { self.selected_on_host() && self.session_path().is_some() }
    /// Drafts may bind under a confirmed null/local intent as well as a persistent one.
    pub fn draft_selection_ready(&self) -> bool { self.selected_on_host() }
    /// Current queue display; an empty vector requires a complete scoped sample.
    pub fn queue_lines(&self) -> Option<Vec<String>> {
        if !self.selected_on_host() { return None; }
        self.queue.lines(self.session_path()?, self.queue_backend()?).map(|lines| lines.to_vec())
    }
    pub(crate) fn slash_mode_backend(&self) -> Option<(&str, u64)> {
        if !self.selected_on_host() { return None; }
        let source = self.live.as_ref()?;
        Some((source.backend.as_str(), source.revision))
    }
    pub(crate) fn current_yolo(&self) -> Option<bool> {
        if !self.selected_on_host() || self.session_path().is_none() || self.verified_runtime_mode().is_none() { return None; }
        self.runtime_yolo
    }
    /// Draft intent is local; established sessions require a verified runtime mode.
    pub fn current_mode(&self) -> Option<ConversationMode> {
        let scope = self.selection()?;
        if scope.target.session_path.is_some() {
            return if self.selected_on_host() { self.verified_runtime_mode() } else { None };
        }
        if !self.active || !self.interactive || self.closing || scope.revision != self.revision
            || self.drafts.get(&scope.route) != Some(&scope.target) { return None; }
        self.draft_modes.get(&scope.route).copied()
    }
    pub fn can_send(&self) -> bool {
        self.selected_on_host() && self.admission.ready()
            && self.current_mode().is_some() && self.draft_start_allows_send()
            && !self.runtime_rpc_in_flight() && !self.trust_pending_for_project() && !self.current_queue_edit_pending()
    }
    pub fn can_resume(&self) -> bool {
        // Bridge verifies the exact saved session and its active branch. A
        // settled State or history read failure does not pin an explicit open.
        self.selected_on_host() && self.admission.ready() && self.session_path().is_some()
            && (!self.saved_runtime_active() || self.runtime_mode.is_none())
            && !self.runtime_rpc_in_flight() && !self.trust_pending_for_project()
    }
    pub fn resume_pending(&self) -> bool {
        self.pending.values().any(|p| p.method == Method::ConversationResume && p.scope == self.selected)
    }
    /// Only an observed run or a still-waiting send for this selection is busy.
    pub fn busy(&self) -> bool {
        self.selected_on_host() && self.running_for_selection()
    }
    pub(crate) fn last_reply_at(&self) -> Option<std::time::Instant> {
        self.live.as_ref().and(self.last_reply_at)
    }
    pub fn can_stop(&self) -> bool {
        self.selected_on_host() && self.stop_for_selection()
    }
    fn stop_for_selection(&self) -> bool {
        self.running_for_selection() && !self.pending.values().any(|p|
            p.method == Method::ConversationAbort && p.scope.as_ref().is_some_and(|scope| self.same_runtime(&scope.target)))
    }
    fn running_for_selection(&self) -> bool {
        self.streaming == Some(true) || self.waiting_send()
            || self.parked_sends.values().any(|(route, receipt)| self.selection().is_some_and(|scope|
                receipt.target == scope.target && (scope.target.session_path.is_some() || route == &scope.route)))
    }
    fn waiting_send(&self) -> bool {
        self.selected.as_ref().is_some_and(|scope| self.sending_route.as_deref() == Some(scope.route.as_str())
            && self.admission.attempt.as_ref().is_some_and(|r|
                r.epoch == self.epoch && r.selection == scope.revision && r.target == scope.target))
    }
    /// Close gate for mapped mutations, independent of visibility. A response
    /// (including unknown delivery), pre-submit rejection, or confirmed owner
    /// Closed retires the ticket; a fault alone does not.
    pub fn mutation_pending(&self) -> bool {
        self.queue_remove_pending() || self.pending.values().any(|p| matches!(p.method,
            Method::ConversationStart | Method::ConversationSend | Method::ConversationResume | Method::ConversationAbort
                | Method::TrustSet | Method::QueueSend | Method::QueueRemove | Method::QueueMove | Method::QueueEdit))
    }

    // Node's conversation port serializes actual Send/Abort and external
    // Start/Resume across selections. Keep its real conflicts separate from
    // project gates and display/read lifetimes.
    fn runtime_rpc_in_flight(&self) -> bool {
        self.pending.values().any(|p| matches!(p.method, Method::ConversationStart | Method::ConversationSend
            | Method::ConversationResume | Method::ConversationAbort | Method::QueueSend | Method::QueueEdit | Method::QueueRemove | Method::QueueMove)
            && p.scope.as_ref().is_some_and(|scope| self.selection().is_some_and(|selected|
                scope.target == selected.target && (scope.target.session_path.is_some() || scope.route == selected.route))))
    }
    fn trust_pending_for_project(&self) -> bool {
        self.pending.values().any(|p| p.method == Method::TrustSet
            && p.scope.as_ref().is_some_and(|scope| scope.target.cwd == self.cwd))
    }
    fn ready(&self) -> bool {
        #[cfg(test)]
        if self.history_test_wire.is_some() { return !self.closing; }
        !self.closing && self.owner.borrow().state() == OwnerState::Ready
    }
    fn dispatch(owner: &RefCell<ReadOnlyOwner>, #[cfg(test)] wire: &Option<history_load_tests::TestWire>,
        method: Method, params: Value, ticket: u64) -> Result<(), &'static str> {
        #[cfg(test)]
        if let Some(wire) = wire {
            pion_native_dev::agent_wire::validate_request(owner.borrow().mode(), method, &params)
                .map_err(|_| "invalid fixture request")?;
            wire.borrow_mut().push_back((method, params, ticket));
            return Ok(());
        }
        owner.borrow_mut().request(method, params, ticket)
    }
    fn available(&self) -> bool { self.active && self.ready() && self.has_workspace() }
    fn selected_on_host(&self) -> bool {
        self.available() && self.interactive && self.admission.selected
            && self.selection().is_some_and(|s| s.revision == self.revision)
    }

    /// The workbench pane keeps the original view scope during a privately
    /// reserved navigation. Other selected-on-host operations are gated.
    pub(crate) fn workbench_display_selection(&self) -> Option<&Selection> {
        self.selection().filter(|_| self.available() && self.interactive && self.admission.selected)
    }

    pub(crate) fn workbench_source(&self, source: &Selection, revision: u64) -> bool {
        self.workbench_display_selection() == Some(source)
            && self.cwd == source.target.cwd && self.revision == revision && !self.hold_host_selection
            && self.catalog_open.is_none()
    }

    pub(crate) fn reserve_workbench_selection(&mut self, source: &Selection, revision: u64) -> bool {
        self.workbench_source(source, source.revision) && self.revision.checked_add(1) == Some(revision)
            && self.advance().is_ok()
    }

    /// The reserved operation was positively not submitted (no host change).
    pub(crate) fn cancel_workbench_reservation(&mut self, source: &Selection, revision: u64) {
        if self.revision == revision && self.selection() == Some(source) { self.revision = source.revision; }
    }

    /// A late/error result may already have changed the host. Reconcile only if
    /// no newer ordinary navigation has been queued (including visibility retire).
    pub(crate) fn recover_workbench_selection(&mut self, source: &Selection, revision: u64) {
        if self.revision == revision && self.selection() == Some(source) {
            if let Err(error) = self.activate(Some((source.route.clone(), source.target.clone()))) { self.error = Some(error); }
        }
    }

    pub(crate) fn workbench_session_route(&self, target: &ConversationTarget) -> Option<String> {
        // The effect receipt binds copy/fork to this cwd and migration to the
        // confirmed destination. Both use the exact saved path and session ID.
        if !target.valid() { return None; }
        let path = target.session_path.as_ref()?;
        let id = target.session_id.as_ref()?;
        if self.rows.iter().any(|row| row.target.session_path.as_ref() == Some(path) && row.target != *target) { return None; }
        Some(self.rows.iter().find(|row| row.target == *target).map_or_else(|| session_route(path, id), |row| row.route.clone()))
    }

    pub(crate) fn discovered_workbench_route(&self, target: &ConversationTarget) -> Option<&str> {
        self.rows.iter().find(|row| row.target == *target && row.target.cwd == self.cwd).map(|row| row.route.as_str())
    }

    pub(crate) fn workbench_local_drafts(&self) -> impl Iterator<Item = &str> {
        self.drafts.iter().filter(|(_, t)| t.cwd == self.cwd && t.session_path.is_none()).map(|(route, _)| route.as_str())
    }

    /// Only call with the exact positively correlated host selection. Do not
    /// dispatch a second select at the reserved revision.
    pub(crate) fn commit_workbench_selection(&mut self, source: &Selection, next: Selection) -> Result<(), &'static str> {
        if !self.workbench_source(source, next.revision) || next.revision <= source.revision {
            return Err("destination selection retired");
        }
        let switching = next.target.cwd != self.cwd;
        let visibility = if switching { self.visibility.checked_add(1).ok_or("visibility space exhausted")? } else { self.visibility };
        self.activate_history(&next)?;
        self.retire_display();
        self.error = None;
        if switching {
            self.visibility = visibility; // fence old list requests, including A → B → A
            self.cwd.clone_from(&next.target.cwd);
            self.listed = false;
            self.list_failed = false;
            self.list_revision = None;
        }
        if next.target.session_path.is_none() {
            self.drafts.insert(next.route.clone(), next.target.clone());
            self.seed_draft_mode(&next.route, &next.target);
        } else {
            self.adopt_row(&next.route, next.target.clone());
        }
        self.selected = Some(next);
        self.admission.selected = true;
        if let Err(error) = self.read_missing_gates() { self.error = Some(error); }
        let _ = self.refresh_state();
        self.start_initial_history();
        let _ = self.refresh_list();
        Ok(())
    }
    fn has(&self, method: Method) -> bool { self.pending.values().any(|p| p.method == method) }
    fn next_ticket(&self) -> Result<u64, &'static str> {
        let ticket = self.tickets.get().checked_add(1).ok_or("ticket space exhausted")?;
        self.tickets.set(ticket);
        Ok(ticket)
    }
    fn request(&mut self, method: Method, params: Value, scope: Option<Selection>) -> Result<u64, &'static str> {
        let ticket = self.next_ticket()?;
        Self::dispatch(&self.owner, #[cfg(test)] &self.history_test_wire, method, params, ticket)?;
        if method == Method::State { self.status_dirty = false; }
        self.pending.insert(ticket, Pending { method, scope, visibility: self.visibility, anchor: None,
            explicit_history: false, history_retired: false, runtime_changed: false });
        Ok(ticket)
    }
    fn query(&mut self, method: Method, params: Value) -> Result<u64, &'static str> {
        let scope = self.selected.clone().ok_or("no selected session")?;
        if self.pending.values().any(|p| p.method == method && p.visibility == self.visibility
            && p.scope.as_ref() == Some(&scope)) {
            return Err("selection request pending");
        }
        self.request(method, params, Some(scope))
    }

    fn has_current_list_request(&self) -> bool {
        self.pending.values().any(|p| p.method == Method::Sessions && p.visibility == self.visibility)
    }

    pub fn can_retry_list(&self) -> bool {
        self.list_failed && self.active && self.ready() && !self.closing
            && if self.startup_project { !self.has(Method::Status) } else { !self.has_current_list_request() }
    }

    pub fn refresh_list(&mut self) -> Result<u64, &'static str> {
        if !self.active || !self.ready() { return Err("workspace inactive"); }
        if self.startup_project {
            if self.has(Method::Status) { return Err("startup project pending"); }
            let result = self.request(Method::Status, json!({"startupProject": true}), None);
            self.list_failed = result.is_err();
            return result;
        }
        if self.has_current_list_request() { return Err("session list pending"); }
        let result = self.request(Method::Sessions, json!({"cwd": self.cwd}), None);
        self.list_failed = result.is_err();
        result
    }

    pub fn open_session_row(&mut self, route: &str) -> Result<(), &'static str> {
        let result = self.select(route);
        // Successful local selection includes deferred host registration.
        if result.is_ok() && self.interactive
            && self.selection().is_some_and(|s| s.route == route
            && s.target.cwd == self.cwd && s.target.session_path.is_some()) {
            self.arm_row_open();
        }
        result
    }

    fn arm_row_open(&mut self) {
        if self.resume_pending() { return; }
        // A missing mode can be reobserved by an explicit Resume. The earlier
        // cache read keeps its wire request without delaying this click.
        if self.saved_runtime_active() && self.runtime_mode.is_some() { return; }
        self.explicit_open = Some(self.revision);
        self.error = None;
        if self.selected_on_host() {
            // A fresh click may reread missing gates; the pump never retries them.
            let _ = self.read_missing_gates();
        }
    }

    /// One activation attempt for a row click or the interactive home page.
    pub fn advance_row_open(&mut self) -> bool {
        if self.explicit_open != Some(self.revision) { return false; }
        if self.saved_runtime_active() && self.runtime_mode.is_some() {
            self.explicit_open = None;
            return true;
        }
        if !self.can_resume() { return false; }
        self.explicit_open = None;
        if let Err(error) = self.resume() { self.error = Some(error); }
        true
    }

    pub(crate) fn sidebar_route_target(&self, route: &str) -> Option<&ConversationTarget> {
        self.rows.iter().find(|row| row.route == route
            && (row.target.cwd == self.cwd || self.route() == Some(route))).map(|row| &row.target)
            .or_else(|| self.drafts.get(route).filter(|t| t.cwd == self.cwd && t.session_path.is_none()))
    }

    pub fn select(&mut self, route: &str) -> Result<(), &'static str> {
        let target = self.sidebar_route_target(route).cloned().ok_or("unknown session route")?;
        if !self.local_selection_available() { return Err("workspace inactive"); }
        if let Some(scope) = self.selected.as_ref().filter(|s| s.route == route && s.target == target && s.revision == self.revision) {
            if !self.interactive || self.admission.selected || self.pending.values().any(|p|
                p.method == Method::ConversationSelect && p.scope.as_ref() == Some(scope)) { return Ok(()); }
        }
        self.activate(Some((route.to_owned(), target)))
    }

    fn local_selection_available(&self) -> bool {
        self.active && !self.closing && self.has_workspace() && self.catalog_open.is_none()
            && matches!(self.owner.borrow().state(), OwnerState::Dormant | OwnerState::Connecting | OwnerState::Ready)
    }

    pub fn clear_selection(&mut self) -> Result<(), &'static str> {
        if !self.local_selection_available() { return Err("workspace inactive"); }
        if self.selected.is_some() { self.activate(None)?; }
        Ok(())
    }

    /// A UUID route comes from the explicit new-draft action or the verified catalog.
    pub fn is_unallocated_route(&self, route: &str) -> bool {
        route.strip_prefix("local-draft:").is_some_and(pion_native_dev::draft_persistence::uuid_v4)
            && self.drafts.get(route).is_none_or(|target| target.session_path.is_none())
            && self.rows.iter().all(|row| row.route != route)
    }

    pub(crate) fn can_discard_local_draft(&self, cwd: &str, route: &str) -> bool {
        self.active && !self.closing && self.interactive && self.cwd == cwd && self.is_unallocated_route(route)
            && self.drafts.get(route).is_none_or(|target| target.cwd == cwd)
            && self.sending_route.as_deref() != Some(route)
            && !self.parked_sends.values().any(|(sending, receipt)| sending == route && receipt.target.cwd == cwd)
            && !matches!(self.draft_starts.get(route), Some(draft_start::DraftStart::Pending(_)))
            && (self.route() != Some(route) || self.revision < SAFE_INTEGER && self.catalog_open.is_none())
    }

    /// A discard receipt retires only the exact unallocated route. In
    /// particular a hidden route never drives host selection.
    pub(crate) fn retire_local_draft(&mut self, cwd: &str, route: &str) -> bool {
        if !self.is_unallocated_route(route) || self.drafts.get(route).is_some_and(|t| t.cwd != cwd) { return false; }
        if self.selection().is_some_and(|s| s.route == route && s.target.cwd == cwd) {
            // Activate mutates the local selection before dispatching its wire
            // retirement. A transient submission error must not resurrect it.
            let _ = self.activate(None);
            if self.route() == Some(route) { return false; }
        }
        self.drafts.remove(route);
        self.draft_modes.remove(route);
        self.draft_starts.remove(route);
        true
    }

    pub fn select_draft(&mut self, route: &str) -> Result<(), &'static str> {
        if !self.available() || !self.interactive || self.catalog_open.is_some()
            || !route.strip_prefix("local-draft:").is_some_and(pion_native_dev::draft_persistence::uuid_v4)
        {
            return Err("new conversation unavailable");
        }
        self.drafts.entry(route.to_owned()).or_insert_with(|| ConversationTarget::new_session(self.cwd.clone()));
        self.select(route)
    }

    fn seed_draft_mode(&mut self, route: &str, target: &ConversationTarget) {
        if self.interactive && target.session_path.is_none()
            && self.is_unallocated_route(route) && self.drafts.get(route) == Some(target)
        {
            self.draft_modes.entry(route.to_owned()).or_insert(ConversationMode::Build);
        }
    }

    /// Record an explicit user mode choice only for the exact unallocated draft.
    /// This is local intent; established runtime mode comes from the host.
    pub fn choose_draft_mode(&mut self, scope: &Selection, mode: ConversationMode) -> Result<(), &'static str> {
        if !self.available() || !self.interactive || self.selection() != Some(scope)
            || scope.target.session_path.is_some() || self.drafts.get(&scope.route) != Some(&scope.target) {
            return Err("draft mode choice unavailable");
        }
        self.draft_modes.insert(scope.route.clone(), mode);
        Ok(())
    }

    fn advance(&mut self) -> Result<u64, &'static str> {
        self.revision = self.revision.checked_add(1).filter(|v| *v <= SAFE_INTEGER).ok_or("selection space exhausted")?;
        Ok(self.revision)
    }
    /// Inject once before consuming owner events. Tests may enqueue the same
    /// jobs manually. The callback must dispatch, not block the UI pump.
    pub(crate) fn set_history_executor(&mut self, executor: impl Fn(HistoryJob) + 'static) {
        if self.history_executor.is_none() { self.history_executor = Some(Rc::new(executor)); }
    }
    pub(crate) fn set_history_async_executor(&mut self, executor: impl Fn(HistoryTask) + 'static) {
        if self.history_async_executor.is_none() { self.history_async_executor = Some(Rc::new(executor)); }
    }
    fn drop_history(&self, stale: impl Send + 'static) {
        if let Some(run) = &self.history_executor { run(Box::new(move || drop(stale))); }
    }
    fn retire_selected_history(&mut self) {
        if let Some(old) = self.read_ahead.take() { self.drop_history(old); }
        self.clear_outputs();
        let Some(scope) = &self.selected else { return; };
        for pending in self.pending.values_mut().chain(self.history_continuations.values_mut())
            .chain(self.history_work.values_mut().map(|work| &mut work.pending)) {
            if matches!(pending.method, Method::HistoryPage | Method::HistoryIndex) && pending.scope.as_ref() == Some(scope) {
                pending.history_retired = true;
            }
        }
        for work in self.history_work.values() {
            if work.pending.scope.as_ref() == Some(scope) && let Some(cancel) = &work.cancel {
                cancel.0.store(true, Ordering::Release);
            }
        }
        if let Some(work) = self.live_history_work.as_mut() { work.scope = None; }
        if let Some(browser) = self.history.get_mut(&scope.route) {
            let retired = browser.interrupt_read();
            self.drop_history(retired);
        }
    }
    fn retire_display(&mut self) {
        if let Some(receipt) = self.admission.attempt.take()
            && let Some(route) = self.sending_route.take() {
            self.parked_sends.insert(receipt.ticket, (route, receipt));
        }
        if self.closing {
            self.display_dirty_again = false;
            self.display_history_dirty = false;
            self.display_state_ticket = None;
        }
        self.retire_selected_history();
        self.retire_catalog_open(false);
        self.retire_draft_start();
        self.explicit_open = None;
        self.tool_images.retire();
        if let Some(scope) = &self.selected {
            if let Some(browser) = self.history.get_mut(&scope.route) { browser.set_active(false); }
        }
        self.admission.selected = false;
        self.set_trust(TrustStatus::Unavailable);
        self.admission.policy_ready = false;
        self.live = None;
        self.runtime_status = None;
        self.status_dirty = false;
        self.queue = QueueProjection::default();
        self.queue_remove.notice = None;
        self.early_lifecycle = None;
        self.state_ticket = None;
        self.runtime_absent = false;
        self.expected_resume_backend = None;
        self.invalidate_idle();
        self.streaming = None;
        self.last_reply_at = None;
        self.turn_history_refresh = TurnHistoryRefresh::Current;
    }
    fn activate(&mut self, selection: Option<(String, ConversationTarget)>) -> Result<(), &'static str> {
        let revision = self.advance()?;
        self.retire_display();
        if let Some((route, target)) = &selection {
            // New and catalog-restored UUIDs share this path. Keep an explicit
            // choice across reselection and seed the default before host work.
            self.seed_draft_mode(route, target);
        }
        self.selected = selection.map(|(route, target)| Selection { route, target, revision });
        self.error = None;
        if let Some(scope) = self.selected.clone() {
            self.activate_history(&scope)?;
            // Queue the new intent before any independent disk read.
            let registration = if self.interactive { self.register_selection() } else { Ok(()) };
            self.start_initial_history();
            registration?;
        } else {
            self.retire_host_selection()?;
        }
        Ok(())
    }
    fn activate_history(&mut self, scope: &Selection) -> Result<(), &'static str> {
        let retired = if let Some(target) = scope.target.history_target() {
            if let Some(browser) = self.history.get_mut(&scope.route).filter(|b| b.target() == &target) {
                browser.activate(self.epoch, scope.revision)?;
                None
            } else {
                let open = if self.interactive { HistoryLive::new_windowed } else { HistoryLive::new };
                self.history.insert(scope.route.clone(), open(target, self.epoch, scope.revision)?)
            }
        } else {
            self.history.remove(&scope.route)
        };
        if let Some(retired) = retired { self.drop_history(retired); }
        Ok(())
    }
    /// Own the existing host incarnation until its accepted draft clear drains.
    /// Local selection and visibility still retire immediately.
    pub fn set_draft_transaction_hold(&mut self, hold: bool) {
        let released = self.hold_host_selection && !hold;
        self.hold_host_selection = hold;
        if released { self.advance_deferred_selection(); }
    }
    fn advance_deferred_selection(&mut self) {
        if !self.hold_host_selection && self.deferred_host_selection && self.ready() {
            // Keep an undispatched selection intent until the owner accepts it.
            // A full request lane or a not-yet-ready owner leaves the latest
            // local selection intact; no conversation mutation is replayed.
            let result = if self.active && self.selected.is_some() { self.register_selection() }
                else { self.retire_host_selection() };
            if let Err(error) = result { self.error = Some(error); }
            if !self.deferred_host_selection && self.active { self.start_initial_history(); }
        }
    }
    pub fn renew_allocated_draft_authority(&mut self, route: &str, target: &ConversationTarget) -> Result<(), &'static str> {
        if target.session_path.is_none() || self.drafts.get(route) != Some(target)
            || !self.selected.as_ref().is_some_and(|s| s.route == route && s.target == *target) {
            return Err("allocated draft no longer selected");
        }
        // The host already matches Send's bound target at the source revision.
        // An extra registration here would supersede the reserved catalog click.
        if self.preserves_catalog_draft() { return Ok(()); }
        if !self.available() { return Err("allocated draft no longer selected"); }
        // Outside the reservation, keep the existing persisted-key journal handoff.
        self.activate(Some((route.to_owned(), target.clone())))
    }
    /// Workspace keeps the old model projection only while this exact auxiliary registration is live.
    pub(crate) fn allocated_draft_registration_pending(&self, selection: &Selection) -> bool {
        self.available() && self.selection() == Some(selection) && self.revision == selection.revision
            && (self.deferred_host_selection || self.pending.values().any(|p|
                p.method == Method::ConversationSelect && self.current(p)))
    }

    fn finish_selection_registration(&mut self, result: Result<u64, &'static str>) -> Result<(), &'static str> {
        match result {
            Ok(_) => { self.deferred_host_selection = false; Ok(()) }
            // These failures occur before transport admission. Only selection
            // registration is retained; Send/resume and disk failures stay final.
            Err("owner not ready" | "owner request admission" | "agent command admission failed") => {
                self.deferred_host_selection = true;
                Ok(())
            }
            Err(error) => { self.deferred_host_selection = false; Err(error) }
        }
    }
    fn register_selection(&mut self) -> Result<(), &'static str> {
        self.deferred_host_selection = true;
        if self.hold_host_selection || !self.ready() { return Ok(()); }
        let selection = self.selection().ok_or("no selected session")?;
        if selection.target.cwd != self.cwd { return self.retire_host_selection(); }
        if self.pending.values().any(|p| p.method == Method::ConversationSelect
            && p.visibility == self.visibility && p.scope.as_ref() == Some(selection)) {
            self.deferred_host_selection = false;
            return Ok(());
        }
        let target = selection.target.wire(self.revision);
        let result = self.query(Method::ConversationSelect, json!({"target": target, "viewEpoch": self.epoch}));
        self.finish_selection_registration(result)
    }
    fn retire_host_selection(&mut self) -> Result<(), &'static str> {
        if self.interactive && self.has_workspace() {
            self.deferred_host_selection = true;
            if self.hold_host_selection || !self.ready() { return Ok(()); }
            let target = ConversationTarget::new_session(self.cwd.clone()).wire(self.revision);
            let result = self.request(Method::ConversationSelect, json!({"target": target, "viewEpoch": self.epoch}), None);
            return self.finish_selection_registration(result);
        }
        self.deferred_host_selection = false;
        Ok(())
    }
    pub fn set_active(&mut self, active: bool) -> Result<(), &'static str> {
        if self.closing || active == self.active { return Ok(()); }
        self.visibility = self.visibility.checked_add(1).ok_or("visibility space exhausted")?;
        self.active = active;
        if !active {
            self.retire_display();
            let revision = self.advance()?;
            if let Some(scope) = &mut self.selected { scope.revision = revision; }
            self.retire_host_selection()?;
        } else {
            if let Some(scope) = self.selected.clone() { self.activate(Some((scope.route, scope.target)))?; }
            if self.ready() && !self.listed { self.refresh_list()?; }
        }
        Ok(())
    }
    /// Permanent local gate plus asynchronous retirement. Continue draining via
    /// the parent; only the real Closed event releases retained attempts.
    pub fn close(&mut self) {
        self.closing = true;
        self.retire_display();
        self.owner.borrow_mut().request_shutdown();
    }

    fn start_initial_history(&mut self) {
        if !self.active || !self.ready() { return; }
        if self.history().is_some_and(|b| (!b.loaded()
            || (b.needs_source_refresh() && (b.is_complete_mode() || b.completed_read_ticket().is_none())))
            && !b.pending() && b.error().is_none()) {
            if let Err(error) = self.request_history(HistoryAction::Latest, None, false) { self.error = Some(error); }
        }
    }
    fn refresh_settled_history(&mut self) {
        if self.turn_history_refresh != TurnHistoryRefresh::Needed || !self.turn_runtime_settled() { return; }
        let Some(route) = self.route().map(str::to_owned) else { return; };
        let Some(history) = self.history.get_mut(&route).filter(|view| view.loaded() && !view.pending()) else { return; };
        // Workspace owns the measured reading anchor and its placement. Retire
        // old-source coordinates here; it will issue one anchored source read
        // after the actual pending request drains, even for an older window.
        history.invalidate_source();
        self.turn_history_refresh = TurnHistoryRefresh::Current;
    }
    fn finish_settled_history(&mut self, ticket: u64, accepted: bool) {
        if self.turn_history_refresh == TurnHistoryRefresh::Reading(ticket) {
            self.turn_history_refresh = if !accepted { TurnHistoryRefresh::Failed }
                else if self.turn_runtime_settled() { TurnHistoryRefresh::Current }
                else { TurnHistoryRefresh::Needed };
        }
        self.refresh_settled_history();
    }
    fn finish_retired_history(&mut self, root: u64, current: bool) {
        // A reserved revision can hide a root without replacing this exact
        // refresh state. Settle it before a reservation can restore the view.
        if current || self.turn_history_refresh == TurnHistoryRefresh::Reading(root) {
            self.finish_settled_history(root, false);
        }
    }
    pub(crate) fn history_root_ticket(&self, wire: u64) -> u64 {
        self.history_roots.get(&wire).copied()
            .or_else(|| self.history_work.get(&wire).map(|work| work.root)).unwrap_or(wire)
    }
    pub(crate) fn history_read_roots(&self) -> Vec<(u64, bool)> {
        self.pending.iter().filter(|(_, pending)| matches!(pending.method, Method::HistoryPage | Method::HistoryIndex))
            .map(|(wire, pending)| (self.history_root_ticket(*wire), pending.method == Method::HistoryIndex))
            .chain(self.history_continuations.iter().map(|(root, pending)| (*root, pending.method == Method::HistoryIndex)))
            .chain(self.history_work.values().map(|work| (work.root, work.pending.method == Method::HistoryIndex)))
            .collect::<BTreeSet<_>>().into_iter().collect()
    }

    /// Pump after the owner's events and the view's current gesture guards.
    /// Completed local work adopts once or retires its logical root. Every
    /// dispatched continuation keeps its own actual pending slot.
    pub fn advance_history_load(&mut self) -> Option<BackendEvent> {
        if let Some(output) = self.advance_history_work() { return Some(output); }
        if self.advance_outputs() { return Some(BackendEvent::Changed); }
        let live_changed = self.advance_live_history_work();
        let Some((&root, _)) = self.history_continuations.first_key_value() else {
            return live_changed.then_some(BackendEvent::Changed);
        };
        let pending = self.history_continuations.remove(&root)?;
        let current = self.history_current(&pending);
        let fresh_owner = self.ready() && self.owner.borrow().connection_epoch() == self.epoch;
        let browser = pending.scope.as_ref().and_then(|scope| self.history.get_mut(&scope.route))
            .filter(|browser| browser.continuation_root() == Some(root));
        let owned = browser.is_some();
        let current = current && !pending.history_retired;
        if !current || !fresh_owner || !owned || browser.as_ref().is_some_and(|b| b.continuation_source_retired()) {
            // Even a stale selection can still own this local staging slot
            // (for example, a reserved revision before its final selection).
            if let Some(browser) = browser {
                if current && !fresh_owner {
                    let retired = browser.fail_continuation(root, "history continuation unavailable");
                    self.drop_history(retired);
                } else {
                    let retired = browser.interrupt_read();
                    self.drop_history(retired);
                }
            }
            self.finish_retired_history(root, current);
            return pending.history_finished(root, false, current).or(Some(BackendEvent::Changed));
        }
        let mut rejected = None;
        let result = self.next_ticket().and_then(|ticket| {
            let scope = pending.scope.as_ref().ok_or("no history selection")?;
            let browser = self.history.get_mut(&scope.route).ok_or("no history target")?;
            let request = browser.load_continuation(ticket)?;
            if let Err(error) = Self::dispatch(&self.owner, #[cfg(test)] &self.history_test_wire, request.method, request.params, ticket) {
                rejected = Some(browser.take_admission_failure(ticket));
                return Err(error);
            }
            Ok((ticket, request.method))
        });
        if let Some(rejected) = rejected { self.drop_history(rejected); }
        match result {
            Ok((ticket, method)) => {
                self.history_roots.insert(ticket, root);
                self.pending.insert(ticket, Pending { method, ..pending });
                live_changed.then_some(BackendEvent::Changed)
            }
            Err(error) => {
                self.error = Some(error);
                if let Some(browser) = self.history.get_mut(&pending.scope.as_ref()?.route)
                    .filter(|browser| browser.continuation_root() == Some(root)) {
                    let retired = browser.fail_continuation(root, error);
                    self.drop_history(retired);
                }
                self.finish_settled_history(root, false);
                pending.history_finished(root, false, true).or(Some(BackendEvent::Changed))
            }
        }
    }
    /// An overlap action takes the measured SDK entry ID; a Jump uses the
    /// indexed user ID as its anchor. Pixel placement belongs to the view.
    pub fn read_history(&mut self, action: HistoryAction, anchor: Option<&str>) -> Result<u64, &'static str> {
        self.request_history(action, anchor, true)
    }
    pub fn can_overlap_history(&self, action: &HistoryAction, entry_id: &str) -> bool {
        self.available() && self.history().is_some_and(|b| b.can_overlap_history(action, entry_id))
    }
    /// Retire publication of an explicit Index or Page. The matched response
    /// or rejection still emits a negative receipt; Closed drains all slots.
    pub fn retire_history(&mut self, ticket: u64) {
        for work in self.history_work.values().filter(|work| work.root == ticket && work.pending.explicit_history) {
            if let Some(cancel) = &work.cancel { cancel.0.store(true, Ordering::Release); }
        }
        let wire = self.history_roots.iter().find_map(|(wire, root)| (*root == ticket).then_some(*wire)).unwrap_or(ticket);
        let Some(pending) = self.pending.get_mut(&wire).or_else(|| self.history_continuations.get_mut(&ticket))
            .or_else(|| self.history_work.values_mut().find(|work| work.root == ticket).map(|work| &mut work.pending))
            .filter(|p| p.explicit_history && !p.history_retired) else { return; };
        pending.history_retired = true;
        let Some(scope) = pending.scope.as_ref().filter(|scope| Some(*scope) == self.selected.as_ref()
            && scope.revision == self.revision) else { return; };
        if let Some(browser) = self.history.get_mut(&scope.route) {
            let retired = browser.abandon_read();
            self.drop_history(retired);
        }
    }
    pub fn retire_history_page(&mut self, ticket: u64) {
        if self.history_roots.values().any(|root| *root == ticket)
            || self.history_continuations.contains_key(&ticket) || self.history_work.values().any(|work| work.root == ticket)
            || self.pending.get(&ticket).is_some_and(|p| p.method == Method::HistoryPage) {
            self.retire_history(ticket);
        }
    }

    pub(crate) fn prefetch_history(&mut self, action: HistoryAction) {
        if !self.available() || self.history_executor.is_none() || self.read_ahead.is_some() { return; }
        let Ok(ticket) = self.next_ticket() else { return; };
        let Some(request) = self.history().filter(|h| !h.is_complete_mode())
            .and_then(|h| h.lookahead(action, ticket)) else { return; };
        if Self::dispatch(&self.owner, #[cfg(test)] &self.history_test_wire, Method::HistoryPage,
            request.params.clone(), ticket).is_ok() {
            self.read_ahead = Some(ReadAhead { ticket, params: request.params, ready: None });
        }
    }

    fn request_history(&mut self, action: HistoryAction, anchor: Option<&str>, explicit: bool) -> Result<u64, &'static str> {
        if !self.available() { return Err("workspace inactive"); }
        if matches!(&action, HistoryAction::Continue) { return Err("history continuation owned by current read"); }
        if action.anchored_scroll() && anchor.is_none_or(|id| id.is_empty()) {
            return Err("history anchor unavailable");
        }
        let scope = self.selected.clone().filter(|scope| scope.revision == self.revision).ok_or("no selected session")?;
        let ahead = self.read_ahead.take();
        let matching = ahead.as_ref().filter(|ahead| (action.anchored_scroll() || matches!(action, HistoryAction::Older | HistoryAction::Newer))
            && self.history().and_then(|h| h.lookahead(action.clone(), ahead.ticket))
                .is_some_and(|request| request.params == ahead.params));
        let ticket = match matching { Some(read) => read.ticket, None => self.next_ticket()? };
        let target = scope.target.history_target().ok_or("no history target")?;
        let browser = self.history.get_mut(&scope.route).filter(|b| b.target() == &target).ok_or("no history target")?;
        let latest = matches!(&action, HistoryAction::Latest);
        let retained = explicit.then(|| browser.retained_destination(&action)).flatten();
        let mut request = browser.begin(action, ticket)?;
        let pending = Pending { method: request.method, scope: Some(scope), visibility: self.visibility,
            anchor: anchor.map(str::to_owned), explicit_history: explicit, history_retired: false, runtime_changed: false };
        if let Some(position) = retained {
            // Rebuild a disconnected run on the same worker and publish it
            // through the normal selection, gesture and live-delta handoff.
            let mut browser = browser.take_response_work();
            let anchor = pending.anchor.clone();
            let (send, result) = mpsc::channel();
            let restore = move || {
                let commit = browser.restore_run(ticket, position, anchor.as_deref());
                let _ = send.send(HistoryWorkMessage::Done(HistoryWorkDone { browser, accepted: commit.is_some(), commit }));
            };
            if let Some(run) = &self.history_executor { run(Box::new(restore)); } else { restore(); }
            self.history_work.insert(ticket, HistoryWork { root: ticket, pending, result, cancel: None });
            return Ok(ticket);
        }
        if latest && !browser.is_complete_mode() && browser.wants_context_preview()
            && request.params["liveProbes"].as_array().is_some_and(Vec::is_empty)
            && self.history_async_executor.is_some() && self.owner.borrow().history_read_port().is_some() {
            request.params["windowPreview"] = json!(true);
        }
        if matching.is_none() && let Err(error) = Self::dispatch(&self.owner, #[cfg(test)] &self.history_test_wire,
            request.method, request.params, ticket) {
            let retired = browser.take_admission_failure(ticket);
            self.drop_history(retired);
            return Err(error);
        }
        self.pending.insert(ticket, pending);
        if request.method == Method::HistoryPage { self.history_roots.insert(ticket, ticket); }
        if let Some(ahead) = ahead {
            if ahead.ticket != ticket { self.drop_history(ahead); }
            else if let Some(response) = ahead.ready {
                let pending = self.pending.remove(&ticket).unwrap();
                self.history_response(pending, response);
            }
            // Otherwise the original owner reply now belongs to this pending page.
        }
        if latest && self.turn_history_refresh != TurnHistoryRefresh::Current && self.turn_runtime_settled() {
            self.turn_history_refresh = TurnHistoryRefresh::Reading(ticket);
        }
        Ok(ticket)
    }

    /// Offer an explicit retry for a missing receipt on the confirmed selection.
    /// A valid Untrusted decision is actionable via approval, not a read fault.
    pub fn gates_need_retry(&self) -> bool {
        self.selected_on_host() && self.gates_retryable()
    }
    fn gates_retryable(&self) -> bool {
        !self.trust_pending_for_project() && !self.hold_host_selection
            && !self.gate_read_pending(Method::TrustGet) && !self.gate_read_pending(Method::PolicyGet)
            && (self.trust == TrustStatus::Unavailable || !self.policy_ready())
    }
    fn gate_read_pending(&self, method: Method) -> bool {
        self.pending.values().any(|p| p.method == method && self.current(p))
    }
    /// Explicit retry of missing reads only; preserve any confirmed trust/policy.
    pub fn refresh_gates(&mut self) -> Result<(), &'static str> {
        if !self.selected_on_host() { return Err("interactive selection unavailable"); }
        if !self.gates_need_retry() { return Ok(()); }
        self.read_missing_gates()
    }
    fn read_missing_trust(&mut self) -> Result<(), &'static str> {
        if self.trust == TrustStatus::Unavailable && !self.trust_pending_for_project()
            && !self.gate_read_pending(Method::TrustGet) {
            self.query(Method::TrustGet, json!({"cwd": self.cwd})).map(|_| ()).inspect_err(|&error|
                self.fail_runtime_prerequisite(Method::TrustGet, error))
        } else { Ok(()) }
    }
    fn read_missing_gates(&mut self) -> Result<(), &'static str> {
        let trust = self.read_missing_trust();
        let policy = if !self.policy_ready() && !self.gate_read_pending(Method::PolicyGet) {
            self.query(Method::PolicyGet, json!({"cwd": self.cwd})).map(|_| ()).inspect_err(|&error|
                self.fail_runtime_prerequisite(Method::PolicyGet, error))
        } else { Ok(()) };
        trust.and(policy)
    }
    fn fail_runtime_prerequisite(&mut self, method: Method, error: &'static str) {
        if self.explicit_open == Some(self.revision) { self.explicit_open = None; }
        // Start has always required Trust only. Policy remains required by Send/Resume.
        if method != Method::PolicyGet { self.fail_armed_draft_start(); }
        self.error = Some(error);
    }
    fn set_trust(&mut self, trust: TrustStatus) {
        self.trust = trust;
        self.admission.trusted = trust == TrustStatus::Trusted;
    }
    /// Invoke only from an explicit approval click for this workspace.
    pub fn approve_trust(&mut self) -> Result<u64, &'static str> {
        if !self.can_approve_trust() { return Err("trust approval unavailable"); }
        let ticket = self.query(Method::TrustSet, json!({"cwd": self.cwd, "trusted": true}))?;
        self.set_trust(TrustStatus::Unavailable);
        Ok(ticket)
    }
    /// Explicitly activate an existing session without dispatching a message.
    pub fn resume(&mut self) -> Result<u64, &'static str> {
        if !self.can_resume() { return Err("resume unavailable"); }
        let scope = self.selection().ok_or("no selected session")?;
        let params = json!({"target": scope.target.wire(scope.revision)});
        let ticket = self.query(Method::ConversationResume, params)?;
        // Resume supplies its own authoritative runtime sample. Earlier display
        // reads keep their wire ownership, without adopting pre-activation facts.
        self.state_ticket = None;
        self.explicit_open = None;
        self.runtime_absent = false;
        self.expected_resume_backend = None;
        self.invalidate_idle();
        self.error = None;
        Ok(ticket)
    }
    pub fn refresh_state(&mut self) -> Result<u64, &'static str> {
        if !self.selected_on_host() || self.session_path().is_none() { return Err("runtime selection unavailable"); }
        let ticket = self.query(Method::State, Value::Null)?;
        // A display read does not revoke the same producer's confirmed mode.
        // Replacement/retirement and actual mode changes invalidate it separately.
        self.idle_confirmed = false;
        self.runtime_absent = false;
        self.state_ticket = Some(ticket);
        Ok(ticket)
    }
    pub(crate) fn refresh_state_now(&mut self) {
        // A previous query could have sampled before this lifecycle boundary.
        // Fence its reply without releasing the actual request.
        if self.selected_on_host() && self.session_path().is_some() {
            self.idle_confirmed = false;
            self.state_ticket = None;
            if let Ok(ticket) = self.request(Method::State, Value::Null, self.selected.clone()) {
                self.state_ticket = Some(ticket);
            }
        }
    }
    fn invalidate_idle(&mut self) {
        self.idle_confirmed = false;
        self.runtime_mode = None;
        self.runtime_yolo = None;
        self.mode_ticket = None;
    }
    /// Called only after the shared owner admits this Workbench request.
    pub(crate) fn workbench_request_admitted(&mut self, request: &BusinessRequest) -> bool {
        let params = &request.params;
        if request.method != Method::BusinessRequest || params["domain"] != "capabilities"
            || !matches!(params["operation"].as_str(), Some("plan.set" | "yolo.set" | "subagents.set")) { return false; }
        let Some(scope) = self.selected.as_ref().filter(|s| s.target.session_path.is_some()
            && params["target"] == s.target.wire(s.revision)) else { return false; };
        let Some(backend) = params["args"]["expectedBackendId"].as_str().filter(|id| !id.is_empty()) else { return false; };
        self.workbench_plan.insert(request.ticket, PlanMutation { scope: scope.clone(), backend: backend.into(), params: params.clone(), retired: false });
        true
    }
    fn owns_plan_mutation(&self, flight: &PlanMutation) -> bool {
        !flight.retired && self.selected.as_ref() == Some(&flight.scope)
            && self.live.as_ref().is_none_or(|source| source.backend == flight.backend)
    }
    fn verified_runtime_mode(&self) -> Option<ConversationMode> {
        if self.workbench_plan.values().any(|flight| self.owns_plan_mutation(flight)) { return None; }
        self.runtime_mode
    }
    fn finish_workbench_plan(&mut self, response: &Response) -> Option<BackendEvent> {
        let flight = self.workbench_plan.remove(&response.ticket)?;
        if !self.admission.selected || !self.owns_plan_mutation(&flight) { return None; }
        // Keep the confirmed display through the setter. Its correlated receipt
        // already carries the resulting mode, so no empty State round trip.
        self.adopt_workbench_mode(response, &flight.params);
        Some(BackendEvent::Changed)
    }
    fn read_runtime_mode(&mut self) -> Result<(), &'static str> {
        // Reuse P4's metadata-only mode/YOLO read, bound to the backend from
        // the exact positive runtime receipt. Resume can already confirm mode.
        let scope = self.selected.clone().ok_or("no selected session")?;
        let backend = self.live.as_ref().ok_or("runtime identity unavailable")?.backend.clone();
        let ticket = self.next_ticket()?;
        let method = Method::BusinessRequest;
        let params = json!({"domain":"capabilities", "operation":"mode.get",
            "target":scope.target.wire(scope.revision), "intentRevision":ticket, "args":{}});
        Self::dispatch(&self.owner, #[cfg(test)] &self.history_test_wire, method, params, ticket)?;
        self.pending.insert(ticket, Pending { method, scope: Some(scope), visibility: self.visibility,
            anchor: None, explicit_history: false, history_retired: false, runtime_changed: false });
        self.mode_ticket = Some((ticket, backend));
        Ok(())
    }
    /// Send only from the current route, using the parent's completed IME draft.
    /// Pass `current_mode()` unchanged; stale or guessed values are rejected.
    /// Desktop commands stay with the parent's command surface.
    #[cfg(test)]
    pub fn send(&mut self, route: &str, draft: DraftReceipt, mode: ConversationMode) -> Result<u64, &'static str> {
        self.submit(route, draft, mode, false)
    }

    pub fn submit(&mut self, route: &str, draft: DraftReceipt, mode: ConversationMode, queue: bool) -> Result<u64, &'static str> {
        if !self.can_send() || self.route() != Some(route) || self.current_mode() != Some(mode) {
            return Err("send unavailable");
        }
        if desktop_command(&draft.text) { return Err("desktop command requires its native action"); }
        if draft.text.trim().is_empty() && draft.attachment_ids.is_empty() && draft.reference_ids.is_empty() {
            return Err("empty draft");
        }
        let scope = self.selected.clone().unwrap();
        let mut params = json!({"target": scope.target.wire(scope.revision), "message": draft.text,
            "mode": mode.wire(), "kind": if queue { "queue" } else { "send" }});
        if !draft.attachment_ids.is_empty() { params["attachmentIds"] = json!(draft.attachment_ids); }
        if !draft.reference_ids.is_empty() { params["referenceIds"] = json!(draft.reference_ids); }
        let ticket = self.request(Method::ConversationSend, params, Some(scope.clone()))?;
        let admitted = self.admission.begin(SendReceipt { ticket, epoch: self.epoch,
            selection: scope.revision, target: scope.target, draft });
        debug_assert!(admitted);
        self.sending_route = Some(scope.route);
        // Even a not-sent receipt can follow runtime preparation or a mode
        // setter. Retire all pre-invocation idle and mode samples immediately.
        self.invalidate_idle();
        self.state_ticket = None;
        Ok(ticket)
    }
    pub fn stop(&mut self) -> Result<u64, &'static str> {
        if !self.can_stop() { return Err("stop unavailable"); }
        let scope = self.selection().unwrap();
        let params = json!({"target": scope.target.wire(scope.revision)});
        self.query(Method::ConversationAbort, params)
    }

    /// Feed each event from the parent's single `owner.borrow_mut().poll()` in
    /// FIFO order, after releasing the owner borrow. Consume each result before
    /// feeding the next event (particularly scope changes and panel pushes).
    pub(crate) fn handle_event_with_sidebar_open(&mut self, event: OwnerEvent, sidebar_open_waiting: bool) -> Option<BackendEvent> {
        let retry_select = matches!(&event, OwnerEvent::Ready { .. } | OwnerEvent::Rejected { .. })
            || matches!(&event, OwnerEvent::Response(reply) if reply.result.as_ref().err().is_none_or(|error| error != "operation-busy"));
        let output = match self.tool_image_owner_event(&event) {
            Some(output) => output,
            None => self.handle_owner_event(event, sidebar_open_waiting),
        };
        // Ready and drained request events may free admission for the latest
        // local selection. This lane never replays a conversation mutation.
        if retry_select { self.advance_deferred_selection(); }
        self.advance_display_recovery();
        let images_changed = self.sync_tool_images();
        output.or_else(|| images_changed.then_some(BackendEvent::Changed))
    }

    #[cfg(test)]
    pub(crate) fn handle_event(&mut self, event: OwnerEvent) -> Option<BackendEvent> {
        self.handle_event_with_sidebar_open(event, false)
    }

    fn handle_owner_event(&mut self, event: OwnerEvent, sidebar_open_waiting: bool) -> Option<BackendEvent> {
        match event {
            OwnerEvent::Ready { epoch } if epoch == self.epoch => {
                self.start_initial_history();
                if self.active && self.ready() && !self.listed {
                    if let Err(error) = self.refresh_list() { self.error = Some(error); }
                }
                Some(BackendEvent::Owner(OwnerEvent::Ready { epoch }))
            }
            OwnerEvent::Fault { epoch, code } if epoch == self.epoch => {
                self.closing = true;
                self.retire_display();
                self.error = Some(code);
                Some(BackendEvent::Owner(OwnerEvent::Fault { epoch, code }))
            }
            OwnerEvent::Closed { epoch } if epoch == self.epoch => {
                self.closing = true;
                self.retire_display();
                self.tool_images.closed();
                self.outputs = Default::default();
                let retired = self.history.values_mut().map(|browser| browser.take_closed(epoch)).collect::<Vec<_>>();
                self.admission.owner_closed(epoch);
                self.sending_route = None;
                self.parked_sends.clear();
                // A joined owner settles transport ownership, not whether the
                // original startup took effect. Do not leave drafts Pending.
                let starts: Vec<_> = self.pending.values().filter(|p| p.method == Method::ConversationStart)
                    .filter_map(|p| p.scope.clone()).collect();
                for scope in starts { self.finish_draft_start(&scope, None, false, false); }
                self.pending.clear();
                self.catalog_open = None;
                self.history_roots.clear();
                self.history_continuations.clear();
                let discarded = std::mem::take(&mut self.history_work);
                let live_work = self.live_history_work.take();
                self.drop_history((retired, discarded, live_work));
                self.workbench_plan.clear();
                self.queue_remove = QueueMutation::default();
                self.queue_edit = queue_edit::QueueEdits::default();
                Some(BackendEvent::Owner(OwnerEvent::Closed { epoch }))
            }
            OwnerEvent::Response(response) => {
                if response.connection_epoch != self.epoch { return None; }
                if response.method == Method::HistoryPage && self.output_pending(response.ticket) {
                    self.settle_output(response);
                    return None;
                }
                if response.method == Method::HistoryPage
                    && let Some(slot) = self.read_ahead.as_mut().filter(|r| r.ticket == response.ticket) {
                    if response.result.is_ok() { slot.ready = Some(response); }
                    else { self.read_ahead = None; }
                    return None;
                }
                if response.method == Method::BusinessRequest && self.workbench_plan.contains_key(&response.ticket) {
                    return self.finish_workbench_plan(&response);
                }
                if !self.pending.get(&response.ticket).is_some_and(|p| p.method == response.method) {
                    return Some(BackendEvent::Owner(OwnerEvent::Response(response)));
                }
                let pending = self.pending.remove(&response.ticket).unwrap();
                self.receive(pending, response, sidebar_open_waiting)
            }
            OwnerEvent::Rejected { ticket } => {
                if self.reject_output(ticket) { return None; }
                if self.read_ahead.as_ref().is_some_and(|r| r.ticket == ticket) {
                    self.read_ahead = None;
                    return None;
                }
                // A local rejection proves the setter was never dispatched.
                if let Some(flight) = self.workbench_plan.remove(&ticket) {
                    return self.owns_plan_mutation(&flight).then_some(BackendEvent::Changed);
                }
                self.rejected(ticket)
            },
            OwnerEvent::Domain(Incoming::Event { connection_epoch, channel, sequence, value }) => {
                if connection_epoch != self.epoch { return None; }
                match channel.as_str() {
                    "pion:display-invalidated" => {
                        if pion_native_dev::agent_wire::display_invalidated_domains(&value).is_some_and(|bits| bits & 1 != 0)
                            && !self.closing {
                            self.display_dirty_again = true;
                        }
                        None
                    }
                    "pion:agent-run-telemetry" => self.accept_metrics(&value).then_some(BackendEvent::Changed),
                    "pion:agent-state" => {
                        // A push may be legacy/cached. Use only an exact target's
                        // metadata changes as a hint for a current scoped State GET.
                        let scope = self.selection().filter(|s| self.selected_on_host()
                            && s.target.matches_snapshot(&value)
                            && value["sessionId"].as_str() == s.target.session_id.as_deref())?;
                        let source = live_source(&value["liveState"])?;
                        let pinned = self.live.as_ref().is_some_and(|old| old.backend == source.backend);
                        if !pinned {
                            if self.expected_resume_backend.as_ref().is_some_and(|id| id != &source.backend)
                                || scope.target.session_path.is_none() || self.waiting_send() { return None; }
                            self.runtime_status = None;
                            self.invalidate_idle();
                            if self.live.is_some() || self.state_ticket.is_none() {
                                self.live = None;
                                self.refresh_state_now();
                            }
                            return Some(BackendEvent::Changed);
                        }
                        if !self.hydrate(&value, true) { return None; }
                        let status = RuntimeStatus::parse(&value);
                        let status_changed = value.get("nativeControls").is_some() && self.runtime_status != status;
                        let switches_changed = status_changed && self.runtime_status.as_ref().is_some_and(|old|
                            status.as_ref().is_none_or(|new| !old.same_switches(new)));
                        // A legacy push can revoke idle; only the scoped read
                        // can grant it, especially after send acceptance.
                        let idle = positive_idle(&value) && self.streaming != Some(true);
                        if !idle {
                            self.idle_confirmed = false;
                            self.mark_runtime_changed();
                        }
                        // A same-runtime switch hint does not replace the confirmed model or meter.
                        if switches_changed && !status.as_ref().is_some_and(|s| s.active) { self.runtime_status = None; }
                        if !self.waiting_send() {
                            if switches_changed || (!self.idle_confirmed && idle && self.state_ticket.is_none()) {
                                self.refresh_state_now();
                            } else if status_changed {
                                self.request_status_sample();
                            }
                        }
                        Some(BackendEvent::Changed)
                    }
                    "pion:agent-event" => {
                        let queue_changed = self.project_queue_event(&value);
                        (self.live_event(&value) || queue_changed).then_some(BackendEvent::Changed)
                    }
                    "pion:agent-running-sessions" => {
                        if !self.ready() { return None; }
                        // Complete owner-wide replacement; absence before a valid snapshot is unknown.
                        let paths = value.as_array()?.iter().map(|item| {
                            let path = item.as_str()?;
                            (Path::new(path).is_absolute() && !path.contains('\0')).then(|| path.to_owned())
                        }).collect::<Option<BTreeSet<_>>>()?;
                        if self.running_paths.as_deref() == Some(&paths) { return None; }
                        // This list tracks busy paths, not backend lifetime. Only the
                        // scoped State result can retire the producer and its metrics.
                        let stopped_running = self.session_path().is_some_and(|path| !paths.contains(path)
                            && self.running_paths.as_ref().is_some_and(|old| old.contains(path)));
                        self.running_paths = Some(std::rc::Rc::new(paths));
                        if stopped_running && !self.waiting_send() { self.refresh_state_now(); }
                        Some(BackendEvent::Changed)
                    }
                    "pion:agent-sessions" => {
                        // An unsolicited bare empty list has no workspace identity.
                        if !self.ready() || !self.available() || !self.listed || self.has_current_list_request() { return None; }
                        if value.as_array().is_some_and(Vec::is_empty) { return None; }
                        self.accept_list_inner(&value, sidebar_open_waiting).ok().map(|_| BackendEvent::Changed)
                    }
                    // Pending card pushes are owner-wide arrays. Panel filters their
                    // exact cwd/path and fences each resolution/refresh itself.
                    _ => Some(BackendEvent::Owner(OwnerEvent::Domain(Incoming::Event { connection_epoch, channel, sequence, value }))),
                }
            }
            other => Some(BackendEvent::Owner(other)),
        }
    }

    fn history_response(&mut self, pending: Pending, response: Response) -> Option<BackendEvent> {
        let ticket = response.ticket;
        let root = self.history_roots.remove(&ticket).unwrap_or(ticket);
        let scope = pending.scope.as_ref()?;
        let current = self.history_current(&pending) && !pending.history_retired;
        if !current || !self.history.get(&scope.route)
            .is_some_and(|browser| browser.owns_response(&response) && browser.accepts_work(ticket)) {
            self.discard_history_work(&pending, ticket);
            self.drop_history(response);
            self.finish_retired_history(root, current);
            return pending.history_finished(root, false, current).or(Some(BackendEvent::Changed));
        }
        let browser = self.history.get_mut(&scope.route).unwrap();
        if let Some(executor) = self.history_executor.clone() {
            let mut browser = browser.take_response_work();
            let anchor = pending.anchor.clone();
            let (send, result) = mpsc::channel();
            let port = (pending.method == Method::HistoryPage && (browser.is_complete_mode()
                || response.result.as_ref().is_ok_and(|v| v["windowPreview"] == true)))
                .then(|| self.owner.borrow().history_read_port()).flatten();
            let cancel = if let Some((run, port)) = self.history_async_executor.clone().zip(port) {
                let cancel = Arc::new(AtomicBool::new(false));
                let retired = cancel.clone();
                let wake = self.owner.borrow().history_wake_notifier();
                run(Box::pin(history_transport::drive(browser, response, anchor, root, port, retired, wake, send)));
                Some(HistoryCancel(cancel))
            } else {
                executor(Box::new(move || {
                    let (accepted, commit) = browser.receive_work(response, anchor.as_deref());
                    let _ = send.send(HistoryWorkMessage::Done(HistoryWorkDone { browser, accepted, commit }));
                }));
                None
            };
            self.history_work.insert(ticket, HistoryWork { root, pending, result, cancel });
            Some(BackendEvent::Changed)
        } else {
            let accepted = browser.receive_preserving(response, pending.anchor.as_deref());
            self.finish_history_work(root, pending, accepted)
        }
    }
    fn discard_history_work(&mut self, pending: &Pending, ticket: u64) {
        if let Some(browser) = pending.scope.as_ref().and_then(|scope| self.history.get_mut(&scope.route))
            .filter(|browser| browser.holds_work(ticket)) {
            let retired = browser.interrupt_read();
            self.drop_history(retired);
        }
    }
    /// Coalesce structural changes from this pump. Disk projection/continuation
    /// keeps its own wire ownership and may publish the same latest live inputs.
    fn advance_live_history_work(&mut self) -> bool {
        let mut changed = false;
        if let Some(work) = &self.live_history_work {
            let mut result = match work.result.try_recv() {
                Ok(result) => Some(result),
                Err(mpsc::TryRecvError::Empty) => return false,
                Err(mpsc::TryRecvError::Disconnected) => None,
            };
            let work = self.live_history_work.take().unwrap();
            if let Some(scope) = work.scope.filter(|scope| self.live_history_current(scope))
                && let Some(front) = self.history.get_mut(&scope.route) {
                changed = front.finish_publication_work(result.as_mut());
            }
            if result.is_some() { self.drop_history(result); }
            if changed { self.sync_tool_images(); }
        }
        let Some(scope) = self.selection().filter(|scope| self.live_history_current(scope)).cloned() else { return changed; };
        let Some(executor) = self.history_executor.as_ref() else { return changed; };
        let Some(mut work) = self.history.get_mut(&scope.route).and_then(HistoryLive::take_publication_work) else { return changed; };
        let (send, result) = mpsc::channel();
        executor(Box::new(move || {
            work.prepare_live_publication();
            let _ = send.send(work);
        }));
        self.live_history_work = Some(LiveHistoryWork { scope: Some(scope), result });
        changed
    }
    fn live_history_current(&self, scope: &Selection) -> bool {
        self.active && !self.closing && scope.revision == self.revision && self.selection() == Some(scope)
    }
    fn advance_history_work(&mut self) -> Option<BackendEvent> {
        // Runtime source invalidation retires this pending display ticket only
        // when the front already has a full body. Share that adoption gate
        // with the driver/guardian before waiting for any worker publication.
        for (&ticket, work) in &self.history_work {
            if let Some(cancel) = &work.cancel
                && !cancel.0.load(Ordering::Relaxed)
                && (!self.history_current(&work.pending) || work.pending.history_retired
                    || !work.pending.scope.as_ref().and_then(|scope| self.history.get(&scope.route))
                        .is_some_and(|front| front.accepts_work(ticket))) {
                cancel.0.store(true, Ordering::Release);
            }
        }
        let (ticket, result) = self.history_work.iter().find_map(|(ticket, work)| match work.result.try_recv() {
            Ok(done) => Some((*ticket, Some(done))),
            Err(mpsc::TryRecvError::Disconnected) => Some((*ticket, None)),
            Err(mpsc::TryRecvError::Empty) => None,
        })?;
        let result = match result {
            Some(HistoryWorkMessage::Context(mut preview)) => {
                let work = self.history_work.get(&ticket)?;
                let current = self.history_current(&work.pending) && !work.pending.history_retired;
                let accepted = current && work.pending.scope.as_ref().and_then(|scope| self.history.get_mut(&scope.route))
                    .is_some_and(|front| front.adopt_context_work(ticket, &mut preview));
                self.drop_history(preview);
                return accepted.then_some(BackendEvent::Changed);
            }
            Some(HistoryWorkMessage::Index(index)) => {
                let work = self.history_work.get(&ticket)?;
                let current = self.history_current(&work.pending) && !work.pending.history_retired;
                let adopted = match work.pending.scope.as_ref().filter(|_| current)
                    .and_then(|scope| self.history.get_mut(&scope.route)) {
                    Some(front) => front.adopt_context_index(ticket, work.root, index),
                    None => Err(index),
                };
                match adopted {
                    Ok(replaced) => {
                        if let Some(replaced) = replaced { self.drop_history(replaced); }
                        return Some(BackendEvent::Changed);
                    }
                    Err(stale) => { self.drop_history(stale); return None; }
                }
            }
            Some(HistoryWorkMessage::Done(done)) => Some(done),
            None => None,
        };
        let HistoryWork { root, pending, .. } = self.history_work.remove(&ticket)?;
        let scoped = self.history_current(&pending) && !pending.history_retired;
        let front = pending.scope.as_ref().and_then(|scope| self.history.get_mut(&scope.route))
            .filter(|front| scoped && front.accepts_work(ticket));
        let Some(front) = front else {
            self.discard_history_work(&pending, ticket);
            self.drop_history(result);
            self.finish_retired_history(root, scoped);
            return pending.history_finished(root, false, scoped).or(Some(BackendEvent::Changed));
        };
        let Some(mut done) = result else {
            front.fail_work(ticket);
            return self.finish_history_work(root, pending, false);
        };
        done.browser.carry_source_refresh(front);
        if done.browser.live_changed_since(front) && done.commit.is_some() {
            // New accepted live data holds authority. Reconcile the already
            // projected disk result against it, with no further wire read.
            let rebase = front.take_rebase_work();
            let (send, result) = mpsc::channel();
            self.history_executor.as_ref().unwrap()(Box::new(move || {
                rebase(&mut done.browser, done.commit.as_ref().unwrap());
                let _ = send.send(HistoryWorkMessage::Done(done));
            }));
            self.history_work.insert(ticket, HistoryWork { root, pending, result, cancel: None });
            return Some(BackendEvent::Changed);
        }
        // Worker-local continuation ordering uses the existing browser ticket
        // space; reserve those values before another UI read on this browser.
        self.tickets.set(self.tickets.get().max(done.browser.transport_ticket()));
        let retired = done.browser.keep_latest_live(front);
        let replaced = std::mem::replace(front, done.browser);
        self.drop_history((replaced, done.commit, retired));
        let output = self.finish_history_work(root, pending, done.accepted);
        let images_changed = self.sync_tool_images();
        output.or_else(|| images_changed.then_some(BackendEvent::Changed))
    }
    fn finish_history_work(&mut self, root: u64, pending: Pending, accepted: bool) -> Option<BackendEvent> {
        if !accepted && self.history().is_some_and(|browser| browser.continuation_root() == Some(root)) {
            self.history_continuations.insert(root, pending);
            return Some(BackendEvent::Changed);
        }
        if accepted && pending.method == Method::HistoryPage { self.retain_outputs(); }
        self.finish_settled_history(root, accepted);
        pending.history_finished(root, accepted, true).or(Some(BackendEvent::Changed))
    }
    fn history_current(&self, pending: &Pending) -> bool {
        self.current(pending) && pending.scope.as_ref().is_some_and(|scope| scope.revision == self.revision)
    }
    fn current(&self, pending: &Pending) -> bool {
        self.active && !self.closing && pending.visibility == self.visibility && pending.scope == self.selected
    }
    fn receive(&mut self, pending: Pending, response: Response, sidebar_open_waiting: bool) -> Option<BackendEvent> {
        let current = self.current(&pending);
        // receive is reached only for this owner's matched method and ticket.
        let pre_dispatch = PreDispatchRejection::from_correlated_response(&response);
        match pending.method {
            Method::ConversationStart => {
                let scope = pending.scope?;
                self.finish_draft_start(&scope, response.result.as_ref().ok(), current, pre_dispatch.is_some());
            }
            Method::ConversationSend => {
                let failure = pre_dispatch.map(|PreDispatchRejection::Busy| SendFailure::OperationPending);
                return self.finish_send(response.ticket, response.result.ok(), current, failure);
            }
            Method::ConversationResume => return self.receive_runtime_resume(&pending, &response, pre_dispatch),
            Method::ConversationAbort => {
                let scope = pending.scope?;
                let value = response.result.ok();
                let outcome = if pre_dispatch == Some(PreDispatchRejection::Busy) {
                    StopOutcome::NotSent
                } else {
                    value.as_ref().filter(|v| stop_target_matches(&scope, &v["target"]))
                        .map_or(StopOutcome::Unknown, |v| match v["phase"].as_str() {
                            Some("accepted") => StopOutcome::Accepted,
                            Some("not-sent") => StopOutcome::NotSent,
                            _ => StopOutcome::Unknown,
                        })
                };
                // First Send can bind the same visible UUID while Abort is in flight.
                let current = current || (self.active && !self.closing && pending.visibility == self.visibility
                    && self.revision == scope.revision && self.selection().is_some_and(|s|
                        s.route == scope.route && s.revision == scope.revision));
                if outcome == StopOutcome::Accepted && (current || self.same_runtime(&scope.target)) {
                    self.refresh_state_now();
                }
                return Some(BackendEvent::StopFinished { outcome, current });
            }
            Method::QueueEdit => return Some(self.finish_queue_edit(response.ticket, response.result.as_ref().ok(), current, false)),
            Method::QueueRemove | Method::QueueMove | Method::QueueSend => {
                self.finish_queue_mutation(response.ticket, pending.method, response.result.as_ref().ok(), current,
                    pre_dispatch == Some(PreDispatchRejection::Busy));
            }
            Method::HistoryPage | Method::HistoryIndex => {
                return self.history_response(pending, response);
            }
            Method::Status if !self.closing && self.startup_project => {
                let cwd = response.result.ok().and_then(|value| {
                    let cwd = value["startupCwd"].as_str()?;
                    pion_native_dev::native_paths::normalize_cwd(cwd).filter(|normalized| normalized == cwd)
                });
                if let Some(cwd) = cwd {
                    self.cwd = cwd;
                    self.startup_project = false;
                    self.error = None;
                    if self.active {
                        if let Err(error) = self.refresh_list() { self.error = Some(error); }
                    }
                } else {
                    self.list_failed = true;
                    self.error = Some("startup project lookup failed");
                }
            }
            // List belongs to visibility/cwd, independent of session selection.
            Method::Sessions if self.active && !self.closing && pending.visibility == self.visibility => {
                if let Err(error) = response.result.map_err(|_| "session list failed")
                    .and_then(|v| self.accept_list_inner(&v, sidebar_open_waiting)) {
                    self.list_failed = true;
                    self.error = Some(error);
                }
            }
            Method::ConversationSelect if pre_dispatch == Some(PreDispatchRejection::Busy) && (current
                || (!self.active && !self.closing && pending.visibility == self.visibility && pending.scope.is_none())) => {
                // G1 refused admission before service.request. The deferred
                // boolean refers to the latest local intent, never this frame.
                self.deferred_host_selection = true;
            }
            Method::ConversationSelect if current && pending.scope.is_some() => {
                let scope = pending.scope.unwrap();
                if response.result.is_ok_and(|v| v["phase"] == "accepted" && v["target"] == scope.target.wire(scope.revision)) {
                    self.admission.selected = true;
                    if let Err(error) = self.read_missing_gates() { self.error = Some(error); }
                    let _ = self.refresh_state();
                } else {
                    self.fail_runtime_prerequisite(Method::ConversationSelect, "selection receipt did not confirm target");
                }
            }
            Method::TrustGet if current && !self.trust_pending_for_project() => {
                let trust = response.result.map_or(TrustStatus::Unavailable, |v| trust_status(&v, &self.cwd));
                self.set_trust(trust);
                if trust == TrustStatus::Unavailable {
                    self.fail_runtime_prerequisite(Method::TrustGet, "project trust read failed");
                }
            }
            // Trust is workspace-wide, even if a different row was selected while saving.
            Method::TrustSet if pending.scope.as_ref().is_some_and(|scope| scope.target.cwd == self.cwd) => {
                let trust = response.result.map_or(TrustStatus::Unavailable, |v| trust_status(&v, &self.cwd));
                if self.selected_on_host() {
                    self.set_trust(trust);
                    if trust != TrustStatus::Trusted {
                        self.fail_runtime_prerequisite(Method::TrustSet, "trust approval not confirmed");
                    }
                }
            }
            Method::PolicyGet if current => {
                self.admission.policy_ready = response.result.is_ok_and(|v| policy_ready(&v, &self.cwd));
                if !self.policy_ready() { self.fail_runtime_prerequisite(Method::PolicyGet, "project policy read failed"); }
            }
            Method::State if current && self.state_ticket == Some(response.ticket) => {
                // Metadata-only recovery is not a new transcript/lifecycle
                // receipt. Keep its pinned producer until full events arrive;
                // its unchanged revision remains eligible for later hydration.
                let metadata_only = self.display_state_ticket == Some(response.ticket)
                    && response.result.as_ref().is_ok_and(|value| value.is_object()
                        && !value["liveState"]["events"].is_array());
                self.receive_runtime_state(pending.runtime_changed || metadata_only, response.ticket, response.result);
            }
            Method::BusinessRequest if current && self.mode_ticket.as_ref().is_some_and(|(ticket, _)| *ticket == response.ticket) => {
                let (ticket, backend) = self.mode_ticket.take().unwrap();
                let scope = pending.scope.unwrap();
                if self.live.as_ref().is_some_and(|source| source.backend == backend) {
                    let snapshot = response.result.ok().and_then(|v| mode_receipt(&v, &scope, ticket, &backend));
                    if let Some(snapshot) = snapshot {
                        self.runtime_yolo = snapshot.active.then_some(snapshot.yolo);
                        if !pending.runtime_changed {
                            if snapshot.active { self.runtime_mode = snapshot.conversation_mode(); }
                            else {
                                self.live.as_mut().unwrap().active = false;
                                self.invalidate_idle();
                            }
                        }
                    } // A settled read error leaves confirmed runtime facts intact.
                }
            }
            _ => return None,
        }
        Some(BackendEvent::Changed)
    }

    fn rejected(&mut self, ticket: u64) -> Option<BackendEvent> {
        let Some(pending) = self.pending.remove(&ticket) else {
            return Some(BackendEvent::Owner(OwnerEvent::Rejected { ticket }));
        };
        let current = self.current(&pending);
        match pending.method {
            // ClientEvent::Rejected is emitted before submitting a request frame.
            Method::ConversationStart => self.finish_draft_start(pending.scope.as_ref()?, None, current, true),
            Method::ConversationSelect if current
                || (!self.active && !self.closing && pending.visibility == self.visibility && pending.scope.is_none()) => {
                self.deferred_host_selection = true;
            }
            Method::ConversationSend => return self.finish_send(ticket, None, current, Some(SendFailure::ClientRejected)),
            Method::ConversationResume if current => {
                self.error = Some("resume not submitted");
            }
            Method::ConversationAbort => return Some(BackendEvent::StopFinished { outcome: StopOutcome::NotSent, current }),
            Method::QueueEdit => return Some(self.finish_queue_edit(ticket, None, current, true)),
            Method::QueueRemove | Method::QueueMove | Method::QueueSend => self.finish_queue_mutation(ticket, pending.method, None, current, true),
            Method::TrustGet if current && !self.trust_pending_for_project() => {
                self.fail_runtime_prerequisite(Method::TrustGet, "project trust read rejected");
            }
            Method::PolicyGet if current => {
                self.fail_runtime_prerequisite(Method::PolicyGet, "project policy read rejected");
            }
            Method::TrustSet if pending.scope.as_ref().is_some_and(|scope| scope.target.cwd == self.cwd) => {
                self.fail_runtime_prerequisite(Method::TrustSet, "trust approval was not sent");
            }
            Method::State => {
                if current && self.state_ticket == Some(ticket) { self.state_ticket = None; }
            }
            Method::BusinessRequest if current && self.mode_ticket.as_ref().is_some_and(|(t, _)| *t == ticket) => {
                self.mode_ticket = None;
            }
            Method::HistoryPage | Method::HistoryIndex => {
                let root = self.history_roots.remove(&ticket).unwrap_or(ticket);
                let current = self.history_current(&pending) && !pending.history_retired;
                if current {
                    if let Some(browser) = pending.scope.as_ref().and_then(|s| self.history.get_mut(&s.route))
                        .filter(|b| b.holds_work(ticket)) {
                        let discarded = browser.take_admission_failure(ticket);
                        self.drop_history(discarded);
                    }
                } else {
                    self.discard_history_work(&pending, ticket);
                }
                self.finish_retired_history(root, current);
                return pending.history_finished(root, false, current).or(Some(BackendEvent::Changed));
            }
            Method::Status if self.startup_project => {
                self.list_failed = true;
                self.error = Some("startup project lookup failed");
            }
            Method::Sessions if self.active && pending.visibility == self.visibility => {
                self.list_failed = true;
                self.error = Some("session list rejected");
            },
            _ if current => self.error = Some("workspace request rejected"),
            _ => {},
        }
        Some(BackendEvent::Changed)
    }

    fn mark_runtime_changed(&mut self) {
        let selected = self.selected.as_ref();
        if let Some(source) = &self.live {
            // Once a replacement is observed, a late setter stays retired even
            // if a subsequent failed State read clears the live identity.
            for flight in self.workbench_plan.values_mut() {
                if Some(&flight.scope) == selected && flight.backend != source.backend { flight.retired = true; }
            }
        }
        for pending in self.pending.values_mut().filter(|p| p.method == Method::State && p.scope.as_ref() == selected) {
            pending.runtime_changed = true;
        }
    }

    fn project_queue_info(&mut self, info: &Value) -> Option<u64> {
        let (scope, live) = (self.selected.as_ref()?, self.live.as_ref()?);
        self.queue.observe_info(&scope.target, &live.backend, info)
    }

    fn project_queue_event(&mut self, value: &Value) -> bool {
        if value["type"] != "queue_update" || !self.selected_on_host()
            || value["parentToolCallId"].as_str().is_some_and(|id| !id.is_empty()) { return false; }
        let scope = self.selected.as_ref().unwrap();
        let pinned = self.expected_resume_backend.as_deref()
            .or(self.live.as_ref().map(|source| source.backend.as_str()));
        // A push can race the receipt that first proves its producer, especially
        // Send's pre-invocation info. Stage it only while such a receipt is pending.
        let waiting_send = self.waiting_send();
        let may_stage = self.state_ticket.is_some() || self.resume_pending() || waiting_send;
        self.queue.observe_event(&scope.target, pinned, may_stage, waiting_send, value)
    }

    fn live_event(&mut self, value: &Value) -> bool {
        if !self.selected_on_host() || value["parentToolCallId"].as_str().is_some_and(|id| !id.is_empty()) { return false; }
        let event_type = value["type"].as_str();
        let lifecycle = match event_type {
            Some("agent_start") => Some(true),
            Some("agent_settled") => Some(false),
            _ => None,
        };
        let metadata = &value["_pionLive"];
        let Some(path) = metadata["sessionPath"].as_str().filter(|p| !p.contains('\0') && Path::new(p).is_absolute()) else { return false; };
        let Some(mut source) = live_source(metadata) else { return false; };
        source.lifecycle = lifecycle;
        let scope = self.selected.as_ref().unwrap();
        if metadata["cwd"].as_str() != Some(self.cwd.as_str()) || match scope.target.session_path.as_deref() {
            Some(expected) => path != expected,
            None => !self.waiting_send(),
        } { return false; }
        if self.live.as_ref().is_none_or(|old| old.backend != source.backend) {
            // The first Send can emit start/settled before its allocation or any
            // SessionInfo arrives. Retain only a lifecycle hint; no unpinned text.
            if let Some(running) = lifecycle {
                if self.early_lifecycle.as_ref().is_none_or(|(_, old, _)|
                    old.backend != source.backend || old.revision < source.revision) {
                    self.early_lifecycle = Some((path.to_owned(), source, running));
                    self.turn_history_refresh = TurnHistoryRefresh::Needed;
                    self.runtime_status = None;
                    self.invalidate_idle();
                    self.mark_runtime_changed();
                    self.refresh_state_now();
                }
            }
            return false;
        }
        if event_type == Some("entry_appended") && matches!(value["entry"]["type"].as_str(),
            Some("model_change" | "thinking_level_change")) {
            let old = self.live.as_mut().unwrap();
            if source.revision <= old.revision { return false; }
            old.revision = source.revision;
            // A model/level append leaves the same producer, mode and run intact.
            if !self.waiting_send() { self.request_status_sample(); }
            return true;
        }
        // Runtime compaction start/end and SDK boundary append packets are
        // invalidation hints only. The scoped settled page read owns the actual
        // marker, physical order and SDK ID, including when the RPC fails.
        let compaction_append = event_type == Some("entry_appended")
            && value["entry"]["type"].as_str() == Some("compaction");
        // Compaction/queue changes keep the pinned mode; Bridge.send owns
        // steering versus queueing through those transitions.
        if compaction_append || matches!(event_type, Some("compaction_start" | "compaction_end" | "queue_update")) {
            if self.live.as_ref().is_some_and(|old| source.revision < old.revision) { return false; }
            self.idle_confirmed = false;
            self.mark_runtime_changed();
            if event_type != Some("queue_update") { self.turn_history_refresh = TurnHistoryRefresh::Needed; }
            if event_type != Some("compaction_start") { self.refresh_state_now(); }
            return true;
        }
        if self.live.as_ref().is_some_and(|old| source.revision <= old.revision) { return false; }
        let projected = self.history.get_mut(&scope.route).and_then(|b|
            b.project_event(self.epoch, scope.revision, value, self.history_executor.is_some()).ok());
        if projected.is_some() || lifecycle.is_some() {
            // Only a live assistant body admitted by the projection can pulse
            // the meter. Hydration, thinking and tools never replay speech.
            if lifecycle.is_some() {
                self.last_reply_at = None;
            } else if event_type == Some("message_update") && projected.is_some_and(|out| out.projected > 0)
                && value["assistantMessageEvent"]["type"] == "text_delta"
                && value["assistantMessageEvent"]["delta"].as_str().is_some_and(|s| !s.is_empty())
            {
                self.last_reply_at = Some(std::time::Instant::now());
            }
            source.active = self.live.as_ref().is_some_and(|old| old.active);
            self.live = Some(source);
            if let Some(running) = lifecycle {
                self.streaming = Some(running);
                self.turn_history_refresh = TurnHistoryRefresh::Needed;
                self.idle_confirmed = false;
            }
            self.mark_runtime_changed();
            if lifecycle == Some(false) { self.refresh_state_now(); }
            return true;
        }
        false
    }

    fn same_runtime(&self, target: &ConversationTarget) -> bool {
        target.session_path.is_some() && self.selection().is_some_and(|scope| &scope.target == target)
    }

    fn finish_send(&mut self, ticket: u64, value: Option<Value>, current: bool, rejection: Option<SendFailure>) -> Option<BackendEvent> {
        let parked = self.parked_sends.remove(&ticket);
        let (route, receipt) = match parked {
            Some(value) => value,
            None => {
                let receipt = self.admission.attempt.as_ref().filter(|r| r.ticket == ticket && r.epoch == self.epoch)?.clone();
                (self.sending_route.clone()?, receipt)
            }
        };
        let failure = rejection.or_else(|| value.as_ref().and_then(|v| SendFailure::from_not_sent(&receipt, v)));
        let outcome = if failure.is_some() { SendOutcome::NotSent } else {
            value.as_ref().filter(|v| v["phase"] == "accepted" && v.get("command").is_none())
                .map_or(SendOutcome::Unknown, |v| receipt.outcome(v))
        };
        // The parent owns the current draft comparison, not this transport slot.
        if self.admission.attempt.as_ref().is_some_and(|active| active.ticket == ticket) {
            self.admission.finish(&receipt, self.epoch, &outcome, &receipt.draft);
            self.sending_route = None;
        }
        let mut allocation = AllocationFact::default();
        let mut allocated_backend = None;
        if let Some(target) = self.drafts.get_mut(&route) {
            if allocation.bind(target, &receipt, self.epoch, &outcome) {
                let target = target.clone();
                self.draft_modes.remove(&route);
                self.draft_starts.remove(&route);
                self.adopt_row(&route, target.clone());
                if self.route() == Some(route.as_str()) {
                    if current {
                        // G1 accepts the bound target at this same revision. Keep
                        // route, panel intent and sender identity; no reselect here.
                        self.bind_catalog_source_allocation(&route, &receipt, &target);
                        self.selected.as_mut().unwrap().target = target.clone();
                        allocated_backend = value.as_ref().and_then(|v| v["info"]["liveState"]["backendId"].as_str()).map(str::to_owned);
                        if let Err(error) = self.activate_history(&self.selected.clone().unwrap()) {
                            self.error = Some(error);
                        }
                        self.start_initial_history();
                    } else if self.available() {
                        // A→B→A registered a newer null intent. Rebind it explicitly.
                        if let Err(error) = self.activate(Some((route.clone(), target))) { self.error = Some(error); }
                    } else if let Some(scope) = &mut self.selected { scope.target = target; }
                }
            }
        }
        let affected = match &outcome {
            SendOutcome::Accepted(Some(target)) => target,
            _ => &receipt.target,
        };
        if current && matches!(outcome, SendOutcome::Accepted(_)) {
            if self.session_path().is_some() { self.turn_history_refresh = TurnHistoryRefresh::Needed; }
            // Send's pre-invocation SessionInfo is useful for projection/pinning
            // only. The next Send needs a new scoped state read after acceptance.
            if let Some(info) = value.as_ref().map(|value| &value["info"]).filter(|info| self.hydrate(info, false)) {
                let _ = self.project_queue_info(info);
            }
        } else if current && receipt.target.session_path.is_none() {
            self.early_lifecycle = None;
            self.queue.discard_staged();
        }
        if current || self.same_runtime(affected) {
            // Includes A→B→A: a fresh selection may have sampled before the old
            // send finished. Re-read without reviving the old display lease.
            self.refresh_state_now();
        }
        Some(BackendEvent::SendFinished { route, receipt, outcome, failure, current, allocated_backend })
    }

    fn adopt_row(&mut self, route: &str, target: ConversationTarget) {
        self.route_catalog_revision = self.route_catalog_revision.saturating_add(1);
        if let Some(row) = self.rows.iter_mut().find(|row| row.target == target) {
            // Discovery won the race. Use its label and retire the superseded route.
            let previous = std::mem::replace(&mut row.route, route.to_owned());
            if previous != route && self.selected.as_ref().is_none_or(|s| s.route != previous) {
                if let Some(retired) = self.history.remove(&previous) { self.drop_history(retired); }
            }
        } else {
            self.undiscovered.insert(route.to_owned());
            self.rows.insert(0, SessionRow { route: route.to_owned(), target, label: "新会话".into(), registered: false, mtime: None, total_tokens: None });
        }
    }
    #[cfg(test)]
    fn accept_list(&mut self, value: &Value) -> Result<(), &'static str> {
        self.accept_list_inner(value, false)
    }

    fn accept_list_inner(&mut self, value: &Value, sidebar_open_waiting: bool) -> Result<(), &'static str> {
        let mut rows = session_rows(value, &self.cwd).ok_or("invalid session list")?;
        if let Some(revision) = sidebar_revision(value) {
            if self.list_revision.is_some_and(|previous| revision < previous) { return Ok(()); }
            self.list_revision = Some(revision);
        }
        for row in &mut rows {
            if let Some((route, _)) = self.drafts.iter().find(|(_, target)| *target == &row.target) {
                row.route.clone_from(route);
            }
            self.undiscovered.remove(&row.route);
        }
        // Retain the allocation or scoped jump until discovery first observes it. A later
        // removal, or any positive same-path/different-ID result, retires it.
        for old in self.rows.iter().filter(|row| row.target.cwd == self.cwd) {
            if self.undiscovered.contains(&old.route)
                && !rows.iter().any(|r| r.target.session_path == old.target.session_path) {
                rows.push(old.clone());
            }
        }
        let selected_catalog_row_replaced = self.catalog_only.as_ref().is_some_and(|target|
            self.selection().is_some_and(|s| s.target == *target && s.target.cwd == self.cwd)
                && rows.iter().any(|row| row.target.session_path == target.session_path && row.target != *target));
        self.retain_catalog_only_row(&mut rows);
        rows.extend(self.rows.iter().filter(|row| row.target.cwd != self.cwd && !row.route.starts_with("pending:")).cloned());
        if let Some(row) = self.rows.iter().find(|row| row.route.starts_with("pending:")
            && self.route() == Some(row.route.as_str())
            && !rows.iter().any(|listed| listed.target.cwd == row.target.cwd && listed.target.session_path == row.target.session_path)) {
            rows.push(row.clone());
        }
        let identities: BTreeMap<_, _> = rows.iter().map(|row| (row.route.as_str(), &row.target)).collect();
        self.drafts.retain(|route, target| target.session_path.is_none()
            || identities.get(route.as_str()).copied() == Some(&*target));
        self.undiscovered.retain(|route| identities.contains_key(route.as_str()));
        let retired: Vec<_> = self.history.extract_if(.., |route, browser| identities.get(route.as_str())
            .and_then(|target| target.history_target()).as_ref() != Some(browser.target())).collect();
        if !retired.is_empty() { self.drop_history(retired); }
        let routes_changed = !self.listed || self.rows.iter().map(|r| (&r.route, &r.target, r.registered))
            .ne(rows.iter().map(|r| (&r.route, &r.target, r.registered)));
        if self.rows != rows { self.rows = rows; }
        if routes_changed { self.route_catalog_revision = self.route_catalog_revision.saturating_add(1); }
        self.listed = true;
        self.list_failed = false;
        self.error = None;
        if self.selected.as_ref().is_some_and(|s| self.rows.iter().any(|r| r.route == s.route && r.target == s.target)
            || (s.target.session_path.is_none() && self.drafts.get(&s.route) == Some(&s.target))) { return Ok(()); }
        if self.catalog_open.is_some() {
            // List discovery may update rows but must not silently take the
            // source lease while an explicit selection is being verified.
            if self.selected.is_some() { self.retire_catalog_open(true); }
            return Ok(());
        }
        if sidebar_open_waiting && self.selected.is_none() {
            // A blank source can be restored while an explicit click waits
            // for its select receipt. Do not replace it with a passive default.
            return Ok(());
        }
        if selected_catalog_row_replaced {
            self.activate(None)?;
            self.error = Some("目录中的会话身份已变更，请重新点选。");
            return Ok(());
        }
        if let Some(row) = self.rows.iter().find(|row| row.target.cwd == self.cwd) { self.activate(Some((row.route.clone(), row.target.clone()))) }
        else if self.selected.is_some() { self.activate(None) }
        else { Ok(()) }
    }
}

fn session_route(path: &str, id: &str) -> String { format!("session:{path}\0{id}") }

fn sidebar_revision(value: &Value) -> Option<u64> {
    let list = value.as_array().or_else(|| value["sessions"].as_array())?;
    let revision = list.first()?["sidebarRevision"].as_u64()?;
    list.iter().all(|row| row["sidebarRevision"].as_u64() == Some(revision)).then_some(revision)
}

// Adapted from the previous P3 workspace's exact session-list projection.
fn session_rows(value: &Value, cwd: &str) -> Option<Vec<SessionRow>> {
    let (list, scoped) = if let Some(list) = value.as_array() { (list, false) } else {
        if value["cwd"].as_str()? != cwd { return None; }
        (value["sessions"].as_array()?, true)
    };
    let mut seen = BTreeSet::new();
    let mut rows = Vec::with_capacity(list.len());
    for item in list {
        let path = item.get("path")?.as_str()?;
        let id = item.get("id")?.as_str()?;
        let target = ConversationTarget { cwd: cwd.to_owned(), session_path: Some(path.into()), session_id: Some(id.into()) };
        let belongs = match item.get("projectCwd") {
            None | Some(Value::Null) => scoped,
            Some(project) => project.as_str() == Some(cwd),
        };
        if !target.valid() || !Path::new(path).is_absolute() || !belongs || !seen.insert(path) { return None; }
        let name = match item.get("name") {
            None | Some(Value::Null) => None,
            Some(value) => Some(value.as_str()?),
        };
        let preview = item["preview"].as_str().filter(|preview| *preview != "(no messages)");
        let label = name.into_iter().chain(preview).find_map(session_label)
            .unwrap_or_else(|| "未命名会话".into());
        let registered = item["optimistic"].is_null() || item["optimistic"].as_bool() == Some(false);
        let mtime = item["mtime"].as_f64().filter(|n| n.is_finite());
        let total_tokens = item["totalTokens"].as_u64().filter(|n| *n <= 9_007_199_254_740_991);
        rows.push(SessionRow { route: session_route(path, id), label, target, registered, mtime, total_tokens });
    }
    Some(rows)
}

fn session_label(text: &str) -> Option<String> {
    let text = text.trim_matches(|c: char| c.is_whitespace() || c.is_control());
    (!text.is_empty()).then(|| text.chars().take(160).map(|c| if c.is_control() { ' ' } else { c }).collect())
}

fn trust_status(value: &Value, cwd: &str) -> TrustStatus {
    use TrustStatus::*;
    if value["cwd"].as_str() != Some(cwd) || value.get("error").is_some() { return Unavailable; }
    match (value["requiresTrust"].as_bool(), value["source"].as_str(), value["decision"].as_str()) {
        (Some(false), Some("not-required"), Some("trusted")) => Trusted,
        (Some(true), Some("default" | "saved" | "inherited"), Some("trusted")) => Trusted,
        (Some(true), Some("default" | "saved" | "inherited"), Some("untrusted"))
        | (Some(true), Some("default"), Some("ask")) => Untrusted,
        _ => Unavailable,
    }
}
fn positive_idle(value: &Value) -> bool {
    value["isStreaming"].as_bool() == Some(false) && value["isCompacting"].as_bool() == Some(false)
        && value["pendingMessageCount"].as_u64() == Some(0)
        && value["queuedMessages"]["steering"].as_array().is_some_and(Vec::is_empty)
        && value["queuedMessages"]["followUp"].as_array().is_some_and(Vec::is_empty)
        && value["queuedMessages"]["nativeFollowUpCount"].as_u64() == Some(0)
}
fn mode_receipt(value: &Value, scope: &Selection, ticket: u64, backend: &str) -> Option<pion_native_dev::p4_capabilities::ModeSnapshot> {
    if value["domain"] != "capabilities" || value["operation"] != "mode.get"
        || value["target"] != scope.target.wire(scope.revision) || value["intentRevision"].as_u64() != Some(ticket) { return None; }
    let snapshot = pion_native_dev::p4_capabilities::ModeSnapshot::parse(&value["payload"])?;
    (snapshot.backend_id == backend).then_some(snapshot)
}
fn live_source(metadata: &Value) -> Option<LiveSource> {
    let backend = metadata["backendId"].as_str().filter(|id| !id.is_empty())?;
    let revision = metadata["revision"].as_u64().filter(|v| *v <= SAFE_INTEGER)?;
    Some(LiveSource { backend: backend.to_owned(), revision, lifecycle: None, active: false })
}
fn resume_backend(scope: &Selection, value: &Value) -> Option<String> {
    let info = &value["info"];
    if scope.target.session_path.is_none() || value["target"] != scope.target.wire(scope.revision)
        || value["phase"] != "accepted" || !scope.target.matches_snapshot(info)
        || info["sessionId"].as_str() != scope.target.session_id.as_deref() { return None; }
    Some(live_source(&info["liveState"])?.backend)
}
fn stop_target_matches(scope: &Selection, value: &Value) -> bool {
    if *value == scope.target.wire(scope.revision) { return true; }
    // A stop admitted for the null intent can return its bound target before
    // that intent's Send response. The abort receipt does not adopt the path.
    if scope.target.session_path.is_some() { return false; }
    let (Some(path), Some(id)) = (value["sessionPath"].as_str(), value["sessionId"].as_str()) else { return false; };
    let actual = ConversationTarget { cwd: scope.target.cwd.clone(), session_path: Some(path.into()), session_id: Some(id.into()) };
    actual.valid() && Path::new(path).is_absolute() && *value == actual.wire(scope.revision)
}
fn policy_ready(value: &Value, cwd: &str) -> bool {
    value["cwd"].as_str() == Some(cwd) && matches!(value["source"].as_str(), Some("default" | "saved"))
        && value.get("error").is_none() && ["read", "write", "shell", "network", "external"].iter().all(|key|
            matches!(value["rules"][*key].as_str(), Some("allow" | "ask" | "deny")))
}

#[cfg(test)]
#[path = "backend_chat/history_load_tests.rs"]
mod history_load_tests;
#[cfg(test)]
#[path = "backend_chat/history_transport_tests.rs"]
mod history_transport_tests;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pending_target_discovery_keeps_the_bound_draft_route() {
        let (mut chat, _) = p4_plan_chat();
        chat.history_test_wire = Some(history_load_tests::TestWire::default());
        chat.select_pending_target("/work", "/sdk/pending.jsonl", &json!({
            "cwd":"/work", "sessionPath":"/sdk/pending.jsonl", "sessionId":"pending",
        })).unwrap();
        chat.admission.selected = true; // Positive select, before Sessions includes this target.
        assert!(chat.draft_selection_ready());
        let selected = chat.selection().unwrap().clone();
        let mut drafts = crate::backend_drafts::BackendDrafts::new(chat.epoch);
        drafts.set_selection(Some(&selected)).unwrap();
        let editor = DraftReceipt { revision:1, text:"keep my draft".into(), attachment_ids:vec![], reference_ids:vec![] };
        assert!(drafts.can_send(&selected, &editor));
        // An earlier catalog snapshot may still omit the scoped target.
        chat.accept_list(&json!([])).unwrap();
        assert_eq!(chat.selection(), Some(&selected));
        chat.accept_list(&json!([{"path":"/sdk/pending.jsonl", "id":"pending", "projectCwd":"/work"}])).unwrap();
        let listed = chat.selection().unwrap();
        drafts.set_selection(None).unwrap();
        assert_eq!(drafts.set_selection(Some(listed)), Ok(()), "discovery must reuse the bound editor route");
        assert_eq!(listed, &selected);
        assert!(drafts.can_send(listed, &editor));
        // Once discovered, actual removal still retires the row normally.
        chat.accept_list(&json!([])).unwrap();
        assert!(chat.selection().is_none());
    }

    #[test]
    fn releasing_selection_hold_before_owner_ready_keeps_the_latest_intent() {
        let (mut chat, scope) = p4_plan_chat();
        chat.hold_host_selection = true;
        chat.register_selection().unwrap();
        assert!(chat.deferred_host_selection);
        chat.set_draft_transaction_hold(false);
        assert!(chat.deferred_host_selection);
        assert_eq!(chat.selection(), Some(&scope));
        assert!(chat.pending.is_empty());
        assert!(chat.admission.attempt.is_none());
    }

    #[test]
    fn home_prepares_saved_selection_once_without_sending_or_restarting_a_live_session() {
        let (mut chat, scope) = p4_plan_chat();
        let wire = history_load_tests::TestWire::default();
        chat.history_test_wire = Some(wire.clone());
        chat.set_trust(TrustStatus::Trusted);
        chat.admission.policy_ready = true;
        chat.prepare_home_selection();
        assert!(!chat.advance_row_open() && wire.borrow().is_empty());

        chat.live = None;
        chat.runtime_mode = None;
        chat.prepare_home_selection();
        assert!(chat.advance_row_open());
        assert!(!chat.advance_row_open());
        let (method, params, _) = wire.borrow_mut().pop_front().unwrap();
        assert_eq!(method, Method::ConversationResume);
        assert_eq!(params, json!({"target":scope.target.wire(scope.revision)}));
        assert!(wire.borrow().is_empty());
    }

    #[test]
    fn migrated_destination_is_a_saved_session_in_the_new_project() {
        let (mut chat, source) = p4_plan_chat();
        chat.history_test_wire = Some(Default::default());
        let target = ConversationTarget { cwd: "/next".into(), session_path: Some("/sdk/moved.jsonl".into()), session_id: Some("a".into()) };
        let route = chat.workbench_session_route(&target).unwrap();
        let next = Selection { route: route.clone(), target: target.clone(), revision: source.revision + 1 };
        assert!(chat.reserve_workbench_selection(&source, next.revision));
        chat.commit_workbench_selection(&source, next).unwrap();
        assert_eq!(chat.cwd(), "/next");
        assert_eq!(chat.sidebar_route_target(&route), Some(&target));
        assert!(!chat.drafts.contains_key(&route));
    }

    #[test]
    fn explicit_row_open_before_owner_ready_retains_latest_selection_and_intent() {
        let (mut chat, scope) = p4_plan_chat();
        chat.rows = vec![SessionRow { route: scope.route.clone(), target: scope.target.clone(), label: "A".into(),
            registered: false, mtime: None, total_tokens: None }];
        chat.admission.selected = false;
        chat.open_session_row(&scope.route).unwrap();
        assert_eq!(chat.route(), Some(scope.route.as_str()));
        assert_eq!(chat.explicit_open, Some(chat.revision));
        assert!(chat.deferred_host_selection);
        assert!(chat.pending.is_empty());
        assert!(chat.admission.attempt.is_none());
        assert!(!chat.advance_row_open());
    }

    #[test]
    fn selection_admission_retains_only_undispatched_registration() {
        let (mut chat, scope) = p4_plan_chat();
        for reason in ["owner not ready", "owner request admission", "agent command admission failed"] {
            chat.finish_selection_registration(Err(reason)).unwrap();
            assert!(chat.deferred_host_selection);
            assert_eq!(chat.selection(), Some(&scope));
            assert!(chat.pending.is_empty());
            assert!(chat.admission.attempt.is_none());
        }
        chat.finish_selection_registration(Ok(10)).unwrap();
        assert!(!chat.deferred_host_selection);
        assert_eq!(chat.finish_selection_registration(Err("invalid selection")), Err("invalid selection"));
        assert!(!chat.deferred_host_selection);
    }

    #[test]
    fn ordinary_select_retains_only_exact_predispatch_busy() {
        for (reason, retired, expected) in [("operation-busy", false, true),
            ("operation-busy", true, false), ("operation-failed", false, false)] {
            let (mut chat, scope) = p4_plan_chat();
            chat.admission.selected = false;
            chat.pending.insert(10, Pending { method: Method::ConversationSelect, scope: Some(scope),
                visibility: chat.visibility, anchor: None, explicit_history: false, history_retired: false, runtime_changed: false });
            if retired { chat.activate(None).unwrap(); chat.deferred_host_selection = false; }
            chat.handle_event(OwnerEvent::Response(Response { connection_epoch: chat.epoch, ticket: 10,
                id: 10, method: Method::ConversationSelect, result: Err(reason.into()) }));
            assert_eq!(chat.deferred_host_selection, expected);
            assert!(chat.pending.is_empty());
        }
    }

    #[test]
    fn visibility_restore_before_owner_ready_restores_cold_history_without_row_open() {
        let (mut chat, scope) = p4_plan_chat();
        chat.set_active(false).unwrap();
        chat.set_active(true).unwrap();
        assert_eq!(chat.route(), Some(scope.route.as_str()));
        assert!(chat.deferred_host_selection);
        assert!(chat.history().is_some());
        assert!(chat.explicit_open.is_none());
        assert!(chat.pending.is_empty());
    }

    #[test]
    fn session_list_labels_prefer_saved_names_then_scalar_safe_user_previews() {
        let mut value = json!([
            {"id":"named", "path":"/sdk/named.jsonl", "projectCwd":"/work", "name":" BlenderMCP 中文🙂 ", "preview":"请检查这个场景🙂"},
            {"id":"unnamed", "path":"/sdk/unnamed.jsonl", "projectCwd":"/work", "preview":"请检查这个场景🙂"},
            {"id":"cleared", "path":"/sdk/cleared.jsonl", "projectCwd":"/work", "name":"  ", "preview":"  中文🙂\n检查 "},
            {"id":"empty", "path":"/sdk/empty.jsonl", "projectCwd":"/work", "preview":"(no messages)", "firstMessage":"ignored"}
        ]);
        let rows = session_rows(&value, "/work").unwrap();
        assert_eq!(rows.iter().map(|row| row.label.as_str()).collect::<Vec<_>>(),
            ["BlenderMCP 中文🙂", "请检查这个场景🙂", "中文🙂 检查", "未命名会话"]);
        let prefix = format!("{}🙂", "中".repeat(159));
        value[1]["name"] = json!(format!("{prefix}尾"));
        let renamed = session_rows(&value, "/work").unwrap();
        assert_eq!(renamed[1].label, prefix);
        assert_eq!(renamed[1].route, rows[1].route);
    }

    fn p4_plan_chat() -> (BackendChat, Selection) {
        let owner = Rc::new(RefCell::new(ReadOnlyOwner::new_interactive(1)));
        let mut chat = BackendChat::new(owner, "/work".into()).unwrap();
        let scope = Selection { route: "a".into(), revision: 3, target: ConversationTarget {
            cwd: "/work".into(), session_path: Some("/sdk/a.jsonl".into()), session_id: Some("a".into()),
        } };
        chat.revision = scope.revision;
        chat.selected = Some(scope.clone());
        chat.admission.selected = true;
        chat.live = Some(LiveSource { backend: "backend-1".into(), revision: 1, lifecycle: None, active: true });
        chat.runtime_mode = Some(ConversationMode::Build);
        chat.idle_confirmed = true;
        (chat, scope)
    }

    #[test]
    fn pinned_mode_receipt_admits_active_input_independently_of_idle() {
        let (mut chat, scope) = p4_plan_chat();
        chat.active = true;
        chat.idle_confirmed = false;
        chat.streaming = Some(true);
        chat.runtime_mode = None;
        let ticket = chat.next_ticket().unwrap();
        chat.mode_ticket = Some((ticket, "backend-1".into()));
        chat.pending.insert(ticket, Pending { method: Method::BusinessRequest, scope: Some(scope.clone()), visibility: chat.visibility,
            anchor: None, explicit_history: false, history_retired: false, runtime_changed: false });
        let response = Response { connection_epoch: chat.epoch, ticket, id: ticket, method: Method::BusinessRequest, result: Ok(json!({
            "domain":"capabilities", "operation":"mode.get", "intentRevision":ticket, "target":scope.target.wire(scope.revision),
            "payload":{"mode":"build", "backendId":"backend-1", "active":true, "yolo":false},
        })) };
        chat.handle_event(OwnerEvent::Response(response));
        assert_eq!(chat.verified_runtime_mode(), Some(ConversationMode::Build));
        assert!(!chat.idle_confirmed);
    }

    #[test]
    fn failed_state_read_keeps_the_selected_run_and_never_dispatches_the_queue() {
        let (mut chat, scope) = p4_plan_chat();
        chat.streaming = Some(true);
        chat.idle_confirmed = false;
        chat.turn_history_refresh = TurnHistoryRefresh::Needed;
        let status = json!({"nativeControls":{"active":true,"mode":"build"}});
        chat.runtime_status = RuntimeStatus::parse(&status);
        let queue = json!({"queuedMessages":{"queueScope":{"backendId":"backend-1","revision":4,
            "cwd":"/work","sessionPath":"/sdk/a.jsonl"}, "steering":[], "followUp":["queued"],
            "nativeFollowUpCount":0, "followUpRunIds":["run-1"]}});
        assert_eq!(chat.project_queue_info(&queue), Some(4));
        let pending = |visibility| Pending { method: Method::State, scope: Some(scope.clone()), visibility,
            anchor: None, explicit_history: false, history_retired: false, runtime_changed: false };
        let reply = |ticket, result| OwnerEvent::Response(Response { connection_epoch: 1, ticket,
            id: ticket, method: Method::State, result });

        let retired = chat.next_ticket().unwrap();
        let current = chat.next_ticket().unwrap();
        chat.state_ticket = Some(current);
        for ticket in [retired, current] { chat.pending.insert(ticket, pending(chat.visibility)); }
        assert!(chat.handle_event(reply(retired, Err("operation-failed".into()))).is_none());
        assert_eq!(chat.state_ticket, Some(current));
        assert!(chat.error().is_none());
        assert!(matches!(chat.handle_event(reply(current, Err("operation-failed".into()))), Some(BackendEvent::Changed)));
        assert_eq!(chat.error(), Some("session state read failed"));
        assert!(chat.state_ticket.is_none() && chat.pending.is_empty());
        // The dormant fixture exercises the same stop rule used after the host-selection gate.
        assert!(chat.stop_for_selection());
        assert_eq!(chat.live.as_ref().map(|source| (source.backend.as_str(), source.revision)), Some(("backend-1", 1)));
        assert_eq!(chat.runtime_status, RuntimeStatus::parse(&status));
        assert!(!chat.idle_confirmed && !chat.runtime_absent && !chat.turn_runtime_settled());
        assert!(matches!(chat.turn_history_refresh, TurnHistoryRefresh::Needed));
        assert_eq!(chat.queue.run_status("/sdk/a.jsonl", "backend-1", "run-1"), Some((4, true)));
        assert_eq!(chat.tickets.get(), current); // No retry, Send or QueueSend admission.
        assert!(!chat.mutation_pending());

        let next = chat.next_ticket().unwrap();
        chat.state_ticket = Some(next);
        chat.pending.insert(next, pending(chat.visibility));
        assert!(matches!(chat.handle_event(reply(next, Ok(Value::Null))), Some(BackendEvent::Changed)));
        assert!(chat.runtime_absent);
        assert!(chat.live.is_none() && chat.runtime_status.is_none());
        assert!(!chat.stop_for_selection());
        assert!(chat.error().is_none());
        assert_eq!(chat.tickets.get(), next);
    }

    #[test]
    fn failed_state_read_does_not_keep_running_flags_from_a_retired_backend() {
        for replacement in [None, Some("backend-2")] {
            let (mut chat, scope) = p4_plan_chat();
            chat.streaming = Some(true);
            chat.idle_confirmed = false;
            if let Some(backend) = replacement {
                chat.expected_resume_backend = Some(backend.into());
            } else {
                chat.live = None; // Runtime retirement can precede the scoped read.
            }
            let ticket = chat.next_ticket().unwrap();
            chat.state_ticket = Some(ticket);
            chat.pending.insert(ticket, Pending { method: Method::State, scope: Some(scope), visibility: chat.visibility,
                anchor: None, explicit_history: false, history_retired: false, runtime_changed: false });
            assert!(matches!(chat.handle_event(OwnerEvent::Response(Response { connection_epoch: 1, ticket,
                id: ticket, method: Method::State, result: Err("operation-failed".into()) })), Some(BackendEvent::Changed)));
            assert_eq!(chat.error(), Some(STATE_READ_FAILED));
            assert!(chat.state_ticket.is_none() && chat.pending.is_empty());
            assert_eq!(chat.expected_resume_backend.as_deref(), replacement);
            assert!(!chat.stop_for_selection() && !chat.runtime_absent && !chat.idle_confirmed);
            assert_eq!(chat.tickets.get(), ticket);
        }
    }

    #[test]
    fn startup_project_receipt_replaces_placeholder_without_opening_a_runtime() {
        let mut chat = BackendChat::new(Rc::new(RefCell::new(ReadOnlyOwner::new_interactive(1))), "/".into()).unwrap();
        chat.discover_startup_project();
        assert!(!chat.has_workspace());
        let pending = Pending { method: Method::Status, scope: None, visibility: 0, anchor: None,
            explicit_history: false, history_retired: false, runtime_changed: false };
        let response = Response { connection_epoch: 1, ticket: 1, id: 1, method: Method::Status,
            result: Ok(json!({"startupCwd": "/fixture/real-worktree"})) };
        assert!(matches!(chat.receive(pending, response, false), Some(BackendEvent::Changed)));
        assert!(chat.has_workspace());
        assert_eq!(chat.cwd(), "/fixture/real-worktree");
        assert!(!chat.advance_row_open());
        assert!(chat.selection().is_none());
    }

    #[test]
    fn p4_hidden_plan_receipt_adopts_mode_and_fences_old_samples_without_extra_state() {
        use pion_native_dev::business_wire::{BusinessPanelState, BusinessScope};
        let (mut chat, scope) = p4_plan_chat();
        let mut panel = BusinessPanelState::new("capabilities", chat.tickets());
        let view = BusinessScope { target: Some(scope.target.clone()), epoch: 1, selection: scope.revision, active: true };
        panel.set_scope(view.clone());
        let request = panel.request("plan.set", json!({"expectedBackendId":"backend-1","enabled":true})).unwrap();
        assert_eq!(chat.verified_runtime_mode(), Some(ConversationMode::Build));
        assert!(chat.workbench_request_admitted(&request));
        chat.state_ticket = Some(chat.next_ticket().unwrap());
        chat.mode_ticket = Some((chat.next_ticket().unwrap(), "backend-1".into()));
        for (ticket, method) in [(chat.state_ticket.unwrap(), Method::State), (chat.mode_ticket.as_ref().unwrap().0, Method::BusinessRequest)] {
            chat.pending.insert(ticket, Pending { method, scope: Some(scope.clone()), visibility: 0,
                anchor: None, explicit_history: false, history_retired: false, runtime_changed: false });
        }
        panel.set_scope(BusinessScope { active: false, ..view });
        assert_eq!(chat.verified_runtime_mode(), None);
        let ticket = request.ticket;
        let reply = Response { connection_epoch: 1, ticket, id: ticket, method: Method::BusinessRequest, result: Ok(json!({
            "domain":"capabilities", "operation":"plan.set", "intentRevision":ticket, "target":request.params["target"],
            "payload":{"mode":"plan","backendId":"backend-1","active":true,"yolo":false},
        })) };
        let display = panel.receive(&reply).unwrap();
        assert!(!display.current && !display.error);
        let issued = chat.tickets.get();
        assert!(matches!(chat.handle_event(OwnerEvent::Response(reply)), Some(BackendEvent::Changed)));
        assert_eq!(chat.tickets.get(), issued);
        assert!(chat.workbench_plan.is_empty());
        assert!(chat.idle_confirmed && chat.state_ticket.is_none() && chat.mode_ticket.is_none());
        assert_eq!(chat.runtime_mode, Some(ConversationMode::Plan));
        assert_eq!(chat.runtime_yolo, Some(false));
        for ticket in [issued - 1, issued] {
            let method = chat.pending[&ticket].method;
            let response = Response { connection_epoch: 1, ticket, id: ticket, method, result: Ok(json!({
                "domain":"capabilities", "operation":"mode.get", "intentRevision":ticket,
                "target":scope.target.wire(scope.revision), "payload":{"mode":"build","backendId":"backend-1"},
            })) };
            assert!(chat.handle_event(OwnerEvent::Response(response)).is_none());
        }
        assert_eq!(chat.verified_runtime_mode(), Some(ConversationMode::Plan));
        assert!(chat.pending.is_empty());
    }

    #[test]
    fn p4_plan_receipt_is_fenced_by_epoch_selection_and_backend() {
        for replacement in [false, true] {
            let (mut chat, scope) = p4_plan_chat();
            let ticket = chat.next_ticket().unwrap();
            let request = BusinessRequest { ticket, method: Method::BusinessRequest, params: json!({
                "domain":"capabilities", "operation":"plan.set", "intentRevision":ticket, "target":scope.target.wire(scope.revision),
                "args":{"expectedBackendId":"backend-1","enabled":true},
            }) };
            let reply = |connection_epoch, method| OwnerEvent::Response(Response { connection_epoch, ticket, id: ticket, method,
                result: Err("operation-failed".into()) });
            assert!(chat.workbench_request_admitted(&request));
            chat.handle_event(reply(2, Method::BusinessRequest));
            chat.handle_event(reply(1, Method::State));
            assert_eq!(chat.verified_runtime_mode(), None);
            if replacement {
                chat.live.as_mut().unwrap().backend = "backend-2".into();
                chat.mark_runtime_changed();
            } else {
                chat.revision = 5;
                chat.selected.as_mut().unwrap().revision = 5; // A → B → A, same target and backend.
            }
            assert_eq!(chat.verified_runtime_mode(), Some(ConversationMode::Build));
            assert!(chat.handle_event(reply(1, Method::BusinessRequest)).is_none());
            assert!(chat.workbench_plan.is_empty());
            assert_eq!(chat.tickets.get(), ticket);
            assert_eq!(chat.verified_runtime_mode(), Some(ConversationMode::Build));
            assert!(chat.idle_confirmed);
        }
    }

    #[test]
    fn retired_send_settlement_preserves_new_source_attempt_and_scoped_stop() {
        let mut chat = BackendChat::new(Rc::new(RefCell::new(ReadOnlyOwner::new_interactive(1))), "/work".into()).unwrap();
        let target = ConversationTarget { cwd: "/work".into(), session_path: Some("/sdk/a".into()), session_id: Some("a".into()) };
        let draft = DraftReceipt { revision: 1, text: "a".into(), attachment_ids: vec![], reference_ids: vec![] };
        let old = SendReceipt { ticket: 1, epoch: 1, selection: 1, target: target.clone(), draft: draft.clone() };
        chat.admission.attempt = Some(old);
        chat.sending_route = Some("a".into());
        chat.retire_display();
        let fresh = SendReceipt { ticket: 2, epoch: 1, selection: 2,
            target: ConversationTarget { session_path: Some("/sdk/b".into()), session_id: Some("b".into()), ..target.clone() }, draft };
        chat.selected = Some(Selection { route: "b".into(), revision: 2, target: fresh.target.clone() });
        chat.admission.attempt = Some(fresh.clone());
        chat.sending_route = Some("b".into());
        chat.streaming = Some(true);
        chat.pending.insert(3, Pending { method: Method::ConversationAbort,
            scope: Some(Selection { route: "a".into(), revision: 1, target }), visibility: 0,
            anchor: None, explicit_history: false, history_retired: false, runtime_changed: false });
        assert!(chat.stop_for_selection());
        assert!(chat.finish_send(1, None, false, None).is_some());
        assert_eq!(chat.admission.attempt.as_ref(), Some(&fresh));
        assert_eq!(chat.sending_route.as_deref(), Some("b"));
        assert!(chat.parked_sends.is_empty());
    }

    #[test]
    fn retired_allocation_remaps_list_without_navigating_or_clearing_other_drafts() {
        let owner = Rc::new(RefCell::new(ReadOnlyOwner::new_interactive(1)));
        let mut chat = BackendChat::new(owner, "/work".into()).unwrap();
        let route = "local-draft:1";
        let logical = ConversationTarget::new_session("/work".into());
        let actual = ConversationTarget { cwd: "/work".into(), session_path: Some("/sdk/a.jsonl".into()), session_id: Some("a".into()) };
        let draft = DraftReceipt { revision: 2, text: "hi".into(), attachment_ids: vec![], reference_ids: vec![] };
        let receipt = SendReceipt { ticket: 1, epoch: 1, selection: 1, target: logical.clone(), draft: draft.clone() };
        chat.drafts.insert(route.into(), logical.clone());
        chat.sending_route = Some(route.into());
        chat.admission.attempt = Some(receipt);
        chat.active = false;
        let other = Selection { route: "local-draft:2".into(), target: logical.clone(), revision: 2 };
        chat.drafts.insert(other.route.clone(), logical);
        chat.selected = Some(other.clone());
        let event = chat.finish_send(1, Some(json!({"phase":"accepted", "target":actual.wire(1), "info": {
            "sessionId":"a", "sessionFile":"/sdk/a.jsonl", "liveState":{"cwd":"/work", "sessionPath":"/sdk/a.jsonl", "backendId":"owned"}
        }})), false, None).unwrap();
        assert!(matches!(&event, BackendEvent::SendFinished { failure: None, .. }));
        assert!(event.accepts_draft(route, &draft));
        assert!(!event.accepts_draft(&other.route, &draft));
        assert!(!event.accepts_draft(route, &DraftReceipt { revision: 3, ..draft }));
        chat.accept_list(&json!([{"projectCwd":"/work", "path":"/sdk/a.jsonl", "id":"a",
            "messageCount":1, "timestamp":"2026-01-01", "name":"Actual"}])).unwrap();
        assert_eq!(chat.selection(), Some(&other));
        assert_eq!(chat.rows()[0].route, route);
        assert_eq!(chat.rows()[0].label, "Actual");
        chat.accept_list(&json!([])).unwrap();
        assert!(chat.rows().is_empty());
        assert!(!chat.drafts.contains_key(route));
    }

    #[test]
    fn send_failure_requires_exact_negative_receipt_or_local_rejection() {
        let owner = Rc::new(RefCell::new(ReadOnlyOwner::new_interactive(1)));
        let mut chat = BackendChat::new(owner, "/work".into()).unwrap();
        let scope = Selection { route: "draft".into(), target: ConversationTarget::new_session("/work".into()), revision: 2 };
        let receipt = SendReceipt { ticket: 1, epoch: 1, selection: 2, target: scope.target.clone(),
            draft: DraftReceipt { revision: 1, text: "hi".into(), attachment_ids: vec![], reference_ids: vec![] } };
        let target = scope.target.wire(2);
        let cases = [
            (Ok(json!({"target":target, "phase":"not-sent", "errorCode":"preparation-failed"})), Some(SendFailure::PreparationFailed)),
            (Ok(json!({"target":target, "phase":"not-sent", "errorCode":"project-untrusted"})), Some(SendFailure::ProjectUntrusted)),
            (Ok(json!({"target":target, "phase":"not-sent", "errorCode":"model-unavailable"})), Some(SendFailure::ModelUnavailable)),
            (Ok(json!({"target":target, "phase":"not-sent", "errorCode":"sdk-host-patch-required"})), Some(SendFailure::SdkHostPatchRequired)),
            (Ok(json!({"target":target, "phase":"not-sent", "errorCode":"scope-unverified"})), Some(SendFailure::ScopeUnverified)),
            (Ok(json!({"target":target, "phase":"not-sent", "errorCode":"operation-pending"})), Some(SendFailure::OperationPending)),
            (Ok(json!({"target":scope.target.wire(1), "phase":"not-sent", "errorCode":"project-untrusted"})), None),
            (Ok(json!({"target":null, "phase":"not-sent", "errorCode":"preparation-failed"})), None),
            (Ok(json!({"target":target, "phase":"not-sent", "errorCode":"project-untrusted", "command":null})), None),
            (Ok(json!({"target":target, "phase":"not-sent"})), None),
            (Ok(json!({"target":target, "phase":"not-sent", "errorCode":"native-command"})), None),
            (Ok(json!({"target":target, "phase":"not-sent", "errorCode":"dispatch-unknown"})), None),
            (Ok(json!({"target":target, "phase":"unknown", "errorCode":"model-unavailable"})), None),
            (Err("model-unavailable"), None),
            (Err("operation-failed"), None),
            (Err("operation-read-only"), None),
            (Err("operation-busy "), None),
            (Err("operation-busy"), Some(SendFailure::OperationPending)),
        ];
        let arm = |chat: &mut BackendChat| {
            chat.admission.attempt = Some(receipt.clone());
            chat.sending_route = Some(scope.route.clone());
            chat.pending.insert(1, Pending { method: Method::ConversationSend, scope: Some(scope.clone()),
                visibility: 0, anchor: None, explicit_history: false, history_retired: false, runtime_changed: false });
        };
        let mut wire = pion_native_dev::agent_wire::Session::new_interactive(1).unwrap();
        let hello = wire.hello().unwrap();
        wire.receive(&hello[4..]).unwrap();
        wire.receive(br#"{"kind":"desktop-selected","major":1,"minor":0,"families":["agent","control"]}"#).unwrap();
        wire.accept().unwrap();
        wire.receive(br#"{"kind":"ready","agentEnabled":true}"#).unwrap();
        for (result, expected) in cases {
            arm(&mut chat);
            let (id, _) = wire.request(Method::ConversationSend, json!({"target":target, "message":receipt.draft.text,
                "kind":"send", "mode":"build"}), receipt.ticket).unwrap();
            let frame = match result {
                Ok(value) => json!({"kind":"response", "id":id, "ok":true, "value":value}),
                Err(error) => json!({"kind":"response", "id":id, "ok":false, "error":error}),
            };
            let Incoming::Response(response) = wire.receive(&serde_json::to_vec(&frame).unwrap()).unwrap()
                else { panic!("expected G1 response") };
            let event = chat.handle_event(OwnerEvent::Response(response)).unwrap();
            assert!(!event.accepts_draft(&scope.route, &receipt.draft));
            let BackendEvent::SendFinished { outcome, failure, .. } = event else { panic!("expected send settlement"); };
            assert_eq!(failure, expected);
            assert_eq!(outcome, if expected.is_some() { SendOutcome::NotSent } else { SendOutcome::Unknown });
            assert!(chat.admission.attempt.is_none());
            assert!(chat.sending_route.is_none());
            assert!(!chat.mutation_pending());
        }
        arm(&mut chat);
        let busy = |connection_epoch, ticket, method| OwnerEvent::Response(Response { connection_epoch, ticket,
            id: 1, method, result: Err("operation-busy".into()) });
        assert!(chat.handle_event(busy(2, 1, Method::ConversationSend)).is_none());
        assert!(matches!(chat.handle_event(busy(1, 1, Method::ConversationAbort)), Some(BackendEvent::Owner(_))));
        assert!(matches!(chat.handle_event(busy(1, 2, Method::ConversationSend)), Some(BackendEvent::Owner(_))));
        assert!(chat.pending.contains_key(&1));
        assert!(matches!(chat.handle_event(OwnerEvent::Rejected { ticket: 2 }), Some(BackendEvent::Owner(_))));
        assert!(matches!(chat.handle_event(OwnerEvent::Rejected { ticket: 1 }), Some(BackendEvent::SendFinished {
            outcome: SendOutcome::NotSent, failure: Some(SendFailure::ClientRejected), ..
        })));
    }

    #[test]
    fn settled_stop_and_resume_failures_release_their_slots() {
        let scope = Selection { route: "a".into(), revision: 3, target: ConversationTarget {
            cwd: "/work".into(), session_path: Some("/sdk/a.jsonl".into()), session_id: Some("a".into()),
        } };
        for (code, unknown) in [("operation-busy", false), ("operation-failed", true)] {
            let owner = Rc::new(RefCell::new(ReadOnlyOwner::new_interactive(1)));
            let mut chat = BackendChat::new(owner, "/work".into()).unwrap();
            chat.selected = Some(scope.clone());
            chat.revision = scope.revision;
            chat.streaming = Some(true);
            for (ticket, method) in [(1, Method::ConversationAbort), (2, Method::ConversationResume)] {
                chat.pending.insert(ticket, Pending { method, scope: Some(scope.clone()), visibility: 0,
                    anchor: None, explicit_history: false, history_retired: false, runtime_changed: false });
                assert!(chat.mutation_pending());
                if method == Method::ConversationResume {
                    chat.arm_row_open();
                    assert!(chat.explicit_open.is_none(), "a repeat click while pending does not queue another Resume");
                }
                let event = chat.handle_event(OwnerEvent::Response(Response { connection_epoch: 1, ticket,
                    id: ticket, method, result: Err(code.into()) }));
                match method {
                    Method::ConversationAbort => {
                        let Some(BackendEvent::StopFinished { outcome, current: true }) = event else { panic!("expected stop settlement"); };
                        assert_eq!(outcome, if unknown { StopOutcome::Unknown } else { StopOutcome::NotSent });
                        assert_eq!(chat.streaming, Some(true)); // The reply makes no idle claim.
                    }
                    Method::ConversationResume => {
                        assert!(matches!(event, Some(BackendEvent::Changed)));
                        assert_eq!(chat.error(), Some(if unknown { "resume outcome unconfirmed" } else { "resume not submitted: backend busy" }));
                        assert!(!chat.runtime_absent);
                        assert!(chat.expected_resume_backend.is_none());
                        assert!(chat.explicit_open.is_none());
                        chat.arm_row_open();
                        assert_eq!(chat.explicit_open, Some(scope.revision));
                    }
                    _ => unreachable!(),
                }
                assert!(!chat.mutation_pending());
            }
            assert_eq!(chat.tickets.get(), 0); // Dormant owner: no follow-up request.
        }
    }

    #[test]
    fn gate_retry_respects_current_scope_and_preserves_confirmed_trust() {
        let owner = Rc::new(RefCell::new(ReadOnlyOwner::new_interactive(1)));
        let mut chat = BackendChat::new(owner, "/work".into()).unwrap();
        let scope = Selection { route: "draft".into(), target: ConversationTarget::new_session("/work".into()), revision: 2 };
        chat.selected = Some(scope.clone());
        chat.set_trust(TrustStatus::Untrusted);
        chat.admission.policy_ready = true;
        assert!(!chat.gates_retryable());
        chat.admission.policy_ready = false;
        assert!(chat.gates_retryable());
        assert!(!chat.gates_need_retry()); // Dormant owner has no confirmed host selection.
        let pending = |method, scope, visibility| Pending { method, scope, visibility,
            anchor: None, explicit_history: false, history_retired: false, runtime_changed: false };
        chat.pending.insert(1, pending(Method::PolicyGet, Some(Selection { revision: 1, ..scope.clone() }), 0));
        chat.pending.insert(2, pending(Method::PolicyGet, Some(scope.clone()), 1));
        assert!(chat.gates_retryable());
        chat.pending.insert(3, pending(Method::PolicyGet, Some(scope.clone()), 0));
        assert!(!chat.gates_retryable());
        assert_eq!(chat.read_missing_gates(), Ok(())); // Neither confirmed Trust nor pending Policy is reread.
        assert_eq!(chat.tickets.get(), 0);
        chat.pending.remove(&3);
        // Approval always captures a Selection. The write still owns its cwd
        // after that row/visibility retires, but an unrelated cwd has its own gates.
        let old_row = Selection { route: "previous".into(), revision: 1, ..scope.clone() };
        chat.pending.insert(4, pending(Method::TrustSet, Some(old_row), 1));
        assert!(!chat.gates_retryable());
        let other_project = Selection { target: ConversationTarget::new_session("/other".into()), ..scope };
        chat.pending.insert(4, pending(Method::TrustSet, Some(other_project), 0));
        assert!(chat.mutation_pending()); // The original writer still holds its lifecycle slot.
        assert!(chat.gates_retryable());
        assert!(chat.read_missing_gates().is_err()); // Only the missing Policy read reaches dormant admission.
        assert_eq!(chat.tickets.get(), 1);
        assert_eq!(chat.trust_status(), TrustStatus::Untrusted);
        assert!(!chat.policy_ready());
    }

    #[test]
    fn queue_resume_receipt_respects_epoch_and_selection_incarnation() {
        let owner = Rc::new(RefCell::new(ReadOnlyOwner::new_interactive(1)));
        let mut chat = BackendChat::new(owner, "/work".into()).unwrap();
        let scope = Selection { route: "a".into(), revision: 3, target: ConversationTarget {
            cwd: "/work".into(), session_path: Some("/sdk/a.jsonl".into()), session_id: Some("a".into()),
        } };
        let path = scope.target.session_path.as_deref().unwrap();
        let method = Method::ConversationResume;
        let reply = |epoch, ticket| OwnerEvent::Response(Response { connection_epoch: epoch, ticket,
            id: ticket, method, result: Ok(json!({"phase":"accepted", "target":scope.target.wire(scope.revision),
                "info":{"sessionFile":path, "sessionId":"a",
                    "liveState":{"cwd":"/work", "sessionPath":path, "backendId":"a", "revision":0},
                    "queuedMessages":{"queueScope":{"cwd":"/work", "sessionPath":path, "backendId":"a", "revision":1},
                        "steering":[], "followUp":[], "nativeFollowUpCount":0}}})) });
        let pending = || Pending { method, scope: Some(scope.clone()), visibility: 0,
            anchor: None, explicit_history: false, history_retired: false, runtime_changed: false };
        chat.selected = Some(scope.clone());
        chat.pending.insert(1, pending());
        assert!(chat.handle_event(reply(2, 1)).is_none());
        assert_eq!(chat.queue.lines(path, "a"), None);
        assert!(matches!(chat.handle_event(reply(1, 1)), Some(BackendEvent::Changed)));
        assert_eq!(chat.queue.lines(path, "a").unwrap().len(), 0);
        assert_eq!(chat.queue_lines(), None); // The dormant owner cannot publish.
        chat.retire_display();
        chat.selected = Some(Selection { revision: 5, ..scope.clone() }); // A → B → A
        chat.pending.insert(2, pending());
        chat.handle_event(reply(1, 2));
        assert_eq!(chat.queue.lines(path, "a"), None);
        assert_eq!(chat.tickets.get(), 0);
    }

    #[test]
    fn resume_receipt_must_match_identity_and_selection_before_pinning_backend() {
        let target = ConversationTarget { cwd: "/work".into(), session_path: Some("/sdk/a.jsonl".into()), session_id: Some("a".into()) };
        let scope = Selection { route: "a".into(), target, revision: 3 };
        let mut receipt = json!({"target": scope.target.wire(3), "phase":"accepted", "info": {
            "sessionId":"a", "sessionFile":"/sdk/a.jsonl",
            "liveState":{"cwd":"/work","sessionPath":"/sdk/a.jsonl","backendId":"instance","revision":1}
        }});
        assert_eq!(resume_backend(&scope, &receipt).as_deref(), Some("instance"));
        assert_eq!(resume_backend(&Selection { revision: 4, ..scope.clone() }, &receipt), None);
        receipt["info"]["sessionId"] = json!("different");
        assert_eq!(resume_backend(&scope, &receipt), None);
    }

    #[test]
    fn idle_requires_explicit_runtime_and_queue_flags() {
        let mut state = json!({"isStreaming":false,"isCompacting":false,"pendingMessageCount":0,
            "queuedMessages":{"steering":[],"followUp":[],"nativeFollowUpCount":0}});
        assert!(positive_idle(&state));
        assert!(!positive_idle(&Value::Null));
        assert!(!positive_idle(&json!({"isStreaming":false})));
        state["queuedMessages"]["followUp"] = json!(["pending"]);
        assert!(!positive_idle(&state));
    }

    #[test]
    fn transport_fault_retains_send_ticket_and_draft_until_actual_close() {
        let owner = Rc::new(RefCell::new(ReadOnlyOwner::new_interactive(1)));
        let mut chat = BackendChat::new(owner, "/work".into()).unwrap();
        let pending = |method| Pending { method, scope: None, visibility: 0, anchor: None,
            explicit_history: false, history_retired: false, runtime_changed: false };
        chat.pending.insert(1, pending(Method::State));
        assert!(!chat.mutation_pending());
        let receipt = SendReceipt { ticket: 2, epoch: 1, selection: 1,
            target: ConversationTarget::new_session("/work".into()), draft: DraftReceipt {
                revision: 5, text: "unsent or delivered".into(), attachment_ids: vec![], reference_ids: vec![],
            } };
        chat.admission.attempt = Some(receipt.clone());
        chat.sending_route = Some("draft".into());
        chat.pending.insert(receipt.ticket, pending(Method::ConversationSend));
        chat.handle_event(OwnerEvent::Fault { epoch: 1, code: "fault" });
        chat.handle_event(OwnerEvent::Closed { epoch: 2 });
        assert!(chat.mutation_pending());
        // Fault retires display ownership; the actual request and draft stay parked.
        assert!(chat.admission.attempt.is_none() && chat.sending_route.is_none());
        assert_eq!(chat.parked_sends.get(&receipt.ticket), Some(&("draft".into(), receipt.clone())));
        chat.handle_event(OwnerEvent::Closed { epoch: 1 });
        assert!(!chat.mutation_pending());
        assert!(chat.admission.attempt.is_none() && chat.sending_route.is_none() && chat.parked_sends.is_empty());
    }

    #[test]
    fn retiring_parked_local_route_preserves_current_selection_and_saved_routes() {
        let mut chat = BackendChat::new(Rc::new(RefCell::new(ReadOnlyOwner::new_interactive(1))), "/work".into()).unwrap();
        let route = "local-draft:12345678-1234-4abc-8def-1234567890ab";
        let current = Selection { route: "saved".into(), revision: 2, target: ConversationTarget {
            cwd: "/work".into(), session_path: Some("/sdk/saved.jsonl".into()), session_id: Some("saved".into()),
        }};
        chat.selected = Some(current.clone());
        chat.revision = current.revision;
        chat.drafts.insert(route.into(), ConversationTarget::new_session("/work".into()));
        chat.draft_modes.insert(route.into(), ConversationMode::Plan);
        assert!(!chat.retire_local_draft("/other", route));
        assert!(chat.retire_local_draft("/work", route));
        assert_eq!(chat.selection(), Some(&current));
        assert_eq!(chat.selection_revision(), current.revision);
        assert!(!chat.drafts.contains_key(route));
        assert!(!chat.draft_modes.contains_key(route));
        chat.drafts.insert(route.into(), current.target.clone());
        assert!(!chat.retire_local_draft("/work", route));
    }

    #[test]
    fn new_and_restored_drafts_seed_mode_before_selection_ack_and_keep_plan_on_return() {
        let owner = Rc::new(RefCell::new(ReadOnlyOwner::new_interactive(1)));
        let mut chat = BackendChat::new(owner, "/work".into()).unwrap();
        let fresh = "local-draft:00000000-0000-4000-8000-000000000001";
        let restored = "local-draft:00000000-0000-4000-8000-000000000002";
        let draft = ConversationTarget::new_session("/work".into());
        // Exercise the common activation path with host registration deferred.
        chat.set_draft_transaction_hold(true);
        chat.drafts.insert(fresh.into(), draft.clone());
        chat.activate(Some((fresh.into(), draft.clone()))).unwrap();
        assert_eq!(chat.current_mode(), Some(ConversationMode::Build));
        // Simulate the local result of an explicit /plan choice.
        chat.draft_modes.insert(fresh.into(), ConversationMode::Plan);
        chat.drafts.insert(restored.into(), draft.clone());
        chat.activate(Some((restored.into(), draft.clone()))).unwrap();
        assert_eq!(chat.current_mode(), Some(ConversationMode::Build));
        chat.activate(Some((fresh.into(), draft))).unwrap();
        assert_eq!(chat.current_mode(), Some(ConversationMode::Plan));
        assert!(!chat.can_send());
        assert_eq!(chat.tickets.get(), 0);
    }

    #[test]
    fn saved_session_never_uses_draft_mode_even_on_the_original_draft_route() {
        let owner = Rc::new(RefCell::new(ReadOnlyOwner::new_interactive(1)));
        let mut chat = BackendChat::new(owner, "/work".into()).unwrap();
        let route = "local-draft:00000000-0000-4000-8000-000000000001";
        let saved = ConversationTarget { cwd: "/work".into(), session_path: Some("/sdk/saved.jsonl".into()), session_id: Some("saved".into()) };
        chat.drafts.insert(route.into(), saved.clone());
        chat.draft_modes.insert(route.into(), ConversationMode::Build);
        chat.set_draft_transaction_hold(true);
        chat.activate(Some((route.into(), saved))).unwrap();
        assert_eq!(chat.current_mode(), None);
        assert!(!chat.can_send());
    }

    #[test]
    fn approval_requires_a_positive_untrusted_read() {
        let ask = json!({"cwd":"/work", "requiresTrust":true, "source":"default", "decision":"ask"});
        assert_eq!(trust_status(&ask, "/work"), TrustStatus::Untrusted);
        assert_eq!(trust_status(&ask, "/other"), TrustStatus::Unavailable);
        let mut failed = ask;
        failed["error"] = json!("read failed");
        assert_eq!(trust_status(&failed, "/work"), TrustStatus::Unavailable);
    }

    #[test]
    fn discovery_keeps_unseen_allocation_and_retires_a_replaced_identity() {
        let owner = Rc::new(RefCell::new(ReadOnlyOwner::new_interactive(1)));
        let mut chat = BackendChat::new(owner, "/work".into()).unwrap();
        let route = "local-draft:1";
        let target = ConversationTarget { cwd: "/work".into(), session_path: Some("/sdk/a.jsonl".into()), session_id: Some("a".into()) };
        chat.drafts.insert(route.into(), target.clone());
        chat.adopt_row(route, target.clone());
        chat.history.insert(route.into(), HistoryLive::new(target.history_target().unwrap(), 1, 1).unwrap());
        chat.selected = Some(Selection { route: route.into(), target, revision: 1 });
        chat.revision = 1;
        chat.accept_list(&json!([])).unwrap();
        assert!(chat.history().is_some());
        // The new row remains valid even if host registration/read admission fails.
        let _ = chat.accept_list(&json!({"cwd":"/work", "sessions":[{"path":"/sdk/a.jsonl", "id":"b"}]}));
        assert_eq!(chat.history().unwrap().target().session_id, "b");
        assert!(!chat.history.contains_key(route));
        assert!(!chat.drafts.contains_key(route));
    }
}
