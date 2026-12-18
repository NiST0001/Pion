//! Session model and thinking picker with selection-scoped display.
//! The workspace supplies the confirmed selection,
//! owns visibility and the owner pump, and keeps this lane in its close barrier.
use std::{
    cell::{Cell, RefCell},
    collections::{HashMap, HashSet},
    hash::Hash,
    path::Path,
    rc::Rc,
};

use pion_native_dev::{
    agent_wire::AgentMode,
    business_wire::{BusinessPanelState, BusinessRequest, BusinessScope},
    read_only_owner::{OwnerEvent, OwnerState, ReadOnlyOwner},
};
use serde_json::{Value, json};

use crate::{backend_chat::Selection, backend_commands::CommandNavigation};

use crate::agent_wire::SAFE_INTEGER;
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

#[derive(Clone, Debug, Eq)]
struct Model {
    provider: String,
    id: String,
    transport: String,
    name: Option<String>,
    visible: bool,
}

impl PartialEq for Model {
    fn eq(&self, other: &Self) -> bool {
        (&self.provider, &self.id, &self.transport) == (&other.provider, &other.id, &other.transport)
    }
}

impl Hash for Model {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        (&self.provider, &self.id, &self.transport).hash(state);
    }
}
impl Model {
    fn parse(value: &Value) -> Option<Self> {
        Some(Self {
            provider: identity(&value["provider"])?.into(),
            id: identity(&value["id"])?.into(),
            transport: identity(&value["transport"])?.into(),
            name: display_name(&value["name"]).map(str::to_owned),
            // Old or malformed UI metadata leaves the identity usable for commands.
            visible: value["visible"].as_bool() == Some(true),
        })
    }

    fn label(&self) -> String {
        format!("{}/{} · {}", self.provider, self.id, self.transport)
    }

    fn matches_parameter(&self, parameter: &str) -> bool {
        self.id == parameter || format!("{}/{}", self.provider, self.id) == parameter
    }
}

/// Compact text only. Selection, search and accessibility keep the full label.
pub(crate) fn model_identity(label: &str) -> &str {
    label.split_once(" · ").map_or(label, |(identity, _)| identity)
}

/// Parse the same exact identity carried by the existing runtime state GET.
pub(crate) fn state_model_label(value: &Value) -> Option<String> {
    Model::parse(value).map(|model| model.label())
}

#[derive(Clone, PartialEq, Eq)]
enum Choice {
    Model(Model),
    Thinking(String),
}
fn display_name(value: &Value) -> Option<&str> {
    let name = value.as_str()?;
    (!name.is_empty()).then_some(name)
}

// Session pages can carry verified display names from the first provider page.
// Global visibility and authentication stay in Settings → Providers.
fn provider_labels(value: &Value, stride: usize) -> Option<HashMap<String, String>> {
    let total = usize::try_from(value["pagination"]["providerTotal"].as_u64()?).ok()?;
    match value["providersAvailability"].as_str()? {
        "available" => (),
        "unavailable" if total == 0 => (),
        _ => return None,
    }
    let rows = value["providers"].as_array()?;
    if rows.len() != total.min(stride) { return None; }
    let mut labels = HashMap::with_capacity(rows.len());
    for value in rows {
        let name = display_name(&value["name"])?;
        if !(value["configured"].is_boolean() || value["configured"] == "unknown") { return None; }
        value["visible"].as_bool()?;
        if labels.insert(identity(&value["id"])?.into(), name.into()).is_some() { return None; }
    }
    Some(labels)
}

#[derive(PartialEq, Eq)]
struct Apply { backend: String, choice: Choice, model_opening: Option<ModelSearch> }
impl Apply {
    fn request(&self) -> (&'static str, Value) {
        match &self.choice {
            Choice::Model(model) => ("setModel", json!({"backendId": self.backend,
                "provider": model.provider, "id": model.id, "transport": model.transport})),
            Choice::Thinking(level) => ("setThinking", json!({"backendId": self.backend, "level": level})),
        }
    }

