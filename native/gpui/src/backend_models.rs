//! Session model and thinking picker with selection-scoped display.
//! The workspace supplies the confirmed selection,
//! owns visibility and the owner pump, and keeps this lane in its close barrier.
mod catalog;
mod display;

use std::{
    cell::{Cell, RefCell},
    path::Path,
    rc::Rc,
};

use pion_native_dev::{
    agent_wire::AgentMode,
    business_wire::{BusinessPanelState, BusinessRequest, BusinessScope},
    read_only_owner::{OwnerEvent, OwnerState, ReadOnlyOwner},
};
use serde_json::{Value, json};

use crate::{agent_wire::SAFE_INTEGER, backend_chat::Selection, backend_commands::CommandNavigation};
use catalog::{Apply, Choice, Page, identity};
pub(crate) use catalog::{ModelRuntimeStatus, model_identity, state_model_label};
#[cfg(test)]
use catalog::Model;

const STALE: &str = "模型选择控件已失效。";
const BUSY: &str = "正在等待上一次模型操作收口。";
const NOT_SENT: &str = "模型请求未发出。";
const APPLY_NOT_SENT: &str = "模型变更请求未发出。";
const READ_FAILED: &str = "模型元数据读取失败，请重试。";
const CATALOG_ONLY: &str = "会话模型暂不可用 · 仅浏览模型目录";
const NO_MODEL_RUNTIME: &str = "会话模型暂不可用";
const APPLY_FAILED: &str = "未取得模型变更结果。";
const MODEL_PARAMETER_NOT_APPLIED: &str = "模型命令未应用：没有唯一的精确匹配。";
const THINKING_PARAMETER_NOT_APPLIED: &str = "思考等级不在候选中。";

/// Forward the opaque token and action from the same `controls` entry. Row
/// indices are local to that projection and carry no authority on their own.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ModelAction {
    /// Internal lifetime marker in the Workspace projection; the drawer never renders it.
    Close,
    Refresh,
    Choose(usize),
    /// Display-only row. It must never stage a write.
    Current(usize),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum ModelSearchKind { Model, Thinking }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct ModelSearch {
    pub opening: u64,
    pub kind: ModelSearchKind,
}

/// Discrete positions in the latest runtime's order. `index` is the existing
/// ModelAction index; it need not equal the position on the scale.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct ThinkingScale {
    pub token: u64,
    pub snapshot: String,
    pub levels: Vec<(usize, String)>,
    pub current: Option<usize>,
    pub(crate) desired: Option<usize>,
    /// Ticket of the last setter with an actual SDK level readback.
    pub(crate) confirmed: Option<u64>,
}

enum ExactParameter {
    Action(ModelAction),
    Applying { backend: String, choice: Choice },
    Applied,
}

struct Display {
    selection: Selection,
    navigation: CommandNavigation,
    page: Option<Page>,
    // Unfinished paging from a requested snapshot; keep display indices stable
    // while the replacement pages in.
    loading: Option<Page>,
    runtime: Option<Rc<Page>>,
    // Last presented candidates and read values for this backend.
    shown: Option<Rc<Page>>,
    // Snapshot ID at the last change to the ordered, distinct slider stops.
    thinking_candidates: Option<(String, Vec<(usize, String)>)>,
    thinking_receipt: Option<u64>,
    // The selection and captured backend own this unsent choice across pages.
    queued: Option<Apply>,
    publish_incrementally: bool,
    notice: &'static str,
    reply_error: Option<String>,
    // A read owed to this opening, independent of Chat start/resume.
    snapshot_requested: bool,
    visibility_dirty: bool,
    folded: bool,
    exact_parameter_consumed: bool,
    exact_parameter: Option<ExactParameter>,
    search: Option<ModelSearch>,
    completed_search: Option<ModelSearch>,
    // A model-directory read already requested by the user may finish paging
    // while the thinking page is shown. Presentation never drives the read lane.
    catalog_requested: bool,
}

struct Runtime {
    selection: Selection,
    model_chosen: bool,
    // Optional, independently observed backend identity from Chat.
    observed: Option<String>,
    // Backend identity and values returned by the Models service.
    status: Option<(String, ModelRuntimeStatus)>,
}

