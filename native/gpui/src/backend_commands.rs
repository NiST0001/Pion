//! Explicit slash commands on the existing conversation.send route. This lane
//! never submits a draft as a prompt, queues a command, or owns draft cleanup.
use std::{cell::{Cell, RefCell}, path::Path, rc::Rc};

use pion_native_dev::{
    agent_wire::{AgentMethod, AgentMode, Incoming, parse_json},
    draft_persistence::new_local_id,
    native_clipboard::{ClipboardRequestContext, NativeClipboard},
    conversation_state::{ConversationMode, retired_slash_command, RETIRED_SLASH_NOTICE},
    read_only_owner::{OwnerEvent, OwnerState, ReadOnlyOwner},
};
use serde_json::{Value, json};

use crate::backend_chat::Selection;

use crate::agent_wire::SAFE_INTEGER;
const METHOD: AgentMethod = AgentMethod::ConversationSend;
const RENAME_DISPLAY: &str = "已提交会话名称。";
const COPIED: &str = "已复制最后一条助手正文。";
const NO_REPLY: &str = "当前分支暂无助手正文。";
const COMPACTED: &str = "压缩操作已收口。";
const CLIPBOARD_CHANNEL: &str = "pion:native-clipboard";

#[derive(Debug, PartialEq, Eq)]
pub enum CommandSubmission {
    /// Only ordinary text is eligible for the caller's normal send path.
    NotCommand,
    Pending(u64),
    Blocked(&'static str),
}

/// Session picker metadata. Workspace applies exact parameters only through
/// the picker and its captured runtime; navigation itself dispatches no write.
#[derive(Debug, PartialEq, Eq)]
pub enum CommandNavigation {
    Model { provider_id: Option<String> },
    Thinking { level: Option<String> },
}

/// UI destinations only; these deliberately bypass the model picker's actions.
#[derive(Debug, PartialEq, Eq)]
pub enum CommandPane {
    Fork(String),
    Settings,
    Trust,
    Auth { provider: Option<String> },
    Usage,
}

#[derive(Debug, PartialEq)]
pub enum CommandOutcome {
    Navigate(CommandNavigation),
    OpenPane(CommandPane),
    Desktop(&'static str, String),
    Copied,
    NoReply,
    Exported(String),
    Compacted,
    Name(String),
    Renamed,
    Session(SessionStats),
    Debug(Option<String>),
    Hotkeys,
    Changelog(Changelog),
    Unsupported,
    Unavailable,
    NotSent,
    Unknown,
}
impl CommandOutcome {
    /// Fixed notices for outcomes without their own bounded display data.
    pub fn notice(&self) -> Option<&'static str> {
        Some(match self {
            Self::Renamed => "已提交会话名称，草稿已保留。",
            Self::Unsupported => "此原生命令尚未接入，草稿已保留。",
            Self::Unavailable => "当前会话暂不可执行此命令，草稿已保留。",
            Self::NotSent => "命令未发出，草稿已保留。",
            Self::Unknown => "命令结果未确认，草稿已保留；请勿自动重试。",
            Self::Copied => "已向系统剪贴板提交最后一条助手正文。",
            Self::NoReply => NO_REPLY,
            Self::Compacted => COMPACTED,
            Self::Desktop(..) | Self::Navigate(_) | Self::OpenPane(_) | Self::Name(_) | Self::Session(_) | Self::Debug(_) | Self::Hotkeys | Self::Changelog(_) | Self::Exported(_) => return None,
        })
    }
}

#[derive(Debug, PartialEq, Eq)]
pub struct Changelog {
    pub version: String,
    pub markdown: String,
    pub truncated: bool,
}

#[derive(Debug, PartialEq)]
pub struct SessionStats {
    pub name: Option<String>,
    pub user_messages: u64,
    pub assistant_messages: u64,
    pub tool_calls: u64,
    pub tool_results: u64,
    pub total_messages: u64,
    pub tokens: SessionTokens,
    pub cost: f64,
}
#[derive(Debug, PartialEq, Eq)]
pub struct SessionTokens {
    pub input: u64,
    pub output: u64,
    pub cache_read: u64,
    pub cache_write: u64,
    pub total: u64,
}

#[derive(Debug, PartialEq, Eq)]
enum Command {
    Fork,
    Desktop(&'static str, Option<String>),
    Model(Option<String>),
    Thinking(Option<String>),
    Name(Option<String>),
    Session,
    Debug,
    Hotkeys,
    Settings,
    Trust,
    Login(Option<String>),
    Logout,
    Stats,
    Copy,
    Export(Option<String>),
    Compact(Option<String>),
    Changelog,
}
impl Command {
    fn parse(raw: &str) -> Result<Option<Self>, &'static str> {
        if retired_slash_command(raw) { return Err(RETIRED_SLASH_NOTICE); }
        let Some(body) = raw.trim_start_matches(slash_space).strip_prefix('/') else { return Ok(None); };
        let invalid = "命令用法无效，草稿已保留。";
        if raw.chars().any(|c| (c.is_control() && c != '\t') || matches!(c, '\u{2028}' | '\u{2029}')) {
            return Err(invalid);
        }
        let body = body.trim_end_matches(slash_space);
        let (name, tail) = body.split_at(body.find(slash_space).unwrap_or(body.len()));
        let arg = tail.trim_matches(slash_space);
        let optional = || (!arg.is_empty()).then(|| arg.to_owned());
        Ok(Some(match name.to_ascii_lowercase().as_str() {
            "model" if arg.is_empty() || (!arg.chars().any(slash_space)
                && arg.split_once('/').is_some_and(|(provider, id)| !provider.is_empty() && !id.is_empty())) => Self::Model(optional()),
            "thinking" if arg.is_empty() || crate::p4_models::THINKING_LEVELS.contains(&arg) => Self::Thinking(optional()),
            "fork" if arg.is_empty() => Self::Fork,
            "tree" | "scoped-models" | "llama" | "bug" | "import" | "reload" | "share" => {
                let verb = pion_native_dev::conversation_state::desktop_command_name(raw).ok_or(invalid)?;
                match verb {
                    "reload" | "share" if !arg.is_empty() => return Err(invalid),
                    "tree" if arg.chars().any(slash_space) => return Err("用法：/tree [条目ID]"),
                    "import" if arg.is_empty() => return Err("用法：/import 文件.jsonl"),
                    "bug" if arg.is_empty() => return Err("用法：/bug 问题描述"),
                    _ => Self::Desktop(verb, optional()),
                }
            }
            "name" => Self::Name(optional()),
            "session" if arg.is_empty() => Self::Session,
            "debug" if arg.is_empty() => Self::Debug,
            "hotkeys" if arg.is_empty() => Self::Hotkeys,
            "settings" if arg.is_empty() => Self::Settings,
            "trust" if arg.is_empty() => Self::Trust,
            "login" if !arg.chars().any(char::is_control) => Self::Login(optional()),
            "logout" if arg.is_empty() => Self::Logout,
            "stats" if arg.is_empty() => Self::Stats,
            "copy" if arg.is_empty() => Self::Copy,
            "export" => Self::Export(export_argument(arg).ok_or(invalid)?),
            "compact" => Self::Compact(optional()),
            "changelog" if arg.is_empty() => Self::Changelog,
            "model" | "thinking" | "session" | "settings" | "trust" | "login" | "logout" |
            "stats" | "copy" | "changelog" | "debug" | "hotkeys" => return Err(invalid),
            _ => return Err("此斜杠命令未开放，草稿已保留。"),
        }))
    }

