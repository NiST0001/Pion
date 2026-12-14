//! Session model and thinking picker with selection-scoped display.
//! The workspace supplies the confirmed selection,
//! owns visibility and the owner pump, and keeps this lane in its close barrier.
use std::{
    cell::{Cell, RefCell},
    collections::HashSet,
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

const SAFE_INTEGER: u64 = 9_007_199_254_740_991;
const STALE: &str = "模型选择控件已失效。";
const BUSY: &str = "正在等待上一次模型操作收口。";
const NOT_SENT: &str = "模型请求未发出。";
const APPLY_NOT_SENT: &str = "模型变更请求未发出。";
const READ_FAILED: &str = "模型元数据读取失败，可手动刷新。";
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
#[derive(Clone)]
struct Provider {
    id: String,
    name: String,
}
impl Provider {
    fn parse(value: &Value) -> Option<Self> {
        let name = display_name(&value["name"])?;
        if !(value["configured"].is_boolean() || value["configured"] == "unknown") { return None; }
        value["visible"].as_bool()?;
        Some(Self { id: identity(&value["id"])?.into(), name: name.into() })
    }
}

fn display_name(value: &Value) -> Option<&str> {
    let name = value.as_str()?;
    (!name.is_empty()).then_some(name)
}

// Session pages can carry verified display names from the first provider page.
// Global visibility and authentication stay in Settings → Providers.
fn provider_labels(value: &Value, stride: usize) -> Option<Vec<Provider>> {
    let total = usize::try_from(value["pagination"]["providerTotal"].as_u64()?).ok()?;
    match value["providersAvailability"].as_str()? {
        "available" => (),
        "unavailable" if total == 0 => (),
        _ => return None,
    }
    let rows = value["providers"].as_array()?;
    if rows.len() != total.min(stride) { return None; }
    let rows = rows.iter().map(Provider::parse).collect::<Option<Vec<_>>>()?;
    (rows.iter().map(|row| &row.id).collect::<HashSet<_>>().len() == rows.len()).then_some(rows)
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
    provider_labels: Vec<Provider>,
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
        let provider = self.provider_labels.iter().find(|provider| provider.id == model.provider)
            .map_or("", |provider| provider.name.as_str());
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
                if runtime.levels.iter().filter(|level| *level == parameter).count() != 1 {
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
    levels: Vec<String>,
}
impl ModelRuntimeStatus {
    pub(crate) fn can_choose_thinking(&self) -> bool {
        self.model.is_some() && self.levels.iter().any(|level| Some(level) != self.thinking.as_ref())
    }

    fn from_page(page: &Page) -> Self {
        Self { model: page.selected.as_ref().map(Model::label),
            thinking: page.thinking.clone(), levels: page.levels.clone() }
    }
}

struct Runtime {
    selection: Selection,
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

    pub(crate) fn choice_backend(&self, selection: &Selection) -> Option<&str> {
        self.display.as_ref().filter(|d| !d.folded && &d.selection == selection)?.shown.as_ref()?.backend.as_deref()
    }

    /// A real change of producer invalidates rows and unsent choices, while
    /// the original request still drains in the wire slot.
    pub(crate) fn observe_runtime(&mut self, current: Option<&Selection>, backend: Option<&str>) -> bool {
        let changed = self.observe_selection(current);
        let Some(selection) = current else { return changed; };
        let runtime = self.runtime.get_or_insert_with(|| Runtime { selection: selection.clone(), observed: None, status: None });
        if runtime.observed.as_deref() == backend { return changed; }
        runtime.observed = backend.map(str::to_owned);
        if backend.is_some() && (runtime.status.as_ref().is_some_and(|(id, _)| Some(id.as_str()) == backend)
            || self.flight_handoff.as_deref() == backend) {
            return true;
        }
        self.flight_handoff = None;
        runtime.status = None;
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
            page: None, loading: None, runtime: None, shown: None, thinking_candidates: None,
            queued: None, publish_incrementally: false, notice: "", reply_error: None,
            snapshot_requested: false, visibility_dirty: false, folded: false,
            exact_parameter_consumed: false, exact_parameter: None, search: None,
            completed_search: None, catalog_requested: false,
        });
        display.navigation = navigation;
        display.search = Some(ModelSearch { opening: self.token, kind });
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
        if matches!(action, ModelAction::Current(_)) {
            let display = self.display.as_mut().ok_or(STALE)?;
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

    pub(crate) fn thinking_scale(&self) -> Option<ThinkingScale> {
        let display = self.display.as_ref()?;
        if display.folded || !matches!(display.navigation, CommandNavigation::Thinking { .. }) { return None; }
        let shown = display.shown.as_ref()?;
        let backend = shown.backend.as_ref()?;
        let (snapshot, levels) = display.thinking_candidates.as_ref()?;
        let current = levels.iter().position(|(_, level)| shown.thinking.as_ref() == Some(level));
        let desired = display.queued.as_ref().and_then(|apply| apply.thinking_for(backend))
            .or_else(|| match self.current_flight() {
                Some(Flight::Apply(apply)) => apply.thinking_for(backend),
                _ => None,
            }).and_then(|wanted| levels.iter().position(|(_, level)| level == wanted));
        Some(ThinkingScale { token: self.token, snapshot: snapshot.clone(), levels: levels.clone(), current, desired })
    }

    pub(crate) fn choices_enabled(&self) -> bool {
        self.display.as_ref().filter(|d| !d.folded).and_then(|d| d.shown.as_ref()).is_some_and(|page| page.backend.is_some())
    }

    pub fn controls(&self) -> Option<(String, Vec<(u64, ModelAction, String)>)> {
        let display = self.display.as_ref()?;
        if display.folded || display.completed_search.is_some() { return None; }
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
        add(ModelAction::Refresh, "刷新".into());
        if let Some((page, shown)) = display.page.as_ref().zip(display.shown.as_ref()) {
            match &display.navigation {
                CommandNavigation::Model { .. } => {
                    let visible: HashSet<_> = shown.models.iter().filter(|model| model.visible).collect();
                    let can_replace = display.queued.is_some() || matches!(self.current_flight(), Some(Flight::Apply(Apply {
                        choice: Choice::Model(_), ..
                    })));
                    for (index, model) in page.models.iter().enumerate() {
                        let Some(&model) = visible.get(model) else { continue; };
                        let action = if !can_replace && shown.selected.as_ref() == Some(model) { ModelAction::Current(index) }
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
                    selection: display.selection.clone(), observed: None, status: None,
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
                        runtime.status = result.backend.as_ref().map(|id| (id.clone(), ModelRuntimeStatus::from_page(result)));
                        if folded { return; }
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
mod tests {
    use super::*;
    use pion_native_dev::{agent_wire::Response, conversation_state::ConversationTarget};

    fn runtime_page() -> Value {
        json!({"availability":"available", "backendId":"backend-a",
            "catalogAvailability":"unavailable", "catalog":null,
            "pagination":{"snapshotId":"snapshot-a", "provider":null, "providerOffset":0,
                "modelOffset":0, "modelTotal":2, "runtimeModelTotal":2, "catalogModelTotal":0,
                "subagentModelTotal":0, "pageSize":2},
            "models":[{"provider":"p", "id":"family/one", "transport":"api-a", "visible":true},
                {"provider":"q", "id":"two", "transport":"api-b", "visible":true}],
            "thinkingLevels":["off", "high"], "selected":null, "thinking":"off"})
    }

    fn fixture(navigation: CommandNavigation) -> (BackendModels, Selection) {
        let mut picker = BackendModels::new(Rc::new(RefCell::new(ReadOnlyOwner::new_interactive(8))), Rc::new(Cell::new(20)));
        let selection = Selection { route: "route-a".into(), revision: 3,
            target: ConversationTarget { cwd: "/project".into(), session_path: Some("/project/a.jsonl".into()), session_id: Some("a".into()) } };
        picker.wire.set_scope(picker_scope(8, &selection));
        let catalog_requested = matches!(navigation, CommandNavigation::Model { .. });
        picker.display = Some(Display { selection: selection.clone(), navigation, page: None, loading: None, runtime: None, shown: None, thinking_candidates: None, queued: None, publish_incrementally: false, notice: "", reply_error: None, snapshot_requested: false, visibility_dirty: false, folded: false, exact_parameter_consumed: false, exact_parameter: None, search: None, completed_search: None, catalog_requested });
        picker.advance_token().unwrap();
        (picker, selection)
    }

    // Use the production business envelope and receipt state without spawning
    // an owner process. Only the transport admission is simulated.
    fn admit(picker: &mut BackendModels, flight: Flight, payload: Value) -> Response {
        let (op, args) = match flight {
            Flight::Status => ("snapshot", json!({})),
            _ => flight.request(picker.display.as_ref().unwrap()).unwrap(),
        };
        if matches!(flight, Flight::Snapshot | Flight::Status)
            && let Some(display) = &mut picker.display
        { display.snapshot_requested = false; }
        let request = picker.wire.request(op, args).unwrap();
        assert!(picker.wire.can_dispatch(&request));
        picker.flight = Some((request.clone(), flight));
        let mut result = request.params;
        result.as_object_mut().unwrap().remove("args");
        result["payload"] = payload;
        Response { connection_epoch: 8, ticket: request.ticket, id: 1, method: request.method, result: Ok(result) }
    }

    fn exact_display(navigation: CommandNavigation, value: Value) -> Display {
        let (mut picker, _) = fixture(navigation);
        let display = picker.display.as_mut().unwrap();
        let page = Page::parse(&value).unwrap();
        let page = Rc::new(page);
        display.publish_page(&page, true);
        display.runtime = Some(page);
        picker.display.take().unwrap()
    }

    #[test]
    fn exact_model_parameter_consumes_once_and_uses_runtime_transport() {
        let mut display = exact_display(CommandNavigation::Model { provider_id: Some("p/family/one".into()) }, runtime_page());
        assert_eq!(display.take_exact_parameter_action("backend-a"), Some(ModelAction::Choose(0)));
        let apply = display.choice(0, true).unwrap();
        assert_eq!(apply.request(), ("setModel", json!({"backendId":"backend-a", "provider":"p", "id":"family/one", "transport":"api-a"})));
        assert_eq!(display.take_exact_parameter_action("backend-a"), None);
        display.runtime = Some(Rc::new(Page::parse(&runtime_page()).unwrap()));
        assert_eq!(display.take_exact_parameter_action("backend-a"), None);
    }

    #[test]
    fn hidden_or_unmarked_runtime_rows_keep_exact_command_actions_only() {
        for visibility in [Some(json!(false)), Some(json!("true")), None] {
            let (mut picker, selection) = fixture(CommandNavigation::Model { provider_id: Some("p/family/one".into()) });
            let mut value = runtime_page();
            let row = value["models"][0].as_object_mut().unwrap();
            row.insert("name".into(), json!("Hidden SDK name"));
            if let Some(mark) = visibility { row.insert("visible".into(), mark); }
            else { row.remove("visible"); }
            let read = admit(&mut picker, Flight::Snapshot, value);
            picker.owner_event(&OwnerEvent::Response(read), Some(&selection));
            let (text, actions) = picker.controls().unwrap();
            assert!(!text.contains("Hidden SDK name"));
            assert!(actions.iter().all(|(_, action, _)| *action != ModelAction::Choose(0)));
            assert!(picker.stage_action(ModelAction::Choose(0)).is_err());
            let display = picker.display.as_mut().unwrap();
            let action = display.take_exact_parameter_action("backend-a").unwrap();
            let apply = picker.stage_action(action).unwrap();
            assert_eq!(apply.request(picker.display.as_ref().unwrap()), Some(("setModel",
                json!({"backendId":"backend-a", "provider":"p", "id":"family/one", "transport":"api-a"}))));
            assert!(picker.display.as_mut().unwrap().take_exact_parameter_action("backend-a").is_none());
        }
    }

    #[test]
    fn exact_parameter_waits_for_matching_backend_and_complete_candidates() {
        let mut display = exact_display(CommandNavigation::Model { provider_id: Some("p/family/one".into()) }, runtime_page());
        display.snapshot_requested = true;
        assert_eq!(display.take_exact_parameter_action("backend-a"), None);
        display.snapshot_requested = false;
        assert_eq!(display.take_exact_parameter_action("backend-b"), None);
        Rc::make_mut(display.runtime.as_mut().unwrap()).runtime_total = 3;
        assert_eq!(display.take_exact_parameter_action("backend-a"), None);
        assert!(!display.exact_parameter_consumed);
        Rc::make_mut(display.runtime.as_mut().unwrap()).runtime_total = 2;
        assert_eq!(display.take_exact_parameter_action("backend-a"), Some(ModelAction::Choose(0)));
    }

    #[test]
    fn unknown_and_ambiguous_parameters_leave_selector_and_never_retry() {
        for parameter in ["p", "p/family", "P/family/one", " p/family/one"] {
            let mut display = exact_display(CommandNavigation::Model { provider_id: Some(parameter.into()) }, runtime_page());
            assert_eq!(display.take_exact_parameter_action("backend-a"), None);
            assert!(display.exact_parameter_consumed);
            assert!(display.page.is_some());
        }
        let mut value = runtime_page();
        value["models"][1] = json!({"provider":"p", "id":"family/one", "transport":"other-api", "visible":false});
        let mut display = exact_display(CommandNavigation::Model { provider_id: Some("p/family/one".into()) }, value);
        assert_eq!(display.take_exact_parameter_action("backend-a"), None);
        assert_eq!(display.notice, MODEL_PARAMETER_NOT_APPLIED);
        Rc::make_mut(display.runtime.as_mut().unwrap()).models[1].id = "different".into();
        assert_eq!(display.take_exact_parameter_action("backend-a"), None);
    }

    #[test]
    fn exact_model_parameter_accepts_slashes_in_provider_and_unqualified_id() {
        let mut value = runtime_page();
        value["models"][1] = json!({"provider":"faux/plugin", "id":"runtime-0", "transport":"plugin-api", "visible":false});
        for (parameter, index, expected) in [
            ("faux/plugin/runtime-0", 1, json!({"backendId":"backend-a", "provider":"faux/plugin", "id":"runtime-0", "transport":"plugin-api"})),
            ("runtime-0", 1, json!({"backendId":"backend-a", "provider":"faux/plugin", "id":"runtime-0", "transport":"plugin-api"})),
            ("family/one", 0, json!({"backendId":"backend-a", "provider":"p", "id":"family/one", "transport":"api-a"})),
        ] {
            let mut display = exact_display(CommandNavigation::Model { provider_id: Some(parameter.into()) }, value.clone());
            assert_eq!(display.take_exact_parameter_action("backend-a"), Some(ModelAction::Choose(index)));
            assert_eq!(display.choice(index, true).unwrap().request(), ("setModel", expected));
        }
    }

    #[test]
    fn exact_model_parameter_reports_slash_collisions_even_with_a_hidden_candidate() {
        for (provider, id) in [("faux", "plugin/runtime-0"), ("other", "faux/plugin/runtime-0")] {
            let (mut picker, _) = fixture(CommandNavigation::Model { provider_id: None });
            let mut value = runtime_page();
            value["models"][0] = json!({"provider":"faux/plugin", "id":"runtime-0", "transport":"plugin-api", "visible":false});
            value["models"][1] = json!({"provider":provider, "id":id, "transport":"api-b", "visible":true});
            let mut display = exact_display(CommandNavigation::Model { provider_id: Some("faux/plugin/runtime-0".into()) }, value);
            assert_eq!(display.take_exact_parameter_action("backend-a"), None);
            assert!(display.exact_parameter_consumed && display.exact_parameter.is_none());
            picker.display = Some(display);
            let (text, actions) = picker.controls().unwrap();
            assert!(text.contains("未找到唯一匹配的模型"));
            assert!(actions.iter().all(|(_, action, _)| *action != ModelAction::Choose(0)));
            assert!(actions.iter().any(|(_, action, _)| *action == ModelAction::Choose(1)));
        }
    }

    #[test]
    fn exact_thinking_and_current_values_are_once_only_actions() {
        let mut display = exact_display(CommandNavigation::Thinking { level: Some("high".into()) }, runtime_page());
        assert_eq!(display.take_exact_parameter_action("backend-a"), Some(ModelAction::Choose(1)));
        assert_eq!(display.choice(1, true).unwrap().request(), ("setThinking", json!({"backendId":"backend-a", "level":"high"})));
        assert_eq!(display.take_exact_parameter_action("backend-a"), None);
        let mut display = exact_display(CommandNavigation::Thinking { level: Some("off".into()) }, runtime_page());
        assert_eq!(display.take_exact_parameter_action("backend-a"), Some(ModelAction::Current(0)));
        assert_eq!(display.take_exact_parameter_action("backend-a"), None);
        let mut value = runtime_page();
        value["selected"] = value["models"][0].clone();
        let mut display = exact_display(CommandNavigation::Model { provider_id: Some("p/family/one".into()) }, value);
        assert_eq!(display.take_exact_parameter_action("backend-a"), Some(ModelAction::Current(0)));
    }

    #[test]
    fn exact_action_uses_stable_display_index_with_latest_runtime_authority() {
        let mut display = exact_display(CommandNavigation::Model { provider_id: Some("q/two".into()) }, runtime_page());
        display.page.as_mut().unwrap().models.insert(0, Model { provider: "retired".into(), id: "old".into(), transport: "api".into(), name: None, visible: false });
        assert_eq!(display.take_exact_parameter_action("backend-a"), Some(ModelAction::Choose(2)));
        let mut display = exact_display(CommandNavigation::Model { provider_id: Some("q/two".into()) }, runtime_page());
        Rc::make_mut(display.runtime.as_mut().unwrap()).models[1].id = "replacement".into();
        assert_eq!(display.take_exact_parameter_action("backend-a"), None);
    }

    #[test]
    fn exact_action_retires_on_captured_selection_revision_change() {
        let (mut picker, mut selection) = fixture(CommandNavigation::Thinking { level: Some("high".into()) });
        selection.revision += 1;
        assert_eq!(picker.take_exact_parameter_action(&selection), None);
        assert!(picker.display.is_none());
    }

    #[test]
    fn applied_current_parameter_requires_the_automatic_action_and_is_taken_once() {
        for navigation in [
            CommandNavigation::Model { provider_id: Some("p/family/one".into()) },
            CommandNavigation::Thinking { level: Some("off".into()) },
        ] {
            let (mut picker, selection) = fixture(navigation);
            assert_eq!(picker.act(&selection, picker.token, ModelAction::Current(0)), Ok(()));
            assert!(!picker.take_applied_parameter(&selection));
            let mut value = runtime_page();
            value["selected"] = value["models"][0].clone();
            let navigation = picker.display.take().unwrap().navigation;
            picker.display = Some(exact_display(navigation, value));
            let kind = match picker.display.as_ref().unwrap().navigation {
                CommandNavigation::Model { .. } => ModelSearchKind::Model,
                CommandNavigation::Thinking { .. } => ModelSearchKind::Thinking,
            };
            let opening = Some(ModelSearch { opening: picker.token, kind });
            picker.display.as_mut().unwrap().search = opening;
            let action = picker.display.as_mut().unwrap().take_exact_parameter_action("backend-a").unwrap();
            assert!(!picker.take_applied_parameter(&selection));
            assert_eq!(picker.act(&selection, picker.token, action), Ok(()));
            assert!(picker.take_applied_parameter(&selection));
            assert!(!picker.take_applied_parameter(&selection));
            assert_eq!(picker.completed_search(), opening);
            assert!(picker.search().is_none());
            assert_eq!(picker.act(&selection, picker.token, ModelAction::Close), Ok(()));
            assert!(picker.completed_search().is_none());
        }
    }

    #[test]
    fn exact_apply_parameter_receipt_requires_the_accepted_runtime_snapshot() {
        for thinking in [false, true] {
            let navigation = || if thinking { CommandNavigation::Thinking { level: Some("high".into()) } }
                else { CommandNavigation::Model { provider_id: Some("p/family/one".into()) } };
            for outcome in ["accepted", "wrong-value", "wrong-backend", "malformed", "error", "rejected", "manual"] {
                let (mut picker, selection) = fixture(navigation());
                let opening = Some(ModelSearch { opening: picker.token, kind: if thinking { ModelSearchKind::Thinking } else { ModelSearchKind::Model } });
                let mut display = exact_display(navigation(), runtime_page());
                display.search = opening;
                picker.display = Some(display);
                let action = if outcome == "manual" { ModelAction::Choose(if thinking { 1 } else { 0 }) }
                    else { picker.display.as_mut().unwrap().take_exact_parameter_action("backend-a").unwrap() };
                let apply = picker.stage_action(action).unwrap();
                assert!(!picker.take_applied_parameter(&selection));
                let mut value = runtime_page();
                value["selected"] = value["models"][0].clone();
                value["thinking"] = json!("high");
                match outcome {
                    "wrong-value" if thinking => value["thinking"] = json!("off"),
                    "wrong-value" => value["selected"] = value["models"][1].clone(),
                    "wrong-backend" => value["backendId"] = json!("backend-b"),
                    "malformed" => value = Value::Null,
                    _ => {}
                }
                let mut reply = admit(&mut picker, apply, value);
                assert_eq!(picker.search(), opening, "keep the same editor while apply is pending");
                assert!(picker.completed_search().is_none());
                let event = match outcome {
                    "rejected" => OwnerEvent::Rejected { ticket: reply.ticket },
                    "error" => { reply.result = Err("failed".into()); OwnerEvent::Response(reply) }
                    _ => OwnerEvent::Response(reply),
                };
                picker.owner_event(&event, Some(&selection));
                assert!(!picker.pending());
                let exiting = outcome == "accepted" || outcome == "manual" && !thinking;
                assert_eq!(picker.search(), if exiting { None } else { opening }, "{outcome}");
                assert_eq!(picker.completed_search(), if exiting { opening } else { None }, "{outcome}");
                assert_eq!(picker.controls().is_none(), exiting);
                if outcome == "manual" && thinking {
                    assert!(picker.controls().unwrap().1.iter().any(|(_, action, _)| *action == ModelAction::Current(1)));
                }
                assert_eq!(picker.take_applied_parameter(&selection), outcome == "accepted");
                assert!(!picker.take_applied_parameter(&selection));
                if outcome != "manual" {
                    assert_eq!(picker.display.as_mut().unwrap().take_exact_parameter_action("backend-a"), None);
                }
            }
        }
    }

    #[test]
    fn visibility_change_survives_a_held_snapshot_without_reopening_search() {
        let (mut picker, selection) = fixture(CommandNavigation::Model { provider_id: None });
        let reply = admit(&mut picker, Flight::Snapshot, runtime_page());
        let opening = picker.search();
        picker.provider_visibility_changed();
        assert!(picker.opening_read().is_none());
        picker.owner_event(&OwnerEvent::Response(reply), Some(&selection));
        assert!(matches!(picker.opening_read(), Some(Flight::Snapshot)));
        assert_eq!(picker.search(), opening);
    }

    #[test]
    fn first_model_open_attaches_held_status_without_an_opening() {
        let nav = || CommandNavigation::Model { provider_id: None };
        for backend in ["backend-a", "wrong-backend"] {
            let (mut picker, selection) = fixture(nav());
            picker.retire_display();
            picker.observe_runtime(Some(&selection), Some("backend-a"));
            picker.wire.set_scope(picker_scope(8, &selection));
            let mut payload = runtime_page();
            payload["backendId"] = json!(backend);
            let status = admit(&mut picker, Flight::Status, payload);
            assert!(picker.search().is_none() && picker.pending());
            picker.open_display(&selection, nav()).unwrap();
            let opening = picker.search().unwrap();
            assert_eq!(opening.kind, ModelSearchKind::Model);
            assert!(picker.controls().is_some() && picker.opening_read().is_none());
            assert_eq!(picker.flight.as_ref().unwrap().0.ticket, status.ticket);
            picker.owner_event(&OwnerEvent::Response(status), Some(&selection));
            assert!(!picker.pending());
            assert_eq!(picker.search(), Some(opening));
            assert_eq!(picker.choices_enabled(), backend == "backend-a");
            assert_eq!(picker.opening_read().is_some(), backend != "backend-a");
        }
    }

    #[test]
    fn new_selection_opens_while_old_scope_drains() {
        let nav = || CommandNavigation::Model { provider_id: None };
        for rejected in [false, true] {
            let (mut picker, a) = fixture(nav());
            let old = admit(&mut picker, Flight::Snapshot, runtime_page());
            // Even the same wire target fences an older route projection.
            let mut b = a.clone();
            b.route = "route-b".into();
            picker.observe_runtime(Some(&b), Some("backend-b"));
            picker.open_display(&b, nav()).unwrap();
            let opening = picker.search().unwrap();
            assert!(picker.pending() && picker.opening_read().is_none());
            assert!(picker.controls().is_some() && !picker.choices_enabled());
            let event = if rejected { OwnerEvent::Rejected { ticket: old.ticket } } else { OwnerEvent::Response(old) };
            picker.owner_event(&event, Some(&b));
            assert!(!picker.pending() && !picker.choices_enabled());
            assert_eq!(picker.display.as_ref().unwrap().notice, "");
            let read_b = picker.opening_read().unwrap();
            let mut payload = runtime_page();
            payload["backendId"] = json!("backend-b");
            let reply = admit(&mut picker, read_b, payload);
            picker.owner_event(&OwnerEvent::Response(reply), Some(&b));
            assert_eq!(picker.search(), Some(opening));
            assert_eq!(picker.display.as_ref().unwrap().shown.as_ref().unwrap().backend.as_deref(), Some("backend-b"));
        }
    }

    #[test]
    fn picker_reopen_and_reversal_preserve_the_real_flight_and_applied_value() {
        let nav = CommandNavigation::Model { provider_id: None };
        let thinking = CommandNavigation::Thinking { level: None };
        let (mut picker, selection) = fixture(CommandNavigation::Model { provider_id: None });
        let mut display = exact_display(CommandNavigation::Model { provider_id: None }, runtime_page());
        let opening = ModelSearch { opening: picker.token, kind: ModelSearchKind::Model };
        display.search = Some(opening);
        picker.display = Some(display);
        let apply = picker.stage_action(ModelAction::Choose(0)).unwrap();
        let mut payload = runtime_page();
        payload["selected"] = payload["models"][0].clone();
        let reply = admit(&mut picker, apply, payload);
        let request = reply.ticket;
        // Reopening the active page and switching back and forth only
        // reproject the existing selection. The original reply still owns the lane.
        assert!(picker.reuse_picker(&selection, &nav));
        assert_eq!(picker.search(), Some(opening));
        assert!(picker.reuse_picker(&selection, &thinking));
        let scale = picker.thinking_scale().unwrap();
        let queued = picker.stage_action(ModelAction::Choose(1)).unwrap();
        assert!(picker.defer_if_pending(queued).is_none());
        assert!(picker.reuse_picker(&selection, &nav));
        assert_ne!(picker.search(), Some(opening));
        assert!(picker.thinking_scale().is_none());
        assert!(picker.reuse_picker(&selection, &thinking));
        let reopened = picker.thinking_scale().unwrap();
        assert_ne!(reopened.token, scale.token);
        assert_eq!(reopened.snapshot, scale.snapshot);
        assert_eq!(reopened.desired, Some(1));
        assert_eq!(picker.flight.as_ref().unwrap().0.ticket, request);
        assert!(picker.take_queued_flight().is_none());
        assert!(picker.reuse_picker(&selection, &nav));
        picker.owner_event(&OwnerEvent::Response(reply), Some(&selection));
        assert!(!picker.pending());
        let queued = picker.take_queued_flight().unwrap();
        assert_eq!(queued.request(picker.display.as_ref().unwrap()), Some(("setThinking", json!({"backendId":"backend-a", "level":"high"}))));
        assert!(picker.take_queued_flight().is_none());
        assert!(picker.completed_search().is_none());
        assert!(picker.controls().unwrap().1.iter().any(|(_, action, _)| *action == ModelAction::Current(0)));
    }

    #[test]
    fn completed_writer_without_snapshot_keeps_actual_values_and_never_replays() {
        let (mut picker, selection) = fixture(CommandNavigation::Model { provider_id: None });
        let read = admit(&mut picker, Flight::Snapshot, runtime_page());
        picker.owner_event(&OwnerEvent::Response(read), Some(&selection));
        let before = picker.display.as_ref().unwrap().shown.clone().unwrap();
        let apply = picker.stage_action(ModelAction::Choose(0)).unwrap();
        let reply = admit(&mut picker, apply, json!({"operationCompleted":true}));
        picker.owner_event(&OwnerEvent::Response(reply), Some(&selection));
        assert!(!picker.pending());
        assert!(Rc::ptr_eq(picker.display.as_ref().unwrap().shown.as_ref().unwrap(), &before));
        assert_eq!(picker.display.as_ref().unwrap().notice, "");
        assert!(picker.take_queued_flight().is_none());
        assert!(picker.completed_search().is_none());
    }

    #[test]
    fn directory_page_survives_fold_and_reopen_on_thinking() {
        let (mut picker, selection) = fixture(CommandNavigation::Model { provider_id: None });
        let mut page = runtime_page();
        page["pagination"]["modelTotal"] = json!(3);
        page["pagination"]["runtimeModelTotal"] = json!(3);
        let head = admit(&mut picker, Flight::Snapshot, page.clone());
        picker.owner_event(&OwnerEvent::Response(head), Some(&selection));
        page["pagination"]["modelOffset"] = json!(2);
        page["models"] = json!([{"provider":"q", "id":"three", "transport":"api-b", "visible":true}]);
        let tail = admit(&mut picker, Flight::Page(2), page);
        picker.close_picker();
        assert!(picker.controls().is_none() && picker.pending());
        picker.open_display(&selection, CommandNavigation::Thinking { level: None }).unwrap();
        assert_eq!(picker.flight.as_ref().unwrap().0.ticket, tail.ticket);
        picker.owner_event(&OwnerEvent::Response(tail), Some(&selection));
        assert!(picker.reuse_picker(&selection, &CommandNavigation::Model { provider_id: None }));
        assert!(picker.opening_read().is_none());
        assert!(picker.controls().unwrap().1.iter().any(|(_, action, _)| *action == ModelAction::Choose(2)));
    }

    #[test]
    fn read_admission_can_complete_a_directory_without_consuming_a_queued_choice() {
        let nav = || CommandNavigation::Model { provider_id: None };
        let (mut picker, selection) = fixture(nav());
        picker.retire_display();
        picker.observe_runtime(Some(&selection), Some("backend-a"));
        assert!(matches!(picker.take_admitted_flight(true, true), (None, false)));
        picker.open_display(&selection, nav()).unwrap();
        // The synthetic owner does not dispatch; stage the first read below.
        let display = picker.display.as_mut().unwrap();
        display.snapshot_requested = true;
        display.notice = "";
        assert!(matches!(picker.take_admitted_flight(false, true), (None, false)));
        let (Some(read @ Flight::Snapshot), false) = picker.take_admitted_flight(true, false) else { panic!("expected an admitted read") };
        let mut page = runtime_page();
        page["pagination"]["modelTotal"] = json!(5);
        page["pagination"]["runtimeModelTotal"] = json!(5);
        let first = admit(&mut picker, read, page.clone());
        picker.owner_event(&OwnerEvent::Response(first), Some(&selection));
        let (Some(second @ Flight::Page(2)), false) = picker.take_admitted_flight(true, false) else { panic!("expected the next page") };
        page["pagination"]["modelOffset"] = json!(2);
        page["selected"] = page["models"][1].clone();
        page["models"] = json!([
            {"provider":"r", "id":"three", "transport":"api-c", "visible":true},
            {"provider":"r", "id":"four", "transport":"api-c", "visible":true}
        ]);
        let second = admit(&mut picker, second, page.clone());
        let queued = picker.stage_action(ModelAction::Choose(1)).unwrap();
        assert!(picker.defer_if_pending(queued).is_none());
        assert!(matches!(picker.take_admitted_flight(true, true), (None, false)));
        assert_eq!(picker.act(&selection, picker.token, ModelAction::Refresh), Err(BUSY));
        assert_eq!(picker.controls().unwrap().0, "选择会话模型");
        picker.owner_event(&OwnerEvent::Response(second), Some(&selection));
        assert!(matches!(picker.take_admitted_flight(false, false), (None, false)));
        let (Some(tail @ Flight::Page(4)), false) = picker.take_admitted_flight(true, false) else { panic!("expected the last page") };
        page["pagination"]["modelOffset"] = json!(4);
        page["models"] = json!([{"provider":"r", "id":"five", "transport":"api-c", "visible":true}]);
        let tail = admit(&mut picker, tail, page);
        picker.owner_event(&OwnerEvent::Response(tail), Some(&selection));
        assert_eq!(picker.display.as_ref().unwrap().shown.as_ref().unwrap().models.len(), 5);
        assert!(matches!(picker.take_admitted_flight(true, false), (None, false)));
        assert!(picker.display.as_ref().unwrap().queued.is_some());
        // This choice is now confirmed by the readback. Only the write path retires it.
        assert!(matches!(picker.take_admitted_flight(false, true), (None, true)));
        assert!(!picker.pending() && picker.display.as_ref().unwrap().queued.is_none());
    }

    #[test]
    fn synchronous_queued_setter_rejection_leaves_the_original_paging_cursor() {
        let (mut picker, selection) = fixture(CommandNavigation::Model { provider_id: None });
        let read = admit(&mut picker, Flight::Snapshot, runtime_page());
        picker.owner_event(&OwnerEvent::Response(read), Some(&selection));
        let mut page = runtime_page();
        page["pagination"]["modelTotal"] = json!(3);
        page["pagination"]["runtimeModelTotal"] = json!(3);
        let first = admit(&mut picker, Flight::Snapshot, page.clone());
        let queued = picker.stage_action(ModelAction::Choose(1)).unwrap();
        assert!(picker.defer_if_pending(queued).is_none());
        picker.owner_event(&OwnerEvent::Response(first), Some(&selection));
        let (Some(write @ Flight::Apply(_)), true) = picker.take_admitted_flight(true, true) else { panic!("expected the queued setter") };
        // The dormant fixture owner rejects the setter before transport admission.
        assert_eq!(picker.dispatch(write), Err(NOT_SENT));
        assert!(!picker.pending() && !picker.apply_pending());
        assert!(picker.display.as_ref().unwrap().queued.is_none());
        let (Some(tail @ Flight::Page(2)), false) = picker.take_admitted_flight(true, true) else { panic!("expected only the original continuation") };
        assert_eq!(tail.request(picker.display.as_ref().unwrap()).unwrap().1["snapshotId"], "snapshot-a");
        page["pagination"]["modelOffset"] = json!(2);
        page["models"] = json!([{"provider":"r", "id":"three", "transport":"api-c", "visible":true}]);
        let tail = admit(&mut picker, tail, page);
        picker.owner_event(&OwnerEvent::Response(tail), Some(&selection));
        assert_eq!(picker.display.as_ref().unwrap().shown.as_ref().unwrap().models.len(), 3);
        assert_eq!(picker.controls().unwrap().0, format!("选择会话模型\n{APPLY_NOT_SENT}"));
        assert!(matches!(picker.take_admitted_flight(true, true), (None, false)));
    }

    #[test]
    fn failed_setter_preserves_latest_choice_and_first_model_directory_demand() {
        let thinking = || CommandNavigation::Thinking { level: None };
        let model = || CommandNavigation::Model { provider_id: None };
        let (mut picker, selection) = fixture(thinking());
        let mut payload = runtime_page();
        payload["pagination"]["modelTotal"] = json!(3);
        payload["pagination"]["runtimeModelTotal"] = json!(3);
        let read = admit(&mut picker, Flight::Status, payload.clone());
        picker.owner_event(&OwnerEvent::Response(read), Some(&selection));
        picker.display.as_mut().unwrap().search = Some(ModelSearch { opening: picker.token, kind: ModelSearchKind::Thinking });
        let flight = picker.stage_action(ModelAction::Choose(1)).unwrap();
        let mut reply = admit(&mut picker, flight, Value::Null);
        reply.result = Err("fixture setter failed".into());
        picker.open_display(&selection, model()).unwrap();
        for index in [0, 1] {
            let choice = picker.stage_action(ModelAction::Choose(index)).unwrap();
            assert!(picker.defer_if_pending(choice).is_none());
        }
        assert!(picker.reuse_picker(&selection, &thinking()));
        assert!(picker.reuse_picker(&selection, &model()));
        assert!(picker.opening_read().is_none() && picker.take_queued_flight().is_none());
        picker.owner_event(&OwnerEvent::Response(reply), Some(&selection));
        let queued = picker.take_queued_flight().unwrap();
        assert_eq!(queued.request(picker.display.as_ref().unwrap()).unwrap().1["id"], "two");
        let reply = admit(&mut picker, queued, json!({"backendId":"backend-a", "selected":payload["models"][1]}));
        picker.owner_event(&OwnerEvent::Response(reply), Some(&selection));
        assert!(picker.take_queued_flight().is_none());
        let read = picker.opening_read().unwrap();
        let mut reply = admit(&mut picker, read, Value::Null);
        reply.result = Err("fixture read failed".into());
        picker.owner_event(&OwnerEvent::Response(reply), Some(&selection));
        assert!(picker.opening_read().is_none());
        assert!(picker.reuse_picker(&selection, &model())); // Explicit retry of the missing directory.
        assert!(matches!(picker.opening_read(), Some(Flight::Snapshot)));
        assert!(picker.take_queued_flight().is_none());
    }

    #[test]
    fn explicit_close_clears_unsent_choice_but_can_reopen_the_held_setter() {
        let nav = || CommandNavigation::Model { provider_id: None };
        let (mut picker, selection) = fixture(nav());
        let read = admit(&mut picker, Flight::Snapshot, runtime_page());
        picker.owner_event(&OwnerEvent::Response(read), Some(&selection));
        let apply = picker.stage_action(ModelAction::Choose(0)).unwrap();
        let mut reply = admit(&mut picker, apply, Value::Null);
        reply.result = Err("fixture setter failed".into());
        let token = picker.token;
        let next = picker.stage_action(ModelAction::Choose(1)).unwrap();
        assert!(picker.defer_if_pending(next).is_none());
        assert!(picker.display.as_ref().unwrap().queued.is_some());
        picker.act(&selection, token, ModelAction::Close).unwrap();
        assert!(picker.controls().is_none() && picker.search().is_none());
        assert!(picker.pending() && picker.apply_pending());
        assert!(picker.display.as_ref().unwrap().queued.is_none());
        picker.open_display(&selection, nav()).unwrap();
        assert_ne!(picker.token, token);
        assert!(picker.choices_enabled());
        assert_eq!(picker.flight.as_ref().unwrap().0.ticket, reply.ticket);
        picker.owner_event(&OwnerEvent::Response(reply), Some(&selection));
        assert!(picker.take_queued_flight().is_none() && picker.opening_read().is_none());
        assert!(picker.stage_action(ModelAction::Choose(0)).is_ok()); // A new explicit action is allowed.
    }

    #[test]
    fn exact_apply_parameter_is_recorded_before_automatic_continuation() {
        let navigation = CommandNavigation::Model { provider_id: Some("p/family/one".into()) };
        let (mut picker, selection) = fixture(navigation);
        let navigation = picker.display.take().unwrap().navigation;
        picker.display = Some(exact_display(navigation, runtime_page()));
        let action = picker.display.as_mut().unwrap().take_exact_parameter_action("backend-a").unwrap();
        let apply = picker.stage_action(action).unwrap();
        let mut value = runtime_page();
        value["selected"] = value["models"][0].clone();
        value["pagination"]["modelTotal"] = json!(3);
        value["pagination"]["runtimeModelTotal"] = json!(3);
        let reply = admit(&mut picker, apply, value);
        picker.owner_event(&OwnerEvent::Response(reply), Some(&selection));
        assert!(picker.display.as_ref().unwrap().loading.is_some());
        assert!(picker.take_applied_parameter(&selection));
        assert!(!picker.take_applied_parameter(&selection));
    }

    #[test]
    fn automatic_parameter_receipt_retires_on_close_selection_or_different_manual_choice() {
        for retire in ["close", "selection", "manual"] {
            let navigation = CommandNavigation::Model { provider_id: Some("p/family/one".into()) };
            let (mut picker, mut selection) = fixture(navigation);
            let navigation = picker.display.take().unwrap().navigation;
            picker.display = Some(exact_display(navigation, runtime_page()));
            let action = picker.display.as_mut().unwrap().take_exact_parameter_action("backend-a").unwrap();
            let apply = picker.stage_action(if retire == "manual" { ModelAction::Choose(1) } else { action }).unwrap();
            let mut value = runtime_page();
            value["selected"] = value["models"][if retire == "manual" { 1 } else { 0 }].clone();
            let reply = admit(&mut picker, apply, value);
            if retire == "close" { picker.retire_display(); }
            if retire == "selection" { selection.revision += 1; }
            picker.owner_event(&OwnerEvent::Response(reply), Some(&selection));
            assert!(!picker.take_applied_parameter(&selection));
        }
    }

    #[test]
    fn adaptive_pages_accept_real_stride_and_reject_nonprogress() {
        let mut value = runtime_page();
        value["pagination"]["pageSize"] = json!(32);
        value["pagination"]["runtimeModelTotal"] = json!(33);
        value["pagination"]["modelTotal"] = json!(33);
        value["models"] = json!((0..32).map(|i| json!({"provider":"p", "id":format!("m-{i}"), "transport":"sse"})).collect::<Vec<_>>());
        let page = Page::parse(&value).unwrap();
        assert_eq!(page.next_offset(), Some(32));
        value["pagination"]["pageSize"] = json!(0);
        assert!(Page::parse(&value).is_none());
        value["pagination"]["pageSize"] = json!(33);
        assert!(Page::parse(&value).is_none());
        value["pagination"]["pageSize"] = json!(31);
        assert!(Page::parse(&value).is_none());
    }

    #[test]
    fn first_rows_are_visible_while_the_rest_are_still_loading() {
        let (mut picker, selection) = fixture(CommandNavigation::Model { provider_id: None });
        let mut value = runtime_page();
        value["pagination"]["modelTotal"] = json!(1609);
        value["pagination"]["runtimeModelTotal"] = json!(1609);
        let reply = admit(&mut picker, Flight::Snapshot, value);
        picker.owner_event(&OwnerEvent::Response(reply), Some(&selection));
        let display = picker.display.as_ref().unwrap();
        assert_eq!(display.page.as_ref().unwrap().models.len(), 2);
        assert_eq!(display.loading.as_ref().unwrap().next_offset(), Some(2));
        let (heading, actions) = picker.controls().unwrap();
        assert!(matches!(picker.opening_read(), Some(Flight::Page(2))));
        assert_eq!(heading, "选择会话模型");
        assert_eq!(actions.iter().filter(|(_, action, _)| matches!(action, ModelAction::Choose(_))).count(), 2);
        let page = display.paging().unwrap().clone();
        assert!(!Flight::Page(0).accepts(display, &page));
        let mut skipped = page;
        skipped.offset = 1;
        assert!(!Flight::Page(1).accepts(display, &skipped));
        skipped.offset = 3;
        assert!(!Flight::Page(3).accepts(display, &skipped));
    }

    #[test]
    fn picker_hides_command_hint_and_choice_applies_the_exact_tuple() {
        let (mut picker, selection) = fixture(CommandNavigation::Model { provider_id: Some("p/family/one".into()) });
        let read = admit(&mut picker, Flight::Snapshot, runtime_page());
        picker.owner_event(&OwnerEvent::Response(read), Some(&selection));
        assert!(!picker.pending());
        let (heading, actions) = picker.controls().unwrap();
        assert_eq!(heading, "选择会话模型");
        assert!(actions.iter().any(|(_, a, label)| *a == ModelAction::Choose(0) && label.starts_with("family/one\0")));
        let apply = picker.stage_action(ModelAction::Choose(1)).unwrap();
        assert!(!picker.pending());
        assert_eq!(apply.request(picker.display.as_ref().unwrap()), Some(("setModel",
            json!({"backendId":"backend-a", "provider":"q", "id":"two", "transport":"api-b"}))));
    }

    #[test]
    fn accumulated_model_pages_keep_global_choice_indices_without_page_buttons() {
        let (mut picker, selection) = fixture(CommandNavigation::Model { provider_id: None });
        let mut first_page = runtime_page();
        first_page["pagination"]["modelTotal"] = json!(3);
        first_page["pagination"]["runtimeModelTotal"] = json!(3);
        let first = admit(&mut picker, Flight::Snapshot, first_page.clone());
        picker.owner_event(&OwnerEvent::Response(first), Some(&selection));
        let mut last = first_page;
        last["pagination"]["modelOffset"] = json!(2);
        last["models"] = json!([{"provider":"r", "id":"three", "transport":"api-c", "visible":true}]);
        let reply = admit(&mut picker, Flight::Page(2), last);
        picker.owner_event(&OwnerEvent::Response(reply), Some(&selection));
        let (_, actions) = picker.controls().unwrap();
        assert_eq!(actions.iter().filter(|(_, action, _)| matches!(action, ModelAction::Choose(_))).count(), 3);
        assert_eq!(actions.len(), 5); // close, refresh, and the three choices
        let apply = picker.stage_action(ModelAction::Choose(2)).unwrap();
        assert_eq!(apply.request(picker.display.as_ref().unwrap()), Some(("setModel",
            json!({"backendId":"backend-a", "provider":"r", "id":"three", "transport":"api-c"}))));
    }

    #[test]
    fn backend_replacement_retires_old_choices_and_preserves_display_indices() {
        let (mut picker, selection) = fixture(CommandNavigation::Model { provider_id: Some("q/two".into()) });
        let read = admit(&mut picker, Flight::Snapshot, runtime_page());
        picker.owner_event(&OwnerEvent::Response(read), Some(&selection));
        let old_token = picker.token;
        let before = picker.display.as_ref().unwrap().page.as_ref().unwrap().models.clone();
        picker.observe_runtime(Some(&selection), Some("backend-b"));
        let token = picker.token;
        assert_ne!(token, old_token);
        assert_eq!(picker.display.as_ref().unwrap().page.as_ref().unwrap().models, before);
        assert!(picker.stage_action(ModelAction::Choose(1)).is_err());

        let mut latest = runtime_page();
        latest["backendId"] = json!("backend-b");
        latest["models"] = json!([
            {"provider":"q", "id":"two", "transport":"api-new", "visible":true},
            {"provider":"p", "id":"family/one", "transport":"api-a", "visible":true}
        ]);
        let read = admit(&mut picker, Flight::Snapshot, latest);
        picker.owner_event(&OwnerEvent::Response(read), Some(&selection));
        assert_eq!(picker.token, token);
        assert!(picker.display.as_mut().unwrap().take_exact_parameter_action("backend-b").is_none());
        assert!(picker.stage_action(ModelAction::Choose(1)).is_err());
        let apply = picker.stage_action(ModelAction::Choose(2)).unwrap();
        assert_eq!(apply.request(picker.display.as_ref().unwrap()), Some(("setModel",
            json!({"backendId":"backend-b", "provider":"q", "id":"two", "transport":"api-new"}))));
    }

    #[test]
    fn stale_read_failure_leaves_the_next_cold_read_owed() {
        let nav = || CommandNavigation::Model { provider_id: None };
        let (mut picker, a) = fixture(nav());
        let mut old = admit(&mut picker, Flight::Snapshot, Value::Null);
        old.result = Err("private error from A".into());
        let mut b = a;
        b.route = "route-b".into();
        b.revision += 1;
        b.target.session_path = None;
        b.target.session_id = None;
        picker.open_display(&b, nav()).unwrap();
        let opening = picker.search().unwrap();
        assert_eq!(picker.controls().unwrap().0, "选择会话模型");
        assert!(picker.take_admitted_flight(true, false).0.is_none());
        picker.owner_event(&OwnerEvent::Response(old), Some(&b));
        assert!(picker.display.as_ref().unwrap().reply_error.is_none());

        let (Some(read @ Flight::Snapshot), false) = picker.take_admitted_flight(true, false) else { panic!("B still owes its first read") };
        let mut cold = runtime_page();
        cold["availability"] = json!("unavailable");
        cold["backendId"] = Value::Null;
        cold["models"] = json!([]);
        cold["thinkingLevels"] = json!([]);
        cold["thinking"] = Value::Null;
        cold["pagination"]["snapshotId"] = json!("cold-b");
        cold["pagination"]["runtimeModelTotal"] = json!(0);
        cold["pagination"]["modelTotal"] = json!(0);
        let read = admit(&mut picker, read, cold);
        assert!(picker.pending());
        picker.owner_event(&OwnerEvent::Response(read), Some(&b));
        assert_eq!(picker.display.as_ref().unwrap().shown.as_ref().unwrap().id, "cold-b");
        assert_eq!(picker.search(), Some(opening));
        let (heading, actions) = picker.controls().unwrap();
        assert_eq!(heading, format!("本地模型目录 · 只读\n{NO_MODEL_RUNTIME}"));
        assert!(actions.iter().any(|(_, action, _)| *action == ModelAction::Refresh));
        assert!(picker.take_admitted_flight(true, false).0.is_none());
    }

    #[test]
    fn pending_thinking_apply_retains_the_live_scale_and_confirmed_value() {
        let (mut picker, selection) = fixture(CommandNavigation::Thinking { level: None });
        let read = admit(&mut picker, Flight::Snapshot, runtime_page());
        picker.owner_event(&OwnerEvent::Response(read), Some(&selection));
        let before = picker.thinking_scale().unwrap();
        let controls = picker.controls().unwrap();
        let apply = picker.stage_action(ModelAction::Choose(1)).unwrap();
        let mut next = runtime_page();
        next["thinking"] = json!("high");
        let response = admit(&mut picker, apply, next);
        assert!(picker.pending() && picker.choices_enabled());
        assert_eq!(picker.thinking_scale().unwrap(), ThinkingScale { desired: Some(1), ..before });

        picker.display.as_mut().unwrap().search = Some(ModelSearch { opening: picker.token, kind: ModelSearchKind::Thinking });
        assert!(picker.reuse_picker(&selection, &CommandNavigation::Model { provider_id: None }));
        let queued_model = picker.stage_action(ModelAction::Choose(1)).unwrap();
        assert!(picker.defer_if_pending(queued_model).is_none());
        assert!(picker.reuse_picker(&selection, &CommandNavigation::Thinking { level: None }));
        let scale = picker.thinking_scale().unwrap();
        assert_eq!((scale.current, scale.desired), (Some(0), Some(1)));
        assert_eq!(picker.flight.as_ref().unwrap().0.ticket, response.ticket);

        picker.owner_event(&OwnerEvent::Response(response), Some(&selection));
        let scale = picker.thinking_scale().unwrap();
        assert_eq!((scale.current, scale.desired), (Some(1), None));
        assert_eq!(picker.controls().unwrap().0, controls.0);
        assert!(matches!(picker.take_queued_flight(), Some(Flight::Apply(Apply { choice: Choice::Model(_), .. }))));
    }

    #[test]
    fn thinking_choices_coalesce_until_the_original_wire_reply() {
        let (mut picker, selection) = fixture(CommandNavigation::Thinking { level: None });
        let mut page = runtime_page();
        page["thinkingLevels"] = json!(["off", "medium", "high", "max"]);
        let read = admit(&mut picker, Flight::Snapshot, page.clone());
        picker.owner_event(&OwnerEvent::Response(read), Some(&selection));
        let original = picker.thinking_scale().unwrap();
        let a = picker.stage_action(ModelAction::Choose(1)).unwrap();
        page["thinking"] = json!("medium");
        page["pagination"]["snapshotId"] = json!("snapshot-after-a");
        let reply_a = admit(&mut picker, a, page.clone());
        for index in [2, 3] {
            let choice = picker.stage_action(ModelAction::Choose(index)).unwrap();
            assert!(picker.defer_if_pending(choice).is_none());
            assert!(picker.take_queued_flight().is_none());
            assert!(picker.pending() && picker.choices_enabled());
            assert_eq!(picker.thinking_scale().unwrap(), ThinkingScale { desired: Some(index), ..original.clone() });
        }
        let mut old_epoch = reply_a.clone();
        old_epoch.connection_epoch -= 1;
        picker.owner_event(&OwnerEvent::Response(old_epoch), Some(&selection));
        assert!(picker.pending());
        picker.owner_event(&OwnerEvent::Response(reply_a.clone()), Some(&selection));
        assert!(!picker.pending());
        assert_eq!(picker.thinking_scale().unwrap(), ThinkingScale { current: Some(1), desired: Some(3), ..original.clone() });
        let c = picker.take_queued_flight().unwrap();
        assert_eq!(c.request(picker.display.as_ref().unwrap()), Some(("setThinking", json!({"backendId":"backend-a", "level":"max"}))));
        let reply_c = admit(&mut picker, c, json!({"backendId":"backend-a", "thinking":"max"}));
        picker.owner_event(&OwnerEvent::Response(reply_a), Some(&selection));
        assert!(picker.pending());
        assert_eq!(picker.thinking_scale().unwrap().desired, Some(3));
        picker.owner_event(&OwnerEvent::Response(reply_c), Some(&selection));
        assert_eq!(picker.thinking_scale().unwrap(), ThinkingScale { current: Some(3), desired: None, ..original });
        assert!(picker.take_queued_flight().is_none() && !picker.pending());
    }

    #[test]
    fn model_receipt_withdraws_a_queued_stop_before_model_paging_finishes() {
        let (mut picker, selection) = fixture(CommandNavigation::Model { provider_id: None });
        picker.display.as_mut().unwrap().search = Some(ModelSearch { opening: picker.token, kind: ModelSearchKind::Model });
        let read = admit(&mut picker, Flight::Snapshot, runtime_page());
        picker.owner_event(&OwnerEvent::Response(read), Some(&selection));
        let apply = picker.stage_action(ModelAction::Choose(0)).unwrap();
        let mut next = runtime_page();
        next["selected"] = next["models"][0].clone();
        next["thinkingLevels"] = json!(["off", "medium"]);
        next["pagination"]["snapshotId"] = json!("snapshot-after-model");
        next["pagination"]["runtimeModelTotal"] = json!(3);
        next["pagination"]["modelTotal"] = json!(3);
        let reply = admit(&mut picker, apply, next);
        assert!(picker.reuse_picker(&selection, &CommandNavigation::Thinking { level: None }));
        let queued = picker.stage_action(ModelAction::Choose(1)).unwrap();
        assert!(picker.defer_if_pending(queued).is_none());
        assert!(picker.take_queued_flight().is_none());
        picker.owner_event(&OwnerEvent::Response(reply), Some(&selection));
        let scale = picker.thinking_scale().unwrap();
        assert_eq!(scale.levels, vec![(0, "off".into()), (2, "medium".into())]);
        assert_eq!(scale.desired, None);
        assert!(picker.take_queued_flight().is_none());
        let display = picker.display.as_ref().unwrap();
        assert!(display.loading.is_some());
        assert!(matches!(picker.opening_read(), Some(Flight::Page(2))));
        assert!(picker.stage_action(ModelAction::Choose(1)).is_err());
        assert!(picker.stage_action(ModelAction::Choose(2)).is_ok());
    }

    #[test]
    fn already_confirmed_queued_choices_are_consumed_without_losing_paging() {
        for navigation in [CommandNavigation::Model { provider_id: None }, CommandNavigation::Thinking { level: None }] {
            let (mut picker, selection) = fixture(navigation);
            picker.display.as_mut().unwrap().catalog_requested = true;
            let read = admit(&mut picker, Flight::Snapshot, runtime_page());
            picker.owner_event(&OwnerEvent::Response(read), Some(&selection));

            let mut page = runtime_page();
            page["selected"] = page["models"][1].clone();
            page["thinking"] = json!("high");
            page["pagination"]["modelTotal"] = json!(3);
            page["pagination"]["runtimeModelTotal"] = json!(3);
            let reply = admit(&mut picker, Flight::Snapshot, page);
            let choice = picker.stage_action(ModelAction::Choose(1)).unwrap();
            assert!(picker.defer_if_pending(choice).is_none());
            picker.owner_event(&OwnerEvent::Response(reply), Some(&selection));
            let display = picker.display.as_ref().unwrap();
            assert_eq!(display.loading.as_ref().unwrap().next_offset(), Some(2));
            assert!(matches!(picker.take_admitted_flight(true, true), (Some(Flight::Page(2)), true)));

            assert!(picker.controls().unwrap().1.iter().any(|(_, action, _)| *action == ModelAction::Current(1)));
            assert!(picker.stage_action(ModelAction::Choose(1)).is_err());

            // The fallback path must also consume a now-redundant intent when
            // a request finishes without a complete replacement page.
            let mut failed = admit(&mut picker, Flight::Page(2), Value::Null);
            failed.result = Err("fixture page failed".into());
            let choice = picker.stage_action(ModelAction::Choose(1)).unwrap();
            assert!(picker.defer_if_pending(choice).is_none());
            picker.owner_event(&OwnerEvent::Response(failed), Some(&selection));
            assert!(picker.display.as_ref().unwrap().queued.is_some());
            assert!(picker.take_queued_flight().is_none());
            assert!(picker.display.as_ref().unwrap().queued.is_none());
        }
    }

    #[test]
    fn partial_setter_receipt_adopts_verified_levels_and_retires_the_queued_stop() {
        let (mut picker, selection) = fixture(CommandNavigation::Model { provider_id: None });
        assert!(picker.observe_runtime(Some(&selection), Some("backend-a")));
        picker.display.as_mut().unwrap().search = Some(ModelSearch { opening: picker.token, kind: ModelSearchKind::Model });
        let mut page = runtime_page();
        page["selected"] = page["models"][0].clone();
        let read = admit(&mut picker, Flight::Snapshot, page);
        picker.owner_event(&OwnerEvent::Response(read), Some(&selection));
        let apply = picker.stage_action(ModelAction::Choose(1)).unwrap();
        let reply = admit(&mut picker, apply, json!({"backendId":"backend-a",
            "pagination":{"snapshotId":"partial-with-new-stops", "modelOffset":0},
            "thinkingLevels":["off", "medium"], "thinking":null}));
        assert!(picker.reuse_picker(&selection, &CommandNavigation::Thinking { level: None }));
        let before = picker.thinking_scale().unwrap();
        let queued = picker.stage_action(ModelAction::Choose(1)).unwrap();
        assert!(picker.defer_if_pending(queued).is_none());
        picker.owner_event(&OwnerEvent::Response(reply), Some(&selection));
        assert!(picker.take_queued_flight().is_none());
        let scale = picker.thinking_scale().unwrap();
        assert_eq!(scale.token, before.token);
        assert_ne!(scale.snapshot, before.snapshot);
        assert_eq!(scale.levels, vec![(0, "off".into()), (2, "medium".into())]);
        assert_eq!((scale.current, scale.desired), (None, None));
        let status = picker.runtime_status(&selection, Some("backend-a")).unwrap();
        assert_eq!(status.model.as_deref(), Some("p/family/one · api-a"));
        assert_eq!(status.thinking, None);
        assert!(status.can_choose_thinking());
        assert!(picker.stage_action(ModelAction::Choose(1)).is_err());

        let apply = picker.stage_action(ModelAction::Choose(2)).unwrap();
        let reply = admit(&mut picker, apply, json!({"backendId":"backend-a",
            "pagination":{"snapshotId":"partial-with-bad-stops"},
            "thinkingLevels":["high", false], "thinking":"medium"}));
        picker.owner_event(&OwnerEvent::Response(reply), Some(&selection));
        assert_eq!(picker.thinking_scale().unwrap(), ThinkingScale { current: Some(1), ..scale });
    }

    #[test]
    fn settled_setter_failure_does_not_retry_and_allows_an_explicit_choice() {
        let (mut picker, selection) = fixture(CommandNavigation::Thinking { level: None });
        let read = admit(&mut picker, Flight::Snapshot, runtime_page());
        picker.owner_event(&OwnerEvent::Response(read), Some(&selection));
        let apply = picker.stage_action(ModelAction::Choose(1)).unwrap();
        let mut reply = admit(&mut picker, apply, Value::Null);
        let again = picker.stage_action(ModelAction::Choose(1)).unwrap();
        assert!(picker.defer_if_pending(again).is_none());
        reply.result = Err("fixture setter failed".into());
        picker.owner_event(&OwnerEvent::Response(reply), Some(&selection));
        assert!(!picker.pending() && picker.choices_enabled());
        assert!(picker.take_queued_flight().is_none());
        assert_eq!(picker.thinking_scale().unwrap().desired, None);
        assert_eq!(picker.controls().unwrap().0, format!("选择思考等级\n{APPLY_FAILED}"));
        assert_eq!(picker.display.as_ref().unwrap().reply_error.as_deref(), Some("fixture setter failed"));
        let fresh = picker.stage_action(ModelAction::Choose(1)).unwrap();
        assert!(picker.defer_if_pending(fresh).is_some());
    }

    #[test]
    fn failed_replacement_page_keeps_displayed_candidates_usable() {
        let (mut picker, selection) = fixture(CommandNavigation::Model { provider_id: None });
        let read = admit(&mut picker, Flight::Snapshot, runtime_page());
        picker.owner_event(&OwnerEvent::Response(read), Some(&selection));
        let before = picker.display.as_ref().unwrap().page.as_ref().unwrap().models.clone();
        let cards = picker.controls().unwrap().1;
        let mut replacement = runtime_page();
        replacement["models"][0]["visible"] = json!(false);
        replacement["pagination"]["modelTotal"] = json!(3);
        replacement["pagination"]["runtimeModelTotal"] = json!(3);
        let read = admit(&mut picker, Flight::Snapshot, replacement);
        assert_eq!(picker.controls().unwrap().1, cards);
        picker.owner_event(&OwnerEvent::Response(read), Some(&selection));
        assert!(picker.choices_enabled()); // Loading and displayed snapshots differ.
        let mut failed = admit(&mut picker, Flight::Page(2), Value::Null);
        failed.result = Err("fixture transport error".into());
        assert_eq!(picker.controls().unwrap().1, cards);
        picker.owner_event(&OwnerEvent::Response(failed), Some(&selection));
        assert_eq!(picker.controls().unwrap(), (format!("选择会话模型\n{READ_FAILED}"), cards));
        assert!(picker.take_admitted_flight(true, false).0.is_none());
        assert!(picker.choices_enabled());
        assert_eq!(picker.display.as_ref().unwrap().reply_error.as_deref(), Some("fixture transport error"));
        let display = picker.display.as_ref().unwrap();
        assert_eq!(display.page.as_ref().unwrap().models, before);
        assert!(display.loading.is_none() && !display.snapshot_requested);
        assert_eq!(display.notice, READ_FAILED);
        assert!(!picker.pending());
        assert!(picker.stage_action(ModelAction::Choose(1)).is_ok());
    }

    #[test]
    fn current_model_and_thinking_rows_cannot_stage_an_apply() {
        for navigation in [CommandNavigation::Model { provider_id: None }, CommandNavigation::Thinking { level: None }] {
            let (mut picker, selection) = fixture(navigation);
            let mut page = runtime_page();
            page["selected"] = page["models"][0].clone();
            let read = admit(&mut picker, Flight::Snapshot, page);
            picker.owner_event(&OwnerEvent::Response(read), Some(&selection));
            let (_, actions) = picker.controls().unwrap();
            assert!(actions.iter().any(|(_, action, _)| *action == ModelAction::Current(0)));
            assert!(!actions.iter().any(|(_, action, _)| *action == ModelAction::Choose(0)));
            assert!(picker.stage_action(ModelAction::Choose(0)).is_err());
            assert!(!picker.pending());
        }
    }

    #[test]
    fn wrong_backend_setter_receipt_preserves_display_and_explicit_choice() {
        let (mut picker, selection) = fixture(CommandNavigation::Thinking { level: Some("high".into()) });
        let read = admit(&mut picker, Flight::Snapshot, runtime_page());
        picker.owner_event(&OwnerEvent::Response(read), Some(&selection));
        let apply = picker.stage_action(ModelAction::Choose(1)).unwrap();
        assert_eq!(apply.request(picker.display.as_ref().unwrap()), Some(("setThinking", json!({"backendId":"backend-a", "level":"high"}))));
        let before = picker.thinking_scale().unwrap();
        let rows = picker.controls().unwrap().1;
        let mut wrong = runtime_page();
        wrong["thinking"] = json!("high");
        wrong["backendId"] = json!("backend-b");
        let reply = admit(&mut picker, apply, wrong);
        picker.owner_event(&OwnerEvent::Response(reply), Some(&selection));
        assert!(!picker.pending());
        assert_eq!(picker.display.as_ref().unwrap().notice, APPLY_FAILED);
        assert_eq!(picker.controls().unwrap(), (format!("选择思考等级\n{APPLY_FAILED}"), rows));
        assert_eq!(picker.thinking_scale().unwrap(), before);
        assert!(picker.choices_enabled());
        assert!(picker.stage_action(ModelAction::Choose(1)).is_ok());
    }

    #[test]
    fn explicit_draft_start_retires_old_read_and_preserves_the_wire_target() {
        for navigation in [CommandNavigation::Model { provider_id: None }, CommandNavigation::Thinking { level: None }] {
            let thinking = matches!(navigation, CommandNavigation::Thinking { .. });
            let (mut picker, mut selection) = fixture(navigation);
            selection.target.session_path = None;
            selection.target.session_id = None;
            let display = picker.display.as_mut().unwrap();
            display.selection = selection.clone();
            picker.wire.set_scope(picker_scope(8, &selection));
            let cold = admit(&mut picker, Flight::Snapshot, runtime_page());
            assert!(picker.observe_runtime(Some(&selection), Some("backend-a")));
            assert!(picker.pending());
            picker.owner_event(&OwnerEvent::Response(cold), Some(&selection));
            assert!(!picker.pending());
            assert!(picker.display.as_ref().unwrap().snapshot_requested);
            assert!(picker.stage_action(ModelAction::Choose(1)).is_err());

            let mut page = runtime_page();
            page["selected"] = page["models"][0].clone();
            if thinking { page["thinking"] = Value::Null; }
            let snapshot = admit(&mut picker, Flight::Snapshot, page.clone());
            assert_eq!(snapshot.result.as_ref().unwrap()["target"], selection.target.wire(selection.revision));
            picker.owner_event(&OwnerEvent::Response(snapshot), Some(&selection));
            let status = picker.runtime_status(&selection, Some("backend-a")).unwrap();
            assert!(status.can_choose_thinking());
            assert_eq!(status.model.as_deref(), Some("p/family/one · api-a"));
            assert_eq!(status.thinking.as_deref(), if thinking { None } else { Some("off") });
            let apply = picker.stage_action(ModelAction::Choose(1)).unwrap();
            let wanted = if thinking {
                page["thinking"] = json!("high");
                ("setThinking", json!({"backendId":"backend-a", "level":"high"}))
            } else {
                page["selected"] = page["models"][1].clone();
                ("setModel", json!({"backendId":"backend-a", "provider":"q", "id":"two", "transport":"api-b"}))
            };
            assert_eq!(apply.request(picker.display.as_ref().unwrap()), Some(wanted));
            let receipt = admit(&mut picker, apply, page);
            assert_eq!(receipt.result.as_ref().unwrap()["target"], selection.target.wire(selection.revision));
            picker.owner_event(&OwnerEvent::Response(receipt), Some(&selection));
            let (title, actions) = picker.controls().unwrap();
            assert_eq!(title, if thinking { "选择思考等级" } else { "选择会话模型" });
            assert!(actions.iter().any(|(_, action, _)| *action == ModelAction::Current(1)));
        }
    }

    #[test]
    fn allocation_does_not_turn_an_old_cold_reply_into_runtime_confirmation() {
        let (mut picker, bound) = fixture(CommandNavigation::Model { provider_id: None });
        let mut original = bound.clone();
        original.target = ConversationTarget::new_session(bound.target.cwd.clone());
        picker.display.as_mut().unwrap().selection = original.clone();
        picker.wire.set_scope(picker_scope(8, &original));
        let cold = json!({"availability":"unavailable", "backendId":null, "models":[],
            "thinkingLevels":[], "selected":null, "thinking":null,
            "catalogAvailability":"available", "catalog":{"source":"fixed-sdk-builtin-and-models-json",
                "models":[{"provider":"p", "id":"family/one", "transport":"api-a", "visible":true}]},
            "pagination":{"snapshotId":"cold", "provider":null, "providerOffset":0, "modelOffset":0,
                "modelTotal":1, "runtimeModelTotal":0, "catalogModelTotal":1, "subagentModelTotal":0, "pageSize":2}});
        let reply = admit(&mut picker, Flight::Snapshot, cold);
        assert!(picker.handoff_selection(&original, &bound, "backend-a", Some("backend-a")));
        assert_eq!(picker.wire.scope(), &picker_scope(8, &original));
        picker.owner_event(&OwnerEvent::Response(reply), Some(&bound));
        assert_eq!(picker.wire.scope(), &picker_scope(8, &bound));
        assert!(picker.runtime_status(&bound, Some("backend-a")).is_none());
        assert!(!picker.choices_enabled());
        assert!(!picker.take_applied_parameter(&bound));
        assert!(picker.controls().unwrap().1.iter().any(|(_, action, label)|
            matches!(action, ModelAction::Choose(_)) && label.starts_with("family/one\0")));
        assert!(matches!(picker.opening_read(), Some(Flight::Snapshot)));
    }

    #[test]
    fn cold_catalog_pages_render_only_explicitly_visible_read_only_cards() {
        let (mut picker, selection) = fixture(CommandNavigation::Model { provider_id: None });
        // Raw catalog metadata has no visibility flag; the host decorates the wire rows.
        let catalog_row = |provider: &str, id: &str, name: &str| json!({
            "provider":provider, "id":id, "name":name, "transport":"api", "api":"api",
            "reasoning":false, "contextWindow":32768, "maxTokens":4096,
            "cost":{"input":0, "output":0, "cacheRead":0, "cacheWrite":0}
        });
        let mut disabled = catalog_row("disabled", "two", "Disabled Catalog Model");
        disabled["visible"] = json!(false);
        let mut cold = json!({
            "availability":"unavailable", "backendId":null, "models":[],
            "thinkingLevels":[], "selected":null, "thinking":null,
            "catalogAvailability":"available", "catalog":{
                "source":"fixed-sdk-builtin-and-models-json",
                "providers":[{"id":"legacy", "name":"Legacy Provider", "configured":"unknown"},
                    {"id":"disabled", "name":"Disabled Provider", "configured":"unknown"}],
                "models":[catalog_row("legacy", "one", "Unmarked Catalog Model"), disabled]
            },
            "providersAvailability":"available", "providers":[
                {"id":"legacy", "name":"Legacy Provider", "configured":"unknown", "visible":true},
                {"id":"disabled", "name":"Disabled Provider", "configured":"unknown", "visible":false}
            ],
            "subagentModelsAvailability":"available", "subagentModels":[
                {"provider":"legacy", "id":"one"}, {"provider":"disabled", "id":"two"}
            ],
            "subagents":null, "authentication":"unsupported",
            "pagination":{"snapshotId":"cold-a", "provider":null, "providerOffset":0, "providerTotal":3,
                "modelOffset":0, "modelTotal":3, "runtimeModelTotal":0, "catalogModelTotal":3,
                "subagentModelTotal":3, "pageSize":2}
        });
        let read = admit(&mut picker, Flight::Snapshot, cold.clone());
        picker.owner_event(&OwnerEvent::Response(read), Some(&selection));
        let (_, actions) = picker.controls().unwrap();
        assert_eq!(actions.iter().map(|(_, action, _)| *action).collect::<Vec<_>>(),
            [ModelAction::Close, ModelAction::Refresh]);
        // Even an entirely hidden prefix advances by the original wire stride.
        let (Some(tail @ Flight::Page(2)), false) = picker.take_admitted_flight(true, true) else { panic!("expected a read-only catalog continuation") };
        cold["pagination"]["modelOffset"] = json!(2);
        let mut enabled = catalog_row("enabled", "three", "Enabled Catalog Model");
        enabled["visible"] = json!(true);
        cold["catalog"]["models"] = json!([enabled]);
        cold["subagentModels"] = json!([{"provider":"enabled", "id":"three"}]);
        let read = admit(&mut picker, tail, cold);
        picker.owner_event(&OwnerEvent::Response(read), Some(&selection));
        let (text, actions) = picker.controls().unwrap();
        assert!(text.ends_with(CATALOG_ONLY));
        assert!(actions.iter().all(|(_, action, _)| !matches!(action, ModelAction::Current(_))));
        // Composer search consumes these projected labels.
        let matches: Vec<_> = actions.iter().filter(|(_, _, label)| label.to_lowercase().contains("catalog model")).collect();
        assert_eq!(matches.len(), 1);
        assert_eq!(matches[0].1, ModelAction::Choose(2));
        assert!(matches[0].2.starts_with("Enabled Catalog Model\0"));
        assert!(!picker.choices_enabled());
        assert!(picker.stage_action(ModelAction::Choose(2)).is_err());
        assert!(matches!(picker.take_admitted_flight(true, true), (None, false)));
        assert!(picker.runtime_status(&selection, None).is_none());
    }

    #[test]
    fn a_withdrawn_model_keeps_its_index_but_never_produces_a_card() {
        let (mut picker, selection) = fixture(CommandNavigation::Model { provider_id: None });
        let read = admit(&mut picker, Flight::Snapshot, runtime_page());
        picker.owner_event(&OwnerEvent::Response(read), Some(&selection));
        let mut next = runtime_page();
        next["models"] = json!([next["models"][1].clone()]);
        next["pagination"]["runtimeModelTotal"] = json!(1);
        next["pagination"]["modelTotal"] = json!(1);
        let read = admit(&mut picker, Flight::Snapshot, next);
        picker.owner_event(&OwnerEvent::Response(read), Some(&selection));
        let (text, actions) = picker.controls().unwrap();
        assert!(!text.contains("family/one"));
        assert!(!actions.iter().any(|(_, _, label)| label.contains("family/one")));
        assert!(actions.iter().any(|(_, action, _)| *action == ModelAction::Choose(1)));
    }

    #[test]
    fn browse_uses_latest_visibility_and_spaced_sdk_names_for_card_search() {
        let (mut picker, selection) = fixture(CommandNavigation::Model { provider_id: None });
        let read = admit(&mut picker, Flight::Snapshot, runtime_page());
        picker.owner_event(&OwnerEvent::Response(read), Some(&selection));
        let mut next = runtime_page();
        next["models"][0]["visible"] = json!(false);
        next["models"][0]["name"] = json!("Hidden Real SDK name");
        next["models"][1]["name"] = json!("Real SDK name");
        let read = admit(&mut picker, Flight::Snapshot, next);
        picker.owner_event(&OwnerEvent::Response(read), Some(&selection));
        let (text, actions) = picker.controls().unwrap();
        assert_eq!(text, "选择会话模型");
        assert!(actions.iter().all(|(_, action, _)| *action != ModelAction::Choose(0)));
        // Composer search consumes these projected labels.
        let matches: Vec<_> = actions.iter().filter(|(_, _, label)| label.to_lowercase().contains("real sdk name")).collect();
        assert_eq!(matches.len(), 1);
        assert_eq!(matches[0].1, ModelAction::Choose(1));
        assert!(matches[0].2.starts_with("Real SDK name\0"));
    }

    #[test]
    fn thinking_scale_tracks_distinct_runtime_stops_without_renumbering_actions() {
        let (mut picker, selection) = fixture(CommandNavigation::Thinking { level: None });
        let read = admit(&mut picker, Flight::Snapshot, runtime_page());
        picker.owner_event(&OwnerEvent::Response(read), Some(&selection));
        let before = picker.thinking_scale().unwrap();
        let mut next = runtime_page();
        next["pagination"]["snapshotId"] = json!("snapshot-b");
        next["thinkingLevels"] = json!(["off", "off", "high"]);
        let read = admit(&mut picker, Flight::Snapshot, next.clone());
        picker.owner_event(&OwnerEvent::Response(read), Some(&selection));
        assert_eq!(picker.thinking_scale().unwrap(), before);

        next["thinkingLevels"] = json!(["high", "off"]);
        let read = admit(&mut picker, Flight::Snapshot, next.clone());
        picker.owner_event(&OwnerEvent::Response(read), Some(&selection));
        let reordered = picker.thinking_scale().unwrap();
        assert_eq!(reordered.token, before.token);
        assert_ne!(reordered.snapshot, before.snapshot);
        assert_eq!(reordered.levels, vec![(1, "high".into()), (0, "off".into())]);
        assert_eq!(reordered.current, Some(1));

        next["pagination"]["snapshotId"] = json!("snapshot-c");
        next["thinkingLevels"] = json!(["high", "max", "max"]);
        let read = admit(&mut picker, Flight::Snapshot, next.clone());
        picker.owner_event(&OwnerEvent::Response(read), Some(&selection));
        let scale = picker.thinking_scale().unwrap();
        assert_eq!(scale.levels, vec![(1, "high".into()), (2, "max".into())]);
        assert_eq!(scale.current, None);
        let apply = picker.stage_action(ModelAction::Choose(scale.levels[1].0)).unwrap();
        assert_eq!(apply.request(picker.display.as_ref().unwrap()), Some(("setThinking", json!({"backendId":"backend-a", "level":"max"}))));

        next["thinkingLevels"] = json!([]);
        let read = admit(&mut picker, Flight::Snapshot, next);
        picker.owner_event(&OwnerEvent::Response(read), Some(&selection));
        assert!(picker.thinking_scale().is_none());
    }

    #[test]
    fn provider_names_decorate_session_models_without_accepting_provider_cursors() {
        let mut page = runtime_page();
        page["providersAvailability"] = json!("available");
        page["pagination"]["providerTotal"] = json!(1);
        page["providers"] = json!([{"id":"p", "name":"Provider P", "configured":"unknown", "visible":true}]);
        let before = Model::parse(&page["models"][0]).unwrap();
        page["models"][0]["name"] = json!("Model One");
        let parsed = Page::parse(&page).unwrap();
        assert_eq!(parsed.model_label(&parsed.models[0]), "Model One\0p/family/one · api-a Provider P");
        assert_eq!(parsed.models[0], before, "display names are excluded from exact identity");
        page["pagination"]["providerOffset"] = json!(2);
        assert!(Page::parse(&page).is_none());
    }

    #[test]
    fn owner_fault_drops_unsent_choice_but_keeps_actual_pending() {
        let (mut picker, selection) = fixture(CommandNavigation::Thinking { level: None });
        let read = admit(&mut picker, Flight::Snapshot, runtime_page());
        picker.owner_event(&OwnerEvent::Response(read), Some(&selection));
        let first = picker.stage_action(ModelAction::Choose(1)).unwrap();
        let reply = admit(&mut picker, first, json!({"backendId":"backend-a", "thinking":"high"}));
        let next = picker.stage_action(ModelAction::Choose(0)).unwrap();
        assert!(picker.defer_if_pending(next).is_none());
        picker.owner_event(&OwnerEvent::Fault { epoch: 8, code: "fixture fault" }, Some(&selection));
        assert!(picker.pending() && picker.thinking_scale().is_none());
        picker.owner_event(&OwnerEvent::Response(reply), Some(&selection));
        assert!(!picker.pending() && picker.take_queued_flight().is_none());
    }

    #[test]
    fn picker_retirement_drops_the_unsent_choice_but_keeps_the_actual_flight() {
        for retire in ["hidden", "route", "backend"] {
            let (mut picker, selection) = fixture(CommandNavigation::Model { provider_id: None });
            let read = admit(&mut picker, Flight::Snapshot, runtime_page());
            assert!(picker.pending() && !picker.apply_pending());
            picker.owner_event(&OwnerEvent::Response(read), Some(&selection));
            let apply = picker.stage_action(ModelAction::Choose(0)).unwrap();
            let mut payload = runtime_page();
            payload["selected"] = payload["models"][0].clone();
            let reply = admit(&mut picker, apply, payload);
            let next = picker.stage_action(ModelAction::Choose(1)).unwrap();
            assert!(picker.defer_if_pending(next).is_none());
            match retire {
                "hidden" => picker.retire_display(),
                "route" => {
                    let mut stale = reply.clone();
                    stale.connection_epoch -= 1;
                    let mut other = selection.clone();
                    other.route = "route-b".into();
                    picker.owner_event(&OwnerEvent::Response(stale), Some(&other));
                }
                "backend" => { assert!(picker.observe_runtime(Some(&selection), Some("backend-b"))); }
                _ => unreachable!(),
            }
            assert!(picker.pending() && picker.apply_pending());
            assert!(!picker.choices_enabled());
            picker.open_display(&selection, CommandNavigation::Thinking { level: None }).unwrap();
            assert!(picker.search().is_some() && picker.pending() && picker.opening_read().is_none());
            picker.owner_event(&OwnerEvent::Response(reply), Some(&selection));
            assert!(!picker.pending() && !picker.apply_pending() && !picker.choices_enabled());
            assert!(picker.take_queued_flight().is_none());
            assert!(picker.opening_read().is_some());
        }
    }
}
