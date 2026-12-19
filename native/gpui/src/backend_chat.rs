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

mod queue_projection;
use queue_projection::QueueProjection;
mod queue_preview;
pub(crate) use queue_preview::QueueThumbnails;
mod queue_remove;
pub use queue_remove::QueueRemoveTarget;
use queue_remove::QueueMutation;
mod queue_edit;
pub use queue_edit::QueueEditRecovery;

mod history_live;
mod history_transport;
pub use history_live::{HistoryLive, HistoryUserImages};
mod tool_images;
mod tool_outputs;
pub(crate) use tool_outputs::{OutputDetail, ToolOutputSource};
mod status;
mod runtime_state;
mod display_recovery;
mod draft_start;
mod catalog_navigation;
mod session_rows;
mod selection;
mod history_load;
mod owner_events;
mod live;
pub(crate) use live::RunPhase;
pub(crate) use session_rows::session_route;
use session_rows::*;
pub(crate) use catalog_navigation::CatalogOpen;
use status::RuntimeStatus;
pub(crate) use status::SwitchPreview;
pub use tool_images::ToolImageSource;
use tool_images::ToolImages;

use crate::agent_wire::SAFE_INTEGER;
const STATE_READ_FAILED: &str = "session state read failed";

use crate::project_catalog::{CatalogReader, CatalogSession as SessionRow};

