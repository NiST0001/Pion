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
    business_wire::{BusinessPanelState, BusinessScope},
    read_only_owner::{OwnerEvent, OwnerState, ReadOnlyOwner},
};
use serde_json::{Value, json};

use crate::{backend_chat::Selection, backend_commands::CommandNavigation};

const SAFE_INTEGER: u64 = 9_007_199_254_740_991;
const PAGE_SIZE: usize = 32;
const STALE: &str = "模型选择控件已失效。";
const BUSY: &str = "正在等待上一次模型操作收口。";
const NOT_SENT: &str = "模型请求未发出。";
const READ_FAILED: &str = "模型元数据读取失败，可手动刷新。";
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
            provider: identity(&value["provider"], 128)?.into(),
            id: identity(&value["id"], 256)?.into(),
            transport: identity(&value["transport"], 64)?.into(),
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
        Some(Self { id: identity(&value["id"], 128)?.into(), name: name.into() })
    }
}

fn display_name(value: &Value) -> Option<&str> {
    let name = value.as_str()?;
    (!name.is_empty() && name.encode_utf16().take(257).count() <= 256
        && !name.chars().any(char::is_control)).then_some(name)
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
struct Apply { backend: String, choice: Choice }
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

    fn needs_dispatch(&self, page: &Page) -> bool {
        page.backend.as_ref() == Some(&self.backend) && !self.confirmed_by(page) && match &self.choice {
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
            Choice::Thinking(_) => identity(&payload["thinking"], 64).is_some(),
        }
    }

    fn read_values(&self, payload: &Value, latest: &Page) -> Option<Page> {
        if payload["backendId"].as_str() != Some(self.backend.as_str())
            || latest.backend.as_ref() != Some(&self.backend)
            || payload["pagination"].get("modelOffset").is_some_and(|v| v.as_u64() != Some(0))
        { return None; }
        let selected = Model::parse(&payload["selected"]);
        let thinking = identity(&payload["thinking"], 64);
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
        let id = identity(&p["snapshotId"], 256)?.to_owned();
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
            ("available", v) => Some(identity(v, 256)?.to_owned()),
            ("unavailable", Value::Null) => None,
            _ => return None,
        };
        let models = rows(&value["models"], runtime_total, model_offset, stride)?;
        match (value["catalogAvailability"].as_str()?, value.get("catalog")?) {
            ("available", c) if c["source"] == "fixed-sdk-builtin-and-models-json" => {
                rows(&c["models"], catalog_total, model_offset, stride)?;
            }
            ("unavailable", Value::Null) if catalog_total == 0 => (),
            _ => return None,
        };
        if let Some(submodels) = value.get("subagentModels") {
            let rows = submodels.as_array()?;
            if rows.len() != subagent_total.saturating_sub(model_offset).min(stride)
                || rows.iter().any(|row| identity(&row["provider"], 128).is_none() || identity(&row["id"], 256).is_none()) { return None; }
        } else if subagent_total != 0 { return None; }
        let levels = thinking_levels(&value["thinkingLevels"])?;
        let selected = match value.get("selected")? {
            Value::Null => None,
            v => Some(Model::parse(v)?),
        };
        let thinking = match value.get("thinking")? {
            Value::Null => None,
            v => Some(identity(v, 64)?.to_owned()),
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
        (offset < self.runtime_total).then_some(offset)
    }

    fn model_label(&self, model: &Model) -> String {
        let name = model.name.as_deref().unwrap_or(&model.id);
        let provider = self.provider_labels.iter().find(|provider| provider.id == model.provider)
            .map_or("", |provider| provider.name.as_str());
        // Metadata excludes control characters. Only the first field is
        // painted; the rest keeps exact identities searchable.
        format!("{name}\0{} {provider}", model.label())
    }
}

fn model_count(value: &Value) -> Option<usize> {
    let n = value.as_u64()?;
    (n <= SAFE_INTEGER).then(|| usize::try_from(n).ok()).flatten()
}

fn page_stride(value: &Value) -> Option<usize> {
    let stride = usize::try_from(value["pagination"]["pageSize"].as_u64()?).ok()?;
    (1..=PAGE_SIZE).contains(&stride).then_some(stride)
}

fn rows(value: &Value, total: usize, offset: usize, stride: usize) -> Option<Vec<Model>> {
    let rows = value.as_array()?;
    if rows.len() != total.saturating_sub(offset).min(stride) { return None; }
    rows.iter().map(Model::parse).collect()
}