    fn route(&self) -> (&'static str, Option<&str>) {
        match self {
            Self::Fork => ("fork", None),
            Self::Desktop(verb, arg) => (verb, arg.as_deref()),
            Self::Model(arg) => ("model", arg.as_deref()),
            Self::Thinking(arg) => ("thinking", arg.as_deref()),
            Self::Name(arg) => ("name", arg.as_deref()),
            Self::Session => ("session", None),
            Self::Debug => ("debug", None),
            Self::Hotkeys => ("hotkeys", None),
            Self::Settings => ("settings", None),
            Self::Trust => ("trust", None),
            Self::Login(arg) => ("login", arg.as_deref()),
            Self::Logout => ("logout", None),
            Self::Stats => ("stats", None),
            Self::Copy => ("copy", None),
            Self::Export(arg) => ("export", arg.as_deref()),
            Self::Compact(arg) => ("compact", arg.as_deref()),
            Self::Changelog => ("changelog", None),
        }
    }

    fn review(&self) -> Option<&'static str> {
        Some(match self {
            Self::Desktop("share", _) => "用 GitHub CLI 将当前分支 JSONL（含消息、附件、工具输出和路径）上传到 GitHub 非公开 Gist。持链接者可读取，内容可能含敏感信息。",
            Self::Desktop("bug", _) => "向 radius.pi.dev 发送问题描述、系统和终端信息、PI_ 环境变量名、会话 ID、消息计数与思考等级。省去聊天正文与日志。",
            Self::Desktop("llama", _) => "访问已配置的 llama.cpp 服务，执行输入框中的操作。下载会联网并占用磁盘，加载或卸载会改变服务状态。",
            Self::Desktop("reload", _) => "重新加载当前会话资源，将运行扩展并可能重新连接服务。",
            Self::Desktop("import", _) => "将指定 JSONL 复制到当前项目会话目录，保留原会话 ID。",
            Self::Desktop("tree", Some(_)) => "切换到指定条目。选择用户消息将回到该消息之前，保留原分支。",
            Self::Desktop("scoped-models", Some(arg)) if arg == "next" => "轮换当前会话的模型，可能访问提供商。",
            Self::Desktop("scoped-models", Some(_)) => "更新 Pi 全局轮换范围并应用于当前会话，解析模型时可能访问提供商。",
            _ => return None,
        })
    }

    fn writer(&self) -> bool {
        self.review().is_some() || matches!(self, Self::Name(Some(_)) | Self::Export(_) | Self::Compact(_))
    }

    fn needs_saved_selection(&self) -> bool {
        matches!(self, Self::Fork | Self::Name(_) | Self::Session | Self::Copy | Self::Export(_) | Self::Compact(_))
    }
}

// The host resolves relative paths, ~/, format and publication. Strip only
// matching outer quotes; reject ambiguous whitespace the Node parser trims.
fn export_argument(arg: &str) -> Option<Option<String>> {
    if arg.is_empty() { return Some(None); }
    let path = match arg.as_bytes() {
        [first @ (b'\'' | b'"'), .., last] if first == last => &arg[1..arg.len()-1],
        _ => arg,
    };
    (!path.is_empty() && path.trim_matches(slash_space) == path
        && !path.chars().any(char::is_control)).then(|| Some(path.to_owned()))
}

// Match JavaScript trim/\s for classification, notably BOM and excluding NEL.
// Multiline/control input stays classified as a command but is rejected above.
fn slash_space(c: char) -> bool { (c.is_whitespace() && c != '\u{0085}') || c == '\u{feff}' }

struct CopyApply {
    context: ClipboardRequestContext,
    state: NativeClipboard,
    ack: Option<Ack>,
}
#[derive(Clone, Copy)]
enum Ack {
    Waiting { ticket: u64, submitted: bool },
    Settled { submitted: bool, confirmed: bool },
}
impl CopyApply {
    fn interface_confirmed(&self) -> bool {
        matches!(self.ack, Some(Ack::Settled { submitted: true, confirmed: true }))
    }
}
struct Flight {
    request_id: u64,
    ticket: u64,
    selection: Selection,
    command: Command,
    retired: bool,
    preparing_copy: bool,
    copy: Option<CopyApply>,
    result: Option<CommandOutcome>,
}

/// Supplied by the workspace after its IME, draft and conflicting-operation checks.
#[derive(Clone, Copy)]
pub struct CommandAdmission<'a> {
    pub selection: &'a Selection,
    pub saved_selection_current: bool,
    pub trusted: bool,
    pub confirmed: bool,
    pub view: (gpui::WindowId, gpui::EntityId),
    /// Epoch of the accepted conversation.select view.
    pub view_epoch: u64,
}

struct ClipboardDocument {
    view: (gpui::WindowId, gpui::EntityId),
    epoch: u64,
    id: String,
}