    fn confirmed_by(&self, page: &Page) -> bool {
        page.backend.as_ref() == Some(&self.backend) && match &self.choice {
            Choice::Model(model) => page.selected.as_ref() == Some(model),
            Choice::Thinking(level) => page.thinking.as_ref() == Some(level),
        }
    }

    fn still_available(&self, page: &Page) -> bool {
        page.backend.as_ref() == Some(&self.backend) && match &self.choice {
            Choice::Thinking(level) => page.levels.contains(level),
            Choice::Model(_) => true, // The existing setter checks the captured model identity.
        }
    }

    fn thinking_for(&self, backend: &str) -> Option<&str> {
        match &self.choice {
            Choice::Thinking(level) if self.backend == backend => Some(level),
            _ => None,
        }
    }

    fn has_read_value(&self, payload: &Value) -> bool {
        match &self.choice {
            Choice::Model(_) => Model::parse(&payload["selected"]).is_some(),
            Choice::Thinking(_) => identity(&payload["thinking"]).is_some(),
        }
    }

    fn read_values(&self, payload: &Value, latest: &Page) -> Option<Page> {
        if payload["backendId"].as_str() != Some(self.backend.as_str())
            || latest.backend.as_ref() != Some(&self.backend)
            || payload["pagination"].get("modelOffset").is_some_and(|v| v.as_u64() != Some(0))
        { return None; }
        let selected = Model::parse(&payload["selected"]);
        let thinking = identity(&payload["thinking"]);
        let levels = thinking_levels(&payload["thinkingLevels"]);
        // A bare null is not a readback. With a verified model or levels,
        // an explicit null can report an unknown current value.
        if selected.is_none() && thinking.is_none() && levels.is_none() { return None; }
        let mut result = latest.clone();
        if let Some(selected) = selected { result.selected = Some(selected); }
        if let Some(thinking) = thinking {
            result.thinking = Some(thinking.to_owned());
        } else if payload.get("thinking").is_some_and(Value::is_null) {
            result.thinking = None;
        }
        if let Some(levels) = levels { result.levels = levels; }
        Some(result)
    }
}

#[derive(Clone)]
struct Page {
    id: String,
    offset: usize,
    stride: usize,
    runtime_total: usize,
    catalog_total: usize,
    backend: Option<String>,
    models: Vec<Model>,
    levels: Vec<String>,
    selected: Option<Model>,
    thinking: Option<String>,
    provider_labels: HashMap<String, String>,
}
impl Page {
    fn parse(value: &Value) -> Option<Self> {
        let p = &value["pagination"];
        let id = identity(&p["snapshotId"])?.to_owned();
        let model_offset = model_count(&p["modelOffset"])?;
        if p["providerOffset"].as_u64()? != 0 { return None; }
        let total = model_count(&p["modelTotal"])?;
        let runtime_total = model_count(&p["runtimeModelTotal"])?;
        let catalog_total = model_count(&p["catalogModelTotal"])?;
        let subagent_total = model_count(&p["subagentModelTotal"])?;
        let stride = page_stride(value)?;
        if !p.get("provider")?.is_null()
            || (model_offset != 0 && model_offset >= total)
            || total != runtime_total.max(catalog_total).max(subagent_total)
        {
            return None;
        }
        let backend = match (value["availability"].as_str()?, value.get("backendId")?) {
            ("available", v) => Some(identity(v)?.to_owned()),
            ("unavailable", Value::Null) => None,
            _ => return None,
        };
        let runtime_models = rows(&value["models"], runtime_total, model_offset, stride)?;
        let catalog = match (value["catalogAvailability"].as_str()?, value.get("catalog")?) {
            ("available", c) if c["source"] == "fixed-sdk-builtin-and-models-json" => {
                Some(rows(&c["models"], catalog_total, model_offset, stride)?)
            }
            ("unavailable", Value::Null) if catalog_total == 0 => None,
            _ => return None,
        };
        let models = if backend.is_some() { runtime_models } else { catalog.unwrap_or_default() };
        if let Some(submodels) = value.get("subagentModels") {
            let rows = submodels.as_array()?;
            if rows.len() != subagent_total.saturating_sub(model_offset).min(stride)
                || rows.iter().any(|row| identity(&row["provider"]).is_none() || identity(&row["id"]).is_none()) { return None; }
        } else if subagent_total != 0 { return None; }
        let levels = thinking_levels(&value["thinkingLevels"])?;
        let selected = match value.get("selected")? {
            Value::Null => None,
            v => Some(Model::parse(v)?),
        };
        let thinking = match value.get("thinking")? {
            Value::Null => None,
            v => Some(identity(v)?.to_owned()),
        };
        if backend.is_none() && (runtime_total != 0 || !levels.is_empty() || selected.is_some() || thinking.is_some()) {
            return None;
        }
        let provider_labels = provider_labels(value, stride).unwrap_or_default();
        Some(Self { id, offset: model_offset, stride, runtime_total, catalog_total, backend, models, levels, selected, thinking, provider_labels })
    }