fn thinking_levels(value: &Value) -> Option<Vec<String>> {
    let levels = value.as_array()?;
    if levels.len() > 32 { return None; }
    levels.iter().map(|v| identity(v, 64).map(str::to_owned)).collect()
}

fn identity(value: &Value, limit: usize) -> Option<&str> {
    let text = value.as_str()?;
    (!text.is_empty() && text.encode_utf16().take(limit + 1).count() <= limit
        && !text.chars().any(|c| c.is_control() || c.is_whitespace() || c == '\u{feff}')).then_some(text)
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
    // Keep display indices stable while a replacement runtime snapshot pages in.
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
    refresh_prepared: bool,
    allow_recovery: bool,
    exact_parameter_consumed: bool,
    exact_parameter: Option<ExactParameter>,
    search: Option<ModelSearch>,
    completed_search: Option<ModelSearch>,
    // A model-directory read already requested by the user may finish paging
    // while the thinking page is shown. Presentation never drives the read lane.
    catalog_requested: bool,
}

impl Display {
    fn complete_search(&mut self) {
        if let Some(search) = self.search.take() {
            self.completed_search = Some(search);
        }
    }

    fn paging(&self) -> Option<&Page> {
        self.loading.as_ref().or(self.page.as_ref())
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
            self.publish_thinking(latest, &latest.id);
        }
    }

    fn publish_thinking(&mut self, latest: &Page, snapshot: &str) {
        if let Some((page, shown)) = self.page.as_mut().zip(self.shown.as_mut())
            && (shown.levels != latest.levels || shown.thinking != latest.thinking)
        {
            // Every runtime page carries the full thinking metadata. It can
            // settle even while replacement model rows are still paging in.
            let shown = Rc::make_mut(shown);
            page.levels = stable_rows(std::mem::take(&mut page.levels), latest.levels.clone());
            shown.levels.clone_from(&latest.levels);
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
        Some(Apply { backend: source.backend.clone()?, choice })
    }

    /// Resolve only against the latest complete authoritative runtime rows.
    /// Stable display rows may include retired models, so they only supply the
    /// final action index after an exact runtime match has been established.
    fn take_exact_parameter_action(&mut self, backend: &str) -> Option<ModelAction> {
        if self.exact_parameter_consumed || self.refresh_prepared {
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
            backend: accepted_backend, choice: accepted_choice,
        })) = (&self.exact_parameter, flight)
            && backend == accepted_backend && choice == accepted_choice
        {
            self.exact_parameter = Some(ExactParameter::Applied);
        }
    }

    fn accepts_backend(&self, page: &Page, prepared: Option<&Prepared>) -> bool {
        if let Some(prepared) = prepared { return page.backend.as_ref() == Some(&prepared.backend); }
        if let Some(backend) = self.shown.as_ref().and_then(|page| page.backend.as_ref()) {
            return page.backend.as_ref() == Some(backend);
        }
        self.selection.target.session_path.is_some() || self.allow_recovery || page.backend.is_none()
    }
}

pub(crate) struct PreparedModelStatus {
    pub model: Option<String>,
    pub thinking: Option<String>,
    levels: Vec<String>,
}
impl PreparedModelStatus {
    pub(crate) fn can_choose_thinking(&self) -> bool {
        self.model.is_some() && self.levels.iter().any(|level| Some(level) != self.thinking.as_ref())
    }

    fn from_page(page: &Page) -> Self {
        Self { model: page.selected.as_ref().map(Model::label),
            thinking: page.thinking.clone().filter(|level| page.levels.contains(level)), levels: page.levels.clone() }
    }
}

struct Prepared {
    selection: Selection,
    backend: String,
    sampled: bool,
    status: Option<PreparedModelStatus>,
}

enum Flight {
    Status,
    Snapshot,
    Page(usize),
    Apply(Apply),
}
impl Flight {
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
    flight: Option<(u64, Flight)>,
    display: Option<Display>,
    prepared: Option<Prepared>,
    token: u64,
}
impl BackendModels {
    pub fn new(owner: Rc<RefCell<ReadOnlyOwner>>, tickets: Rc<Cell<u64>>) -> Self {
        let epoch = owner.borrow().connection_epoch();
        Self { owner, epoch, wire: BusinessPanelState::new("models", tickets), flight: None, display: None, prepared: None, token: 0 }
    }