pub struct BackendCommands {
    owner: Rc<RefCell<ReadOnlyOwner>>,
    tickets: Rc<Cell<u64>>,
    epoch: u64,
    document: Option<ClipboardDocument>,
    flights: Vec<Flight>,
}
impl BackendCommands {
    /// One adapter per owner. Use the same owner and ticket counter as chat.
    pub fn new(owner: Rc<RefCell<ReadOnlyOwner>>, tickets: Rc<Cell<u64>>) -> Self {
        let epoch = owner.borrow().connection_epoch();
        Self { owner, tickets, epoch, document: None, flights: Vec::new() }
    }

    /// Actual RPC drain summary, independently of visibility. Source writers
    /// use writer_pending; display retirement keeps pumping the original owner.
    pub fn pending(&self) -> bool { !self.flights.is_empty() }
    pub fn ticket_pending(&self, ticket: u64) -> bool { self.flights.iter().any(|flight| flight.request_id == ticket) }
    pub fn writer_pending(&self, selection: &Selection) -> bool {
        self.flights.iter().any(|flight| same_source(&flight.selection, selection) && flight.command.writer())
    }

    pub fn owner_joined(&mut self) { self.flights.clear(); self.document = None; }

    /// Call when selection or command surface intent is retired, including hide
    /// or close without a selection change. Showing it again does not revive it.
    pub fn retire_display(&mut self) {
        for flight in &mut self.flights {
            flight.retired = true;
            if let Some(copy) = &mut flight.copy { copy.state.retire_intent(); }
        }
    }

    pub fn retire_display_for(&mut self, ticket: u64) {
        for flight in self.flights.iter_mut().filter(|flight| flight.request_id == ticket) {
            flight.retired = true;
            if let Some(copy) = &mut flight.copy { copy.state.retire_intent(); }
        }
    }

    /// Call only for explicit Send after the normal IME/current draft check.
    /// Provide admission only for a confirmed selection when conflicting
    /// operations admit this request. All slash outcomes keep the draft and
    /// its attachment/reference IDs. Only `NotCommand` permits chat.
    pub(super) fn review(&self, text: &str) -> Option<(u64, &'static str)> {
        let warning = Command::parse(text).ok()??.review()?;
        Some((next_ticket(&self.tickets)?, warning))
    }

    pub fn submit(&mut self, text: &str, admission: Option<CommandAdmission<'_>>) -> CommandSubmission {
        use CommandSubmission::*;
        let command = match Command::parse(text) {
            Ok(Some(command)) => command,
            Ok(None) => return NotCommand,
            Err(notice) => return Blocked(notice),
        };
        let unavailable = Blocked("当前会话暂不可执行此命令，草稿已保留。");
        let Some(admission) = admission else { return unavailable; };
        if command.review().is_some() && !admission.confirmed { return Blocked("请先确认命令。"); }
        let selection = admission.selection;
        if command.writer() && self.writer_pending(selection) {
            return Blocked("此会话的写入仍在处理，草稿已保留。");
        }
        let target = &selection.target;
        if selection.route.is_empty() || !(1..=SAFE_INTEGER).contains(&selection.revision)
            || !target.valid() || !Path::new(&target.cwd).is_absolute()
            || target.session_path.as_deref().is_some_and(|p| !Path::new(p).is_absolute())
            || (command.needs_saved_selection() && (!admission.saved_selection_current || target.session_path.is_none()))
            || (matches!(command, Command::Compact(_)) && !admission.trusted) {
            return unavailable;
        }
        let mut owner = self.owner.borrow_mut();
        if owner.mode() != AgentMode::Interactive || owner.state() != OwnerState::Ready || self.epoch == 0 {
            return unavailable;
        }
        let preparing_copy = command == Command::Copy;
        if preparing_copy {
            if admission.view_epoch != self.epoch || self.epoch > SAFE_INTEGER { return unavailable; }
            match &self.document {
                Some(document) if document.view != admission.view || document.epoch != admission.view_epoch => return unavailable,
                Some(_) => {},
                None => {
                    let Some(id) = new_local_id() else { return unavailable; };
                    self.document = Some(ClipboardDocument { view: admission.view, epoch: admission.view_epoch, id });
                }
            }
        }
        let Some(ticket) = next_ticket(&self.tickets) else { return unavailable; };
        let (method, params) = if preparing_copy {
            // Copy is cache-only on conversation.send. Prepare the already active
            // client explicitly; this business read never resumes or starts one.
            (AgentMethod::BusinessRequest, json!({"domain":"commands", "operation":"prepare",
                "target":target.wire(selection.revision), "intentRevision":ticket, "args":{}}))
        } else if matches!(command, Command::Desktop(..)) {
            let mut args = json!({"rawSlash": text});
            if admission.confirmed { args["confirmed"] = json!(true); }
            (AgentMethod::BusinessRequest, json!({"domain":"commands", "operation":"execute",
                "target":target.wire(selection.revision), "intentRevision":ticket, "args":args}))
        } else if command == Command::Debug {
            (AgentMethod::BusinessRequest, json!({"domain":"commands", "operation":"diagnostics",
                "target":target.wire(selection.revision), "intentRevision":ticket, "args":{}}))
        } else { (METHOD, send_params(&command, selection)) };
        if owner.request(method, params, ticket).is_err() { return unavailable; }
        self.flights.push(Flight { request_id: ticket, ticket, selection: selection.clone(), command, retired: false,
            preparing_copy, copy: None, result: None });
        Pending(ticket)
    }

    /// Forward only this owner's events in order, including after UI retirement.
    /// `current` also fences original editor revision, IME and window ownership.
    /// `saved_selection_current` is rechecked before the second phase of Copy.
    #[cfg(test)]
    pub fn owner_event(&mut self, event: &OwnerEvent, current: Option<&Selection>, saved_selection_current: bool,
        cx: &mut gpui::App) -> Option<CommandOutcome> {
        self.owner_event_with(event, current, saved_selection_current, |state, value, current| state.apply(value, current, cx))
    }

    /// Route a captured root command independently of other source intents.
    pub fn owner_event_for(&mut self, ticket: u64, event: &OwnerEvent, current: Option<&Selection>,
        saved_selection_current: bool, cx: &mut gpui::App,
    ) -> Option<CommandOutcome> {
        self.owner_event_for_with(Some(ticket), event, current, saved_selection_current,
            |state, value, current| state.apply(value, current, cx))
    }

