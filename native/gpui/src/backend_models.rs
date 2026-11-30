//! Slash picker with selection-scoped display and a global provider preferences lane.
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
const PROVIDERS_READ_FAILED: &str = "提供商目录读取失败，请手动刷新。";
const STALE: &str = "模型选择控件已失效。";
const BUSY: &str = "正在等待上一次模型操作收口。";
const NOT_SENT: &str = "模型请求未发出。";
const READ_FAILED: &str = "模型元数据读取失败，可手动刷新。";
const APPLY_UNKNOWN: &str = "变更结果未确认，请先刷新核对当前设置。";

/// Forward the opaque token and action from the same `controls` entry. Row
/// indices are local to that projection and carry no authority on their own.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ModelAction {
    Close,
    Refresh,
    PreviousPage,
    NextPage,
    Choose(usize),
    /// Display-only row. It must never stage a write.
    Current(usize),
    CancelChoice,
    Confirm,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct Model {
    provider: String,
    id: String,
    transport: String,
}
impl Model {
    fn parse(value: &Value) -> Option<Self> {
        Some(Self {
            provider: identity(&value["provider"], 128)?.into(),
            id: identity(&value["id"], 256)?.into(),
            transport: identity(&value["transport"], 64)?.into(),
        })
    }

    fn label(&self) -> String {
        format!("{}/{} · {}", self.provider, self.id, self.transport)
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
impl Choice {
    fn label(&self) -> String {
        match self {
            Self::Model(model) => model.label(),
            Self::Thinking(level) => level.clone(),
        }
    }
}

#[derive(Clone)]
struct Provider {
    id: String,
    name: String,
    configured: Option<bool>,
    visible: bool,
}
impl Provider {
    fn parse(value: &Value) -> Option<Self> {
        let name = value["name"].as_str()?;
        if name.is_empty() || name.encode_utf16().take(257).count() > 256
            || name.chars().any(char::is_control)
        {
            return None;
        }
        let configured = match &value["configured"] {
            Value::Bool(configured) => Some(*configured),
            v if v.as_str() == Some("unknown") => None,
            _ => return None,
        };
        Some(Self { id: identity(&value["id"], 128)?.into(), name: name.into(),
            configured, visible: value["visible"].as_bool()? })
    }

    fn configured_label(&self) -> &'static str {
        match self.configured { Some(true) => "true", Some(false) => "false", None => "unknown" }
    }

    fn toggle_label(&self) -> &'static str {
        if self.visible { "隐藏" } else { "显示" }
    }
}

#[derive(Clone)]
struct ProviderPage {
    available: bool,
    total: usize,
    rows: Vec<Provider>,
}
impl ProviderPage {
    fn parse(value: &Value, offset: usize) -> Option<Self> {
        let total = usize::try_from(value["pagination"]["providerTotal"].as_u64()?).ok()?;
        let available = match value["providersAvailability"].as_str()? {
            "available" => true,
            "unavailable" if total == 0 => false,
            _ => return None,
        };
        if offset != 0 && offset >= total { return None; }
        let rows = value["providers"].as_array()?;
        let stride = page_stride(value)?;
        if rows.len() != (total - offset).min(stride) { return None; }
        let rows = rows.iter().map(Provider::parse).collect::<Option<Vec<_>>>()?;
        if rows.iter().map(|row| &row.id).collect::<HashSet<_>>().len() != rows.len() { return None; }
        Some(Self { available, total, rows })
    }
}

enum Apply {
    Session { backend: String, choice: Choice },
    ProviderVisibility { provider: Provider, snapshot_id: String, offset: usize },
}
impl Apply {
    fn label(&self) -> String {
        match self {
            Self::Session { choice, .. } => choice.label(),
            Self::ProviderVisibility { provider, .. } => {
                format!("{} {}（{}）的模型", provider.toggle_label(), provider.id, provider.name)
            }
        }
    }

    fn request(&self) -> (&'static str, Value) {
        match self {
            Self::Session { backend, choice: Choice::Model(model) } => ("setModel", json!({"backendId": backend,
                "provider": model.provider, "id": model.id, "transport": model.transport})),
            Self::Session { backend, choice: Choice::Thinking(level) } => ("setThinking", json!({"backendId": backend, "level": level})),
            Self::ProviderVisibility { provider, snapshot_id, offset } => ("setProviderVisible", json!({
                "provider": provider.id, "visible": !provider.visible, "snapshotId": snapshot_id, "providerOffset": offset
            })),
        }
    }

    fn confirmed_by(&self, page: &Page) -> bool {
        match self {
            Self::Session { backend, choice } => page.offset == 0 && page.backend.as_ref() == Some(backend)
                && match choice {
                    Choice::Model(model) => page.selected.as_ref() == Some(model),
                    Choice::Thinking(level) => page.thinking.as_ref() == Some(level),
                },
            Self::ProviderVisibility { provider, snapshot_id, offset } => {
                // A cached page from before the mutation cannot confirm the preference.
                page.offset == *offset && page.id.as_str() != snapshot_id.as_str() && page.providers.as_ref().is_some_and(|p| {
                    p.rows.iter().any(|row| row.id == provider.id && row.visible != provider.visible)
                })
            }
        }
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
    catalog: Vec<Model>,
    levels: Vec<String>,
    selected: Option<Model>,
    thinking: Option<String>,
    providers: Option<ProviderPage>,
    provider_labels: Vec<Provider>,
}
impl Page {
    fn parse(value: &Value, providers_view: bool) -> Option<Self> {
        let p = &value["pagination"];
        let id = identity(&p["snapshotId"], 256)?.to_owned();
        let model_offset = model_count(&p["modelOffset"])?;
        let provider_offset = usize::try_from(p["providerOffset"].as_u64()?).ok()?;
        let (offset, providers) = if providers_view {
            if model_offset != 0 { return None; }
            (provider_offset, Some(ProviderPage::parse(value, provider_offset)?))
        } else {
            if provider_offset != 0 { return None; }
            (model_offset, None)
        };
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
        if providers_view && backend.is_some() { return None; }
        let models = rows(&value["models"], runtime_total, model_offset, stride)?;
        let catalog = match (value["catalogAvailability"].as_str()?, value.get("catalog")?) {
            ("available", c) if c["source"] == "fixed-sdk-builtin-and-models-json" => {
                rows(&c["models"], catalog_total, model_offset, stride)?
            }
            ("unavailable", Value::Null) if catalog_total == 0 => Vec::new(),
            _ => return None,
        };
        if let Some(submodels) = value.get("subagentModels") {
            let rows = submodels.as_array()?;
            if rows.len() != subagent_total.saturating_sub(model_offset).min(stride)
                || rows.iter().any(|row| identity(&row["provider"], 128).is_none() || identity(&row["id"], 256).is_none()) { return None; }
        } else if subagent_total != 0 { return None; }
        let levels = value["thinkingLevels"].as_array()?;
        if levels.len() > 32 { return None; }
        let levels = levels.iter().map(|v| identity(v, 64).map(str::to_owned)).collect::<Option<Vec<_>>>()?;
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
        // A session snapshot may include only the first provider page. Use its
        // verified names for display, and use the exact ID for unmatched rows.
        let provider_labels = if providers_view { Vec::new() } else {
            ProviderPage::parse(value, 0).map_or_else(Vec::new, |page| page.rows)
        };
        Some(Self { id, offset, stride, runtime_total, catalog_total, backend, models, catalog, levels, selected, thinking, providers, provider_labels })
    }