    pub fn pending(&self) -> bool { self.wire.busy() }

    /// Only a submitted write owns selection; reads still drain in the wire slot.
    pub(crate) fn apply_pending(&self) -> bool {
        matches!(&self.flight, Some((_, Flight::Apply(_))))
    }

    pub(crate) fn prepared_status(&self, selection: &Selection, backend: &str) -> Option<&PreparedModelStatus> {
        self.prepared.as_ref().filter(|p| &p.selection == selection && p.backend == backend)?.status.as_ref()
    }

    /// Retire the old projection without releasing its in-flight request.
    pub(crate) fn observe_prepared(&mut self, current: Option<&Selection>, backend: Option<&str>) -> bool {
        self.observe_selection(current);
        let next = current.zip(backend);
        let old = self.prepared.as_ref().map(|p| (&p.selection, p.backend.as_str()));
        if old == next { return false; }
        self.prepared = next.map(|(selection, backend)| Prepared {
            selection: selection.clone(), backend: backend.to_owned(), sampled: false, status: None,
        });
        if let Some(display) = self.display.as_mut() {
            display.loading = None;
            display.runtime = None;
            display.shown = None;
            display.thinking_candidates = None;
            display.queued = None;
            self.token = self.token.saturating_add(1);
            display.refresh_prepared = self.prepared.is_some();
            if !matches!(display.exact_parameter, Some(ExactParameter::Applied)) { display.exact_parameter = None; }
            let scope = self.wire.scope().clone();
            self.wire.set_scope(BusinessScope { active: false, ..scope.clone() });
            self.wire.set_scope(scope);
        } else {
            let mut scope = self.wire.scope().clone();
            scope.active = false;
            self.wire.set_scope(scope);
        }
        true
    }

    pub(crate) fn sync_prepared(&mut self, current: Option<&Selection>, backend: Option<&str>, admitted: bool) -> bool {
        let changed = self.observe_prepared(current, backend);
        if !admitted || self.pending() || self.ready().is_err() { return changed; }
        let had_queued = self.display.as_ref().is_some_and(|d| d.queued.is_some());
        if let Some(flight) = self.take_queued_flight() {
            let _ = self.dispatch(flight);
        } else if self.display.as_ref().is_some_and(|d| d.refresh_prepared) {
            let _ = self.dispatch(Flight::Snapshot);
        } else if self.display.is_none() && let Some(p) = self.prepared.as_mut().filter(|p| !p.sampled) {
            p.sampled = true;
            self.wire.set_scope(picker_scope(self.epoch, &p.selection));
            let _ = self.send(Flight::Status, "snapshot", json!({}));
        } else { return changed || had_queued; }
        true
    }

    pub(crate) fn runtime_failed(&mut self, selection: &Selection, error: &'static str) -> bool {
        let Some(display) = self.display.as_mut().filter(|display| &display.selection == selection) else { return false; };
        let changed = display.notice != error || display.refresh_prepared;
        display.notice = error;
        display.refresh_prepared = false;
        if !matches!(display.exact_parameter, Some(ExactParameter::Applied)) { display.exact_parameter = None; }
        changed
    }

    pub fn retire_display(&mut self) {
        if self.display.take().is_none() { return; }
        let mut scope = self.wire.scope().clone();
        scope.active = false;
        self.wire.set_scope(scope);
    }

    /// Call only after the original owner's joined outcome (never a timeout).
    pub fn owner_joined(&mut self) {
        self.retire_display();
        self.wire.owner_closed(self.epoch);
        self.flight = None;
        self.prepared = None;
        self.epoch = 0;
    }