enum Flight {
    // The first thinking-only read can also supply a Model opening's first page.
    Status,
    Snapshot,
    Page(usize),
    Apply(Apply),
}
impl Flight {
    fn reads(&self) -> bool { !matches!(self, Self::Apply(_)) }

    fn request(&self, display: &Display) -> Option<(&'static str, Value)> {
        Some(match self {
            Self::Status | Self::Snapshot => ("snapshot", json!({})),
            Self::Page(offset) => ("pageSnapshot", display.paging()?.page_args(*offset)),
            Self::Apply(apply) => apply.request(),
        })
    }

    fn accepts(&self, display: &Display, page: &Page) -> bool {
        match self {
            Self::Status | Self::Snapshot => page.offset == 0,
            Self::Page(offset) => display.paging().is_some_and(|old| {
                page.id == old.id && page.offset == *offset
                    && old.next_offset() == Some(*offset)
                    && page.backend == old.backend
                    && page.runtime_total == old.runtime_total && page.catalog_total == old.catalog_total
            }),
            Self::Apply(apply) => page.offset == 0 && page.backend.as_ref() == Some(&apply.backend),
        }
    }
}

fn picker_scope(epoch: u64, selection: &Selection) -> BusinessScope {
    BusinessScope { target: Some(selection.target.clone()), epoch, selection: selection.revision, active: true }
}

pub struct BackendModels {
    owner: Rc<RefCell<ReadOnlyOwner>>,
    epoch: u64,
    wire: BusinessPanelState,
    flight: Option<(BusinessRequest, Flight)>,
    // A current allocation may rehome the display while the original wire scope drains.
    flight_handoff: Option<String>,
    display: Option<Display>,
    runtime: Option<Runtime>,
    token: u64,
}
impl BackendModels {
    pub fn new(owner: Rc<RefCell<ReadOnlyOwner>>, tickets: Rc<Cell<u64>>) -> Self {
        let epoch = owner.borrow().connection_epoch();
        Self { owner, epoch, wire: BusinessPanelState::new("models", tickets), flight: None, flight_handoff: None,
            display: None, runtime: None, token: 0 }
    }

    pub fn pending(&self) -> bool { self.wire.busy() }

    /// Chat revisions are unique across routes in this owner, including the null-to-bound change.
    pub(crate) fn pending_at(&self, revision: u64) -> bool {
        self.flight.as_ref().is_some_and(|(request, _)| request.params["target"]["selectionRevision"].as_u64() == Some(revision))
    }

    /// Called only for a verified Send allocation or its confirmed journal renewal.
    /// Rehome matching data, leaving the original request envelope and pending slot intact.
    pub(crate) fn handoff_selection(&mut self, from: &Selection, to: &Selection, backend: &str, observed: Option<&str>) -> bool {
        let same_backend = |id: Option<&str>| id.is_none_or(|id| id == backend);
        let display = self.display.as_ref();
        let runtime = self.runtime.as_ref();
        if from.route != to.route || from.target.cwd != to.target.cwd || to.target.session_path.is_none()
            || !(if from.target.session_path.is_none() { from.revision == to.revision }
                else { from.target == to.target && from.revision < to.revision })
            || (display.is_none() && runtime.is_none()) || !same_backend(observed)
            || display.is_some_and(|d| &d.selection != from
                || [&d.runtime, &d.shown].iter().any(|page| !same_backend(page.as_ref().and_then(|p| p.backend.as_deref()))))
            || runtime.is_some_and(|r| &r.selection != from || !same_backend(r.observed.as_deref())
                || !same_backend(r.status.as_ref().map(|(id, _)| id.as_str())))
            || matches!(self.current_flight(), Some(Flight::Apply(apply)) if apply.backend != backend)
        { return false; }
        if let Some(runtime) = &mut self.runtime {
            runtime.selection.clone_from(to);
            runtime.observed = observed.map(str::to_owned);
        }
        let carrying_flight = self.current_flight().is_some();
        if let Some(display) = &mut self.display {
            display.selection.clone_from(to);
            display.queued = display.queued.take().filter(|choice| choice.backend == backend);
            if carrying_flight {
                self.flight_handoff = Some(backend.to_owned());
            } else {
                self.rebase_wire();
            }
        }
        true
    }

