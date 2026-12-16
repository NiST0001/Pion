//! Terminal-only consumer of the existing G1 owner. Its cache never owns a PTY.
use std::{collections::{BTreeMap, VecDeque}, time::{Duration, Instant}};

use pion_native_dev::read_only_owner::OwnerEvent;
use pion_native_dev::agent_wire::AgentMethod;
use serde_json::{Value, json};

use crate::p6_terminal_state::{Metadata, Output, Size, Vt};

#[cfg(test)]
#[path = "backend_terminal_tests.rs"]
mod tests;

// Encode the complete envelope, reserving the valid wire IDs' full decimal width.
fn input_chunk(id: &str, data: &str) -> usize {
    if data.is_empty() { return 0; }
    let params = json!({"domain":"terminal","operation":"write","target":null,
        "intentRevision":crate::agent_wire::SAFE_INTEGER,"args":{"terminalId":id,"data":""}});
    let available = pion_native_dev::agent_wire::request_headroom(AgentMethod::BusinessRequest, &params);
    pion_native_dev::agent_wire::json_string_prefix(data, available)
}
const PULL: Duration = Duration::from_millis(100);
const BACKGROUND_PULL: Duration = Duration::from_millis(350);
const READ_FAILED: &str = "终端输出读取失败 · 进程状态未确认";
const CLOSE_UNKNOWN: &str = "退出尚未确认 · 仍由原服务管理";

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Availability { Unavailable, Checking, Ready, Failed }

#[derive(Clone)]
enum Op {
    Snapshot,
    Open(String, Size),
    Read(String),
    Write(String, String),
    Resize(String, Size),
    Close(String),
}
impl Op {
    fn name(&self) -> &'static str {
        match self { Self::Snapshot => "snapshot", Self::Open(..) => "open", Self::Read(_) => "read",
            Self::Write(..) => "write", Self::Resize(..) => "resize", Self::Close(_) => "close" }
    }
    fn args(&self, model: &TerminalModel) -> Value {
        match self {
            Self::Snapshot => json!({}),
            Self::Open(cwd, size) => json!({"cwd":cwd,"cols":size.columns,"rows":size.rows}),
            Self::Read(id) => {
                let vt = &model.sessions[id].vt;
                let mut args = json!({"terminalId":id,"after":vt.sequence});
                if let Some(cursor) = &vt.cursor { args["cursor"] = json!(cursor); }
                args
            }
            Self::Write(id, data) => json!({"terminalId":id,"data":data}),
            Self::Resize(id, size) => json!({"terminalId":id,"cols":size.columns,"rows":size.rows}),
            Self::Close(id) => json!({"terminalId":id}),
        }
    }
    fn id(&self) -> Option<&str> {
        match self { Self::Read(id) | Self::Write(id, _) | Self::Resize(id, _) | Self::Close(id) => Some(id), _ => None }
    }
}

type Send<'a> = dyn FnMut(Value) -> Option<u64> + 'a;

pub(super) struct Session {
    pub vt: Vt,
    pub notice: Option<&'static str>,
    opened_from: Option<String>,
    next_read: Instant,
    read_failed: bool,
    drained_exit: bool,
    input_paused: bool,
    bad_size: Option<Size>,
    input: String,
}

impl Session {
    pub fn finished(&self) -> bool { self.vt.closed || self.drained_exit }
}

