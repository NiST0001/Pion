//! Task, run and child-session snapshots, independent of panel layout.
use super::child_session_view::{ChildProjection, ChildRow};
use crate::business_wire::BusinessScope;
use serde_json::Value;
use std::{
    collections::{BTreeMap, HashSet},
    time::{Duration, Instant},
};

#[derive(Clone, Debug)]
pub struct Dependency {
    pub id: String,
    pub state: Option<String>,
}

#[derive(Clone, Debug)]
pub struct Task {
    pub id: Option<String>,
    pub reason: Option<String>,
    pub dependencies: Vec<Dependency>,
    pub title: String,
    pub state: String,
    pub active_form: Option<String>,
    pub description: Option<String>,
}

#[derive(Clone, Debug)]
pub struct Tool {
    pub name: String,
    pub state: String,
}
#[derive(Clone, Debug)]
pub struct Run {
    pub id: String,
    pub state: String,
    pub total: Option<u64>,
    pub tools: Vec<Tool>,
}
#[derive(Clone, Debug)]
pub struct Child {
    pub id: String,
    pub name: String,
    pub state: String,
    pub revision: u64,
    pub runtime: String,
    pub parent_tool_call: String,
    pub truncated: bool,
    pub deadline: Option<Instant>,
}
impl Child {
    pub fn parse(s: &Value, started: Instant) -> Option<Self> {
        let state = string(&s["status"])?;
        if !matches!(state.as_str(), "starting" | "running" | "cancelling" | "completed" | "failed" | "aborted") {
            return None;
        }
        let deadline = if let Some(ms) = s.get("retentionRemainingMs") {
            Some(started + Duration::from_secs_f64(ms.as_f64()
                .filter(|n| (0.0..=1_800_000.0).contains(n))? / 1000.0))
        } else { None };
        let identity = |v| string(v).filter(|s| !s.is_empty());
        Some(Self {
            id: identity(&s["id"])?, name: string(&s["name"])?, state,
            revision: number(&s["revision"])?, runtime: identity(&s["runtimeId"])?,
            parent_tool_call: identity(&s["parentToolCallId"])?,
            truncated: s["truncated"].as_bool()?, deadline,
        })
    }

    pub fn projection(&self, scope: &BusinessScope, backend: &str, s: &Value) -> Option<ChildProjection> {
        let parent = scope.target.as_ref()?;
        if s["id"] != self.id || s["runtimeId"] != self.runtime || number(&s["revision"]) != Some(self.revision)
            || s["backendId"] != backend || s["cwd"] != parent.cwd
            || s["parentSessionId"].as_str() != parent.session_id.as_deref()
            || s["parentSessionPath"].as_str() != parent.session_path.as_deref()
            || s["parentToolCallId"] != self.parent_tool_call || s["truncated"].as_bool() != Some(self.truncated)
        { return None; }
        let values = s["rows"].as_array()?;
        let mut rows = Vec::with_capacity(values.len());
        let mut ids = HashSet::with_capacity(values.len());
        for row in values {
            let (kind, body) = (string(&row["kind"])?, string(&row["text"])?);
            if !matches!(kind.as_str(), "assistant" | "thinking" | "tool") {
                return None;
            }
            let id = text(&row["id"]).filter(|id| !id.is_empty())?;
            if !ids.insert(id) { return None; }
            let tool_name = if row.get("toolName").is_some() {
                Some(string(&row["toolName"])?)
            } else {
                None
            };
            let state = if row.get("state").is_some() {
                Some(
                    string(&row["state"])
                        .filter(|s| matches!(s.as_str(), "running" | "completed" | "failed"))?,
                )
            } else {
                None
            };
            rows.push(ChildRow {
                id: id.to_owned(),
                kind,
                text: body,
                tool_name,
                state,
            });
        }
        Some(ChildProjection {
            scope: scope.clone(), backend: backend.to_owned(), rows,
            id: self.id.clone(), runtime: self.runtime.clone(), parent_tool_call: self.parent_tool_call.clone(),
            revision: self.revision, name: self.name.clone(), truncated: self.truncated, deadline: self.deadline,
        })
    }
}
#[derive(Clone)]
pub struct Detail {
    pub id: String,
    pub revision: u64,
    pub rows: Vec<ChildRow>,
}
fn text(v: &Value) -> Option<&str> {
    v.as_str().filter(|s| !s.contains('\0'))
}
fn string(v: &Value) -> Option<String> {
    text(v).map(str::to_owned)
}
fn number(v: &Value) -> Option<u64> {
    v.as_u64().filter(|n| *n <= crate::agent_wire::SAFE_INTEGER)
}
pub fn tasks(v: &Value) -> Option<Vec<Task>> {
    let values = v.as_array()?;
    let id = |v: &Value| if v.is_number() { Some(v.to_string()) } else { string(v) };
    let states: BTreeMap<_, _> = values.iter().filter_map(|t| {
        Some((id(&t["id"])?, t["status"].as_str()?))
    }).collect();
    values
        .iter()
        .map(|t| {
            let state = string(&t["status"])?;
            if !matches!(
                state.as_str(),
                "pending" | "in_progress" | "completed" | "deleted" | "waiting" | "blocked" | "cancelled"
            ) {
                return None;
            }
            let dependencies = t["blockedBy"].as_array().into_iter().flatten().filter_map(id)
                .map(|id| Dependency { state: states.get(&id).copied().map(str::to_owned), id })
                .collect();
            Some(Task {
                id: id(&t["id"]),
                reason: string(&t["reason"]).filter(|s| !s.is_empty()),
                dependencies,
                title: string(&t["title"])?,
                state,
                active_form: string(&t["activeForm"]),
                description: string(&t["description"]),
            })
        })
        .collect()
}