    fn rebase_wire(&mut self) {
        let Some(display) = &mut self.display else { return; };
        self.wire.set_scope(picker_scope(self.epoch, &display.selection));
        // Page cursors are owned by Node's original wire target; the shown rows stay put.
        display.snapshot_requested |= display.loading.take().is_some()
            || display.runtime.as_ref().is_some_and(|page| page.next_offset().is_some())
            || display.shown.as_ref().is_some_and(|page| page.backend.is_none());
    }

    /// A setter still owns its slot after its display retires. Reads are independent.
    pub(crate) fn apply_pending(&self) -> bool {
        matches!(&self.flight, Some((_, Flight::Apply(_))))
    }

    pub(crate) fn runtime_status(&self, selection: &Selection, observed: Option<&str>) -> Option<&ModelRuntimeStatus> {
        let (backend, status) = self.runtime.as_ref().filter(|r| &r.selection == selection)?.status.as_ref()?;
        observed.is_none_or(|id| id == backend).then_some(status)
    }

    pub(crate) fn show_model(&self, selection: &Selection) -> bool {
        selection.target.session_path.is_some()
            || self.runtime.as_ref().is_some_and(|r| &r.selection == selection && r.model_chosen)
    }

    pub(crate) fn choice_backend(&self, selection: &Selection) -> Option<&str> {
        self.display.as_ref().filter(|d| !d.folded && &d.selection == selection)?.shown.as_ref()?.backend.as_deref()
    }

    /// A real change of producer invalidates rows and unsent choices, while
    /// the original request still drains in the wire slot.
    pub(crate) fn observe_runtime(&mut self, current: Option<&Selection>, backend: Option<&str>) -> bool {
        let changed = self.observe_selection(current);
        let Some(selection) = current else { return changed; };
        let runtime = self.runtime.get_or_insert_with(|| Runtime { selection: selection.clone(), model_chosen: false, observed: None, status: None });
        if runtime.observed.as_deref() == backend { return changed; }
        runtime.observed = backend.map(str::to_owned);
        if backend.is_some() && (runtime.status.as_ref().is_some_and(|(id, _)| Some(id.as_str()) == backend)
            || self.flight_handoff.as_deref() == backend) {
            return true;
        }
        self.flight_handoff = None;
        runtime.status = None;
        runtime.model_chosen = false;
        if self.display.as_ref().is_some_and(|d| d.folded) { self.retire_display(); }
        if let Some(display) = self.display.as_mut() {
            display.snapshot_requested = true;
            display.loading = None;
            display.runtime = None;
            display.shown = None;
            display.thinking_candidates = None;
            display.queued = None;
            display.notice = "";
            display.reply_error = None;
            self.token = self.token.saturating_add(1);
            // Neither staged nor unresolved exact choices carry over to a new producer.
            display.exact_parameter = None;
            display.exact_parameter_consumed = true;
            let scope = self.wire.scope().clone();
            self.wire.set_scope(BusinessScope { active: false, ..scope });
            self.wire.set_scope(picker_scope(self.epoch, selection));
        }
        true
    }

    pub(crate) fn advance(&mut self, read_admitted: bool, write_admitted: bool) -> bool {
        if !(read_admitted || write_admitted) || self.ready().is_err() { return false; }
        let (flight, took_queued) = self.take_admitted_flight(read_admitted, write_admitted);
        if let Some(flight) = flight {
            let _ = self.dispatch(flight);
            return true;
        }
        took_queued
    }

    fn take_admitted_flight(&mut self, read_admitted: bool, write_admitted: bool) -> (Option<Flight>, bool) {
        if self.pending() { return (None, false); }
        let took_queued = write_admitted && self.display.as_ref().is_some_and(|d| d.queued.is_some());
        let write = if took_queued { self.take_queued_flight() } else { None };
        let next = write.or_else(|| if read_admitted { self.opening_read() } else { None });
        (next, took_queued)
    }

    pub(crate) fn provider_visibility_changed(&mut self) {
        if let Some(display) = self.display.as_mut() { display.visibility_dirty = true; }
    }

    fn opening_read(&self) -> Option<Flight> {
        let display = self.display.as_ref().filter(|d| !d.folded)?;
        if self.pending() { return None; }
        if display.snapshot_requested || display.visibility_dirty && display.catalog_requested {
            return Some(if display.catalog_requested { Flight::Snapshot } else { Flight::Status });
        }
        // Only an accepted prefix can schedule a continuation. A failed page
        // drops this cursor, leaving any shown candidates in place.
        Some(Flight::Page(display.loading.as_ref()?.next_offset()?))
    }