    #[cfg(test)]
    fn owner_event_with(&mut self, event: &OwnerEvent, current: Option<&Selection>, saved_selection_current: bool,
        apply: impl FnMut(&mut NativeClipboard, &Value, Option<&ClipboardRequestContext>) -> Result<Value, &'static str>,
    ) -> Option<CommandOutcome> {
        self.owner_event_for_with(None, event, current, saved_selection_current, apply)
    }

    fn owner_event_for_with(&mut self, ticket: Option<u64>, event: &OwnerEvent, current: Option<&Selection>, saved_selection_current: bool,
        mut apply: impl FnMut(&mut NativeClipboard, &Value, Option<&ClipboardRequestContext>) -> Result<Value, &'static str>,
    ) -> Option<CommandOutcome> {
        let mut outcome = None;
        for mut flight in std::mem::take(&mut self.flights) {
            if ticket.is_some_and(|ticket| ticket != flight.request_id) {
                self.flights.push(flight);
                continue;
            }
            if current != Some(&flight.selection) {
                flight.retired = true;
                if let Some(copy) = &mut flight.copy { copy.state.retire_intent(); }
            }
            let result = self.flight_event(flight, event, saved_selection_current, &mut apply);
            if outcome.is_none() { outcome = result; }
        }
        outcome
    }

    fn flight_event(&mut self, mut flight: Flight, event: &OwnerEvent, saved_selection_current: bool,
        apply: &mut impl FnMut(&mut NativeClipboard, &Value, Option<&ClipboardRequestContext>) -> Result<Value, &'static str>,
    ) -> Option<CommandOutcome> {
        let epoch = self.epoch;
        if matches!(event, OwnerEvent::Closed { epoch: closed } if *closed == epoch) {
            return (!flight.retired).then_some(CommandOutcome::Unknown);
        }
        let matches_response = |ticket, method| matches!(event, OwnerEvent::Response(r)
            if r.ticket == ticket && r.method == method && r.connection_epoch == epoch);
        let rejected = |expected| matches!(event, OwnerEvent::Rejected { ticket } if *ticket == expected);
        if let Command::Desktop(verb, _) = flight.command {
            if matches_response(flight.ticket, AgentMethod::BusinessRequest) {
                let OwnerEvent::Response(r) = event else { unreachable!() };
                if flight.retired { return None; }
                let body = r.result.as_ref().ok().filter(|v| v["target"] == flight.selection.target.wire(flight.selection.revision)
                    && v["domain"] == "commands" && v["operation"] == "execute" && v["intentRevision"] == flight.ticket)
                    .map(|v| &v["payload"]);
                return Some(match body {
                    Some(v) if v["status"] == "display" && v["text"].is_string() =>
                        CommandOutcome::Desktop(verb, v["text"].as_str().unwrap().to_owned()),
                    Some(v) if v["status"] == "unavailable" => CommandOutcome::Unavailable,
                    _ => CommandOutcome::Unknown,
                });
            } else if rejected(flight.ticket) { return (!flight.retired).then_some(CommandOutcome::NotSent); }
        } else if flight.command == Command::Debug {
            if matches_response(flight.ticket, AgentMethod::BusinessRequest) {
                let OwnerEvent::Response(r) = event else { unreachable!() };
                return (!flight.retired).then(|| CommandOutcome::Debug(r.result.as_ref().ok()
                    .and_then(|v| project_diagnostics(&flight.selection, flight.ticket, v))));
            } else if rejected(flight.ticket) {
                return (!flight.retired).then_some(CommandOutcome::Debug(None));
            }
        } else if flight.preparing_copy {
            if matches_response(flight.ticket, AgentMethod::BusinessRequest) {
                if flight.retired { return None; }
                let OwnerEvent::Response(r) = event else { unreachable!() };
                if !saved_selection_current || !r.result.as_ref().is_ok_and(|v| prepared_copy(&flight, v)) {
                    return Some(CommandOutcome::Unavailable);
                }
                if self.send_copy(&mut flight).is_none() { return Some(CommandOutcome::NotSent); }
            } else if rejected(flight.ticket) {
                return (!flight.retired).then_some(CommandOutcome::NotSent);
            }
        } else {
            if let Some(copy) = &mut flight.copy {
                if let OwnerEvent::Domain(Incoming::Event { connection_epoch, channel, value, .. }) = event
                    && *connection_epoch == epoch && channel == CLIPBOARD_CHANNEL
                    && copy.ack.is_none() && flight.result.is_none()
                    && value["ownerEpoch"].as_u64() == Some(copy.context.owner_epoch)
                    && value["documentId"].as_str() == Some(copy.context.document_id.as_str())
                    && value["requestId"].as_u64() == Some(copy.context.request_id)
                {
                    // Reserve a distinct ticket before touching the interface.
                    if let Some(ticket) = next_ticket(&self.tickets) {
                        let ready = self.owner.borrow().state() == OwnerState::Ready;
                        let current = (!flight.retired && ready && saved_selection_current).then_some(&copy.context);
                        if let Ok(ack) = apply(&mut copy.state, value, current) {
                            let submitted = ack["outcome"] == "interface-submitted";
                            copy.ack = Some(if self.owner.borrow_mut().request(AgentMethod::ClipboardAck, ack, ticket).is_ok() {
                                Ack::Waiting { ticket, submitted }
                            } else { Ack::Settled { submitted, confirmed: false } });
                        }
                    }
                }
                if let Some(Ack::Waiting { ticket, submitted }) = copy.ack {
                    if matches_response(ticket, AgentMethod::ClipboardAck) {
                        let OwnerEvent::Response(r) = event else { unreachable!() };
                        copy.ack = Some(Ack::Settled { submitted,
                            confirmed: r.result.as_ref().is_ok_and(|v| exact(v, &["acknowledged"]) && v["acknowledged"] == true) });
                    } else if rejected(ticket) {
                        copy.ack = Some(Ack::Settled { submitted, confirmed: false });
                    }
                }
            }
            if matches_response(flight.ticket, METHOD) {
                let OwnerEvent::Response(r) = event else { unreachable!() };
                let result = r.result.as_ref().ok().and_then(|v| project(&flight.command, &flight.selection, v))
                    .unwrap_or(CommandOutcome::Unknown);
                flight.result = Some(if matches!(&result, CommandOutcome::Session(_)) && !saved_selection_current {
                    CommandOutcome::Unavailable
                } else { result });
            } else if rejected(flight.ticket) { flight.result = Some(CommandOutcome::NotSent); }
            if !matches!(flight.copy.as_ref().and_then(|c| c.ack.as_ref()), Some(Ack::Waiting { .. }))
                && let Some(result) = flight.result.take()
            {
                return (!flight.retired).then(|| finalize_copy(flight.copy.as_ref(), result));
            }
        }
        self.flights.push(flight);
        None
    }