    pub fn open(&mut self, selection: &Selection, navigation: CommandNavigation, allow_recovery: bool, wait_for_start: bool) -> Result<(), &'static str> {
        self.observe_selection(Some(selection));
        if self.pending() { return Err(BUSY); }
        let target = &selection.target;
        if selection.route.is_empty() || !(1..=SAFE_INTEGER).contains(&selection.revision)
            || !target.valid() || !Path::new(&target.cwd).is_absolute()
            || target.session_path.as_deref().is_some_and(|p| !Path::new(p).is_absolute())
        {
            return Err(STALE);
        }
        self.ready()?;
        self.advance_token()?;
        self.wire.set_scope(picker_scope(self.epoch, selection));
        let kind = match &navigation {
            CommandNavigation::Model { .. } => ModelSearchKind::Model,
            CommandNavigation::Thinking { .. } => ModelSearchKind::Thinking,
        };
        let search = Some(ModelSearch { opening: self.token, kind });
        self.display = Some(Display { selection: selection.clone(), navigation, page: None, loading: None, runtime: None, shown: None, thinking_candidates: None, queued: None, publish_incrementally: false, notice: "", reply_error: None, refresh_prepared: wait_for_start, allow_recovery, exact_parameter_consumed: false, exact_parameter: None, search, completed_search: None, catalog_requested: kind == ModelSearchKind::Model });
        // This opening owns the Refresh entry even if its first read could
        // not be dispatched. Dispatch keeps that failure in the model lane.
        if !wait_for_start { let _ = self.dispatch(Flight::Snapshot); }
        Ok(())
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
        let reading_first = display.refresh_prepared || matches!(self.flight.as_ref(), Some((_, Flight::Snapshot)));
        // Reopening after a cold read/start failure is itself an explicit retry.
        if !reading_first && !self.pending() && !self.choices_enabled() { return None; }
        if search.kind == kind { return Some(kind); }
        // A first model browse may need its own directory read when idle.
        // During settlement, the existing picker keeps the lane and its intent.
        if kind == ModelSearchKind::Model && !display.catalog_requested && !reading_first
            && !self.pending() && display.queued.is_none()
            && display.runtime.as_ref().is_none_or(|page| page.models.len() != page.runtime_total) {
            return None;
        }
        self.token.checked_add(1).map(|_| kind)
    }

    /// Admission for the status button's local presentation path. Workspace
    /// still validates the rendered selection, route and all input gates.
    pub(crate) fn can_reuse_picker(&self, selection: &Selection, navigation: &CommandNavigation) -> bool {
        self.reusable_kind(selection, navigation).is_some()
    }

    /// Reuse the current projection without preparing a runtime, replacing the
    /// wire scope or dispatching. An explicit first Model opening may still
    /// need the original directory path if only thinking metadata was fetched.
    pub(crate) fn reuse_picker(&mut self, selection: &Selection, navigation: &CommandNavigation) -> bool {
        let Some(kind) = self.reusable_kind(selection, navigation) else { return false; };
        let Some(display) = self.display.as_mut() else { return false; };
        if display.search.is_some_and(|search| search.kind == kind) { return true; }
        let Some(token) = self.token.checked_add(1) else { return false; };
        self.token = token;
        display.catalog_requested |= kind == ModelSearchKind::Model;
        display.navigation = match kind {
            ModelSearchKind::Model => CommandNavigation::Model { provider_id: None },
            ModelSearchKind::Thinking => CommandNavigation::Thinking { level: None },
        };
        // A different page gets a fresh input identity; an already adopted
        // choice still belongs to the same selection and backend.
        display.search = Some(ModelSearch { opening: token, kind });
        true
    }

    /// Workspace calls this after preparing the current backend and processing
    /// model receipts, then forwards the returned pair to its normal activation
    /// path. A match is consumed before activation, including a current-value
    /// no-op; later pages, stream receipts and failed writes never replay it.
    pub(crate) fn take_exact_parameter_action(&mut self, selection: &Selection, backend: &str) -> Option<(u64, ModelAction)> {
        self.observe_selection(Some(selection));
        if self.pending() { return None; }
        self.ready().ok()?;
        self.prepared.as_ref().filter(|prepared| &prepared.selection == selection && prepared.backend == backend)?;
        let action = self.display.as_mut()?.take_exact_parameter_action(backend)?;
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
        if token != self.token || self.display.is_none() { return Err(STALE); }
        if action == ModelAction::Close {
            self.retire_display();
            return Ok(());
        }
        if matches!(action, ModelAction::Current(_)) {
            let display = self.display.as_mut().ok_or(STALE)?;
            display.exact_parameter_consumed = true;
            if matches!(display.exact_parameter, Some(ExactParameter::Action(expected)) if expected == action) {
                display.exact_parameter = Some(ExactParameter::Applied);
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
            let already_called = matches!(&self.flight, Some((_, Flight::Apply(active))) if active == &apply);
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
        apply.needs_dispatch(latest).then_some(Flight::Apply(apply))
    }

    pub(crate) fn thinking_scale(&self) -> Option<ThinkingScale> {
        let display = self.display.as_ref()?;
        if !matches!(display.navigation, CommandNavigation::Thinking { .. }) { return None; }
        let shown = display.shown.as_ref()?;
        let backend = shown.backend.as_ref()?;
        let (snapshot, levels) = display.thinking_candidates.as_ref()?;
        let current = levels.iter().position(|(_, level)| shown.thinking.as_ref() == Some(level));
        let desired = display.queued.as_ref().and_then(|apply| apply.thinking_for(backend))
            .or_else(|| match &self.flight {
                Some((_, Flight::Apply(apply))) => apply.thinking_for(backend),
                _ => None,
            }).and_then(|wanted| levels.iter().position(|(_, level)| level == wanted));
        Some(ThinkingScale { token: self.token, snapshot: snapshot.clone(), levels: levels.clone(), current, desired })
    }

    pub(crate) fn choices_enabled(&self) -> bool {
        self.display.as_ref().and_then(|d| d.shown.as_ref()).is_some_and(|page| page.backend.is_some())
    }

    pub fn controls(&self) -> Option<(String, Vec<(u64, ModelAction, String)>)> {
        let display = self.display.as_ref()?;
        if display.completed_search.is_some() { return None; }
        let title = match &display.navigation {
            CommandNavigation::Model { .. } => "选择会话模型",
            CommandNavigation::Thinking { .. } => "选择思考等级",
        };
        // Operation diagnostics stay in the model lane. Only an explicit
        // parameter checked against the current runtime gets inline text.
        let problem = match display.notice {
            MODEL_PARAMETER_NOT_APPLIED => Some("未找到唯一匹配的模型"),
            THINKING_PARAMETER_NOT_APPLIED => Some("此思考等级不可用"),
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
                    let can_replace = display.queued.is_some() || matches!(&self.flight, Some((_, Flight::Apply(Apply {
                        choice: Choice::Model(_), ..
                    }))));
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
        let text = problem.map_or_else(|| title.to_owned(), |problem| format!("{title}\n{problem}"));
        Some((text, actions))
    }

    /// Feed the original owner's events in order, with the currently visible
    /// confirmed selection. A fault retires display; only a correlated result,
    /// pre-write rejection, or owner completion releases the transport lane.
    pub fn owner_event(&mut self, event: &OwnerEvent, current: Option<&Selection>) {
        self.observe_selection(current);
        match event {
            OwnerEvent::Closed { epoch } if *epoch == self.epoch => self.owner_joined(),
            OwnerEvent::Fault { epoch, .. } if *epoch == self.epoch => {
                self.retire_display();
                self.prepared = None;
            }
            OwnerEvent::Rejected { ticket } if self.flight.as_ref().is_some_and(|(t, _)| t == ticket) => {
                self.wire.rejected(*ticket);
                self.flight = None;
                if let Some(display) = &mut self.display {
                    display.notice = NOT_SENT;
                    if !matches!(display.exact_parameter, Some(ExactParameter::Applied)) { display.exact_parameter = None; }
                }
            }
            OwnerEvent::Response(response) => {
                let Some(reply) = self.wire.receive(response) else { return; };
                let Some((_, flight)) = self.flight.take() else { return; };
                if !reply.current { return; }
                if matches!(flight, Flight::Status) {
                    if let Some(prepared) = &mut self.prepared {
                        prepared.status = (!reply.error).then(|| Page::parse(&reply.payload)).flatten()
                            .filter(|page| page.offset == 0 && page.backend.as_ref() == Some(&prepared.backend))
                            .as_ref().map(PreparedModelStatus::from_page);
                    }
                    return;
                }
                let Some(display) = &mut self.display else { return; };
                let prepared = self.prepared.as_mut().filter(|p| p.selection == display.selection);
                let mut page = (!reply.error).then(|| Page::parse(&reply.payload)).flatten()
                    .filter(|page| flight.accepts(display, page) && display.accepts_backend(page, prepared.as_deref()));
                if let Flight::Apply(apply) = &flight {
                    // Node returns a snapshot. Consume the setter's own read
                    // values independently of optional catalog/pagination data.
                    let partial = (!reply.error && page.is_none()).then(|| {
                        let latest = display.runtime.as_deref().or(display.shown.as_deref())?;
                        apply.read_values(&reply.payload, latest)
                    }).flatten().filter(|page| display.accepts_backend(page, prepared.as_deref()));
                    if let Some(result) = page.as_ref().or(partial.as_ref()) {
                        if let Some(shown) = display.shown.as_mut().filter(|p| p.backend == result.backend) {
                            if page.is_some() {
                                let shown = Rc::make_mut(shown);
                                shown.selected.clone_from(&result.selected);
                                shown.thinking.clone_from(&result.thinking);
                            } else if let Some(selected) = Model::parse(&reply.payload["selected"]) {
                                Rc::make_mut(shown).selected = Some(selected);
                            }
                        }
                        if let Some(prepared) = prepared {
                            prepared.sampled = true;
                            prepared.status = Some(PreparedModelStatus::from_page(result));
                        }
                        // Only an actual matching value may clear a slash draft.
                        if apply.confirmed_by(result) && (page.is_some() || apply.has_read_value(&reply.payload)) {
                            display.accept_parameter_apply(&flight);
                        }
                        if matches!(display.exact_parameter, Some(ExactParameter::Applied)) {
                            display.complete_search();
                        } else if matches!(display.exact_parameter, Some(ExactParameter::Applying { .. })) {
                            display.exact_parameter = None;
                        }
                        if let Some(runtime) = partial {
                            // Only the verified runtime fields advance; the partial
                            // receipt supplies no model rows or pagination cursor.
                            let snapshot = identity(&reply.payload["pagination"]["snapshotId"], 256).unwrap_or(&runtime.id);
                            display.publish_thinking(&runtime, snapshot);
                            display.runtime = Some(Rc::new(runtime));
                            display.loading = None;
                            display.notice = "";
                            display.reply_error = None;
                            return;
                        }
                    }
                } else if let Some(prepared) = prepared {
                    if matches!(flight, Flight::Snapshot) {
                        prepared.sampled = true;
                        if let Some(page) = &page { prepared.status = Some(PreparedModelStatus::from_page(page)); }
                    }
                }
                if let Some(mut page) = page.take() {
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
                    if display.queued.as_ref().is_some_and(|apply| !apply.needs_dispatch(&page)) {
                        // A withdrawn or already confirmed choice leaves the next slot for paging.
                        display.queued = None;
                    }
                    if let Some(offset) = next {
                        display.loading = Some((*page).clone());
                        // Give a newer explicit choice the next wire slot.
                        if display.queued.is_none() { let _ = self.dispatch(Flight::Page(offset)); }
                    } else {
                        display.loading = None;
                        display.notice = "";
                        display.reply_error = None;
                    }
                } else {
                    display.loading = None;
                    display.refresh_prepared = false;
                    if !matches!(display.exact_parameter, Some(ExactParameter::Applied)) { display.exact_parameter = None; }
                    display.notice = if matches!(flight, Flight::Apply(_)) { APPLY_FAILED } else { READ_FAILED };
                    display.reply_error = response.result.as_ref().err().cloned();
                }
            }
            _ => {}
        }
    }

    fn observe_selection(&mut self, current: Option<&Selection>) {
        if self.display.as_ref().is_some_and(|d| current != Some(&d.selection)) { self.retire_display(); }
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
        if matches!(flight, Flight::Snapshot) {
            display.loading = None;
            display.runtime = None;
            display.refresh_prepared = false;
            if !matches!(display.exact_parameter, Some(ExactParameter::Applied)) { display.exact_parameter = None; }
        }
        if let Err(error) = self.send(flight, operation, args) {
            if let Some(display) = &mut self.display {
                display.notice = error;
                if matches!(display.exact_parameter, Some(ExactParameter::Applying { .. })) { display.exact_parameter = None; }
            }
            return Err(error);
        }
        Ok(())
    }

    fn send(&mut self, flight: Flight, operation: &str, args: Value) -> Result<(), &'static str> {
        let request = self.wire.request(operation, args).ok_or(NOT_SENT)?;
        let ticket = request.ticket;
        if !self.wire.can_dispatch(&request) || self.owner.borrow_mut().request(request.method, request.params, ticket).is_err() {
            self.wire.rejected(ticket);
            return Err(NOT_SENT);
        }
        self.flight = Some((ticket, flight));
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
        picker.display = Some(Display { selection: selection.clone(), navigation, page: None, loading: None, runtime: None, shown: None, thinking_candidates: None, queued: None, publish_incrementally: false, notice: "", reply_error: None, refresh_prepared: false, allow_recovery: false, exact_parameter_consumed: false, exact_parameter: None, search: None, completed_search: None, catalog_requested });
        picker.advance_token().unwrap();
        (picker, selection)
    }

    // Use the production business envelope and receipt state without spawning
    // an owner process. Only the transport admission is simulated.
    fn admit(picker: &mut BackendModels, flight: Flight, payload: Value) -> Response {
        let (op, args) = flight.request(picker.display.as_ref().unwrap()).unwrap();
        let request = picker.wire.request(op, args).unwrap();
        assert!(picker.wire.can_dispatch(&request));
        picker.flight = Some((request.ticket, flight));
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
    fn exact_parameter_waits_for_prepare_backend_and_complete_candidates() {
        let mut display = exact_display(CommandNavigation::Model { provider_id: Some("p/family/one".into()) }, runtime_page());
        display.refresh_prepared = true;
        assert_eq!(display.take_exact_parameter_action("backend-a"), None);
        display.refresh_prepared = false;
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
        assert_eq!(picker.take_exact_parameter_action(&selection, "backend-a"), None);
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
                let exiting = outcome == "accepted";
                assert_eq!(picker.search(), if exiting { None } else { opening }, "{outcome}");
                assert_eq!(picker.completed_search(), if exiting { opening } else { None }, "{outcome}");
                assert_eq!(picker.controls().is_none(), exiting);
                if outcome == "manual" {
                    assert!(picker.controls().unwrap().1.iter().any(|(_, action, _)|
                        *action == ModelAction::Current(if thinking { 1 } else { 0 })));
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
        // Reopening after a local fold, and switching back and forth, only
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
        assert_eq!(picker.flight.as_ref().unwrap().0, request);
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
        assert_eq!(display.notice, NOT_SENT); // fixture has no continuation transport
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
    fn prepared_arrival_preserves_display_indices_and_only_latest_runtime_can_apply() {
        let (mut picker, selection) = fixture(CommandNavigation::Model { provider_id: Some("q/two".into()) });
        let read = admit(&mut picker, Flight::Snapshot, runtime_page());
        picker.owner_event(&OwnerEvent::Response(read), Some(&selection));
        let old_token = picker.token;
        let before = picker.display.as_ref().unwrap().page.as_ref().unwrap().models.clone();
        picker.observe_prepared(Some(&selection), Some("backend-b"));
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
        assert!(picker.stage_action(ModelAction::Choose(1)).is_err());
        let apply = picker.stage_action(ModelAction::Choose(2)).unwrap();
        assert_eq!(apply.request(picker.display.as_ref().unwrap()), Some(("setModel",
            json!({"backendId":"backend-b", "provider":"q", "id":"two", "transport":"api-new"}))));
    }

    #[test]
    fn runtime_failure_exposes_refresh_without_painting_the_raw_error() {
        let (mut picker, selection) = fixture(CommandNavigation::Model { provider_id: None });
        picker.display.as_mut().unwrap().refresh_prepared = true;
        assert_eq!(picker.controls().unwrap().0, "选择会话模型");
        assert!(picker.runtime_failed(&selection, "运行时启动失败。"));
        let display = picker.display.as_ref().unwrap();
        assert!(!display.refresh_prepared);
        assert_eq!(display.notice, "运行时启动失败。");
        let (heading, actions) = picker.controls().unwrap();
        assert_eq!(heading, "选择会话模型");
        assert!(actions.iter().any(|(_, action, _)| *action == ModelAction::Refresh));
        assert!(!picker.runtime_failed(&selection, "运行时启动失败。"));
        assert!(!picker.pending());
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
        assert_eq!(picker.flight.as_ref().unwrap().0, response.ticket);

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
        assert_eq!(display.notice, NOT_SENT); // The fixture has no page continuation transport.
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
            assert_eq!(display.notice, NOT_SENT); // The fixture has no page continuation transport.
            assert!(picker.take_queued_flight().is_none());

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
        assert!(picker.observe_prepared(Some(&selection), Some("backend-a")));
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
        let status = picker.prepared_status(&selection, "backend-a").unwrap();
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
        assert_eq!(picker.controls().unwrap(), ("选择会话模型".into(), cards));
        assert!(picker.choices_enabled());
        assert_eq!(picker.display.as_ref().unwrap().reply_error.as_deref(), Some("fixture transport error"));
        let display = picker.display.as_ref().unwrap();
        assert_eq!(display.page.as_ref().unwrap().models, before);
        assert!(display.loading.is_none() && !display.refresh_prepared);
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
        assert_eq!(picker.controls().unwrap(), ("选择思考等级".into(), rows));
        assert_eq!(picker.thinking_scale().unwrap(), before);
        assert!(picker.choices_enabled());
        assert!(picker.stage_action(ModelAction::Choose(1)).is_ok());
    }

    #[test]
    fn prepared_draft_retires_the_cold_flight_and_confirms_both_choices_on_the_same_backend() {
        for navigation in [CommandNavigation::Model { provider_id: None }, CommandNavigation::Thinking { level: None }] {
            let thinking = matches!(navigation, CommandNavigation::Thinking { .. });
            let (mut picker, mut selection) = fixture(navigation);
            selection.target.session_path = None;
            selection.target.session_id = None;
            let display = picker.display.as_mut().unwrap();
            display.selection = selection.clone();
            picker.wire.set_scope(picker_scope(8, &selection));
            let cold = admit(&mut picker, Flight::Snapshot, runtime_page());
            assert!(picker.observe_prepared(Some(&selection), Some("backend-a")));
            assert!(picker.pending());
            picker.owner_event(&OwnerEvent::Response(cold), Some(&selection));
            assert!(!picker.pending());
            assert!(picker.display.as_ref().unwrap().refresh_prepared);
            assert!(picker.stage_action(ModelAction::Choose(1)).is_err());

            let mut page = runtime_page();
            page["selected"] = page["models"][0].clone();
            if thinking { page["thinking"] = Value::Null; }
            let snapshot = admit(&mut picker, Flight::Snapshot, page.clone());
            assert_eq!(snapshot.result.as_ref().unwrap()["target"], selection.target.wire(selection.revision));
            picker.owner_event(&OwnerEvent::Response(snapshot), Some(&selection));
            let status = picker.prepared_status(&selection, "backend-a").unwrap();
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
    fn cold_catalog_does_not_produce_cards_or_trigger_catalog_only_continuations() {
        let (mut picker, selection) = fixture(CommandNavigation::Model { provider_id: None });
        let mut cold = runtime_page();
        cold["availability"] = json!("unavailable");
        cold["backendId"] = Value::Null;
        cold["models"] = json!([]);
        cold["thinkingLevels"] = json!([]);
        cold["thinking"] = Value::Null;
        cold["pagination"]["runtimeModelTotal"] = json!(0);
        cold["pagination"]["modelTotal"] = json!(3);
        cold["pagination"]["catalogModelTotal"] = json!(3);
        cold["catalogAvailability"] = json!("available");
        cold["catalog"] = json!({"source":"fixed-sdk-builtin-and-models-json", "models": runtime_page()["models"]});
        let read = admit(&mut picker, Flight::Snapshot, cold);
        picker.owner_event(&OwnerEvent::Response(read), Some(&selection));
        assert!(picker.stage_action(ModelAction::Choose(0)).is_err());
        assert!(picker.display.as_ref().unwrap().paging().unwrap().next_offset().is_none());
        let (text, actions) = picker.controls().unwrap();
        assert!(!text.contains("p/family/one"));
        assert_eq!(actions.iter().map(|(_, action, _)| *action).collect::<Vec<_>>(),
            vec![ModelAction::Close, ModelAction::Refresh]);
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
        for retire in ["close", "route", "backend"] {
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
                "close" => picker.act(&selection, picker.token, ModelAction::Close).unwrap(),
                "route" => {
                    let mut stale = reply.clone();
                    stale.connection_epoch -= 1;
                    let mut other = selection.clone();
                    other.route = "route-b".into();
                    picker.owner_event(&OwnerEvent::Response(stale), Some(&other));
                }
                "backend" => { assert!(picker.observe_prepared(Some(&selection), Some("backend-b"))); }
                _ => unreachable!(),
            }
            assert!(picker.pending() && picker.apply_pending());
            assert!(!picker.choices_enabled());
            assert_eq!(picker.open(&selection, CommandNavigation::Thinking { level: None }, false, false), Err(BUSY));
            picker.owner_event(&OwnerEvent::Response(reply), Some(&selection));
            assert!(!picker.pending() && !picker.apply_pending() && !picker.choices_enabled());
            assert!(picker.take_queued_flight().is_none());
        }
    }
}
