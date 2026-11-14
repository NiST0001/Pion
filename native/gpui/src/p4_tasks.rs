//! Read-only task, run and child-session projections. No IO or dispatch.
#[cfg(test)]
#[path = "p4_tasks_tests.rs"]
mod tests;
#[path = "child_session_view.rs"]
pub mod child_session_view;

use child_session_view::{ChildProjection, ChildRow};
use std::{collections::BTreeMap, time::{Duration, Instant}};
use serde_json::Value;
use crate::business_wire::BusinessScope;

#[derive(Clone, Debug)]
pub struct Task { pub title: String, pub state: String }
#[derive(Clone, Debug)]
pub struct Tool { pub name: String, pub state: String }
#[derive(Clone, Debug)]
pub struct Run { pub id: String, pub state: String, pub total: Option<u64>, pub tools: Vec<Tool> }
#[derive(Clone, Debug)]
pub struct Child { pub id: String, pub name: String, pub state: String, pub revision: u64, pub runtime: String, pub parent_tool_call: String, pub truncated: bool, pub deadline: Option<Instant> }
#[derive(Clone)]
pub struct Detail { pub id: String, pub revision: u64, pub rows: Vec<ChildRow> }
fn string(v: &Value, max: usize) -> Option<String> { v.as_str().filter(|s| s.len() <= max && !s.contains('\0')).map(str::to_owned) }
fn number(v: &Value) -> Option<u64> { v.as_u64().filter(|n| *n <= 9_007_199_254_740_991) }
pub fn tasks(v: &Value) -> Option<Vec<Task>> {
    v.as_array()?.iter().map(|t| {
        let state = string(&t["status"], 32)?;
        if !matches!(state.as_str(), "pending" | "in_progress" | "completed" | "deleted") { return None; }
        Some(Task { title: string(&t["title"], 2048)?, state })
    }).collect()
}
pub fn runs(v: &Value) -> Option<Vec<Run>> {
    let values = v.as_array()?; if values.len() > 50 { return None; }
    values.iter().map(|r| {
        let tools = r["tools"].as_array()?; if tools.len() > 200 { return None; }
        Some(Run { id: string(&r["id"], 512)?, state: string(&r["state"], 32)?, total: number(&r["usage"]["total"]),
            tools: tools.iter().map(|t| Some(Tool { name: string(&t["name"], 1024)?, state: string(&t["state"], 32)? })).collect::<Option<Vec<_>>>()? })
    }).collect()
}