    fn send_copy(&mut self, flight: &mut Flight) -> Option<()> {
        let mut owner = self.owner.borrow_mut();
        if owner.state() != OwnerState::Ready || owner.mode() != AgentMode::Interactive { return None; }
        let ticket = next_ticket(&self.tickets)?;
        let document = self.document.as_ref()?;
        let context = ClipboardRequestContext { owner_epoch: document.epoch, document_id: document.id.clone(), request_id: ticket };
        let mut state = NativeClipboard::new(document.epoch, context.document_id.clone()).ok()?;
        if !state.capture_request(context.clone()) { return None; }
        let mut params = send_params(&Command::Copy, &flight.selection);
        params["clipboard"] = json!({"ownerEpoch":context.owner_epoch, "documentId":context.document_id, "requestId":context.request_id});
        owner.request(METHOD, params, ticket).ok()?;
        flight.ticket = ticket;
        flight.preparing_copy = false;
        flight.copy = Some(CopyApply { context, state, ack: None });
        Some(())
    }
}

fn same_source(a: &Selection, b: &Selection) -> bool { a.target == b.target }

fn next_ticket(tickets: &Cell<u64>) -> Option<u64> {
    let ticket = tickets.get().checked_add(1).filter(|n| *n <= SAFE_INTEGER)?;
    tickets.set(ticket);
    Some(ticket)
}

fn send_params(command: &Command, selection: &Selection) -> Value {
    let (verb, arg) = command.route();
    let message = arg.map_or_else(|| format!("/{verb}"), |arg| format!("/{verb} {arg}"));
    // Node intercepts these exact verbs before ordinary send preparation.
    json!({"target":selection.target.wire(selection.revision), "message":message,
        "kind":"send", "mode":ConversationMode::Build.wire()})
}

fn project_diagnostics(selection: &Selection, ticket: u64, value: &Value) -> Option<String> {
    if !exact(value, &["target", "domain", "operation", "intentRevision", "payload"])
        || value["target"] != selection.target.wire(selection.revision) || value["domain"] != "commands"
        || value["operation"] != "diagnostics" || value["intentRevision"].as_u64() != Some(ticket) { return None; }
    crate::backend_workspace::command_reading::diagnostics_text(&value["payload"])
}

fn prepared_copy(flight: &Flight, value: &Value) -> bool {
    let target = flight.selection.target.wire(flight.selection.revision);
    let payload = &value["payload"];
    let scope = &payload["scope"];
    exact(value, &["target", "domain", "operation", "intentRevision", "payload"])
        && value["target"] == target && value["domain"] == "commands" && value["operation"] == "prepare"
        && value["intentRevision"].as_u64() == Some(flight.ticket)
        && exact(payload, &["status", "text", "scope", "commands"]) && payload["status"] == "display"
        && payload["text"].as_str().is_some_and(|s| !s.is_empty())
        && exact(scope, &["cwd", "sessionPath", "sessionId", "selectionRevision", "backendId", "revision", "leafId"])
        && ["cwd", "sessionPath", "sessionId", "selectionRevision"].iter().all(|&k| scope[k] == target[k])
        && scope["backendId"].as_str().is_some_and(|id| !id.is_empty() && !id.chars().any(char::is_control))
        && safe_count(&scope["revision"]).is_some()
        && (scope["leafId"].is_null() || scope["leafId"].as_str().is_some_and(|id| !id.is_empty() && !id.chars().any(char::is_control)))
}

fn finalize_copy(copy: Option<&CopyApply>, result: CommandOutcome) -> CommandOutcome {
    let ack = copy.and_then(|c| c.ack.as_ref());
    match result {
        CommandOutcome::Copied if !copy.is_some_and(CopyApply::interface_confirmed) => CommandOutcome::Unknown,
        CommandOutcome::NoReply | CommandOutcome::NotSent if ack.is_some() => CommandOutcome::Unknown,
        other => other,
    }
}

fn exact(value: &Value, keys: &[&str]) -> bool {
    value.as_object().is_some_and(|obj| obj.len() == keys.len() && keys.iter().all(|&key| obj.contains_key(key)))
}
fn safe_count(value: &Value) -> Option<u64> { value.as_u64().filter(|&n| n <= SAFE_INTEGER) }