impl Run {
    fn parse(value: &Value) -> Option<Self> {
        let tools = value["tools"].as_array()?.iter().map(|tool| {
            Some(Tool {
                name: string(&tool["name"])?,
                state: string(&tool["state"])?,
            })
        }).collect::<Option<Vec<_>>>()?;
        Some(Self {
            id: string(&value["id"])?,
            state: string(&value["state"])?,
            total: number(&value["usage"]["total"]),
            tools,
        })
    }
}

pub fn runs(v: &Value) -> Option<Vec<Run>> {
    v.as_array()?.iter().map(Run::parse).collect()
}

/// Display state only. Request ownership and actual pending remain in business_wire.
pub struct TaskState {
    pub scope: Option<Value>,
    pub tasks: Option<Vec<Task>>,
    pub task_unknown: bool,
    pub runs_unknown: bool,
    pub runs: Vec<Run>,
    pub persisted_tasks: Option<Vec<Task>>,
    pub persisted_receipt: Option<(String, Option<String>)>,
    pub children: Vec<Child>,
    pub detail: Option<Detail>,
    deadlines: BTreeMap<(String, String), Instant>,
    list_revision: Option<u64>,
    owner: Option<BusinessScope>,
    pub(super) last_source: Option<Value>,
}
impl Default for TaskState {
    fn default() -> Self {
        Self {
            scope: None,
            tasks: None,
            task_unknown: true,
            runs_unknown: true,
            runs: Vec::new(),
            persisted_tasks: None,
            persisted_receipt: None,
            children: Vec::new(),
            detail: None,
            deadlines: BTreeMap::new(),
            list_revision: None,
            owner: None,
            last_source: None,
        }
    }
}
impl TaskState {
    pub(super) fn live_task_note(&self) -> Option<&'static str> {
        if !self.task_unknown {
            None
        } else if self.tasks.is_some() {
            Some("既有快照")
        } else {
            self.scope.is_some().then_some("任务数据不可用")
        }
    }

    pub(super) fn run_window_note(&self) -> Option<&'static str> {
        match (self.runs_unknown, self.runs.is_empty()) {
            (true, false) => Some("既有快照"),
            (true, true) => self.scope.is_some().then_some("运行数据不可用"),
            (false, true) => Some("窗口内暂无运行"),
            (false, false) => None,
        }
    }

    pub fn scope_valid(scope: &BusinessScope, v: &Value) -> bool {
        let Some(t) = &scope.target else {
            return false;
        };
        v["cwd"].as_str() == Some(t.cwd.as_str())
            && v["sessionPath"].as_str() == t.session_path.as_deref()
            && v["sessionId"].as_str() == t.session_id.as_deref()
            && string(&v["backendId"]).is_some_and(|s| !s.is_empty())
            && number(&v["revision"]).is_some()
    }
    pub fn persisted_display(&mut self, scope: &BusinessScope, v: &Value) -> bool {
        let Some(target) = &scope.target else {
            return false;
        };
        if target.session_path.is_none()
            || target.session_id.is_none()
            || v.get("leafId").is_none()
            || v["status"] != "persisted-display"
            || v["target"]["cwd"].as_str() != Some(target.cwd.as_str())
            || v["target"]["sessionPath"].as_str() != target.session_path.as_deref()
            || v["target"]["sessionId"].as_str() != target.session_id.as_deref()
            || number(&v["target"]["selectionRevision"]) != Some(scope.selection)
        {
            return false;
        }
        let Some(revision) = string(&v["sourceRevision"]).filter(|s| {
            s.len() == 68
                && s.starts_with("nh1:")
                && s[4..]
                    .bytes()
                    .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
        }) else {
            return false;
        };
        let leaf = if v["leafId"].is_null() {
            None
        } else {
            let Some(id) = string(&v["leafId"]).filter(|s| !s.is_empty()) else {
                return false;
            };
            Some(id)
        };
        let Some(parsed) = tasks(&v["tasks"]) else {
            return false;
        };
        self.persisted_tasks = Some(parsed);
        self.persisted_receipt = Some((revision, leaf));
        true
    }
    pub fn persisted_snapshot(&mut self, scope: &BusinessScope, v: &Value) -> bool {
        if !scope.active {
            return false;
        }
        if v["status"] != "persisted-display"
            || v["taskState"] != "unavailable"
            || v["runsState"] != "unavailable"
            || v["childrenState"] != "unavailable"
            || !self.persisted_display(scope, &v["persistedDisplay"])
        {
            return false;
        }
        if self.owner.as_ref().is_some_and(|old| !old.same_selection(scope)) {
            self.tasks = None;
            self.runs.clear();
            self.deadlines.clear();
            self.list_revision = None;
            self.last_source = None;
        }
        self.suspend_live();
        self.owner = Some(scope.clone());
        true
    }
    pub(super) fn suspend_live(&mut self) {
        self.task_unknown = true;
        self.runs_unknown = true;
        self.scope = None;
        self.detail = None;
        self.children.clear();
    }
    pub fn snapshot(&mut self, scope: &BusinessScope, v: &Value) -> bool {
        if !scope.active || !Self::scope_valid(scope, &v["scope"]) {
            return false;
        }
        if !matches!(v["runsState"].as_str(), Some("available" | "unavailable")) {
            return false;
        }
        let Some(parsed_runs) = runs(&v["runs"]) else {
            return false;
        };
        let parsed_tasks = if v["taskState"] == "available" {
            let Some(parsed) = tasks(&v["tasks"]) else {
                return false;
            };
            Some(parsed)
        } else if v["taskState"] == "unavailable" {
            None
        } else {
            return false;
        };
        let owner_changed = self.owner.as_ref().is_some_and(|old| !old.same_selection(scope));
        if v.get("persistedDisplay").is_some()
            && !self.persisted_display(scope, &v["persistedDisplay"])
        {
            return false;
        }
        let backend_changed = self
            .last_source
            .as_ref()
            .is_none_or(|old| old["backendId"] != v["scope"]["backendId"]);
        if owner_changed || backend_changed {
            self.tasks = None;
            self.children.clear();
            self.detail = None;
            self.deadlines.clear();
            self.list_revision = None;
        }
        if owner_changed || backend_changed
            || self.last_source.as_ref().is_some_and(|old| old["usageBackendId"] != v["scope"]["usageBackendId"])
        {
            self.runs.clear();
        }
        if owner_changed && v.get("persistedDisplay").is_none() {
            self.persisted_tasks = None;
            self.persisted_receipt = None;
        }
        self.owner = Some(scope.clone());
        self.last_source = Some(v["scope"].clone());
        self.scope = self.last_source.clone();
        self.runs_unknown = v["runsState"] != "available";
        if !self.runs_unknown {
            self.runs = parsed_runs;
        }
        self.task_unknown = parsed_tasks.is_none();
        if parsed_tasks.is_some() {
            self.tasks = parsed_tasks;
        }
        true
    }
    fn current_scope(&self, scope: &BusinessScope, v: &Value) -> bool {
        scope.active
            && self.owner.as_ref().is_some_and(|old| old.same_selection(scope))
            && Self::scope_valid(scope, &v["scope"])
            && self.scope.as_ref() == Some(&v["scope"])
    }
    pub fn run_detail(&mut self, scope: &BusinessScope, v: &Value) -> bool {
        if !self.current_scope(scope, v) {
            return false;
        }
        let Some(run) = Run::parse(&v["run"]) else {
            return false;
        };
        if let Some(old) = self.runs.iter_mut().find(|r| r.id == run.id) {
            *old = run;
            true
        } else {
            false
        }
    }
    pub fn child_list(&mut self, scope: &BusinessScope, v: &Value, started: Instant) -> bool {
        if !self.current_scope(scope, v) || v["readOnly"] != true {
            return false;
        }
        let Some(revision) = number(&v["revision"]) else {
            return false;
        };
        if self.list_revision.is_some_and(|old| revision < old) {
            return false;
        }
        let Some(values) = v["sessions"].as_array() else {
            return false;
        };
        let mut parsed = Vec::new();
        let mut deadlines = self.deadlines.clone();
        for s in values {
            if s["backendId"] != v["scope"]["backendId"]
                || s["cwd"] != v["scope"]["cwd"]
                || s["parentSessionPath"] != v["scope"]["sessionPath"]
                || s["parentSessionId"] != v["scope"]["sessionId"]
            {
                return false;
            }
            let Some(mut child) = Child::parse(s, started) else { return false; };
            if parsed.iter().any(|c: &Child| c.id == child.id)
                || self.children.iter().any(|old| old.id == child.id && (old.runtime != child.runtime
                    || old.parent_tool_call != child.parent_tool_call || old.revision > child.revision))
            { return false; }
            let key = (child.runtime.clone(), child.id.clone());
            if let Some(deadline) = child.deadline {
                let previous = deadlines.entry(key.clone()).or_insert(deadline);
                *previous = (*previous).min(deadline);
            }
            child.deadline = deadlines.get(&key).copied();
            parsed.push(child);
        }
        if self.detail.as_ref().is_some_and(|d| {
            !parsed
                .iter()
                .any(|c| c.id == d.id && c.revision == d.revision)
        }) {
            self.detail = None;
        }
        deadlines
            .retain(|(runtime, id), _| parsed.iter().any(|c| c.runtime == *runtime && c.id == *id));
        self.children = parsed;
        self.deadlines = deadlines;
        self.list_revision = Some(revision);
        true
    }
    pub fn child_detail(
        &mut self,
        scope: &BusinessScope,
        v: &Value,
        requested: &Child,
        now: Instant,
    ) -> Option<ChildProjection> {
        if !self.current_scope(scope, v) || v["readOnly"] != true {
            return None;
        }
        let s = &v["session"];
        let child = self.children.iter().find(|c| {
            c.id == requested.id
                && c.runtime == requested.runtime
                && c.revision == requested.revision
                && c.deadline.is_none_or(|d| d > now)
        })?;
        let projection = child.projection(scope, v["scope"]["backendId"].as_str()?, s)?;
        self.detail = Some(Detail {
            id: child.id.clone(),
            revision: child.revision,
            rows: projection.rows.clone(),
        });
        Some(projection)
    }
}