    fn supports_thinking_argument(&self, argument: &str) -> bool {
        self.levels.iter().filter(|level| *level == argument).count() == 1
    }

    fn page_args(&self, offset: usize) -> Value {
        json!({"snapshotId": self.id, "provider": null, "providerOffset": 0, "modelOffset": offset})
    }

    fn next_offset(&self) -> Option<usize> {
        let offset = self.offset.checked_add(self.stride)?;
        let total = if self.backend.is_some() { self.runtime_total } else { self.catalog_total };
        (offset < total).then_some(offset)
    }

    fn model_label(&self, model: &Model) -> String {
        let name = model.name.as_deref().unwrap_or(&model.id);
        let provider = self.provider_labels.get(&model.provider).map_or("", String::as_str);
        // Only the name is visible. Keep the full identity for search and accessibility.
        format!("{name}\0{} {provider}", model.label())
    }
}

fn model_count(value: &Value) -> Option<usize> {
    let n = value.as_u64()?;
    (n <= SAFE_INTEGER).then(|| usize::try_from(n).ok()).flatten()
}

fn page_stride(value: &Value) -> Option<usize> {
    let stride = usize::try_from(value["pagination"]["pageSize"].as_u64()?).ok()?;
    (stride > 0).then_some(stride)
}

fn rows(value: &Value, total: usize, offset: usize, stride: usize) -> Option<Vec<Model>> {
    let rows = value.as_array()?;
    if rows.len() != total.saturating_sub(offset).min(stride) { return None; }
    rows.iter().map(Model::parse).collect()
}

fn thinking_levels(value: &Value) -> Option<Vec<String>> {
    let levels = value.as_array()?;
    levels.iter().map(|v| identity(v).map(str::to_owned)).collect()
}