    fn page_args(&self, offset: usize) -> Value {
        let (providers, models) = if self.providers.is_some() { (offset, 0) } else { (0, offset) };
        json!({"snapshotId": self.id, "provider": null, "providerOffset": providers, "modelOffset": models})
    }

    fn browse_total(&self) -> usize {
        self.providers.as_ref().map_or_else(|| self.runtime_total.max(self.catalog_total), |p| p.total)
    }

    fn next_offset(&self) -> Option<usize> {
        let offset = self.offset.checked_add(self.stride)?;
        (offset < self.browse_total()).then_some(offset)
    }

    fn model_label(&self, model: &Model) -> String {
        let provider = self.provider_labels.iter().find(|provider| provider.id == model.provider);
        let label = model.label();
        match provider {
            Some(provider) if provider.name != provider.id => format!("{} · {label}", provider.name),
            _ => label,
        }
    }

    fn choice(&self, navigation: &CommandNavigation, index: usize) -> Option<Apply> {
        let choice = match navigation {
            CommandNavigation::Model { .. } => {
                let model = self.models.get(index)?;
                if self.selected.as_ref() == Some(model) { return None; }
                Choice::Model(model.clone())
            }
            CommandNavigation::Thinking { .. } => {
                let level = self.levels.get(index)?;
                if self.thinking.as_ref() == Some(level) { return None; }
                Choice::Thinking(level.clone())
            }
            CommandNavigation::Providers => return Some(Apply::ProviderVisibility {
                provider: self.providers.as_ref()?.rows.get(index)?.clone(),
                snapshot_id: self.id.clone(),
                offset: self.offset,
            }),
        };
        Some(Apply::Session { backend: self.backend.clone()?, choice })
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
    runtime: Option<Page>,
    confirm: Option<Apply>,
    notice: &'static str,
    refresh_prepared: bool,
    allow_recovery: bool,
    exact_parameter_consumed: bool,
    exact_parameter: Option<ExactParameter>,
}

impl Display {
    fn paging(&self) -> Option<&Page> {
        self.loading.as_ref().or(self.page.as_ref())
    }

    fn choice(&self, index: usize) -> Option<Apply> {
        let page = self.page.as_ref()?;
        if matches!(self.navigation, CommandNavigation::Providers) {
            return page.choice(&self.navigation, index);
        }
        let runtime = self.runtime.as_ref()?;
        let choice = match self.navigation {
            CommandNavigation::Model { .. } => {
                let model = page.models.get(index)?;
                if !runtime.models.contains(model) || runtime.selected.as_ref() == Some(model) { return None; }
                Choice::Model(model.clone())
            }
            CommandNavigation::Thinking { .. } => {
                let level = page.levels.get(index)?;
                if !runtime.levels.contains(level) || runtime.thinking.as_ref() == Some(level) { return None; }
                Choice::Thinking(level.clone())
            }
            CommandNavigation::Providers => return None,
        };
        Some(Apply::Session { backend: runtime.backend.clone()?, choice })
    }

    /// Resolve only against the latest complete authoritative runtime rows.
    /// Stable display rows may include retired models, so they only supply the
    /// final action index after an exact runtime match has been established.
    fn take_exact_parameter_action(&mut self, backend: &str) -> Option<ModelAction> {
        if self.exact_parameter_consumed || self.refresh_prepared || self.confirm.is_some() {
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
                let (provider, id) = parameter.split_once('/')?;
                let mut matches = runtime.models.iter().filter(|model| model.provider == provider && model.id == id);
                let model = matches.next()?;
                if matches.next().is_some() { return None; }
                let index = page.models.iter().position(|row| row == model)?;
                if runtime.selected.as_ref() == Some(model) { Some(ModelAction::Current(index)) }
                else { self.choice(index).map(|_| ModelAction::Choose(index)) }
            }
            CommandNavigation::Thinking { level: Some(parameter) } => {
                if runtime.levels.iter().filter(|level| *level == parameter).count() != 1 { return None; }
                let index = page.levels.iter().position(|level| level == parameter)?;
                if runtime.thinking.as_ref() == Some(parameter) { Some(ModelAction::Current(index)) }
                else { self.choice(index).map(|_| ModelAction::Choose(index)) }
            }
            _ => None,
        }?;
        self.exact_parameter = Some(ExactParameter::Action(action));
        Some(action)
    }

    fn accept_parameter_apply(&mut self, flight: &Flight) {
        if let (Some(ExactParameter::Applying { backend, choice }), Flight::Apply(Apply::Session {
            backend: accepted_backend, choice: accepted_choice,
        })) = (&self.exact_parameter, flight)
            && backend == accepted_backend && choice == accepted_choice
        {
            self.exact_parameter = Some(ExactParameter::Applied);
        }
    }

    fn accepts_backend(&self, page: &Page, prepared: Option<&Prepared>) -> bool {
        if let Some(prepared) = prepared { return page.backend.as_ref() == Some(&prepared.backend); }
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
        self.model.is_some() && self.thinking.as_ref().is_some_and(|current| {
            self.levels.contains(current) && self.levels.iter().any(|level| level != current)
        })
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
                    && (old.providers.is_some() && *offset != old.offset || old.providers.is_none() && old.next_offset() == Some(*offset))
                    && page.backend == old.backend
                    && page.runtime_total == old.runtime_total && page.catalog_total == old.catalog_total
                    && page.providers.as_ref().map(|p| (p.available, p.total))
                        == old.providers.as_ref().map(|p| (p.available, p.total))
            }),
            Self::Apply(apply) => apply.confirmed_by(page),
        }
    }
}