pub(super) struct TerminalModel {
    pub availability: Availability,
    epoch: u64,
    flights: BTreeMap<u64, Op>,
    sessions: BTreeMap<String, Session>,
    order: VecDeque<String>,
    visited: Option<String>,
    open: Option<(String, Size)>,
    pub open_error: Option<String>,
    exposed: bool,
}
impl TerminalModel {
    pub fn new(epoch: u64, interactive: bool) -> Self {
        Self { availability: if interactive { Availability::Checking } else { Availability::Unavailable },
            epoch, flights: BTreeMap::new(), sessions: BTreeMap::new(), order: VecDeque::new(),
            visited: None, open: None, open_error: None, exposed: false }
    }
    pub fn current(&self, cwd: &str) -> Option<&Session> {
        self.order.iter().rev().filter_map(|id| self.sessions.get(id)).find(|s| s.vt.meta.cwd == cwd || s.opened_from.as_deref() == Some(cwd))
    }
    pub fn current_mut(&mut self, cwd: &str) -> Option<&mut Session> {
        let id = self.current(cwd)?.vt.meta.terminal_id.clone();
        self.sessions.get_mut(&id)
    }
    pub fn opening(&self) -> bool { self.open.is_some() || self.flights.values().any(|op| matches!(op, Op::Open(..))) }
    /// A committed tab visit (also in a split) or an explicit retry. Wait for
    /// the snapshot, current directory and measured grid in the ordinary pump.
    pub fn enter(&mut self) {
        self.visited = None;
        if self.availability == Availability::Failed || self.sessions.values().any(|s| s.read_failed) {
            self.availability = Availability::Checking;
        }
    }
    fn visit(&mut self, cwd: &str, size: Size) {
        if self.visited.as_deref() == Some(cwd) || self.opening()
            || self.current(cwd).is_some_and(|s| s.vt.close_requested) { return; }
        // Consume even for a live shell: exit, failure and repaint stay on
        // the last screen until the next visit, never a respawn loop.
        self.visited = Some(cwd.to_owned());
        self.open_error = None;
        if self.current(cwd).is_some_and(|s| !s.finished()) { return; }
        // The service returns an exited snapshot until it receives Close.
        self.request_close(cwd);
        self.open = Some((cwd.to_owned(), size));
    }
    pub fn request_close(&mut self, cwd: &str) {
        if self.availability == Availability::Ready && let Some(s) = self.current_mut(cwd) && !s.vt.closed {
            s.vt.close_requested = true;
            s.input.clear();
        }
    }
    pub fn accepts_input(&self, cwd: &str) -> bool {
        self.availability == Availability::Ready && self.current(cwd).is_some_and(|s|
            !s.vt.closed && !s.vt.close_requested && s.vt.meta.exit_code.is_none())
    }
    pub fn input(&mut self, cwd: &str, data: &str) -> bool {
        if !self.accepts_input(cwd) || data.is_empty() || data.contains('\0') { return false; }
        let s = self.current_mut(cwd).unwrap();
        s.vt.follow_input();
        s.input_paused = false;
        s.input.push_str(data);
        true
    }
    /// Effects not yet admitted must never follow a new selection or a hidden pane.
    pub fn retire_input(&mut self) {
        if self.open.take().is_some() { self.visited = None; }
        for s in self.sessions.values_mut() { s.input.clear(); }
    }
    fn admit(&mut self, op: Op, send: &mut Send<'_>) -> bool {
        let params = json!({"domain":"terminal","operation":op.name(),"target":null,"args":op.args(self)});
        if let Some(ticket) = send(params) { self.flights.insert(ticket, op); true } else { false }
    }
    fn pending(&self, operation: &str, id: Option<&str>) -> bool {
        self.flights.values().any(|op| op.name() == operation && op.id() == id)
    }
    pub fn drive(&mut self, exposed: bool, view: Option<(&str, Size)>, now: Instant, send: &mut Send<'_>) -> bool {
        let mut changed = false;
        if exposed && !self.exposed { self.enter(); }
        self.exposed = exposed;
        if self.availability == Availability::Checking && exposed && !self.pending("snapshot", None) {
            if !self.admit(Op::Snapshot, send) { self.availability = Availability::Failed; return true; }
        }
        if self.availability != Availability::Ready { return changed; }
        if exposed && let Some((cwd, size)) = view { self.visit(cwd, size); }
        let closing = self.open.as_ref().and_then(|(cwd, _)| self.current(cwd)).is_some_and(|s| s.vt.close_requested);
        if !closing && let Some((cwd, size)) = self.open.take() {
            changed = true;
            if view.is_some_and(|v| v.0 == cwd) && self.current(&cwd).is_none_or(|s| s.vt.closed)
                && !self.admit(Op::Open(cwd.clone(), size), send) { self.open_error = Some(cwd); }
        }
        let shown_id = view.and_then(|(cwd, _)| self.current(cwd)).map(|s| s.vt.meta.terminal_id.clone());
        for id in self.order.clone() {
            let shown = shown_id.as_deref() == Some(id.as_str());
            let s = &self.sessions[&id];
            if s.vt.closed { continue; }
            if s.vt.close_requested {
                // The host closes by removing the pull record. Finish any
                // admitted read/write/resize before sending the close intent.
                if !self.flights.values().any(|op| op.id() == Some(&id)) && !self.admit(Op::Close(id.clone()), send) {
                    self.fail(Op::Close(id)); changed = true;
                }
                continue;
            }
            if !self.pending("write", Some(&id)) && !self.sessions[&id].input_paused {
                let s = self.sessions.get_mut(&id).unwrap();
                let end = input_chunk(&id, &s.input);
                if end > 0 {
                    let input: String = s.input.drain(..end).collect();
                    if !self.admit(Op::Write(id.clone(), input.clone()), send) {
                        self.sessions.get_mut(&id).unwrap().input.insert_str(0, &input);
                        self.fail(Op::Write(id.clone(), String::new())); changed = true;
                    }
                }
            }
            let s = &self.sessions[&id];
            if shown && let Some((_, size)) = view && size != s.vt.size && s.bad_size != Some(size)
                && s.vt.meta.exit_code.is_none() && s.vt.cursor.is_none()
                && !self.pending("read", Some(&id)) && !self.pending("resize", Some(&id)) {
                if !self.admit(Op::Resize(id.clone(), size), send) { self.fail(Op::Resize(id.clone(), size)); changed = true; }
            }
            let s = &self.sessions[&id];
            if !s.read_failed && !s.drained_exit && (s.vt.cursor.is_some() || now >= s.next_read)
                && !self.pending("read", Some(&id)) && !self.pending("resize", Some(&id)) {
                self.sessions.get_mut(&id).unwrap().next_read = now + if shown { PULL } else { BACKGROUND_PULL };
                if !self.admit(Op::Read(id.clone()), send) { self.fail(Op::Read(id)); changed = true; }
            }
        }
        changed
    }
    pub fn owns_event(&self, event: &OwnerEvent) -> bool {
        match event {
            OwnerEvent::Response(r) => self.flights.contains_key(&r.ticket)
                && r.connection_epoch == self.epoch && r.method == AgentMethod::BusinessRequest,
            OwnerEvent::Rejected { ticket } => self.flights.contains_key(ticket),
            _ => false,
        }
    }
    pub fn event(&mut self, event: &OwnerEvent) -> bool {
        let (ticket, result) = match event {
            OwnerEvent::Response(r) if r.connection_epoch == self.epoch && r.method == AgentMethod::BusinessRequest =>
                (r.ticket, r.result.as_ref().ok()),
            OwnerEvent::Rejected { ticket } => {
                // Known non-dispatch: close remains retryable without claiming exit.
                if let Some(Op::Close(id)) = self.flights.get(ticket)
                    && let Some(s) = self.sessions.get_mut(id) {
                    s.vt.close_requested = false;
                    s.notice = Some("退出请求未发送 · 可重试");
                    self.flights.remove(ticket);
                    return true;
                }
                (*ticket, None)
            }
            OwnerEvent::Fault { epoch, .. } | OwnerEvent::Closed { epoch } if *epoch == self.epoch => {
                self.flights.clear();
                self.retire_input();
                self.availability = Availability::Unavailable;
                return true;
            }
            _ => return false,
        };
        let Some(op) = self.flights.remove(&ticket) else { return false; };
        if let Some(value) = result.filter(|r| r["domain"] == "terminal" && r["operation"] == op.name()
            && r["intentRevision"].as_u64() == Some(ticket) && r.get("target") == Some(&Value::Null))
            && let Some(changed) = self.accept(&op, &value["payload"]) { return changed; }
        self.fail(op);
        true
    }
    fn insert(&mut self, meta: Metadata, size: Size, opened_from: Option<String>) -> Option<()> {
        let id = meta.terminal_id.clone();
        if let Some(existing) = self.sessions.get_mut(&id) {
            if existing.vt.meta.cwd != meta.cwd || existing.vt.closed { return None; }
            if opened_from.is_some() { existing.opened_from = opened_from; }
            return Some(());
        }
        // Keep the last screen through a failed restart, release it on replacement.
        if let Some(previous) = self.current(&meta.cwd).filter(|s| s.vt.closed) {
            let previous = previous.vt.meta.terminal_id.clone();
            self.sessions.remove(&previous);
            self.order.retain(|entry| *entry != previous);
        }
        self.order.push_back(id.clone());
        self.sessions.insert(id, Session { vt: Vt::new(meta, size, self.epoch), notice: None, opened_from, next_read: Instant::now(),
            read_failed: false, drained_exit: false, input_paused: false, bad_size: None, input: String::new() });
        Some(())
    }
    fn accept(&mut self, op: &Op, value: &Value) -> Option<bool> {
        let kind = value["kind"].as_str()?;
        match (op, kind) {
            (Op::Snapshot, "snapshot") => {
                let available = value["available"].as_bool()?;
                let terminals: Vec<Metadata> = serde_json::from_value(value["terminals"].clone()).ok()?;
                if terminals.iter().any(|m| !m.valid() || !std::path::Path::new(&m.cwd).is_absolute()) { return None; }
                for meta in terminals {
                    let id = meta.terminal_id.clone();
                    self.insert(meta, Size::bounded(80, 24), None)?;
                    let s = self.sessions.get_mut(&id)?;
                    s.read_failed = false;
                    if s.notice == Some(READ_FAILED) { s.notice = None; }
                }
                self.availability = if available { Availability::Ready } else { Availability::Unavailable };
            }
            (Op::Open(cwd, size), "opened") => {
                let meta: Metadata = serde_json::from_value(value["terminal"].clone()).ok()?;
                if !meta.valid() || !std::path::Path::new(&meta.cwd).is_absolute() { return None; }
                // This exact open ticket is the binding from the selected
                // lexical cwd to the service's revalidated realpath.
                let alias = (meta.cwd != *cwd).then(|| cwd.to_owned());
                self.insert(meta, *size, alias)?;
            }
            _ => {
                let id = op.id()?;
                if value["terminalId"].as_str() != Some(id) { return None; }
                let s = self.sessions.get_mut(id)?;
                if s.vt.epoch != self.epoch { return None; }
                match (op, kind) {
                    (Op::Read(_), "output") => {
                        let output: Output = serde_json::from_value(value.clone()).ok()?;
                        let changed = output.sequence != s.vt.sequence || !output.data.is_empty()
                            || output.exit_code != s.vt.meta.exit_code || output.lost_output;
                        // after:0 asks for a replay, even when the owner has no output yet.
                        if !s.vt.output(output) { return None; }
                        if s.vt.meta.exit_code.is_some() {
                            s.input.clear();
                            if s.vt.cursor.is_none() { s.drained_exit = true; s.notice = None; }
                        }
                        for reply in s.vt.replies() {
                            if !s.vt.close_requested && s.vt.meta.exit_code.is_none() {
                                s.input.push_str(&reply);
                            }
                        }
                        return Some(changed);
                    }
                    (Op::Write(..), "written") => {
                        // Pull the echo on the next owner tick instead of waiting for the idle interval.
                        if s.input.is_empty() { s.next_read = Instant::now(); }
                        return Some(false);
                    }
                    (Op::Resize(_, size), "resized") => { s.vt.resize(*size); s.bad_size = None; }
                    (Op::Close(_), "closed") => {
                        s.vt.closed = true;
                        s.vt.close_requested = false;
                        s.notice = None;
                    }
                    _ => return None,
                }
            }
        }
        Some(true)
    }
    fn fail(&mut self, op: Op) {
        match op {
            Op::Snapshot => self.availability = Availability::Failed,
            Op::Open(cwd, _) => self.open_error = Some(cwd),
            Op::Read(id) => { let s = self.sessions.get_mut(&id).unwrap(); s.read_failed = true; s.notice = Some(READ_FAILED); }
            Op::Close(id) => { let s = self.sessions.get_mut(&id).unwrap(); s.vt.close_requested = false; s.notice = Some(CLOSE_UNKNOWN); }
            Op::Write(id, _) => { let s = self.sessions.get_mut(&id).unwrap(); s.input_paused = true; s.notice = Some("输入未获确认 · 不自动重发 · 后续输入留存至下次明确输入"); }
            Op::Resize(id, size) => { let s = self.sessions.get_mut(&id).unwrap(); s.bad_size = Some(size); s.notice = Some("终端尺寸未获确认"); }
        }
    }
}