fn identity(value: &Value) -> Option<&str> {
    value.as_str().filter(|text| !text.is_empty())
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

impl Display {
    fn direct_thinking(&self) -> bool {
        self.search.is_none() && matches!(self.navigation, CommandNavigation::Thinking { level: Some(_) })
    }

    fn complete_model_choice(&mut self, apply: &Apply) {
        // Only the latest manual choice can close its own Model opening.
        if self.queued.is_none() && apply.model_opening.is_some() && apply.model_opening == self.search {
            self.complete_search();
        }
    }

    fn complete_search(&mut self) {
        if let Some(search) = self.search.take() {
            self.completed_search = Some(search);
        }
    }

    fn paging(&self) -> Option<&Page> {
        self.loading.as_ref().or(self.page.as_ref())
    }

    fn request_directory(&mut self) {
        if self.catalog_requested { return; }
        self.catalog_requested = true;
        // A Thinking snapshot already includes the first model page.
        if let Some(page) = self.runtime.as_ref().filter(|page| page.next_offset().is_some()) {
            self.loading = Some((**page).clone());
        }
    }

    fn request_not_sent(&mut self, read: bool) {
        self.notice = if read { NOT_SENT } else { APPLY_NOT_SENT };
        self.reply_error = None;
        if read {
            self.loading = None;
        }
        if !matches!(self.exact_parameter, Some(ExactParameter::Applied)) {
            self.exact_parameter = None;
        }
    }

    fn publish_page(&mut self, latest: &Rc<Page>, publish_models: bool) {
        if publish_models {
            let mut page = latest.as_ref().clone();
            if let Some(old) = self.page.take() {
                page.models = stable_rows(old.models, page.models);
                page.levels = stable_rows(old.levels, page.levels);
            }
            self.page = Some(page);
            self.shown = Some(latest.clone());
            self.refresh_thinking_candidates(&latest.id);
        } else {
            self.publish_values(latest, &latest.id);
        }
    }

    fn publish_values(&mut self, latest: &Page, snapshot: &str) {
        if let Some((page, shown)) = self.page.as_mut().zip(self.shown.as_mut())
            && shown.backend == latest.backend
            && (shown.selected != latest.selected || shown.thinking != latest.thinking || shown.levels != latest.levels)
        {
            // Current values are independent of replacement model rows.
            let shown = Rc::make_mut(shown);
            if shown.levels != latest.levels {
                page.levels = stable_rows(std::mem::take(&mut page.levels), latest.levels.clone());
                shown.levels.clone_from(&latest.levels);
            }
            shown.selected.clone_from(&latest.selected);
            shown.thinking.clone_from(&latest.thinking);
        }
        self.refresh_thinking_candidates(snapshot);
    }

    fn refresh_thinking_candidates(&mut self, snapshot: &str) {
        let Some((page, shown)) = self.page.as_ref().zip(self.shown.as_ref()) else { return; };
        let mut seen = HashSet::new();
        let levels: Vec<_> = shown.levels.iter().filter(|level| seen.insert(*level))
            .filter_map(|level| Some((page.levels.iter().position(|row| row == level)?, level.clone())))
            .collect();
        if levels.is_empty() {
            self.thinking_candidates = None;
        } else if self.thinking_candidates.as_ref().is_none_or(|(_, stops)| stops != &levels) {
            self.thinking_candidates = Some((snapshot.to_owned(), levels));
        }
    }

    fn choice(&self, index: usize, exact_parameter: bool) -> Option<Apply> {
        let page = self.page.as_ref()?;
        let source = if exact_parameter { self.runtime.as_ref()? } else { self.shown.as_ref()? };
        let choice = match self.navigation {
            CommandNavigation::Model { .. } => {
                let model = page.models.get(index)?;
                if !source.models.iter().any(|row| row == model && (exact_parameter || row.visible)) { return None; }
                Choice::Model(model.clone())
            }
            CommandNavigation::Thinking { .. } => {
                let level = page.levels.get(index)?;
                let available = if exact_parameter { source.levels.contains(level) } else {
                    self.thinking_candidates.as_ref()?.1.iter().any(|(row, _)| *row == index)
                };
                if !available { return None; }
                Choice::Thinking(level.clone())
            }
        };
        let model_opening = self.search.filter(|s| !exact_parameter && s.kind == ModelSearchKind::Model);
        Some(Apply { backend: source.backend.clone()?, choice, model_opening })
    }

    /// Resolve only against the latest complete authoritative runtime rows.
    /// Stable display rows may include retired models, so they only supply the
    /// final action index after an exact runtime match has been established.
    fn take_exact_parameter_action(&mut self, backend: &str) -> Option<ModelAction> {
        if self.exact_parameter_consumed || self.snapshot_requested {
            return None;
        }
        let runtime = self.runtime.as_ref()?;
        if runtime.backend.as_deref() != Some(backend) { return None; }
        if matches!(self.navigation, CommandNavigation::Model { .. })
            && (runtime.offset.checked_add(runtime.stride)? < runtime.runtime_total
                || runtime.models.len() != runtime.runtime_total)
        {
            return None;
        }
        self.exact_parameter_consumed = true;
        let page = self.page.as_ref()?;
        let action = match &self.navigation {
            CommandNavigation::Model { provider_id: Some(parameter) } => {
                // Neither the slash boundary nor the qualified spelling is unique by construction.
                let mut matches = runtime.models.iter().filter(|model| model.matches_parameter(parameter));
                let (Some(model), None) = (matches.next(), matches.next()) else {
                    self.notice = MODEL_PARAMETER_NOT_APPLIED;
                    return None;
                };
                let index = page.models.iter().position(|row| row == model)?;
                if runtime.selected.as_ref() == Some(model) { Some(ModelAction::Current(index)) }
                else { self.choice(index, true).map(|_| ModelAction::Choose(index)) }
            }
            CommandNavigation::Thinking { level: Some(parameter) } => {
                if !runtime.supports_thinking_argument(parameter) {
                    self.notice = THINKING_PARAMETER_NOT_APPLIED;
                    return None;
                }
                let index = page.levels.iter().position(|level| level == parameter)?;
                if runtime.thinking.as_ref() == Some(parameter) { Some(ModelAction::Current(index)) }
                else { self.choice(index, true).map(|_| ModelAction::Choose(index)) }
            }
            _ => None,
        }?;
        self.exact_parameter = Some(ExactParameter::Action(action));
        Some(action)
    }

    fn accept_parameter_apply(&mut self, flight: &Flight) {
        if let (Some(ExactParameter::Applying { backend, choice }), Flight::Apply(Apply {
            backend: accepted_backend, choice: accepted_choice, ..
        })) = (&self.exact_parameter, flight)
            && backend == accepted_backend && choice == accepted_choice
        {
            self.exact_parameter = Some(ExactParameter::Applied);
        }
    }

}

pub(crate) struct ModelRuntimeStatus {
    pub model: Option<String>,
    pub thinking: Option<String>,
    pub can_choose_thinking: bool,
    pub slash_levels: Vec<&'static str>,
}
impl ModelRuntimeStatus {
    fn from_page(page: &Page) -> Self {
        Self {
            model: page.selected.as_ref().map(Model::label),
            thinking: page.thinking.clone(),
            can_choose_thinking: page.selected.is_some() && page.levels.iter().any(|level| Some(level) != page.thinking.as_ref()),
            // Completion offers exactly the arguments accepted by the command, once per snapshot.
            slash_levels: crate::p4_models::THINKING_LEVELS.into_iter()
                .filter(|level| page.supports_thinking_argument(level)).collect(),
        }
    }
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

    pub(crate) fn search(&self) -> Option<ModelSearch> { self.display.as_ref()?.search }

    /// Positive exit for this exact opening, scoped just like the active search.
    /// Close, replacement and owner retirement discard both projections.
    pub(crate) fn completed_search(&self) -> Option<ModelSearch> { self.display.as_ref()?.completed_search }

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

    pub(crate) fn direct_thinking(&self) -> bool { self.display.as_ref().is_some_and(Display::direct_thinking) }

    pub(crate) fn thinking_command_error(&self) -> Option<&'static str> {
        let display = self.display.as_ref().filter(|d| d.direct_thinking())?;
        if self.pending() || display.snapshot_requested || display.exact_parameter.is_some() { return None; }
        match display.notice {
            NOT_SENT | APPLY_NOT_SENT | APPLY_FAILED | READ_FAILED | THINKING_PARAMETER_NOT_APPLIED => Some(display.notice),
            _ if display.shown.as_ref().is_some_and(|p| p.backend.is_none()) => Some(NO_MODEL_RUNTIME),
            _ if display.exact_parameter_consumed => Some("未确认目标思考等级，已保留命令。"),
            _ => None,
        }
    }

    pub(crate) fn thinking_scale(&self) -> Option<ThinkingScale> {
        let display = self.display.as_ref()?;
        if display.folded || display.direct_thinking() || !matches!(display.navigation, CommandNavigation::Thinking { .. }) { return None; }
        let shown = display.shown.as_ref()?;
        let backend = shown.backend.as_ref()?;
        let (snapshot, levels) = display.thinking_candidates.as_ref()?;
        let current = levels.iter().position(|(_, level)| shown.thinking.as_ref() == Some(level));
        let desired = display.queued.as_ref().and_then(|apply| apply.thinking_for(backend))
            .or_else(|| match self.current_flight() {
                Some(Flight::Apply(apply)) => apply.thinking_for(backend),
                _ => None,
            }).and_then(|wanted| levels.iter().position(|(_, level)| level == wanted));
        Some(ThinkingScale { token: self.token, snapshot: snapshot.clone(), levels: levels.clone(), current, desired, confirmed: display.thinking_receipt })
    }

    pub(crate) fn choices_enabled(&self) -> bool {
        self.display.as_ref().filter(|d| !d.folded).and_then(|d| d.shown.as_ref()).is_some_and(|page| page.backend.is_some())
    }

    pub fn controls(&self) -> Option<(String, Vec<(u64, ModelAction, String)>)> {
        let display = self.display.as_ref()?;
        if display.folded || display.direct_thinking() || display.completed_search.is_some() { return None; }
        let title = match &display.navigation {
            CommandNavigation::Model { .. } if display.shown.as_ref().is_some_and(|page| page.backend.is_none()) => "本地模型目录 · 只读",
            CommandNavigation::Model { .. } => "选择会话模型",
            CommandNavigation::Thinking { .. } => "选择思考等级",
        };
        let problem = match display.notice {
            MODEL_PARAMETER_NOT_APPLIED => Some("未找到唯一匹配的模型"),
            THINKING_PARAMETER_NOT_APPLIED => Some("此思考等级不可用"),
            NOT_SENT | APPLY_NOT_SENT | READ_FAILED | APPLY_FAILED => Some(display.notice),
            _ => None,
        };
        let mut actions = Vec::new();
        let mut add = |action, label| actions.push((self.token, action, label));
        add(ModelAction::Close, String::new());
        if matches!(display.navigation, CommandNavigation::Model { .. }) {
            add(ModelAction::Refresh, "刷新".into());
        }
        if let Some((page, shown)) = display.page.as_ref().zip(display.shown.as_ref()) {
            match &display.navigation {
                CommandNavigation::Model { .. } => {
                    let visible: HashSet<_> = shown.models.iter().filter(|model| model.visible).collect();
                    let can_replace = display.queued.is_some() || matches!(self.current_flight(), Some(Flight::Apply(Apply {
                        choice: Choice::Model(_), ..
                    })));
                    for (index, model) in page.models.iter().enumerate() {
                        let Some(&model) = visible.get(model) else { continue; };
                        let action = if !can_replace && self.show_model(&display.selection) && shown.selected.as_ref() == Some(model) { ModelAction::Current(index) }
                            else { ModelAction::Choose(index) };
                        add(action, shown.model_label(model));
                    }
                }
                CommandNavigation::Thinking { .. } => {
                    if let Some(scale) = self.thinking_scale() {
                        for (position, (index, level)) in scale.levels.into_iter().enumerate() {
                            let action = if scale.desired.is_none() && scale.current == Some(position) { ModelAction::Current(index) }
                                else { ModelAction::Choose(index) };
                            add(action, level);
                        }
                    }
                }
            }
        }
        let mut text = title.to_owned();
        let availability = display.shown.as_ref().filter(|page| page.backend.is_none())
            .and_then(|page| matches!(display.navigation, CommandNavigation::Model { .. })
                .then_some(if page.catalog_total > 0 { CATALOG_ONLY } else { NO_MODEL_RUNTIME }));
        if let Some(detail) = problem.or(availability) {
            text.push('\n');
            text.push_str(detail);
        }
        Some((text, actions))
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

fn stable_rows<T: Clone + Eq + Hash>(mut previous: Vec<T>, latest: Vec<T>) -> Vec<T> {
    let mut seen: HashSet<T> = previous.iter().cloned().collect();
    previous.extend(latest.into_iter().filter(|row| seen.insert(row.clone())));
    previous
}

#[cfg(test)]
mod tests;