fn picker_scope(epoch: u64, selection: &Selection, navigation: &CommandNavigation) -> BusinessScope {
    // Global on the wire, with local display retirement still keyed to Selection.
    let target = (!matches!(navigation, CommandNavigation::Providers)).then(|| selection.target.clone());
    BusinessScope { target, epoch, selection: selection.revision, active: true }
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
        if let Some(display) = self.display.as_mut().filter(|d| !matches!(d.navigation, CommandNavigation::Providers)) {
            display.loading = None;
            display.runtime = None;
            display.refresh_prepared = self.prepared.is_some();
            if !matches!(display.exact_parameter, Some(ExactParameter::Applied)) { display.exact_parameter = None; }
            let scope = self.wire.scope().clone();
            self.wire.set_scope(BusinessScope { active: false, ..scope.clone() });
            self.wire.set_scope(scope);
        } else if self.display.is_none() {
            let mut scope = self.wire.scope().clone();
            scope.active = false;
            self.wire.set_scope(scope);
        }
        true
    }

    pub(crate) fn sync_prepared(&mut self, current: Option<&Selection>, backend: Option<&str>, admitted: bool) -> bool {
        let changed = self.observe_prepared(current, backend);
        if !admitted || self.pending() || self.ready().is_err() { return changed; }
        if self.display.as_ref().is_some_and(|d| d.refresh_prepared) {
            let _ = self.dispatch(Flight::Snapshot);
        } else if self.display.is_none() && let Some(p) = self.prepared.as_mut().filter(|p| !p.sampled) {
            p.sampled = true;
            self.wire.set_scope(picker_scope(self.epoch, &p.selection, &CommandNavigation::Model { provider_id: None }));
            let _ = self.send(Flight::Status, "snapshot", json!({}));
        } else { return changed; }
        true
    }

    pub(crate) fn runtime_failed(&mut self, selection: &Selection, error: &'static str) -> bool {
        let Some(display) = self.display.as_mut().filter(|display| &display.selection == selection
            && !matches!(display.navigation, CommandNavigation::Providers)) else { return false; };
        let changed = display.notice != error || display.refresh_prepared;
        display.notice = error;
        display.refresh_prepared = false;
        display.runtime = None;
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
        self.wire.set_scope(picker_scope(self.epoch, selection, &navigation));
        let notice = if wait_for_start { "正在等待 Agent 运行时启动…" } else { "" };
        self.display = Some(Display { selection: selection.clone(), navigation, page: None, loading: None, runtime: None, confirm: None, notice, refresh_prepared: wait_for_start, allow_recovery, exact_parameter_consumed: false, exact_parameter: None });
        if wait_for_start { Ok(()) } else { self.dispatch(Flight::Snapshot) }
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
            }
            return Ok(());
        }
        if self.pending() { return Err(BUSY); }
        self.ready()?;
        self.advance_token()?;
        if let Some(flight) = self.stage_action(action)? { self.dispatch(flight)?; }
        Ok(())
    }

    fn stage_action(&mut self, action: ModelAction) -> Result<Option<Flight>, &'static str> {
        let display = self.display.as_mut().ok_or(STALE)?;
        let automatic = matches!(display.exact_parameter, Some(ExactParameter::Action(expected)) if expected == action);
        if !matches!(display.exact_parameter, Some(ExactParameter::Applied)) {
            display.exact_parameter = None;
        }
        let flight = match action {
            ModelAction::Close | ModelAction::Current(_) => return Err(STALE),
            ModelAction::CancelChoice => {
                display.confirm.take().ok_or(STALE)?;
                return Ok(None);
            }
            ModelAction::Confirm => Flight::Apply(display.confirm.take().ok_or(STALE)?),
            _ if display.confirm.is_some() => return Err(STALE),
            ModelAction::Refresh => Flight::Snapshot,
            ModelAction::Choose(index) => {
                let apply = display.choice(index).ok_or(STALE)?;
                display.exact_parameter_consumed = true;
                if let Apply::Session { backend, choice } = &apply {
                    if automatic {
                        display.exact_parameter = Some(ExactParameter::Applying { backend: backend.clone(), choice: choice.clone() });
                    }
                    Flight::Apply(apply)
                } else {
                    display.confirm = Some(apply);
                    return Ok(None);
                }
            }
            ModelAction::PreviousPage | ModelAction::NextPage => {
                if matches!(display.navigation, CommandNavigation::Thinking { .. }) { return Err(STALE); }
                let page = display.paging().ok_or(STALE)?;
                let offset = match action {
                    ModelAction::PreviousPage => page.offset.checked_sub(page.stride).or((page.offset > 0).then_some(0)),
                    _ => page.next_offset(),
                }.ok_or(STALE)?;
                Flight::Page(offset)
            }
        };
        Ok(Some(flight))
    }

    pub fn controls(&self) -> Option<(String, Vec<(u64, ModelAction, String)>)> {
        let display = self.display.as_ref()?;
        let (title, hint) = match &display.navigation {
            CommandNavigation::Model { provider_id } => ("选择会话模型", provider_id.as_deref()),
            CommandNavigation::Thinking { level } => ("选择思考等级", level.as_deref()),
            CommandNavigation::Providers => ("提供商模型显示", None),
        };
        let providers_view = matches!(display.navigation, CommandNavigation::Providers);
        let mut text = title.to_owned();
        if providers_view { text.push_str("\n适用于整个配置档，仅影响 Pion 模型列表的显示。"); }
        // Search hints decorate rows; exact parameter activation separately
        // requires a complete authoritative runtime candidate and captured owner.
        let hint = hint.filter(|s| s.encode_utf16().take(386).count() <= 385
            && !s.chars().any(|c| c.is_control() || c.is_whitespace()));
        if let Some(hint) = hint { text.push_str(&format!(" · 命令提示：{hint}")); }
        let mut actions = Vec::new();
        let mut add = |action, label| actions.push((self.token, action, label));
        add(ModelAction::Close, "关闭".into());
        if !providers_view && let Some(page) = &display.page {
            let current = match &display.navigation {
                CommandNavigation::Model { .. } => page.selected.as_ref().map(|model| page.model_label(model)),
                CommandNavigation::Thinking { .. } => page.thinking.clone(),
                CommandNavigation::Providers => None,
            };
            text.push_str(&format!("\n当前：{}", current.as_deref().unwrap_or("未获取")));
        }
        if self.pending() {
            let progress = match self.flight.as_ref().map(|(_, flight)| flight) {
                Some(Flight::Snapshot) if providers_view => "正在读取提供商目录…",
                Some(Flight::Snapshot | Flight::Status) => "正在读取会话设置…",
                Some(Flight::Page(_)) => "正在加载目录页…",
                Some(Flight::Apply(_)) => "正在核对变更结果…",
                None => "正在等待请求收口…",
            };
            text.push_str(&format!("\n{progress}"));
        }
        if !self.pending() && let Some(apply) = &display.confirm {
            text.push_str(&format!("\n确认应用：{}", apply.label()));
            add(ModelAction::Confirm, "确认应用".into());
            add(ModelAction::CancelChoice, "返回选择".into());
        } else {
            if !display.notice.is_empty() { text.push_str(&format!("\n{}", display.notice)); }
            if !self.pending() { add(ModelAction::Refresh, "刷新".into()); }
            if let Some(page) = &display.page {
                if !providers_view && page.backend.is_none() { text.push_str("\n当前无可用的现存运行时；目录仅供浏览。"); }
                match &display.navigation {
                    CommandNavigation::Model { .. } => {
                        let total = page.browse_total().max(page.models.len()).max(page.catalog.len());
                        if total == 0 {
                            text.push_str("\n模型目录为空，可手动刷新。");
                        } else {
                            text.push_str(&format!("\n已显示目录 {} 行（本快照 {} 行）· 已显示运行时 {} 行（本快照 {} 行）",
                                page.catalog.len(), page.catalog_total, page.models.len(), page.runtime_total));
                            if page.models.is_empty() && page.backend.is_some() {
                                text.push_str("\n此页没有可切换的会话模型。");
                            }
                        }
                        for model in &page.catalog {
                            if !page.models.contains(model) {
                                text.push_str(&format!("\n目录 · 仅浏览：{}", page.model_label(model)));
                            }
                        }
                        for (index, model) in page.models.iter().enumerate() {
                            let matched = hint.and_then(|s| s.split_once('/')) == Some((model.provider.as_str(), model.id.as_str()));
                            let label = hint_label(page.model_label(model), matched);
                            if page.selected.as_ref() == Some(model) {
                                add(ModelAction::Current(index), format!("✓ {label} · 当前"));
                            } else if !self.pending() && display.choice(index).is_some() {
                                add(ModelAction::Choose(index), label);
                            } else {
                                text.push_str(&format!("\n目录 · 仅浏览：{label}"));
                            }
                        }
                    }
                    CommandNavigation::Providers => {
                        let providers = page.providers.as_ref()?;
                        if !providers.available {
                            text.push_str("\n提供商目录不可用，可手动刷新。");
                        } else {
                            let total = providers.total;
                            let start = if total == 0 { 0 } else { page.offset + 1 };
                            text.push_str(&format!("\n提供商页 {start}–{} / {total}", (page.offset + providers.rows.len()).min(total)));
                            for (index, provider) in providers.rows.iter().enumerate() {
                                let visibility = if provider.visible { "已显示" } else { "已隐藏" };
                                text.push_str(&format!("\n{} · {}（{}）· configured: {} · {visibility}",
                                    start + index, provider.id, provider.name, provider.configured_label()));
                                if !self.pending() { add(ModelAction::Choose(index), format!("{}第 {} 项", provider.toggle_label(), start + index)); }
                            }
                        }
                    }
                    CommandNavigation::Thinking { .. } => {
                        if let Some(model) = &page.selected {
                            text.push_str(&format!("\n模型：{}", page.model_label(model)));
                        }
                        if page.levels.is_empty() {
                            text.push_str("\n没有可选思考等级。");
                        } else {
                            text.push_str("\n当前模型支持的思考等级：");
                        }
                        for (index, level) in page.levels.iter().enumerate() {
                            let label = hint_label(level.clone(), hint == Some(level.as_str()));
                            if page.thinking.as_ref() == Some(level) {
                                add(ModelAction::Current(index), format!("✓ {label} · 当前"));
                            } else if !self.pending() && display.choice(index).is_some() {
                                add(ModelAction::Choose(index), label);
                            }
                        }
                    }
                }
                if providers_view && !self.pending() {
                    if page.offset > 0 { add(ModelAction::PreviousPage, "上一页".into()); }
                    if page.next_offset().is_some() { add(ModelAction::NextPage, "下一页".into()); }
                }
            }
        }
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
                        prepared.status = (!reply.error).then(|| Page::parse(&reply.payload, false)).flatten()
                            .filter(|page| page.offset == 0 && page.backend.as_ref() == Some(&prepared.backend))
                            .as_ref().map(PreparedModelStatus::from_page);
                    }
                    return;
                }
                let Some(display) = &mut self.display else { return; };
                let providers_view = matches!(display.navigation, CommandNavigation::Providers);
                let prepared = self.prepared.as_mut().filter(|p| p.selection == display.selection && !providers_view);
                let page = (!reply.error).then(|| Page::parse(&reply.payload, providers_view)).flatten()
                    .filter(|page| flight.accepts(display, page) && display.accepts_backend(page, prepared.as_deref()));
                if let Some(prepared) = prepared {
                    if !matches!(flight, Flight::Page(_)) {
                        prepared.sampled = true;
                        prepared.status = page.as_ref().filter(|page| page.backend.as_ref() == Some(&prepared.backend))
                            .map(PreparedModelStatus::from_page);
                    }
                }
                if let Some(mut page) = page {
                    // The accepted first page already verifies backend and exact
                    // selected/thinking identity. Continuation uses Flight::Page.
                    display.accept_parameter_apply(&flight);
                    if !providers_view && matches!(flight, Flight::Page(_))
                        && let Some(old) = display.loading.take() {
                        let mut models = old.models;
                        models.append(&mut page.models);
                        page.models = models;
                        let mut catalog = old.catalog;
                        catalog.append(&mut page.catalog);
                        page.catalog = catalog;
                    }
                    let next = (!providers_view && matches!(display.navigation, CommandNavigation::Model { .. }))
                        .then(|| page.next_offset()).flatten();
                    if let Some(offset) = next {
                        // Publish accepted rows immediately; continuation keeps its
                        // wire cursor separate from the stable display indices.
                        let mut visible = page.clone();
                        if let Some(old) = display.page.take() {
                            visible.models = stable_rows(old.models, visible.models);
                            visible.catalog = stable_rows(old.catalog, visible.catalog);
                            visible.levels = stable_rows(old.levels, visible.levels);
                        }
                        display.page = Some(visible);
                        display.runtime = Some(page.clone());
                        display.loading = Some(page);
                        // One attempt per page. A dispatch/reply failure leaves a manual Refresh.
                        let _ = self.dispatch(Flight::Page(offset));
                    } else {
                        if !providers_view {
                            display.runtime = Some(page.clone());
                            if let Some(old) = display.page.take() {
                                page.models = stable_rows(old.models, page.models);
                                page.catalog = stable_rows(old.catalog, page.catalog);
                                page.levels = stable_rows(old.levels, page.levels);
                            }
                        }
                        display.page = Some(page);
                        display.loading = None;
                        display.notice = if matches!(flight, Flight::Apply(_)) { "已应用所选设置。" } else { "" };
                    }
                } else {
                    display.loading = None;
                    display.runtime = None;
                    display.refresh_prepared = false;
                    if providers_view { display.page = None; }
                    if !matches!(display.exact_parameter, Some(ExactParameter::Applied)) { display.exact_parameter = None; }
                    display.notice = if matches!(flight, Flight::Apply(_)) { APPLY_UNKNOWN }
                        else if providers_view { PROVIDERS_READ_FAILED } else { READ_FAILED };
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
        let mutating_prepared = matches!(&flight, Flight::Apply(Apply::Session { backend, .. })
            if self.prepared.as_ref().is_some_and(|p| p.backend == *backend && p.selection == display.selection));
        display.notice = NOT_SENT;
        self.send(flight, operation, args)?;
        if mutating_prepared && let Some(prepared) = &mut self.prepared {
            prepared.status = None;
            prepared.sampled = false;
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

fn hint_label(label: String, matched: bool) -> String {
    if matched { format!("{label} · 匹配命令提示") } else { label }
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
            "models":[{"provider":"p", "id":"family/one", "transport":"api-a"},
                {"provider":"q", "id":"two", "transport":"api-b"}],
            "thinkingLevels":["off", "high"], "selected":null, "thinking":"off"})
    }

    fn fixture(navigation: CommandNavigation) -> (BackendModels, Selection) {
        let mut picker = BackendModels::new(Rc::new(RefCell::new(ReadOnlyOwner::new_interactive(8))), Rc::new(Cell::new(20)));
        let selection = Selection { route: "route-a".into(), revision: 3,
            target: ConversationTarget { cwd: "/project".into(), session_path: Some("/project/a.jsonl".into()), session_id: Some("a".into()) } };
        picker.wire.set_scope(picker_scope(8, &selection, &navigation));
        picker.display = Some(Display { selection: selection.clone(), navigation, page: None, loading: None, runtime: None, confirm: None, notice: "", refresh_prepared: false, allow_recovery: false, exact_parameter_consumed: false, exact_parameter: None });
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
        let page = Page::parse(&value, false).unwrap();
        display.page = Some(page.clone());
        display.runtime = Some(page);
        picker.display.take().unwrap()
    }

    #[test]
    fn exact_model_parameter_consumes_once_and_uses_runtime_transport() {
        let mut display = exact_display(CommandNavigation::Model { provider_id: Some("p/family/one".into()) }, runtime_page());
        assert_eq!(display.take_exact_parameter_action("backend-a"), Some(ModelAction::Choose(0)));
        let apply = display.choice(0).unwrap();
        assert_eq!(apply.request(), ("setModel", json!({"backendId":"backend-a", "provider":"p", "id":"family/one", "transport":"api-a"})));
        assert_eq!(display.take_exact_parameter_action("backend-a"), None);
        display.runtime = Some(Page::parse(&runtime_page(), false).unwrap());
        assert_eq!(display.take_exact_parameter_action("backend-a"), None);
    }

    #[test]
    fn exact_parameter_waits_for_prepare_backend_and_complete_candidates() {
        let mut display = exact_display(CommandNavigation::Model { provider_id: Some("p/family/one".into()) }, runtime_page());
        display.refresh_prepared = true;
        assert_eq!(display.take_exact_parameter_action("backend-a"), None);
        display.refresh_prepared = false;
        assert_eq!(display.take_exact_parameter_action("backend-b"), None);
        display.runtime.as_mut().unwrap().runtime_total = 3;
        assert_eq!(display.take_exact_parameter_action("backend-a"), None);
        assert!(!display.exact_parameter_consumed);
        display.runtime.as_mut().unwrap().runtime_total = 2;
        assert_eq!(display.take_exact_parameter_action("backend-a"), Some(ModelAction::Choose(0)));
    }

    #[test]
    fn unknown_and_ambiguous_parameters_leave_selector_and_never_retry() {
        for parameter in ["p", "family/one", "p/family", "P/family/one", " p/family/one"] {
            let mut display = exact_display(CommandNavigation::Model { provider_id: Some(parameter.into()) }, runtime_page());
            assert_eq!(display.take_exact_parameter_action("backend-a"), None);
            assert!(display.exact_parameter_consumed);
            assert!(display.page.is_some());
        }
        let mut value = runtime_page();
        value["models"][1] = json!({"provider":"p", "id":"family/one", "transport":"other-api"});
        let mut display = exact_display(CommandNavigation::Model { provider_id: Some("p/family/one".into()) }, value);
        assert_eq!(display.take_exact_parameter_action("backend-a"), None);
        display.runtime.as_mut().unwrap().models[1].id = "different".into();
        assert_eq!(display.take_exact_parameter_action("backend-a"), None);
    }

    #[test]
    fn exact_thinking_and_current_values_are_once_only_actions() {
        let mut display = exact_display(CommandNavigation::Thinking { level: Some("high".into()) }, runtime_page());
        assert_eq!(display.take_exact_parameter_action("backend-a"), Some(ModelAction::Choose(1)));
        assert_eq!(display.choice(1).unwrap().request(), ("setThinking", json!({"backendId":"backend-a", "level":"high"})));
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
        display.page.as_mut().unwrap().models.insert(0, Model { provider: "retired".into(), id: "old".into(), transport: "api".into() });
        assert_eq!(display.take_exact_parameter_action("backend-a"), Some(ModelAction::Choose(2)));
        let mut display = exact_display(CommandNavigation::Model { provider_id: Some("q/two".into()) }, runtime_page());
        display.runtime.as_mut().unwrap().models[1].id = "replacement".into();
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
            let action = picker.display.as_mut().unwrap().take_exact_parameter_action("backend-a").unwrap();
            assert!(!picker.take_applied_parameter(&selection));
            assert_eq!(picker.act(&selection, picker.token, action), Ok(()));
            assert!(picker.take_applied_parameter(&selection));
            assert!(!picker.take_applied_parameter(&selection));
        }
    }

    #[test]
    fn exact_apply_parameter_receipt_requires_the_accepted_runtime_snapshot() {
        for thinking in [false, true] {
            let navigation = || if thinking { CommandNavigation::Thinking { level: Some("high".into()) } }
                else { CommandNavigation::Model { provider_id: Some("p/family/one".into()) } };
            for outcome in ["accepted", "wrong-value", "wrong-backend", "malformed", "error", "manual"] {
                let (mut picker, selection) = fixture(navigation());
                picker.display = Some(exact_display(navigation(), runtime_page()));
                let action = if outcome == "manual" { ModelAction::Choose(if thinking { 1 } else { 0 }) }
                    else { picker.display.as_mut().unwrap().take_exact_parameter_action("backend-a").unwrap() };
                let apply = picker.stage_action(action).unwrap().unwrap();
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
                if outcome == "error" { reply.result = Err("failed".into()); }
                picker.owner_event(&OwnerEvent::Response(reply), Some(&selection));
                assert!(!picker.pending());
                assert_eq!(picker.take_applied_parameter(&selection), outcome == "accepted");
                assert!(!picker.take_applied_parameter(&selection));
                if outcome != "manual" {
                    assert_eq!(picker.display.as_mut().unwrap().take_exact_parameter_action("backend-a"), None);
                }
            }
        }
    }

    #[test]
    fn exact_apply_parameter_is_recorded_before_automatic_continuation() {
        let navigation = CommandNavigation::Model { provider_id: Some("p/family/one".into()) };
        let (mut picker, selection) = fixture(navigation);
        let navigation = picker.display.take().unwrap().navigation;
        picker.display = Some(exact_display(navigation, runtime_page()));
        let action = picker.display.as_mut().unwrap().take_exact_parameter_action("backend-a").unwrap();
        let apply = picker.stage_action(action).unwrap().unwrap();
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
            let apply = picker.stage_action(if retire == "manual" { ModelAction::Choose(1) } else { action }).unwrap().unwrap();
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
        let page = Page::parse(&value, false).unwrap();
        assert_eq!(page.next_offset(), Some(32));
        value["pagination"]["pageSize"] = json!(0);
        assert!(Page::parse(&value, false).is_none());
        value["pagination"]["pageSize"] = json!(33);
        assert!(Page::parse(&value, false).is_none());
        value["pagination"]["pageSize"] = json!(31);
        assert!(Page::parse(&value, false).is_none());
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
        assert!(picker.controls().unwrap().0.contains("运行时 2 行"));
        let page = display.paging().unwrap().clone();
        assert!(!Flight::Page(0).accepts(display, &page));
        let mut skipped = page;
        skipped.offset = 1;
        assert!(!Flight::Page(1).accepts(display, &skipped));
        skipped.offset = 3;
        assert!(!Flight::Page(3).accepts(display, &skipped));
    }

    #[test]
    fn model_hint_only_decorates_and_choice_applies_the_exact_tuple() {
        let (mut picker, selection) = fixture(CommandNavigation::Model { provider_id: Some("p/family/one".into()) });
        let read = admit(&mut picker, Flight::Snapshot, runtime_page());
        picker.owner_event(&OwnerEvent::Response(read), Some(&selection));
        assert!(!picker.pending());
        let (_, actions) = picker.controls().unwrap();
        assert!(actions.iter().any(|(_, a, label)| *a == ModelAction::Choose(0) && label.contains("匹配命令提示")));
        assert!(picker.stage_action(ModelAction::Confirm).is_err());
        let apply = picker.stage_action(ModelAction::Choose(1)).unwrap().unwrap();
        assert!(!picker.pending());
        assert_eq!(apply.request(picker.display.as_ref().unwrap()), Some(("setModel",
            json!({"backendId":"backend-a", "provider":"q", "id":"two", "transport":"api-b"}))));
        assert!(picker.stage_action(ModelAction::Confirm).is_err());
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
        last["models"] = json!([{"provider":"r", "id":"three", "transport":"api-c"}]);
        let reply = admit(&mut picker, Flight::Page(2), last);
        picker.owner_event(&OwnerEvent::Response(reply), Some(&selection));
        let (_, actions) = picker.controls().unwrap();
        assert_eq!(actions.iter().filter(|(_, action, _)| matches!(action, ModelAction::Choose(_))).count(), 3);
        assert!(!actions.iter().any(|(_, action, _)| matches!(action, ModelAction::NextPage | ModelAction::PreviousPage)));
        let apply = picker.stage_action(ModelAction::Choose(2)).unwrap().unwrap();
        assert_eq!(apply.request(picker.display.as_ref().unwrap()), Some(("setModel",
            json!({"backendId":"backend-a", "provider":"r", "id":"three", "transport":"api-c"}))));
    }

    #[test]
    fn prepared_arrival_preserves_display_indices_and_only_latest_runtime_can_apply() {
        let (mut picker, selection) = fixture(CommandNavigation::Model { provider_id: Some("q/two".into()) });
        let read = admit(&mut picker, Flight::Snapshot, runtime_page());
        picker.owner_event(&OwnerEvent::Response(read), Some(&selection));
        let token = picker.token;
        let before = picker.display.as_ref().unwrap().page.as_ref().unwrap().models.clone();
        picker.observe_prepared(Some(&selection), Some("backend-b"));
        assert_eq!(picker.token, token);
        assert_eq!(picker.display.as_ref().unwrap().page.as_ref().unwrap().models, before);
        assert!(picker.stage_action(ModelAction::Choose(1)).is_err());

        let mut latest = runtime_page();
        latest["backendId"] = json!("backend-b");
        latest["models"] = json!([
            {"provider":"q", "id":"two", "transport":"api-new"},
            {"provider":"p", "id":"family/one", "transport":"api-a"}
        ]);
        let read = admit(&mut picker, Flight::Snapshot, latest);
        picker.owner_event(&OwnerEvent::Response(read), Some(&selection));
        assert_eq!(picker.token, token);
        assert!(picker.stage_action(ModelAction::Choose(1)).is_err());
        let apply = picker.stage_action(ModelAction::Choose(2)).unwrap().unwrap();
        assert_eq!(apply.request(picker.display.as_ref().unwrap()), Some(("setModel",
            json!({"backendId":"backend-b", "provider":"q", "id":"two", "transport":"api-new"}))));
        assert!(picker.display.as_ref().unwrap().confirm.is_none());
    }

    #[test]
    fn runtime_failure_replaces_wait_notice_and_retires_automatic_refresh() {
        let (mut picker, selection) = fixture(CommandNavigation::Model { provider_id: None });
        let display = picker.display.as_mut().unwrap();
        display.notice = "正在等待 Agent 运行时启动…";
        display.refresh_prepared = true;
        assert!(picker.runtime_failed(&selection, "运行时启动失败。"));
        assert!(!picker.display.as_ref().unwrap().refresh_prepared);
        assert!(picker.controls().unwrap().0.contains("运行时启动失败。"));
        assert!(!picker.runtime_failed(&selection, "运行时启动失败。"));
        assert!(!picker.pending());
    }

    #[test]
    fn failed_replacement_page_keeps_catalog_and_retires_runtime_choices() {
        let (mut picker, selection) = fixture(CommandNavigation::Model { provider_id: None });
        let read = admit(&mut picker, Flight::Snapshot, runtime_page());
        picker.owner_event(&OwnerEvent::Response(read), Some(&selection));
        let before = picker.display.as_ref().unwrap().page.as_ref().unwrap().models.clone();
        let mut replacement = runtime_page();
        replacement["pagination"]["modelTotal"] = json!(3);
        replacement["pagination"]["runtimeModelTotal"] = json!(3);
        let read = admit(&mut picker, Flight::Snapshot, replacement);
        picker.owner_event(&OwnerEvent::Response(read), Some(&selection));
        let failed = admit(&mut picker, Flight::Page(2), Value::Null);
        picker.owner_event(&OwnerEvent::Response(failed), Some(&selection));
        let display = picker.display.as_ref().unwrap();
        assert_eq!(display.page.as_ref().unwrap().models, before);
        assert!(display.loading.is_none() && display.runtime.is_none() && !display.refresh_prepared);
        assert_eq!(display.notice, READ_FAILED);
        assert!(!picker.pending());
        assert!(picker.stage_action(ModelAction::Choose(1)).is_err());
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
    fn direct_thinking_choice_requires_the_exact_refreshed_backend_and_level() {
        let (mut picker, selection) = fixture(CommandNavigation::Thinking { level: Some("high".into()) });
        let read = admit(&mut picker, Flight::Snapshot, runtime_page());
        picker.owner_event(&OwnerEvent::Response(read), Some(&selection));
        assert!(picker.stage_action(ModelAction::NextPage).is_err());
        let apply = picker.stage_action(ModelAction::Choose(1)).unwrap().unwrap();
        assert_eq!(apply.request(picker.display.as_ref().unwrap()), Some(("setThinking", json!({"backendId":"backend-a", "level":"high"}))));
        let mut wrong = runtime_page();
        wrong["thinking"] = json!("high");
        wrong["backendId"] = json!("backend-b");
        let reply = admit(&mut picker, apply, wrong);
        picker.owner_event(&OwnerEvent::Response(reply), Some(&selection));
        assert!(!picker.pending());
        assert!(picker.controls().unwrap().0.contains(APPLY_UNKNOWN));
        assert!(picker.stage_action(ModelAction::Choose(1)).is_err());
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
            picker.wire.set_scope(picker_scope(8, &selection, &display.navigation));
            let cold = admit(&mut picker, Flight::Snapshot, runtime_page());
            assert!(picker.observe_prepared(Some(&selection), Some("backend-a")));
            assert!(picker.pending());
            picker.owner_event(&OwnerEvent::Response(cold), Some(&selection));
            assert!(!picker.pending());
            assert!(picker.display.as_ref().unwrap().refresh_prepared);
            assert!(picker.stage_action(ModelAction::Choose(1)).is_err());

            let mut page = runtime_page();
            page["selected"] = page["models"][0].clone();
            let snapshot = admit(&mut picker, Flight::Snapshot, page.clone());
            assert_eq!(snapshot.result.as_ref().unwrap()["target"], selection.target.wire(selection.revision));
            picker.owner_event(&OwnerEvent::Response(snapshot), Some(&selection));
            let status = picker.prepared_status(&selection, "backend-a").unwrap();
            assert!(status.can_choose_thinking());
            assert_eq!(status.model.as_deref(), Some("p/family/one · api-a"));
            let apply = picker.stage_action(ModelAction::Choose(1)).unwrap().unwrap();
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
            assert!(picker.controls().unwrap().0.contains("已应用所选设置。"));
        }
    }

    #[test]
    fn cold_catalog_can_page_but_never_produces_an_apply_choice() {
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
        let read = admit(&mut picker, Flight::Snapshot, cold.clone());
        picker.owner_event(&OwnerEvent::Response(read), Some(&selection));
        assert!(picker.stage_action(ModelAction::Choose(0)).is_err());
        let page = picker.stage_action(ModelAction::NextPage).unwrap().unwrap();
        assert_eq!(page.request(picker.display.as_ref().unwrap()), Some(("pageSnapshot",
            json!({"snapshotId":"snapshot-a", "provider":null, "providerOffset":0, "modelOffset":2}))));
        cold["catalog"]["models"] = json!([{"provider":"r", "id":"three", "transport":"api-c"}]);
        cold["pagination"]["modelOffset"] = json!(2);
        let reply = admit(&mut picker, page, cold);
        picker.owner_event(&OwnerEvent::Response(reply), Some(&selection));
        let (text, actions) = picker.controls().unwrap();
        assert!(text.contains("r/three"));
        assert!(!actions.iter().any(|(_, a, _)| matches!(a, ModelAction::Choose(_) | ModelAction::NextPage)));
    }

    fn provider_page(snapshot: &str, offset: usize, providers: Value) -> Value {
        json!({"availability":"unavailable", "backendId":null,
            "catalogAvailability":"unavailable", "catalog":null,
            "providersAvailability":"available", "providers":providers,
            "pagination":{"snapshotId":snapshot, "provider":null, "providerOffset":offset,
                "providerTotal":3, "modelOffset":0, "modelTotal":0, "runtimeModelTotal":0,
                "catalogModelTotal":0, "subagentModelTotal":0, "pageSize":2},
            "models":[], "thinkingLevels":[], "selected":null, "thinking":null})
    }

    fn last_provider_page(snapshot: &str, id: &str, visible: Value) -> Value {
        provider_page(snapshot, 2, json!([{"id":id, "name":"Third Provider", "configured":"unknown", "visible":visible}]))
    }

    #[test]
    fn provider_confirmation_uses_the_global_off_first_page_cursor_and_exact_receipt() {
        for (receipt, accepted) in [
            (last_provider_page("snapshot-b", "third", json!(false)), true),
            (last_provider_page("snapshot-b", "replacement", json!(false)), false),
            (last_provider_page("snapshot-b", "third", json!(true)), false),
            (last_provider_page("snapshot-b", "third", json!("unknown")), false),
            (last_provider_page("snapshot-a", "third", json!(false)), false),
            (provider_page("snapshot-b", 0, json!([
                {"id":"first", "name":"First Provider", "configured":true, "visible":true},
                {"id":"third", "name":"Third Provider", "configured":"unknown", "visible":false}
            ])), false),
        ] {
            let (mut picker, selection) = fixture(CommandNavigation::Providers);
            let read = admit(&mut picker, Flight::Snapshot, provider_page("snapshot-a", 0, json!([
                {"id":"first", "name":"First Provider", "configured":true, "visible":true},
                {"id":"second", "name":"Second Provider", "configured":false, "visible":false}
            ])));
            assert_eq!(read.result.as_ref().unwrap().get("target"), Some(&Value::Null));
            picker.owner_event(&OwnerEvent::Response(read), Some(&selection));
            let (text, actions) = picker.controls().unwrap();
            assert!(text.contains("整个配置档") && text.contains("仅影响"));
            assert!(text.contains("configured: true") && text.contains("configured: false"));
            assert_eq!(actions.iter().filter(|(_, a, _)| matches!(a, ModelAction::Choose(_))).count(), 2);
            assert!(picker.stage_action(ModelAction::Confirm).is_err());
            let next = picker.stage_action(ModelAction::NextPage).unwrap().unwrap();
            assert_eq!(next.request(picker.display.as_ref().unwrap()), Some(("pageSnapshot",
                json!({"snapshotId":"snapshot-a", "provider":null, "providerOffset":2, "modelOffset":0}))));
            let read = admit(&mut picker, next, last_provider_page("snapshot-a", "third", json!(true)));
            assert_eq!(read.result.as_ref().unwrap().get("target"), Some(&Value::Null));
            picker.owner_event(&OwnerEvent::Response(read), Some(&selection));
            assert!(picker.controls().unwrap().0.contains("third（Third Provider）· configured: unknown · 已显示"));
            assert!(picker.stage_action(ModelAction::Choose(0)).unwrap().is_none());
            assert!(!picker.pending());
            let apply = picker.stage_action(ModelAction::Confirm).unwrap().unwrap();
            assert_eq!(apply.request(picker.display.as_ref().unwrap()), Some(("setProviderVisible",
                json!({"provider":"third", "visible":false, "snapshotId":"snapshot-a", "providerOffset":2}))));
            let reply = admit(&mut picker, apply, receipt);
            assert_eq!(reply.result.as_ref().unwrap().get("target"), Some(&Value::Null));
            assert_eq!(picker.controls().unwrap().1.iter().map(|(_, a, _)| *a).collect::<Vec<_>>(), vec![ModelAction::Close]);
            picker.owner_event(&OwnerEvent::Response(reply), Some(&selection));
            let text = picker.controls().unwrap().0;
            assert!(!picker.pending());
            assert!(!picker.take_applied_parameter(&selection));
            if accepted {
                assert!(text.contains("提供商页 3–3 / 3") && text.contains("已隐藏"));
                let prev = picker.stage_action(ModelAction::PreviousPage).unwrap().unwrap();
                assert_eq!(prev.request(picker.display.as_ref().unwrap()), Some(("pageSnapshot",
                    json!({"snapshotId":"snapshot-b", "provider":null, "providerOffset":0, "modelOffset":0}))));
            } else {
                assert!(text.contains(APPLY_UNKNOWN));
                assert!(picker.stage_action(ModelAction::Choose(0)).is_err());
            }
        }
    }

    #[test]
    fn provider_display_retirement_leaves_the_original_request_pending() {
        for close in [true, false] {
            let (mut picker, selection) = fixture(CommandNavigation::Providers);
            let reply = admit(&mut picker, Flight::Snapshot, provider_page("snapshot-a", 0, json!([
                {"id":"first", "name":"First Provider", "configured":true, "visible":true},
                {"id":"second", "name":"Second Provider", "configured":false, "visible":false}
            ])));
            let token = picker.controls().unwrap().1[0].0;
            assert_eq!(picker.act(&selection, token - 1, ModelAction::Close), Err(STALE));
            if close {
                assert_eq!(picker.act(&selection, token, ModelAction::Close), Ok(()));
            } else {
                let mut other = selection.clone();
                other.revision += 1;
                picker.observe_selection(Some(&other));
            }
            assert!(picker.controls().is_none());
            assert!(picker.pending());
            picker.owner_event(&OwnerEvent::Response(reply), Some(&selection));
            assert!(!picker.pending());
            assert!(picker.controls().is_none());
        }
    }

    #[test]
    fn selection_retirement_keeps_the_lane_until_the_original_reply() {
        let (mut picker, selection) = fixture(CommandNavigation::Model { provider_id: None });
        let reply = admit(&mut picker, Flight::Snapshot, runtime_page());
        let mut stale = reply.clone();
        stale.connection_epoch -= 1;
        let mut other = selection.clone();
        other.revision += 1;
        picker.owner_event(&OwnerEvent::Response(stale), Some(&other));
        assert!(picker.pending());
        assert!(picker.controls().is_none());
        assert_eq!(picker.open(&selection, CommandNavigation::Thinking { level: None }, false, false), Err(BUSY));
        picker.owner_event(&OwnerEvent::Response(reply), Some(&selection));
        assert!(!picker.pending());
        assert!(picker.controls().is_none());
    }
}
