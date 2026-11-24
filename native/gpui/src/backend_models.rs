//! Slash picker with selection-scoped display and a global provider preferences lane.
//! The workspace supplies the confirmed selection,
//! owns visibility and the owner pump, and keeps this lane in its close barrier.
use std::{
    cell::{Cell, RefCell},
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
const PAGE_SIZE: usize = 2;
const MODEL_LIMIT: usize = 32_768;
const PROVIDER_LIMIT: usize = 4096;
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

#[derive(Clone, Debug, PartialEq, Eq)]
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

#[derive(Clone)]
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
        if total > PROVIDER_LIMIT || (offset != 0 && offset >= total) { return None; }
        let rows = value["providers"].as_array()?;
        if rows.len() != (total - offset).min(PAGE_SIZE) { return None; }
        let rows = rows.iter().map(Provider::parse).collect::<Option<Vec<_>>>()?;
        if rows.len() == 2 && rows[0].id == rows[1].id { return None; }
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

struct Page {
    id: String,
    offset: usize,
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
        if !p.get("provider")?.is_null() || p["pageSize"].as_u64()? != PAGE_SIZE as u64
            || offset % PAGE_SIZE != 0 || (model_offset != 0 && model_offset >= total)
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
        let models = rows(&value["models"], runtime_total, model_offset)?;
        let catalog = match (value["catalogAvailability"].as_str()?, value.get("catalog")?) {
            ("available", c) if c["source"] == "fixed-sdk-builtin-and-models-json" => {
                rows(&c["models"], catalog_total, model_offset)?
            }
            ("unavailable", Value::Null) if catalog_total == 0 => Vec::new(),
            _ => return None,
        };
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
        Some(Self { id, offset, runtime_total, catalog_total, backend, models, catalog, levels, selected, thinking, providers, provider_labels })
    }

    fn page_args(&self, offset: usize) -> Value {
        let (providers, models) = if self.providers.is_some() { (offset, 0) } else { (0, offset) };
        json!({"snapshotId": self.id, "provider": null, "providerOffset": providers, "modelOffset": models})
    }

    fn browse_total(&self) -> usize {
        self.providers.as_ref().map_or_else(|| self.runtime_total.max(self.catalog_total), |p| p.total)
    }

    fn next_offset(&self) -> Option<usize> {
        let offset = self.offset + PAGE_SIZE;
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
    let n = usize::try_from(value.as_u64()?).ok()?;
    (n <= MODEL_LIMIT).then_some(n)
}

fn rows(value: &Value, total: usize, offset: usize) -> Option<Vec<Model>> {
    let rows = value.as_array()?;
    if rows.len() != total.saturating_sub(offset).min(PAGE_SIZE) { return None; }
    rows.iter().map(Model::parse).collect()
}

fn identity(value: &Value, limit: usize) -> Option<&str> {
    let text = value.as_str()?;
    (!text.is_empty() && text.encode_utf16().take(limit + 1).count() <= limit
        && !text.chars().any(|c| c.is_control() || c.is_whitespace() || c == '\u{feff}')).then_some(text)
}

struct Display {
    selection: Selection,
    navigation: CommandNavigation,
    page: Option<Page>,
    confirm: Option<Apply>,
    notice: &'static str,
    refresh_prepared: bool,
    allow_recovery: bool,
}

impl Display {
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
            Self::Page(offset) => ("pageSnapshot", display.page.as_ref()?.page_args(*offset)),
            Self::Apply(apply) => apply.request(),
        })
    }

    fn accepts(&self, display: &Display, page: &Page) -> bool {
        match self {
            Self::Status | Self::Snapshot => page.offset == 0,
            Self::Page(offset) => display.page.as_ref().is_some_and(|old| {
                page.id == old.id && page.offset == *offset && page.backend == old.backend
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
            display.page = None;
            display.confirm = None;
            display.notice = "";
            display.refresh_prepared = self.prepared.is_some();
            let scope = self.wire.scope().clone();
            self.wire.set_scope(BusinessScope { active: false, ..scope.clone() });
            self.wire.set_scope(scope);
            let _ = self.advance_token();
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
        self.display = Some(Display { selection: selection.clone(), navigation, page: None, confirm: None, notice, refresh_prepared: wait_for_start, allow_recovery });
        if wait_for_start { Ok(()) } else { self.dispatch(Flight::Snapshot) }
    }

    pub fn act(&mut self, selection: &Selection, token: u64, action: ModelAction) -> Result<(), &'static str> {
        self.observe_selection(Some(selection));
        if token != self.token || self.display.is_none() { return Err(STALE); }
        if action == ModelAction::Close {
            self.retire_display();
            return Ok(());
        }
        if matches!(action, ModelAction::Current(_)) { return Ok(()); }
        if self.pending() { return Err(BUSY); }
        self.ready()?;
        self.advance_token()?;
        if let Some(flight) = self.stage_action(action)? { self.dispatch(flight)?; }
        Ok(())
    }

    fn stage_action(&mut self, action: ModelAction) -> Result<Option<Flight>, &'static str> {
        let display = self.display.as_mut().ok_or(STALE)?;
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
                let page = display.page.as_ref().ok_or(STALE)?;
                display.confirm = Some(page.choice(&display.navigation, index).ok_or(STALE)?);
                return Ok(None);
            }
            ModelAction::PreviousPage | ModelAction::NextPage => {
                if matches!(display.navigation, CommandNavigation::Thinking { .. }) { return Err(STALE); }
                let page = display.page.as_ref().ok_or(STALE)?;
                let offset = match action {
                    ModelAction::PreviousPage => page.offset.checked_sub(PAGE_SIZE),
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
        // Hints only decorate exact matches. They never initiate a request or
        // stand in for a provider/id/transport tuple captured from a runtime row.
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
        } else if let Some(apply) = &display.confirm {
            text.push_str(&format!("\n确认应用：{}", apply.label()));
            add(ModelAction::Confirm, "确认应用".into());
            add(ModelAction::CancelChoice, "返回选择".into());
        } else {
            if !display.notice.is_empty() { text.push_str(&format!("\n{}", display.notice)); }
            add(ModelAction::Refresh, "刷新".into());
            if let Some(page) = &display.page {
                if !providers_view && page.backend.is_none() { text.push_str("\n当前无可用的现存运行时；目录仅供浏览。"); }
                match &display.navigation {
                    CommandNavigation::Model { .. } => {
                        let total = page.browse_total();
                        if total == 0 {
                            text.push_str("\n模型目录为空，可手动刷新。");
                        } else {
                            text.push_str(&format!("\n模型 {}–{} / {total}", page.offset + 1, (page.offset + PAGE_SIZE).min(total)));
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
                            } else {
                                add(ModelAction::Choose(index), label);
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
                            text.push_str(&format!("\n提供商页 {start}–{} / {total}", (page.offset + PAGE_SIZE).min(total)));
                            for (index, provider) in providers.rows.iter().enumerate() {
                                let visibility = if provider.visible { "已显示" } else { "已隐藏" };
                                text.push_str(&format!("\n{} · {}（{}）· configured: {} · {visibility}",
                                    start + index, provider.id, provider.name, provider.configured_label()));
                                add(ModelAction::Choose(index), format!("{}第 {} 项", provider.toggle_label(), start + index));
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
                            } else {
                                add(ModelAction::Choose(index), label);
                            }
                        }
                    }
                }
                if !matches!(display.navigation, CommandNavigation::Thinking { .. }) {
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
                if let Some(display) = &mut self.display { display.notice = NOT_SENT; }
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
                if let Some(page) = page {
                    display.page = Some(page);
                    display.notice = if matches!(flight, Flight::Apply(_)) { "已应用所选设置。" } else { "" };
                } else if matches!(flight, Flight::Apply(_)) {
                    display.page = None;
                    display.notice = APPLY_UNKNOWN;
                } else if providers_view {
                    display.page = None;
                    display.notice = PROVIDERS_READ_FAILED;
                } else {
                    display.notice = READ_FAILED;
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
            display.page = None;
            display.refresh_prepared = false;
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
                "modelOffset":0, "modelTotal":3, "runtimeModelTotal":3, "catalogModelTotal":0,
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
        picker.display = Some(Display { selection: selection.clone(), navigation, page: None, confirm: None, notice: "", refresh_prepared: false, allow_recovery: false });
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

    #[test]
    fn model_hint_only_decorates_then_confirm_uses_the_chosen_tuple() {
        let (mut picker, selection) = fixture(CommandNavigation::Model { provider_id: Some("p/family/one".into()) });
        let read = admit(&mut picker, Flight::Snapshot, runtime_page());
        picker.owner_event(&OwnerEvent::Response(read), Some(&selection));
        assert!(!picker.pending());
        let (_, actions) = picker.controls().unwrap();
        assert!(actions.iter().any(|(_, a, label)| *a == ModelAction::Choose(0) && label.contains("匹配命令提示")));
        assert!(picker.stage_action(ModelAction::Confirm).is_err());
        assert!(picker.stage_action(ModelAction::Choose(1)).unwrap().is_none());
        assert!(!picker.pending());
        let apply = picker.stage_action(ModelAction::Confirm).unwrap().unwrap();
        assert_eq!(apply.request(picker.display.as_ref().unwrap()), Some(("setModel",
            json!({"backendId":"backend-a", "provider":"q", "id":"two", "transport":"api-b"}))));
        assert!(picker.stage_action(ModelAction::Confirm).is_err());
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
    fn thinking_confirmation_requires_the_exact_refreshed_backend_and_level() {
        let (mut picker, selection) = fixture(CommandNavigation::Thinking { level: Some("high".into()) });
        let read = admit(&mut picker, Flight::Snapshot, runtime_page());
        picker.owner_event(&OwnerEvent::Response(read), Some(&selection));
        assert!(picker.stage_action(ModelAction::NextPage).is_err());
        assert!(picker.stage_action(ModelAction::Choose(1)).unwrap().is_none());
        let apply = picker.stage_action(ModelAction::Confirm).unwrap().unwrap();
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
            picker.stage_action(ModelAction::Choose(1)).unwrap();
            let apply = picker.stage_action(ModelAction::Confirm).unwrap().unwrap();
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