/// Display state only. Request ownership and actual pending remain in business_wire.
pub struct TaskState {
    pub scope: Option<Value>, pub tasks: Option<Vec<Task>>, pub task_unknown: bool, pub runs_unknown: bool, pub runs: Vec<Run>,
    pub persisted_tasks: Option<Vec<Task>>, pub persisted_receipt: Option<(String, Option<String>)>,
    pub children: Vec<Child>, pub detail: Option<Detail>,
    deadlines: BTreeMap<String, Instant>, list_revision: Option<u64>, owner: Option<BusinessScope>,
}
impl Default for TaskState {
    fn default() -> Self {
        Self { scope: None, tasks: None, task_unknown: true, runs_unknown: true, runs: Vec::new(), persisted_tasks: None,
            persisted_receipt: None, children: Vec::new(), detail: None, deadlines: BTreeMap::new(), list_revision: None, owner: None }
    }
}
impl TaskState {
    pub fn scope_valid(scope: &BusinessScope, v: &Value) -> bool {
        let Some(t) = &scope.target else { return false; };
        v["cwd"].as_str() == Some(t.cwd.as_str()) && v["sessionPath"].as_str() == t.session_path.as_deref()
            && v["sessionId"].as_str() == t.session_id.as_deref() && string(&v["backendId"], 512).is_some_and(|s| !s.is_empty())
            && number(&v["revision"]).is_some()
    }
    pub fn persisted_display(&mut self, scope: &BusinessScope, v: &Value) -> bool {
        let Some(target) = &scope.target else { return false; };
        if target.session_path.is_none() || target.session_id.is_none() || v.get("leafId").is_none()
            || v["status"] != "persisted-display" || v["target"]["cwd"].as_str() != Some(target.cwd.as_str())
            || v["target"]["sessionPath"].as_str() != target.session_path.as_deref()
            || v["target"]["sessionId"].as_str() != target.session_id.as_deref()
            || number(&v["target"]["selectionRevision"]) != Some(scope.selection) { return false; }
        let Some(revision) = string(&v["sourceRevision"], 68).filter(|s| s.len() == 68 && s.starts_with("nh1:") && s[4..].bytes().all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())) else { return false; };
        let leaf = if v["leafId"].is_null() { None } else {
            let Some(id) = string(&v["leafId"], 2048).filter(|s| !s.is_empty()) else { return false; }; Some(id)
        };
        let Some(parsed) = tasks(&v["tasks"]) else { return false; };
        self.persisted_tasks = Some(parsed); self.persisted_receipt = Some((revision, leaf)); true
    }
    pub fn persisted_snapshot(&mut self, scope: &BusinessScope, v: &Value) -> bool {
        if !scope.active { return false; }
        if v["status"] != "persisted-display" || v["taskState"] != "unavailable" || v["runsState"] != "unavailable"
            || v["childrenState"] != "unavailable" || !self.persisted_display(scope, &v["persistedDisplay"]) { return false; }
        if self.owner.as_ref().is_some_and(|old| old.target != scope.target || old.epoch != scope.epoch || old.selection != scope.selection) {
            self.tasks = None; self.runs.clear(); self.deadlines.clear(); self.list_revision = None;
        }
        self.task_unknown = true; self.runs_unknown = true; self.scope = None; self.detail = None; self.children.clear();
        self.owner = Some(scope.clone());
        true
    }
    pub fn snapshot(&mut self, scope: &BusinessScope, v: &Value) -> bool {
        if !scope.active || !Self::scope_valid(scope, &v["scope"]) { return false; }
        let Some(parsed_runs) = runs(&v["runs"]) else { return false; };
        let parsed_tasks = if v["taskState"] == "available" {
            let Some(parsed) = tasks(&v["tasks"]) else { return false; }; Some(parsed)
        } else if v["taskState"] == "unavailable" { None } else { return false; };
        let owner_changed = self.owner.as_ref().is_some_and(|old| old.target != scope.target || old.epoch != scope.epoch || old.selection != scope.selection);
        if v.get("persistedDisplay").is_some() && !self.persisted_display(scope, &v["persistedDisplay"]) { return false; }
        if owner_changed || self.scope.as_ref().is_some_and(|old| old["backendId"] != v["scope"]["backendId"]) {
            self.tasks = None; self.children.clear(); self.detail = None; self.deadlines.clear(); self.list_revision = None;
            if owner_changed {
                self.runs.clear();
                if v.get("persistedDisplay").is_none() { self.persisted_tasks = None; self.persisted_receipt = None; }
            }
        }
        self.owner = Some(scope.clone());
        self.scope = Some(v["scope"].clone());
        self.runs_unknown = v["runsState"] != "available";
        if !self.runs_unknown { self.runs = parsed_runs; }
        self.task_unknown = parsed_tasks.is_none();
        if parsed_tasks.is_some() { self.tasks = parsed_tasks; }
        true
    }
    fn current_scope(&self, scope: &BusinessScope, v: &Value) -> bool {
        scope.active && self.owner.as_ref().is_some_and(|old| old.target == scope.target && old.epoch == scope.epoch && old.selection == scope.selection)
            && Self::scope_valid(scope, &v["scope"]) && self.scope.as_ref() == Some(&v["scope"])
    }
    pub fn run_detail(&mut self, scope: &BusinessScope, v: &Value) -> bool {
        if !self.current_scope(scope, v) { return false; }
        let Some(mut parsed) = runs(&Value::Array(vec![v["run"].clone()])) else { return false; };
        let run = parsed.remove(0);
        if let Some(old) = self.runs.iter_mut().find(|r| r.id == run.id) { *old = run; true } else { false }
    }
    pub fn child_list(&mut self, scope: &BusinessScope, v: &Value, started: Instant) -> bool {
        if !self.current_scope(scope, v) || v["readOnly"] != true { return false; }
        let Some(revision) = number(&v["revision"]) else { return false; };
        if self.list_revision.is_some_and(|old| revision < old) { return false; }
        let Some(values) = v["sessions"].as_array() else { return false; }; if values.len() > 256 { return false; }
        let mut parsed = Vec::new(); let mut deadlines = self.deadlines.clone();
        for s in values {
            if s["backendId"] != v["scope"]["backendId"] || s["cwd"] != v["scope"]["cwd"]
                || s["parentSessionPath"] != v["scope"]["sessionPath"] || s["parentSessionId"] != v["scope"]["sessionId"] { return false; }
            let (Some(id), Some(name), Some(state), Some(revision), Some(runtime)) = (string(&s["id"], 512), string(&s["name"], 1024), string(&s["status"], 32), number(&s["revision"]), string(&s["runtimeId"], 512)) else { return false; };
            let Some(parent_tool_call) = string(&s["parentToolCallId"], 512).filter(|s| !s.is_empty()) else { return false; };
            if parsed.iter().any(|c: &Child| c.id == id) || self.children.iter().any(|old| old.id == id && (old.runtime != runtime || old.parent_tool_call != parent_tool_call || old.revision > revision)) { return false; }
            let key = format!("{}:{}", runtime, id);
            let deadline = if s.get("retentionRemainingMs").is_some() {
                let Some(ms) = s["retentionRemainingMs"].as_f64().filter(|n| n.is_finite() && *n >= 0.0 && *n <= 1_800_000.0) else { return false; };
                let proposed = started + Duration::from_secs_f64(ms / 1000.0);
                let deadline = deadlines.entry(key).or_insert(proposed); *deadline = (*deadline).min(proposed); Some(*deadline)
            } else { deadlines.get(&key).copied() };
            let Some(truncated) = s["truncated"].as_bool() else { return false; };
            if !matches!(state.as_str(), "starting" | "running" | "cancelling" | "completed" | "failed" | "aborted") || id.is_empty() || runtime.is_empty() { return false; }
            parsed.push(Child { id, name, state, revision, runtime, parent_tool_call, truncated, deadline });
        }
        if self.detail.as_ref().is_some_and(|d| !parsed.iter().any(|c| c.id == d.id && c.revision == d.revision)) { self.detail = None; }
        deadlines.retain(|key, _| parsed.iter().any(|c| *key == format!("{}:{}", c.runtime, c.id)));
        self.children = parsed; self.deadlines = deadlines; self.list_revision = Some(revision); true
    }
    pub fn child_detail(&mut self, scope: &BusinessScope, v: &Value, requested: &Child, now: Instant) -> Option<ChildProjection> {
        if !self.current_scope(scope, v) || v["readOnly"] != true { return None; }
        let s = &v["session"];
        let child = self.children.iter().find(|c| c.id == requested.id && c.runtime == requested.runtime && c.revision == requested.revision && s["id"].as_str() == Some(c.id.as_str()) && s["runtimeId"].as_str() == Some(c.runtime.as_str()) && number(&s["revision"]) == Some(c.revision) && c.deadline.is_none_or(|d| d > now))?;
        if s["backendId"] != v["scope"]["backendId"] || s["cwd"] != v["scope"]["cwd"]
            || s["parentSessionPath"] != v["scope"]["sessionPath"] || s["parentSessionId"] != v["scope"]["sessionId"]
            || s["parentToolCallId"].as_str() != Some(child.parent_tool_call.as_str()) || s["truncated"].as_bool() != Some(child.truncated) { return None; }
        let values = s["rows"].as_array()?; if values.len() > 200 { return None; }
        let mut bytes = 0usize; let mut rows = Vec::new();
        for row in values {
            let (kind, body) = (string(&row["kind"], 16)?, string(&row["text"], 256 * 1024)?);
            if !matches!(kind.as_str(), "assistant" | "thinking" | "tool") { return None; }
            bytes = bytes.saturating_add(body.len()); if bytes > 256 * 1024 { return None; }
            let id = string(&row["id"], 2048).filter(|id| !id.is_empty())?;
            if rows.iter().any(|old: &ChildRow| old.id == id) { return None; }
            let tool_name = if row.get("toolName").is_some() { Some(string(&row["toolName"], 1024)?) } else { None };
            let state = if row.get("state").is_some() { Some(string(&row["state"], 32).filter(|s| matches!(s.as_str(), "running" | "completed" | "failed"))?) } else { None };
            rows.push(ChildRow { id, kind, text: body, tool_name, state });
        }
        let projection = ChildProjection { scope: scope.clone(), backend: v["scope"]["backendId"].as_str()?.into(), id: child.id.clone(), runtime: child.runtime.clone(), parent_tool_call: child.parent_tool_call.clone(), revision: child.revision, name: child.name.clone(), rows: rows.clone(), truncated: child.truncated, deadline: child.deadline };
        self.detail = Some(Detail { id: child.id.clone(), revision: child.revision, rows });
        Some(projection)
    }
}
