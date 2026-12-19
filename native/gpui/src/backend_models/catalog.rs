//! Model identities, runtime and cold directory pages, and setter readbacks.
use std::{collections::HashMap, hash::Hash};

use serde_json::{Value, json};

use super::ModelSearch;
use crate::agent_wire::SAFE_INTEGER;

#[derive(Clone, Debug, Eq)]
pub(super) struct Model {
    pub(super) provider: String,
    pub(super) id: String,
    pub(super) transport: String,
    pub(super) name: Option<String>,
    pub(super) visible: bool,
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
    pub(super) fn parse(value: &Value) -> Option<Self> {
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

    pub(super) fn matches_parameter(&self, parameter: &str) -> bool {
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

#[derive(Clone)]
pub(super) struct Page {
    pub(super) id: String,
    pub(super) offset: usize,
    pub(super) stride: usize,
    pub(super) runtime_total: usize,
    pub(super) catalog_total: usize,
    pub(super) backend: Option<String>,
    pub(super) models: Vec<Model>,
    pub(super) levels: Vec<String>,
    pub(super) selected: Option<Model>,
    pub(super) thinking: Option<String>,
    provider_labels: HashMap<String, String>,
}

impl Page {
    pub(super) fn parse(value: &Value) -> Option<Self> {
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

    pub(super) fn supports_thinking_argument(&self, argument: &str) -> bool {
        self.levels.iter().filter(|level| *level == argument).count() == 1
    }

    pub(super) fn page_args(&self, offset: usize) -> Value {
        json!({"snapshotId": self.id, "provider": null, "providerOffset": 0, "modelOffset": offset})
    }

    pub(super) fn next_offset(&self) -> Option<usize> {
        let offset = self.offset.checked_add(self.stride)?;
        let total = if self.backend.is_some() { self.runtime_total } else { self.catalog_total };
        (offset < total).then_some(offset)
    }

    pub(super) fn model_label(&self, model: &Model) -> String {
        let name = model.name.as_deref().unwrap_or(&model.id);
        let provider = self.provider_labels.get(&model.provider).map_or("", String::as_str);
        // Only the name is visible. Keep the full identity for search and accessibility.
        format!("{name}\0{} {provider}", model.label())
    }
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

pub(super) fn identity(value: &Value) -> Option<&str> {
    value.as_str().filter(|text| !text.is_empty())
}

#[derive(Clone, PartialEq, Eq)]
pub(super) enum Choice {
    Model(Model),
    Thinking(String),
}

#[derive(PartialEq, Eq)]
pub(super) struct Apply {
    pub(super) backend: String,
    pub(super) choice: Choice,
    pub(super) model_opening: Option<ModelSearch>,
}

impl Apply {
    pub(super) fn request(&self) -> (&'static str, Value) {
        match &self.choice {
            Choice::Model(model) => ("setModel", json!({"backendId": self.backend,
                "provider": model.provider, "id": model.id, "transport": model.transport})),
            Choice::Thinking(level) => ("setThinking", json!({"backendId": self.backend, "level": level})),
        }
    }

    pub(super) fn confirmed_by(&self, page: &Page) -> bool {
        page.backend.as_ref() == Some(&self.backend) && match &self.choice {
            Choice::Model(model) => page.selected.as_ref() == Some(model),
            Choice::Thinking(level) => page.thinking.as_ref() == Some(level),
        }
    }

    pub(super) fn still_available(&self, page: &Page) -> bool {
        page.backend.as_ref() == Some(&self.backend) && match &self.choice {
            Choice::Thinking(level) => page.levels.contains(level),
            Choice::Model(_) => true, // The existing setter checks the captured model identity.
        }
    }

    pub(super) fn thinking_for(&self, backend: &str) -> Option<&str> {
        match &self.choice {
            Choice::Thinking(level) if self.backend == backend => Some(level),
            _ => None,
        }
    }

    pub(super) fn has_read_value(&self, payload: &Value) -> bool {
        match &self.choice {
            Choice::Model(_) => Model::parse(&payload["selected"]).is_some(),
            Choice::Thinking(_) => identity(&payload["thinking"]).is_some(),
        }
    }

    pub(super) fn read_values(&self, payload: &Value, latest: &Page) -> Option<Page> {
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

pub(crate) struct ModelRuntimeStatus {
    pub model: Option<String>,
    pub thinking: Option<String>,
    pub can_choose_thinking: bool,
    pub slash_levels: Vec<&'static str>,
}

impl ModelRuntimeStatus {
    pub(super) fn from_page(page: &Page) -> Self {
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