    fn current_flight(&self) -> Option<&Flight> {
        let (request, flight) = self.flight.as_ref()?;
        self.wire.can_dispatch(request).then_some(flight)
    }

    pub fn retire_display(&mut self) {
        self.display = None;
        self.flight_handoff = None;
        let mut scope = self.wire.scope().clone();
        scope.active = false;
        self.wire.set_scope(scope);
    }

    /// Fold the current opening and discard its unsent choice. Keep any
    /// same-scope read/setter and its verified data available for a quick reopen.
    pub(crate) fn close_picker(&mut self) {
        if self.current_flight().is_some() && let Some(display) = &mut self.display {
            display.folded = true;
            display.queued = None;
            display.search = None;
            display.completed_search = None;
            display.exact_parameter = None;
            display.snapshot_requested = false;
        } else {
            self.retire_display();
        }
    }

    /// Call only after the original owner's joined outcome (never a timeout).
    pub fn owner_joined(&mut self) {
        self.retire_display();
        self.wire.owner_closed(self.epoch);
        self.flight = None;
        self.runtime = None;
        self.epoch = 0;
    }

    /// Open the projection even when the lane is busy. Reuse same-scope data;
    /// any needed read waits for settlement. Workspace still owns action admission.
    pub fn open(&mut self, selection: &Selection, navigation: CommandNavigation) -> Result<(), &'static str> {
        self.ready()?;
        self.open_display(selection, navigation)
    }

    fn open_display(&mut self, selection: &Selection, navigation: CommandNavigation) -> Result<(), &'static str> {
        let target = &selection.target;
        if selection.route.is_empty() || !(1..=SAFE_INTEGER).contains(&selection.revision)
            || !target.valid() || !Path::new(&target.cwd).is_absolute()
            || target.session_path.as_deref().is_some_and(|p| !Path::new(p).is_absolute())
        {
            return Err(STALE);
        }
        self.observe_selection(Some(selection));
        if self.flight_handoff.is_none() { self.wire.set_scope(picker_scope(self.epoch, selection)); }
        if self.reuse_picker(selection, &navigation) { return Ok(()); }
        self.advance_token()?;
        let reading = self.current_flight().is_some_and(Flight::reads);
        let attaching_status = self.display.is_none() && matches!(self.current_flight(), Some(Flight::Status));
        let (kind, exact) = match &navigation {
            CommandNavigation::Model { provider_id } => (ModelSearchKind::Model, provider_id.is_some()),
            CommandNavigation::Thinking { level } => (ModelSearchKind::Thinking, level.is_some()),
        };
        let display = self.display.get_or_insert_with(|| Display {
            selection: selection.clone(), navigation: CommandNavigation::Model { provider_id: None },
            page: None, loading: None, runtime: None, shown: None, thinking_candidates: None, thinking_receipt: None,
            queued: None, publish_incrementally: false, notice: "", reply_error: None,
            snapshot_requested: false, visibility_dirty: false, folded: false,
            exact_parameter_consumed: false, exact_parameter: None, search: None,
            completed_search: None, catalog_requested: false,
        });
        display.navigation = navigation;
        // Exact /thinking uses the same snapshot and setter, without mounting a search editor.
        display.search = (kind != ModelSearchKind::Thinking || !exact).then_some(ModelSearch { opening: self.token, kind });
        display.completed_search = None;
        display.folded = false;
        display.exact_parameter_consumed = false;
        display.exact_parameter = None;
        if matches!(display.notice, MODEL_PARAMETER_NOT_APPLIED | THINKING_PARAMETER_NOT_APPLIED) {
            display.notice = "";
        }
        if kind == ModelSearchKind::Model { display.request_directory(); }
        let missing_exact_rows = exact && display.loading.is_none() && display.runtime.as_ref().is_none_or(|page|
            kind == ModelSearchKind::Model && page.backend.is_some() && page.models.len() != page.runtime_total);
        display.snapshot_requested |= attaching_status || (!reading && (display.shown.is_none() || missing_exact_rows));
        if display.shown.as_ref().is_some_and(|page| page.backend.is_none()) { display.exact_parameter_consumed = true; }
        // A retired flight still owns the lane; the pump reads after settlement.
        // An attached status can satisfy the read if its result verifies.
        self.dispatch_opening_read();
        Ok(())
    }

    fn dispatch_opening_read(&mut self) {
        if self.display.as_ref().is_some_and(|d| d.queued.is_none())
            && let Some(read) = self.opening_read()
        { let _ = self.dispatch(read); }
    }

    fn reusable_kind(&self, selection: &Selection, navigation: &CommandNavigation) -> Option<ModelSearchKind> {
        let kind = match navigation {
            CommandNavigation::Model { provider_id: None } => ModelSearchKind::Model,
            CommandNavigation::Thinking { level: None } => ModelSearchKind::Thinking,
            _ => return None,
        };
        let display = self.display.as_ref().filter(|d| &d.selection == selection)?;
        let search = display.search?;
        if matches!(display.navigation, CommandNavigation::Model { provider_id: Some(_) }
            | CommandNavigation::Thinking { level: Some(_) }) { return None; }
        // Explicit reopening can retry a failed first read. Verified cold
        // pages are reusable, just like runtime pages.
        if !display.snapshot_requested && !self.pending() && display.shown.is_none() { return None; }
        if search.kind == kind { Some(kind) } else { self.token.checked_add(1).map(|_| kind) }
    }

    /// Admission for the status button's local presentation path. Workspace
    /// still validates the rendered selection, route and all input gates.
    pub(crate) fn can_reuse_picker(&self, selection: &Selection, navigation: &CommandNavigation) -> bool {
        self.reusable_kind(selection, navigation).is_some()
    }

    /// Reproject without preparing a runtime or dispatching. If the requested
    /// directory is still missing, register a read for the admitted owner pump.
    pub(crate) fn reuse_picker(&mut self, selection: &Selection, navigation: &CommandNavigation) -> bool {
        let Some(kind) = self.reusable_kind(selection, navigation) else { return false; };
        let Some(display) = self.display.as_mut() else { return false; };
        if kind == ModelSearchKind::Model {
            display.request_directory();
            // A failed continuation may have retired its snapshot ID.
            // Only another explicit opening (or Refresh) retries it.
            if display.loading.is_none() && matches!(display.notice, READ_FAILED | NOT_SENT)
                && display.runtime.as_ref().is_some_and(|page| page.next_offset().is_some())
            { display.snapshot_requested = true; }
        }
        if display.search.is_some_and(|search| search.kind == kind) { return true; }
        let Some(token) = self.token.checked_add(1) else { return false; };
        self.token = token;
        display.navigation = match kind {
            ModelSearchKind::Model => CommandNavigation::Model { provider_id: None },
            ModelSearchKind::Thinking => CommandNavigation::Thinking { level: None },
        };
        // A different page gets a fresh input identity; an already adopted
        // choice still belongs to the same selection and backend.
        display.search = Some(ModelSearch { opening: token, kind });
        true
    }

    /// Workspace calls this after observing the current backend and processing
    /// model receipts, then forwards the returned pair to its normal activation
    /// path. A match is consumed before activation, including a current-value
    /// no-op; later pages, stream receipts and failed writes never replay it.
    pub(crate) fn take_exact_parameter_action(&mut self, selection: &Selection) -> Option<(u64, ModelAction)> {
        self.observe_selection(Some(selection));
        if self.pending() { return None; }
        self.ready().ok()?;
        let backend = self.choice_backend(selection)?.to_owned();
        let action = self.display.as_mut()?.take_exact_parameter_action(&backend)?;
        Some((self.token, action))
    }

    /// One positive receipt for the original automatic parameter action. The
    /// display owns its selection and retires this receipt on close/replacement.
    pub(crate) fn take_applied_parameter(&mut self, selection: &Selection) -> bool {
        self.observe_selection(Some(selection));
        let Some(display) = self.display.as_mut() else { return false; };
        if !matches!(display.exact_parameter, Some(ExactParameter::Applied)) { return false; }
        display.exact_parameter = None;
        true
    }

    pub fn act(&mut self, selection: &Selection, token: u64, action: ModelAction) -> Result<(), &'static str> {
        self.observe_selection(Some(selection));
        if token != self.token || self.display.as_ref().is_none_or(|d| d.folded) { return Err(STALE); }
        if action == ModelAction::Close {
            self.close_picker();
            return Ok(());
        }
        // A fresh draft's SDK default has no current marker. Selecting that
        // card confirms the existing value without issuing a redundant setter.
        let confirm_default = matches!(action, ModelAction::Choose(index) if !self.show_model(selection)
            && !self.apply_pending() && self.display.as_ref().is_some_and(|d| d.queued.is_none()
                && matches!(d.navigation, CommandNavigation::Model { .. })
                && d.choice(index, false).zip(d.shown.as_ref()).is_some_and(|(a, p)| a.confirmed_by(p))));
        if confirm_default || matches!(action, ModelAction::Current(_)) {
            let display = self.display.as_mut().ok_or(STALE)?;
            if matches!(display.navigation, CommandNavigation::Model { .. }) && let Some(runtime) = &mut self.runtime {
                runtime.model_chosen = true;
            }
            display.exact_parameter_consumed = true;
            if matches!(display.exact_parameter, Some(ExactParameter::Action(expected)) if expected == action) {
                display.exact_parameter = Some(ExactParameter::Applied);
                display.complete_search();
            } else if display.search.is_some_and(|s| s.kind == ModelSearchKind::Model) {
                display.complete_search();
            }
            return Ok(());
        }
        if action == ModelAction::Refresh && self.pending() { return Err(BUSY); }
        self.ready()?;
        let flight = self.stage_action(action)?;
        if let Some(flight) = self.defer_if_pending(flight) { self.dispatch(flight) } else { Ok(()) }
    }

    fn stage_action(&mut self, action: ModelAction) -> Result<Flight, &'static str> {
        let pending = self.pending();
        let display = self.display.as_mut().ok_or(STALE)?;
        let automatic = matches!(display.exact_parameter, Some(ExactParameter::Action(expected)) if expected == action);
        if !matches!(display.exact_parameter, Some(ExactParameter::Applied)) {
            display.exact_parameter = None;
        }
        Ok(match action {
            ModelAction::Close | ModelAction::Current(_) => return Err(STALE),
            ModelAction::Refresh => Flight::Snapshot,
            ModelAction::Choose(index) => {
                let apply = display.choice(index, automatic).ok_or(STALE)?;
                let read = if automatic { &display.runtime } else { &display.shown };
                if !pending && display.queued.is_none()
                    && read.as_ref().is_some_and(|page| apply.confirmed_by(page)) {
                    return Err(STALE);
                }
                display.exact_parameter_consumed = true;
                if automatic {
                    display.exact_parameter = Some(ExactParameter::Applying { backend: apply.backend.clone(), choice: apply.choice.clone() });
                }
                Flight::Apply(apply)
            }
        })
    }

    fn defer_if_pending(&mut self, flight: Flight) -> Option<Flight> {
        if !self.pending() {
            if matches!(flight, Flight::Apply(_)) { self.display.as_mut()?.queued = None; }
            return Some(flight);
        }
        if let Flight::Apply(apply) = flight {
            let already_called = matches!(self.current_flight(), Some(Flight::Apply(active)) if active == &apply);
            self.display.as_mut()?.queued = (!already_called).then_some(apply);
        }
        None
    }

    fn take_queued_flight(&mut self) -> Option<Flight> {
        if self.pending() { return None; }
        let display = self.display.as_mut()?;
        let apply = display.queued.take()?;
        // A failed refresh leaves the last verified values in the display.
        let latest = display.runtime.as_ref().or(display.shown.as_ref())?;
        if apply.confirmed_by(latest) {
            display.complete_model_choice(&apply);
            return None;
        }
        apply.still_available(latest).then_some(Flight::Apply(apply))
    }

    /// Feed the original owner's events in order, with the currently visible
    /// confirmed selection. A fault retires display; only a correlated result,
    /// pre-write rejection, or owner completion releases the transport lane.
    pub fn owner_event(&mut self, event: &OwnerEvent, current: Option<&Selection>) {
        self.observe_selection(current);
        self.receive_event(event);
        if !self.pending() && self.flight_handoff.take().is_some() { self.rebase_wire(); }
    }

    fn receive_event(&mut self, event: &OwnerEvent) {
        match event {
            OwnerEvent::Closed { epoch } if *epoch == self.epoch => self.owner_joined(),
            OwnerEvent::Fault { epoch, .. } if *epoch == self.epoch => {
                self.retire_display();
                self.runtime = None;
            }
            OwnerEvent::Rejected { ticket } if self.flight.as_ref().is_some_and(|(r, _)| r.ticket == *ticket) => {
                let current = self.current_flight().is_some();
                self.wire.rejected(*ticket);
                let Some((_, flight)) = self.flight.take() else { return; };
                if !current { return; }
                if self.display.as_ref().is_some_and(|d| d.folded) {
                    self.retire_display();
                } else if let Some(display) = &mut self.display {
                    display.request_not_sent(flight.reads());
                }
            }
            OwnerEvent::Response(response) => {
                let Some(reply) = self.wire.receive(response) else { return; };
                let Some((_, flight)) = self.flight.take() else { return; };
                if !reply.current { return; }
                if matches!(flight, Flight::Apply(_)) && reply.operation_completed() {
                    if let Some(display) = &mut self.display {
                        display.notice = "";
                        display.reply_error = None;
                        // No SDK values arrived; preserve rows, selection and slash draft.
                        if matches!(display.exact_parameter, Some(ExactParameter::Applying { .. })) {
                            display.exact_parameter = None;
                        }
                    }
                    return;
                }
                let handoff_backend = self.flight_handoff.clone();
                let folded = self.display.as_ref().is_some_and(|d| d.folded);
                let mut parked = if folded { self.display.take() } else { None };
                if folded { self.retire_display(); }
                let Some(display) = self.display.as_mut().or(parked.as_mut()) else { return; };
                let runtime = self.runtime.get_or_insert_with(|| Runtime {
                    selection: display.selection.clone(), model_chosen: false, observed: None, status: None,
                });
                let observed = runtime.observed.as_deref();
                // A cold page may carry directory rows, never a runtime confirmation.
                let cold_read = flight.reads() && runtime.status.is_none()
                    && display.shown.as_ref().is_none_or(|page| page.backend.is_none());
                let backend_matches = |page: &Page| match page.backend.as_deref() {
                    Some(id) => handoff_backend.as_deref().is_none_or(|expected| expected == id)
                        && observed.is_none_or(|expected| expected == id),
                    None => handoff_backend.is_none() || cold_read,
                };
                let mut page = (!reply.error).then(|| Page::parse(&reply.payload)).flatten()
                    .filter(|page| flight.accepts(display, page) && backend_matches(page));
                if let Flight::Apply(apply) = &flight {
                    // Node returns a snapshot. Consume the setter's own read
                    // values independently of optional catalog/pagination data.
                    let partial = (!reply.error && page.is_none()).then(|| {
                        let latest = display.runtime.as_deref().or(display.shown.as_deref())?;
                        apply.read_values(&reply.payload, latest)
                    }).flatten().filter(backend_matches);
                    if let Some(result) = page.as_ref().or(partial.as_ref()) {
                        if matches!(apply.choice, Choice::Model(_)) && apply.confirmed_by(result) {
                            runtime.model_chosen = true;
                        }
                        runtime.status = result.backend.as_ref().map(|id| (id.clone(), ModelRuntimeStatus::from_page(result)));
                        if folded { return; }
                        if matches!(apply.choice, Choice::Thinking(_)) && apply.has_read_value(&reply.payload) {
                            display.thinking_receipt = Some(response.ticket);
                        }
                        // Only an actual matching value may clear a slash draft.
                        if apply.confirmed_by(result) && (page.is_some() || apply.has_read_value(&reply.payload)) {
                            display.accept_parameter_apply(&flight);
                            display.complete_model_choice(apply);
                        }
                        if matches!(display.exact_parameter, Some(ExactParameter::Applied)) {
                            display.complete_search();
                        } else if matches!(display.exact_parameter, Some(ExactParameter::Applying { .. })) {
                            display.exact_parameter = None;
                        }
                        if let Some(runtime) = partial {
                            // Only the verified runtime fields advance; the partial
                            // receipt supplies no model rows or pagination cursor.
                            let snapshot = identity(&reply.payload["pagination"]["snapshotId"]).unwrap_or(&runtime.id);
                            display.publish_values(&runtime, snapshot);
                            display.runtime = Some(Rc::new(runtime));
                            display.snapshot_requested |= display.loading.take().is_some();
                            display.notice = "";
                            display.reply_error = None;
                            return;
                        }
                    }
                } else if let Some(page) = &page {
                    runtime.status = page.backend.as_ref().map(|id| (id.clone(), ModelRuntimeStatus::from_page(page)));
                }
                if folded { return; }
                if let Some(mut page) = page.take() {
                    display.snapshot_requested = false;
                    if display.shown.as_ref().is_some_and(|old| old.backend != page.backend) {
                        display.queued = None;
                        display.thinking_candidates = None;
                        display.exact_parameter_consumed = true;
                        self.token = self.token.saturating_add(1);
                    }
                    if page.backend.is_none() { display.exact_parameter_consumed = true; }
                    if matches!(flight, Flight::Page(_))
                        && let Some(old) = display.loading.take() {
                        let mut models = old.models;
                        models.append(&mut page.models);
                        page.models = models;
                    }
                    if !matches!(flight, Flight::Page(_)) {
                        display.publish_incrementally = display.shown.as_ref().is_none_or(|old| old.backend.is_none());
                    }
                    let next = display.catalog_requested.then(|| page.next_offset()).flatten();
                    let page = Rc::new(page);
                    display.runtime = Some(page.clone());
                    display.publish_page(&page, display.publish_incrementally || next.is_none());
                    display.loading = next.map(|_| (*page).clone());
                    // A successful continuation cannot acknowledge a failed setter.
                    if !flight.reads() || (next.is_none() && !matches!(display.notice, APPLY_FAILED | APPLY_NOT_SENT)) {
                        display.notice = "";
                        display.reply_error = None;
                    }
                } else {
                    if !flight.reads() { display.snapshot_requested |= display.loading.is_some(); }
                    display.loading = None;
                    if !matches!(display.exact_parameter, Some(ExactParameter::Applied)) { display.exact_parameter = None; }
                    display.notice = if flight.reads() { READ_FAILED } else { APPLY_FAILED };
                    display.reply_error = response.result.as_ref().err().cloned();
                }
            }
            _ => {}
        }
    }

    fn observe_selection(&mut self, current: Option<&Selection>) -> bool {
        let old_display = self.display.as_ref().is_some_and(|d| current != Some(&d.selection));
        let old_runtime = self.runtime.as_ref().is_some_and(|r| current != Some(&r.selection));
        if old_display || old_runtime { self.retire_display(); }
        if old_runtime { self.runtime = None; }
        old_display || old_runtime
    }

    fn advance_token(&mut self) -> Result<(), &'static str> {
        self.token = self.token.checked_add(1).ok_or(STALE)?;
        Ok(())
    }

    fn ready(&self) -> Result<(), &'static str> {
        let owner = self.owner.borrow();
        if self.epoch == 0 || owner.mode() != AgentMode::Interactive || owner.state() != OwnerState::Ready {
            return Err("模型选择需要已连接的交互式会话。");
        }
        Ok(())
    }

    fn dispatch(&mut self, flight: Flight) -> Result<(), &'static str> {
        let display = self.display.as_mut().ok_or(STALE)?;
        let (operation, args) = flight.request(display).ok_or(STALE)?;
        if matches!(flight, Flight::Snapshot | Flight::Status) {
            display.loading = None;
            display.runtime = None;
            display.snapshot_requested = false;
            display.visibility_dirty = false;
            if !matches!(display.exact_parameter, Some(ExactParameter::Applied)) { display.exact_parameter = None; }
        }
        let read = flight.reads();
        // A pre-write rejection leaves any existing paging cursor usable.
        if let Err(error) = self.send(flight, operation, args) {
            if let Some(display) = &mut self.display { display.request_not_sent(read); }
            return Err(error);
        }
        Ok(())
    }

    fn send(&mut self, flight: Flight, operation: &str, args: Value) -> Result<(), &'static str> {
        let request = self.wire.request(operation, args).ok_or(NOT_SENT)?;
        if !self.wire.can_dispatch(&request)
            || self.owner.borrow_mut().request(request.method, request.params.clone(), request.ticket).is_err()
        {
            self.wire.rejected(request.ticket);
            return Err(NOT_SENT);
        }
        self.flight = Some((request, flight));
        Ok(())
    }
}

#[cfg(test)]
mod tests;