/// Local display only. One SDK entry can replace one provisional row per batch.
#[derive(Default)]
struct SendPreviews {
    rows: Vec<(u64, String)>,
    start: (u64, Option<u64>),
    matched: BTreeSet<String>,
    checked: Option<u64>,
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

struct LiveSource {
    backend: String,
    revision: u64,
    lifecycle: Option<bool>,
    phase: RunPhase,
    active: bool,
    compacting_since: Option<std::time::Instant>,
}

impl LiveSource {
    fn set_compacting(&mut self, compacting: bool) {
        if compacting { self.compacting_since.get_or_insert_with(std::time::Instant::now); }
        else { self.compacting_since = None; }
    }
}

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
    pub(crate) catalog: CatalogReader,
    listed: bool,
    list_failed: bool,
    list_revisions: BTreeMap<String, u64>,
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
    send_previews: SendPreviews,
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
        let cwd = pion_native_dev::native_paths::normalize_cwd(&cwd).ok_or("invalid workspace directory")?;
        let mut chat = Self::discovering(owner)?;
        chat.cwd = cwd;
        chat.startup_project = false;
        Ok(chat)
    }

    /// The host supplies the initial project via Status. No provisional path owns a workspace.
    pub fn discovering(owner: Rc<RefCell<ReadOnlyOwner>>) -> Result<Self, &'static str> {
        let (epoch, interactive) = {
            let owner = owner.borrow();
            (owner.connection_epoch(), owner.mode() == AgentMode::Interactive)
        };
        if epoch == 0 || (interactive && epoch > SAFE_INTEGER) { return Err("invalid workspace epoch"); }
        Ok(Self { owner, #[cfg(test)] history_test_wire: None,
            tickets: Rc::new(Cell::new(0)), epoch, cwd: String::new(), interactive,
            active: true, startup_project: true, explicit_open: None, catalog_open: None, catalog_only: None,
            closing: false, visibility: 0, revision: 0, selected: None,
            hold_host_selection: false, deferred_host_selection: false, catalog: CatalogReader::default(),
            listed: false, list_failed: false, list_revisions: BTreeMap::new(),
            running_paths: None, drafts: BTreeMap::new(),
            draft_modes: BTreeMap::new(), draft_starts: BTreeMap::new(), undiscovered: BTreeSet::new(), history: BTreeMap::new(), read_ahead: None, history_executor: None, history_async_executor: None, history_work: BTreeMap::new(), live_history_work: None, tool_images: ToolImages::default(), outputs: Default::default(),
            pending: BTreeMap::new(), history_roots: BTreeMap::new(),
            history_continuations: BTreeMap::new(), admission: Admission::default(), sending_route: None,
            send_previews: SendPreviews::default(), parked_sends: BTreeMap::new(),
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
    fn rows(&self) -> &[SessionRow] { self.catalog.rows(&self.cwd) }

    pub(crate) fn pending_row(&self, cwd: &str, path: &str) -> Option<&SessionRow> {
        self.catalog.by_path(cwd, path)
    }

    /// A foreign request can be opened without switching the workspace.
    /// This transient link is not a saved session of the current worktree.
    pub(crate) fn pending_alias(&self) -> Option<&Selection> {
        self.selection().filter(|s| s.route.starts_with("pending:"))
    }

    pub(crate) fn sidebar_running(&self) -> Option<std::rc::Rc<BTreeSet<String>>> {
        self.running_paths.clone().filter(|_| self.ready())
    }

    pub(crate) fn registered_session_route(&self, target: &ConversationTarget) -> Option<&str> {
        if !self.listed || target.cwd != self.cwd { return None; }
        self.catalog.session(target).filter(|row| row.registered).map(|row| row.route.as_str())
    }

    #[cfg(test)]
    pub(crate) fn registered_session_targets(&self) -> impl Iterator<Item = (&str, &ConversationTarget)> {
        self.rows().iter().filter(|row| self.listed && row.registered
            && row.target.history_target().is_some())
            .map(|row| (row.route.as_str(), &row.target))
    }

    pub(crate) fn row_history_available(&self) -> bool {
        self.listed && self.selected_on_host() && self.trusted()
            && self.selection().is_some_and(|selection| selection.target.cwd == self.cwd)
    }

    pub(crate) fn row_history_source(&self, cwd: &str, route: &str) -> Option<(&ConversationTarget, &str)> {
        if cwd != self.cwd || !self.row_history_available() { return None; }
        let mut rows = self.rows().iter().filter(|row| row.route == route && row.registered);
        let row = rows.next()?;
        (rows.next().is_none() && row.target.history_target().is_some()).then_some((&row.target, row.label.as_str()))
    }

    pub(crate) fn row_history_current(&self, target: &ConversationTarget) -> bool {
        self.row_history_available() && self.registered_session_route(target).is_some()
    }

    /// Exact route receipts, including allocated drafts that keep their original key.
    pub(crate) fn pending_routes(&self) -> impl Iterator<Item = (&str, &str, &str, &str)> {
        self.rows().iter().filter_map(|row| Some((row.target.cwd.as_str(), row.target.session_path.as_deref()?,
            row.route.as_str(), row.label.as_str())))
    }

    pub(crate) fn unread_history_ticket(&mut self, after: u64) -> Result<Option<u64>, &'static str> {
        if let Some(root) = self.pending.iter().filter(|(_, p)| p.method == Method::HistoryPage
            && self.history_current(p) && !p.history_retired).find_map(|(wire, _)| {
                let root = self.history_roots.get(wire).copied().unwrap_or(*wire);
                (root > after).then_some(root)
            }).or_else(|| self.history_continuations.iter().find_map(|(root, p)|
                (*root > after && self.history_current(p) && !p.history_retired).then_some(*root)))
            .or_else(|| self.history_work.values().find_map(|work| (work.root > after
                && self.history_current(&work.pending) && !work.pending.history_retired
                && work.pending.method == Method::HistoryPage).then_some(work.root))) {
            return Ok(Some(root));
        }
        // Warm selections bind their unread prefix to the measured refresh.
        // Starting Latest here would discard a manual reading window.
        if self.history().is_some_and(|h| h.loaded() && !h.is_complete_mode() && h.needs_source_refresh()) {
            return Ok(None);
        }
        self.request_history(HistoryAction::Latest, None, false).map(Some)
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
        let route = if cwd != self.cwd {
            format!("{prefix}:{cwd}\0{path}\0{id}")
        } else if let Some(row) = self.catalog.session(&target) {
            row.route.clone()
        } else {
            let route = session_route(path, id);
            self.undiscovered.insert(route.clone());
            self.catalog.put_session(SessionRow { route: route.clone(), label: label.into(), target: target.clone(),
                registered: false, mtime: None, tokens: None });
            route
        };
        self.activate(Some((route, target)))
    }
    pub fn listed(&self) -> bool { self.listed }
    pub fn history(&self) -> Option<&HistoryLive> {
        let scope = self.selection()?;
        let browser = self.history.get(&scope.route)?;
        let target = browser.target();
        (scope.target.cwd == target.cwd && scope.target.session_path.as_deref() == Some(&target.session_path)
            && scope.target.session_id.as_deref() == Some(&target.session_id)).then_some(browser)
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
    /// The visible slot belongs to the local row, even while its actions are paused.
    pub fn queue_row_is_local(&self, index: usize) -> bool {
        self.session_path().zip(self.queue_backend())
            .is_some_and(|(path, backend)| self.queue.row_identity(path, backend, index).is_some())
    }
    pub(crate) fn slash_mode_backend(&self) -> Option<(&str, u64)> {
        if !self.selected_on_host() { return None; }
        if self.session_path().is_none() { return self.prepared_mode_backend(); }
        let source = self.live.as_ref()?;
        Some((source.backend.as_str(), source.revision))
    }
    pub(crate) fn current_yolo(&self) -> Option<bool> {
        self.current_mode()?;
        self.status_yolo()
    }
    /// Draft intent is local; established sessions require a verified runtime mode.
    pub fn current_mode(&self) -> Option<ConversationMode> {
        if self.session_path().is_some() {
            return if self.selected_on_host() { self.verified_runtime_mode() } else { None };
        }
        if self.mode_change_pending() { return None; }
        self.draft_mode()
    }
    fn draft_mode(&self) -> Option<ConversationMode> {
        let scope = self.selection()?;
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
    /// Test observation of actual owner-wide tickets, including parked work.
    #[cfg(test)]
    pub fn mutation_pending(&self) -> bool {
        self.queue_remove_pending() || self.pending.values().any(|p| matches!(p.method,
            Method::ConversationStart | Method::ConversationSend | Method::ConversationResume | Method::ConversationAbort
                | Method::TrustSet | Method::QueueSend | Method::QueueRemove | Method::QueueMove | Method::QueueEdit))
    }

    // Match the host's per-runtime admission. Two unallocated UUID drafts
    // share a null wire target but have independent startup leases.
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
        let Some(backend) = params["args"]["expectedBackendId"].as_str().filter(|id| !id.is_empty()) else { return false; };
        let Some(scope) = self.selected.as_ref().filter(|s| params["target"] == s.target.wire(s.revision)
            && (s.target.session_path.is_some() || self.prepared_backend_id() == Some(backend))) else { return false; };
        self.workbench_plan.insert(request.ticket, PlanMutation { scope: scope.clone(), backend: backend.into(), params: params.clone(), retired: false });
        true
    }
    fn owns_plan_mutation(&self, flight: &PlanMutation) -> bool {
        !flight.retired && self.selected.as_ref() == Some(&flight.scope)
            && if flight.scope.target.session_path.is_none() { self.prepared_backend_id() == Some(&flight.backend) }
                else { self.live.as_ref().is_none_or(|source| source.backend == flight.backend) }
    }
    fn pending_mode_change(&self) -> Option<&PlanMutation> {
        self.workbench_plan.values().rev().find(|flight| self.owns_plan_mutation(flight))
    }
    fn mode_change_pending(&self) -> bool { self.pending_mode_change().is_some() }
    fn verified_runtime_mode(&self) -> Option<ConversationMode> {
        if self.mode_change_pending() { return None; }
        self.runtime_mode
    }
    fn finish_workbench_plan(&mut self, response: &Response) -> Option<BackendEvent> {
        let flight = self.workbench_plan.remove(&response.ticket)?;
        if !self.admission.selected || !self.owns_plan_mutation(&flight) { return None; }
        // Removing the flight ends the visual preview. Only a matching success
        // replaces the confirmed values underneath it.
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
        if !queue {
            self.reconcile_send_previews();
            if self.send_previews.rows.is_empty() {
                let history = self.history();
                self.send_previews = SendPreviews {
                    start: history.map_or((0, Some(0)), HistoryLive::publication_watermark),
                    checked: history.map(HistoryLive::display_revision),
                    ..Default::default()
                };
            }
            let text = if !draft.text.trim().is_empty() { draft.text.clone() }
                else if !draft.attachment_ids.is_empty() { format!("图片 × {}", draft.attachment_ids.len()) }
                else { format!("文件引用 × {}", draft.reference_ids.len()) };
            self.send_previews.rows.push((ticket, text));
        }
        let admitted = self.admission.begin(SendReceipt { ticket, epoch: self.epoch,
            selection: scope.revision, target: scope.target, draft });
        debug_assert!(admitted);
        self.sending_route = Some(scope.route);
        // A prepared draft keeps its switches if first Send is rejected.
        // Bound sessions resample idle and mode after the invocation.
        if self.session_path().is_some() { self.invalidate_idle(); }
        self.state_ticket = None;
        Ok(ticket)
    }
    pub fn stop(&mut self) -> Result<u64, &'static str> {
        if !self.can_stop() { return Err("stop unavailable"); }
        let scope = self.selection().unwrap();
        let params = json!({"target": scope.target.wire(scope.revision)});
        self.query(Method::ConversationAbort, params)
    }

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
    Some(LiveSource { backend: backend.to_owned(), revision, lifecycle: None, active: false,
        phase: RunPhase::parse(&metadata["activity"]), compacting_since: None })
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
mod history_load_tests;
#[cfg(test)]
mod history_transport_tests;

#[cfg(test)]
mod tests;