fn project(command: &Command, selection: &Selection, value: &Value) -> Option<CommandOutcome> {
    let target = selection.target.wire(selection.revision);
    if value["target"] != target || value["phase"] != "not-sent" { return None; }
    if value["errorCode"] != "native-command" {
        if !exact(value, &["target", "phase", "errorCode"]) { return None; }
        return match value["errorCode"].as_str()? {
            "operation-pending" | "stale-selection" | "scope-unverified" | "owner-retired" | "cancelled" => Some(CommandOutcome::Unavailable),
            _ => None,
        };
    }
    if !exact(value, &["target", "phase", "errorCode", "command"]) { return None; }
    let body = &value["command"];
    let text = body["text"].as_str()?;
    match body["status"].as_str()? {
        "unsupported" if exact(body, &["status", "text"]) && !text.is_empty() => return Some(CommandOutcome::Unsupported),
        "unavailable" if exact(body, &["status", "text"]) && !text.is_empty() => {
            // The Node catch path also uses this status for ambiguous effects.
            return Some(if matches!(command, Command::Copy | Command::Export(_) | Command::Compact(_)) {
                CommandOutcome::Unknown
            } else { CommandOutcome::Unavailable });
        }
        "display" => {},
        _ => return None,
    }
    match command {
        Command::Model(arg) | Command::Thinking(arg) => {
            if !exact(body, &["status", "text", "navigation"]) || text.is_empty() { return None; }
            let nav = &body["navigation"];
            let fields = ["kind", "target", "ownerId", "intentRevision", "argument"];
            let arg_fields = if arg.is_some() { &fields[..] } else { &fields[..4] };
            let kind = if matches!(command, Command::Model(_)) { "models" } else { "thinking" };
            // Node's composer owner id is host-assigned; require positive safe
            // metadata and exact intent revision/target/verb/argument binding.
            if !exact(nav, arg_fields) || nav["kind"] != kind || nav["target"] != target
                || nav["ownerId"].as_u64() != Some(1) || nav["intentRevision"].as_u64() != Some(selection.revision)
                || nav.get("argument").and_then(Value::as_str) != arg.as_deref() { return None; }
            Some(CommandOutcome::Navigate(if kind == "models" { CommandNavigation::Model { provider_id: arg.clone() } }
                else { CommandNavigation::Thinking { level: arg.clone() } }))
        }
        Command::Fork | Command::Settings | Command::Trust | Command::Login(_) | Command::Logout | Command::Stats => {
            if !exact(body, &["status", "text", "navigation"]) || text.is_empty() { return None; }
            let (kind, auth, argument, pane) = match command {
                Command::Fork => ("fork-session", None, None, CommandPane::Fork(selection.target.session_path.clone()?)),
                Command::Settings => ("settings", None, None, CommandPane::Settings),
                Command::Trust => ("trust", None, None, CommandPane::Trust),
                Command::Login(provider) => ("auth", Some("login"), provider.as_deref(), CommandPane::Auth { provider: provider.clone() }),
                Command::Logout => ("auth", Some("logout"), None, CommandPane::Auth { provider: None }),
                Command::Stats => ("usage", None, None, CommandPane::Usage),
                _ => unreachable!(),
            };
            let nav = &body["navigation"];
            let mut keys = vec!["kind", "target", "ownerId", "intentRevision"];
            if auth.is_some() { keys.push("authIntent"); }
            if argument.is_some() { keys.push("argument"); }
            if !exact(nav, &keys) || nav["kind"] != kind || nav["target"] != target
                || nav["ownerId"].as_u64() != Some(1) || nav["intentRevision"].as_u64() != Some(selection.revision)
                || nav["authIntent"].as_str() != auth || nav["argument"].as_str() != argument { return None; }
            Some(CommandOutcome::OpenPane(pane))
        }
        Command::Desktop(..) | Command::Debug => None, // Dedicated explicit read; never use a send receipt.
        Command::Hotkeys => {
            if !exact(body, &["status", "text", "navigation"]) || text.is_empty() { return None; }
            let nav = &body["navigation"];
            if !exact(nav, &["kind", "target", "ownerId", "intentRevision"]) || nav["kind"] != "hotkeys"
                || nav["target"] != target || nav["ownerId"].as_u64() != Some(1)
                || nav["intentRevision"].as_u64() != Some(selection.revision) { return None; }
            Some(CommandOutcome::Hotkeys)
        }
        Command::Changelog => {
            if !exact(body, &["status", "text", "changelog"]) { return None; }
            let log = &body["changelog"];
            if !exact(log, &["version", "markdown", "truncated"]) { return None; }
            let version = log["version"].as_str()?;
            let markdown = log["markdown"].as_str()?;
            if version.is_empty() || !version.bytes().all(|c| c.is_ascii_alphanumeric() || b"_.+-".contains(&c))
                || text != format!("Pi SDK {version}") || markdown.trim().is_empty()
                || markdown.chars().any(|c| c.is_control() && !matches!(c, '\n' | '\t')) { return None; }
            Some(CommandOutcome::Changelog(Changelog {
                version: version.to_owned(), markdown: markdown.to_owned(), truncated: log["truncated"].as_bool()?,
            }))
        }
        _ if !exact(body, &["status", "text"]) => None,
        Command::Name(None) => Some(CommandOutcome::Name(display_name(text)?)),
        Command::Name(Some(_)) if text == RENAME_DISPLAY => Some(CommandOutcome::Renamed),
        Command::Name(Some(_)) => None,
        Command::Session => Some(CommandOutcome::Session(session_stats(text, selection)?)),
        Command::Copy if text == COPIED => Some(CommandOutcome::Copied),
        Command::Copy if text == NO_REPLY => Some(CommandOutcome::NoReply),
        Command::Compact(_) if text == COMPACTED => Some(CommandOutcome::Compacted),
        Command::Export(_) if Path::new(text).is_absolute() && !text.chars().any(|c| c.is_control() || matches!(c, '\u{2028}' | '\u{2029}')) => {
            Some(CommandOutcome::Exported(text.to_owned()))
        }
        _ => None,
    }
}

fn display_name(text: &str) -> Option<String> {
    // Plain text only. Keep even a legacy multiline name within a single UI row.
    Some(text.chars().map(|c| {
        if c.is_control() || matches!(c, '\u{2028}' | '\u{2029}') { ' ' } else { c }
    }).collect())
}

/// Only /session carries JSON text. Decode a complete SessionCommandInfo for
/// the known saved target; never use partial statistics or zero defaults.
fn session_stats(text: &str, selection: &Selection) -> Option<SessionStats> {
    let value = parse_json(text.as_bytes()).ok()?;
    let fields = ["cwd", "sessionId", "sessionPath", "stats", "sessionName"];
    let name = if value.get("sessionName").is_some() { Some(display_name(value["sessionName"].as_str()?)?) } else { None };
    if !exact(&value, if name.is_some() { &fields[..] } else { &fields[..4] })
        || value["cwd"].as_str()? != selection.target.cwd.as_str()
        || value["sessionPath"].as_str()? != selection.target.session_path.as_deref()?
        || value["sessionId"].as_str()? != selection.target.session_id.as_deref()? { return None; }
    let stats = &value["stats"];
    let tokens = &stats["tokens"];
    if !exact(stats, &["userMessages", "assistantMessages", "toolCalls", "toolResults", "totalMessages", "tokens", "cost"])
        || !exact(tokens, &["input", "output", "cacheRead", "cacheWrite", "total"]) { return None; }
    Some(SessionStats {
        name,
        user_messages: safe_count(&stats["userMessages"])?, assistant_messages: safe_count(&stats["assistantMessages"])?,
        tool_calls: safe_count(&stats["toolCalls"])?, tool_results: safe_count(&stats["toolResults"])?,
        total_messages: safe_count(&stats["totalMessages"])?,
        tokens: SessionTokens { input: safe_count(&tokens["input"])?, output: safe_count(&tokens["output"])?,
            cache_read: safe_count(&tokens["cacheRead"])?, cache_write: safe_count(&tokens["cacheWrite"])?, total: safe_count(&tokens["total"])? },
        cost: stats["cost"].as_f64().filter(|n| n.is_finite() && *n >= 0.0)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use pion_native_dev::conversation_state::ConversationTarget;

    fn selection() -> Selection {
        Selection { route: "saved".into(), revision: 3, target: ConversationTarget {
            cwd: "/project".into(), session_path: Some("/session.jsonl".into()), session_id: Some("id".into()),
        }}
    }

    fn projected(selection: &Selection, body: Value) -> Value {
        json!({"target":selection.target.wire(selection.revision),"phase":"not-sent","errorCode":"native-command","command":body})
    }

    #[test]
    fn consumers_final_commands_keep_independent_source_flights_and_real_writer_ownership() {
        let a = selection();
        let mut b = a.clone(); b.target.session_path = Some("/other.jsonl".into());
        let owner = Rc::new(RefCell::new(ReadOnlyOwner::new_interactive(7)));
        let mut commands = BackendCommands::new(owner, Rc::new(Cell::new(30)));
        for (ticket, source, command) in [(10, a.clone(), Command::Name(Some("new".into()))),
            (11, b.clone(), Command::Export(None)), (12, a.clone(), Command::Debug)] {
            commands.flights.push(Flight { request_id: ticket, ticket, selection: source, command,
                retired:false, preparing_copy:false, copy:None, result:None });
        }
        assert!(commands.writer_pending(&a) && commands.writer_pending(&b));
        assert!(!Command::Name(None).writer() && !Command::Copy.writer() && !Command::Debug.writer());
        commands.retire_display_for(10);
        assert!(commands.writer_pending(&a)); // Display retirement keeps the actual writer.
        let event = OwnerEvent::Rejected { ticket:10 };
        let result = commands.owner_event_for_with(Some(10), &event, Some(&a), true,
            |_, _, _| panic!("no OS call"));
        assert!(result.is_none());
        assert!(!commands.writer_pending(&a) && commands.writer_pending(&b));
        assert!(commands.ticket_pending(11) && commands.ticket_pending(12));
        let result = commands.owner_event_for_with(Some(12), &OwnerEvent::Rejected { ticket:12 }, Some(&a), true,
            |_, _, _| panic!("no OS call"));
        assert_eq!(result, Some(CommandOutcome::Debug(None)));
        assert!(commands.ticket_pending(11));
        assert!(Command::parse(&format!("/name {}", "x".repeat(17000))).is_ok());
        assert!(Command::parse(&format!("/export /{}", "x".repeat(5000))).is_ok());
    }
    #[test]
    fn desktop_reviews_cover_external_actions_and_preserve_local_browsing() {
        for raw in ["/share", "/bug sample", "/llama", "/llama load m", "/import a.jsonl",
            "/reload", "/tree a", "/scoped-models next", "/scoped-models p/a,p/b"] {
            let command = Command::parse(raw).unwrap().unwrap();
            assert!(command.review().is_some() && command.writer(), "{raw}");
        }
        for raw in ["/tree", "/scoped-models", "/fork"] {
            let command = Command::parse(raw).unwrap().unwrap();
            assert!(command.review().is_none() && !command.writer(), "{raw}");
        }
        for raw in ["/bug", "/share other", "/reload extra", "/import", "/tree a b", "/fork other"] {
            assert!(Command::parse(raw).is_err());
        }
    }
    #[test]
    fn export_parsing_and_command_wire_have_no_side_effect_options() {
        let s = selection();
        for (source, wire) in [("/export", "/export"), ("/EXPORt '~/my run.jsonl'", "/export ~/my run.jsonl"),
            ("/export 'a;$(b).html'", "/export a;$(b).html"), (" /COPY ", "/copy"),
            ("/COMPACT keep decisions", "/compact keep decisions")] {
            let c = Command::parse(source).unwrap().unwrap();
            let params = send_params(&c, &s);
            assert_eq!(params, json!({"target":s.target.wire(3),"message":wire,"kind":"send","mode":"build"}));
            use pion_native_dev::agent_wire::validate_request;
            assert!(validate_request(AgentMode::Interactive, METHOD, &params).is_ok());
            assert!(validate_request(AgentMode::ReadOnly, METHOD, &params).is_err());
        }
        for text in ["/copy extra", "/export ''", "/export ' x.html'", "/export a\tb", "/logout provider", "/stats x", "/unknown", "/compact\nfoo"] {
            assert!(Command::parse(text).is_err(), "{text}");
        }
        let export = Command::Export(None);
        assert_eq!(project(&export, &s, &projected(&s, json!({"status":"display","text":"/tmp/new file.html"}))),
            Some(CommandOutcome::Exported("/tmp/new file.html".into())));
        assert_eq!(project(&export, &s, &projected(&s, json!({"status":"unavailable","text":"未确认"}))), Some(CommandOutcome::Unknown));
        let compact = Command::Compact(Some("keep decisions".into()));
        assert_eq!(project(&compact, &s, &projected(&s, json!({"status":"display","text":COMPACTED}))), Some(CommandOutcome::Compacted));
        assert_eq!(project(&compact, &s, &projected(&s, json!({"status":"display","text":"正在压缩"}))), None);
    }

    #[test]
    fn navigation_checks_exact_intent_and_never_carries_auth_actions() {
        let s = selection();
        let nav = json!({"target":s.target.wire(3),"kind":"auth","ownerId":1,"intentRevision":3,
            "argument":"Exact-Provider","authIntent":"login"});
        let value = projected(&s, json!({"status":"display","text":"ready","navigation":nav}));
        let login = Command::Login(Some("Exact-Provider".into()));
        assert_eq!(project(&login, &s, &value), Some(CommandOutcome::OpenPane(CommandPane::Auth { provider: Some("Exact-Provider".into()) })));
        let mut wrong = value.clone(); wrong["command"]["navigation"]["authIntent"] = json!("logout");
        assert_eq!(project(&login, &s, &wrong), None);
        let mut wrong = value.clone(); wrong["command"]["navigation"]["ownerId"] = json!(2);
        assert_eq!(project(&login, &s, &wrong), None);
        let mut wrong = value; wrong["command"]["navigation"]["intentRevision"] = json!(4);
        assert_eq!(project(&login, &s, &wrong), None);
        let usage = projected(&s, json!({"status":"display","text":"ready","navigation":{
            "kind":"usage","target":s.target.wire(3),"ownerId":1,"intentRevision":3}}));
        assert_eq!(project(&Command::Stats, &s, &usage), Some(CommandOutcome::OpenPane(CommandPane::Usage)));
    }

    #[test]
    fn copy_holds_both_tickets_and_requires_ack_and_send_success() {
        use pion_native_dev::agent_wire::Response;
        let s = selection();
        let owner = Rc::new(RefCell::new(ReadOnlyOwner::new_interactive(7)));
        let reply = |ticket, method, value| OwnerEvent::Response(Response { connection_epoch: 7, ticket, method, id: ticket, result: Ok(value) });
        for retired in [false, true] {
            let mut commands = BackendCommands::new(owner.clone(), Rc::new(Cell::new(30)));
            let context = ClipboardRequestContext { owner_epoch: 7, document_id: "11234567-89ab-4def-8123-456789abcdef".into(), request_id: 20 };
            let mut state = NativeClipboard::new(7, context.document_id.clone()).unwrap();
            assert!(state.capture_request(context.clone()));
            commands.flights.push(Flight { request_id: 17, ticket: 20, selection: s.clone(), command: Command::Copy, retired: false,
                preparing_copy: false, copy: Some(CopyApply { context, state, ack: Some(Ack::Waiting { ticket: 21, submitted: true }) }), result: None });
            assert!(commands.ticket_pending(17));
            assert!(!commands.ticket_pending(20));
            if retired { commands.retire_display(); }
            let mut pump = |event: OwnerEvent| commands.owner_event_with(&event, Some(&s), true, |_, _, _| panic!("no OS call"));
            let result = projected(&s, json!({"status":"display","text":COPIED}));
            assert_eq!(pump(reply(20, METHOD, result)), None);
            assert_eq!(pump(reply(22, AgentMethod::ClipboardAck, json!({"acknowledged":true}))), None);
            assert_eq!(pump(reply(21, AgentMethod::ClipboardAck, json!({"acknowledged":true}))), (!retired).then_some(CommandOutcome::Copied));
            assert!(!commands.pending());
        }
        assert_eq!(finalize_copy(None, CommandOutcome::Copied), CommandOutcome::Unknown);
    }

    #[test]
    fn command_reading_requires_the_exact_metadata_only_receipt() {
        let selection = selection();
        let command = Command::parse("/hotkeys").unwrap().unwrap();
        assert!(!command.needs_saved_selection());
        assert!(Command::parse("/hotkeys extra").is_err());
        let mut value = projected(&selection, json!({ "status": "display", "text": "ready", "navigation": {
            "kind": "hotkeys", "target": selection.target.wire(3), "ownerId": 1, "intentRevision": 3,
        }}));
        assert_eq!(project(&command, &selection, &value), Some(CommandOutcome::Hotkeys));
        value["command"]["navigation"]["target"]["selectionRevision"] = json!(4);
        assert_eq!(project(&command, &selection, &value), None);
        value["command"]["navigation"]["target"]["selectionRevision"] = json!(3);
        value["command"]["stderr"] = json!("must not reach the dialog");
        assert_eq!(project(&command, &selection, &value), None);
    }

    #[test]
    fn debug_requires_its_own_response_and_projects_only_scoped_categories() {
        let selection = selection();
        assert!(!Command::parse("/debug").unwrap().unwrap().needs_saved_selection());
        assert!(Command::parse("/debug extra").is_err());
        let mut value = json!({"target":selection.target.wire(3), "domain":"commands", "operation":"diagnostics",
            "intentRevision":20, "payload":{"activity":"idle", "recent":[], "runtime":{"status":"running",
                "stderr":{"status":"available", "truncated":true, "entries":["network"]}}}});
        let report = project_diagnostics(&selection, 20, &value).unwrap();
        assert!(report.contains("ECONNREFUSED") && report.contains("已截断"));
        assert!(project_diagnostics(&selection, 21, &value).is_none());
        value["target"]["selectionRevision"] = json!(4);
        assert!(project_diagnostics(&selection, 20, &value).is_none());
        value["target"]["selectionRevision"] = json!(3);
        value["payload"]["runtime"]["stderr"]["entries"] = json!(["arbitrary signed or private value"]);
        assert!(project_diagnostics(&selection, 20, &value).is_none());
    }

    #[test]
    fn projects_only_complete_session_stats_for_exact_saved_target() {
        let selection = selection();
        let mut info = json!({"cwd":"/project", "sessionPath":"/session.jsonl", "sessionId":"id", "sessionName":"Example",
            "stats":{"userMessages":1,"assistantMessages":2,"toolCalls":1,"toolResults":1,"totalMessages":4,
                "tokens":{"input":12,"output":8,"cacheRead":4,"cacheWrite":0,"total":24},"cost":0.02}});
        let envelope = |text: String| json!({"target":selection.target.wire(3), "phase":"not-sent", "errorCode":"native-command",
            "command":{"status":"display", "text":text}});
        assert!(matches!(project(&Command::Session, &selection, &envelope(info.to_string())),
            Some(CommandOutcome::Session(stats)) if stats.total_messages == 4 && stats.tokens.total == 24));
        let mut wrong = envelope(info.to_string());
        wrong["target"]["selectionRevision"] = json!(4);
        assert!(project(&Command::Session, &selection, &wrong).is_none());
        let duplicate = format!("{{\"sessionId\":\"other\",{}", &info.to_string()[1..]);
        assert!(project(&Command::Session, &selection, &envelope(duplicate)).is_none());
        info["sessionId"] = json!("other");
        assert!(project(&Command::Session, &selection, &envelope(info.to_string())).is_none());
        info["sessionId"] = json!("id");
        info["stats"].as_object_mut().unwrap().remove("totalMessages");
        assert!(project(&Command::Session, &selection, &envelope(info.to_string())).is_none());
        assert!(project(&Command::Session, &selection, &envelope("{\"stats\":".into())).is_none());
    }
}
