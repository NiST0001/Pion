//! Resident P4 panes. Tab changes retire publication, never the transport slot.
use std::{cell::Cell, collections::BTreeMap, rc::Rc};
use gpui::{div, prelude::*, px, rgb, Context, Entity, EventEmitter, Subscription, Window};
use crate::{agent_wire::Response, business_wire::{BusinessRequest, BusinessScope},
    p4_models::ModelsPanel, p4_capabilities::{CapabilitiesPanel, ModeChanged}, p4_tasks::RustTasksPanel,
    p4_git::GitPanel, p4_workflows::RustWorkflowsPanel, p4_sessions::RustSessionsPanel,
    p4_usage::UsagePanel, p4_commands::CommandsPanel, theme::{self, NativePalette}};

const TABS: [&str; 8] = ["模型", "能力", "任务", "Git", "工作流", "会话", "用量", "命令"];
const DOMAINS: [&str; 8] = ["models", "capabilities", "tasks", "git", "workflows", "sessions", "usage", "commands"];
fn request_matches(scope: &BusinessScope, tab: usize, request: &BusinessRequest) -> bool {
    scope.active && DOMAINS.get(tab).is_some_and(|domain| request.params["domain"].as_str() == Some(*domain))
        && request.params["target"] == scope.target.as_ref().map(|t| t.wire(scope.selection)).unwrap_or(serde_json::Value::Null)
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::{business_wire::BusinessPanelState, conversation_state::ConversationTarget};
    #[test]
    fn command_snapshot_is_exact_once_and_retires_on_tab_or_selection_aba() {
        let scope = BusinessScope { target: Some(ConversationTarget::new_session("/project".into())), epoch: 2, selection: 4, active: true };
        let make = || PendingCommand { ticket: 42, navigation: 8, scope: scope.clone(), kind: "thinking".into(), argument: "high".into() };
        let mut pending = Some(make());
        // Another panel or a late prior snapshot leaves this ticket untouched.
        assert!(take_command(&mut pending, 41).is_none());
        assert!(pending.is_some());
        let command = take_command(&mut pending, 42).unwrap();
        assert!(command.matches(42, 8, &scope));
        assert!(take_command(&mut pending, 42).is_none());
        assert!(!command.matches(42, 10, &scope)); // tab A -> B -> A
        let mut changed = scope.clone(); changed.selection += 2;
        assert!(!command.matches(42, 8, &changed)); // selection A -> B -> A
        changed = scope.clone(); changed.epoch += 1;
        assert!(!command.matches(42, 8, &changed));
        changed = scope.clone(); changed.active = false;
        assert!(!command.matches(42, 8, &changed));
        // Same argument is a fresh explicit intent, with its own exact ticket.
        pending = Some(PendingCommand { ticket: 43, ..make() });
        assert!(take_command(&mut pending, 42).is_none());
        assert!(take_command(&mut pending, 43).unwrap().matches(43, 8, &scope));
    }
    #[test]
    fn only_current_tab_exact_target_and_selection_can_admit() {
        let mut state = BusinessPanelState::new("models", Rc::new(Cell::new(0)));
        let scope = BusinessScope { target: Some(ConversationTarget::new_session("/project".into())), epoch: 2, selection: 4, active: true };
        state.set_scope(scope.clone());
        let request = state.request("snapshot", serde_json::json!({})).unwrap();
        assert!(request_matches(&scope, 0, &request));
        for tab in 1..8 { assert!(!request_matches(&scope, tab, &request)); }
        let mut changed = scope.clone(); changed.active = false; assert!(!request_matches(&changed, 0, &request));
        changed = scope.clone(); changed.selection += 1; assert!(!request_matches(&changed, 0, &request));
        changed = scope.clone(); changed.target = Some(ConversationTarget::new_session("/other".into()));
        assert!(!request_matches(&changed, 0, &request));
        changed = scope; changed.target = None; assert!(!request_matches(&changed, 0, &request));
    }
}
/// Only the exact snapshot requested by this command may unlock one domain action.
struct PendingCommand {
    ticket: u64, navigation: u64, scope: BusinessScope, kind: String, argument: String,
}
impl PendingCommand {
    fn matches(&self, ticket: u64, navigation: u64, scope: &BusinessScope) -> bool {
        self.ticket == ticket && self.navigation == navigation && &self.scope == scope && scope.active
    }
}
fn take_command(pending: &mut Option<PendingCommand>, ticket: u64) -> Option<PendingCommand> {
    if pending.as_ref().is_some_and(|command| command.ticket == ticket) { pending.take() } else { None }
}
pub struct BusinessWorkbench {
    models: Entity<ModelsPanel>, capabilities: Entity<CapabilitiesPanel>, tasks: Entity<RustTasksPanel>,
    git: Entity<GitPanel>, workflows: Entity<RustWorkflowsPanel>, sessions: Entity<RustSessionsPanel>, usage: Entity<UsagePanel>,
    commands: Entity<CommandsPanel>, tab: usize, navigation_revision: u64, scope: BusinessScope, palette: NativePalette, pending: BTreeMap<u64, (u64, usize)>,
    command: Option<PendingCommand>, _subscriptions: Vec<Subscription>,
}
impl EventEmitter<BusinessRequest> for BusinessWorkbench {}
impl EventEmitter<ModeChanged> for BusinessWorkbench {}
impl EventEmitter<crate::p4_tasks::child_session_view::ChildSurfaceEvent> for BusinessWorkbench {}
impl EventEmitter<crate::p4_sessions::SessionOperationReceipt> for BusinessWorkbench {}
macro_rules! each {
    ($this:ident, $cx:ident, $view:ident, $inner:ident, $body:block) => {{
        $this.models.update($cx, |$view, $inner| $body);
        $this.capabilities.update($cx, |$view, $inner| $body);
        $this.tasks.update($cx, |$view, $inner| $body);
        $this.git.update($cx, |$view, $inner| $body);
        $this.workflows.update($cx, |$view, $inner| $body);
        $this.sessions.update($cx, |$view, $inner| $body);
        $this.usage.update($cx, |$view, $inner| $body);
        $this.commands.update($cx, |$view, $inner| $body);
    }};
}
impl BusinessWorkbench {
    pub fn new(tickets: Rc<Cell<u64>>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let models = cx.new(|cx| ModelsPanel::new(tickets.clone(), window, cx));
        let capabilities = cx.new(|cx| CapabilitiesPanel::new(tickets.clone(), window, cx));
        let tasks = cx.new(|cx| RustTasksPanel::new(tickets.clone(), window, cx));
        let git = cx.new(|cx| GitPanel::new(tickets.clone(), window, cx));
        let workflows = cx.new(|cx| RustWorkflowsPanel::new(tickets.clone(), window, cx));
        let sessions = cx.new(|cx| RustSessionsPanel::new(tickets.clone(), window, cx));
        let usage = cx.new(|cx| UsagePanel::new(tickets.clone(), window, cx));
        let commands = cx.new(|cx| CommandsPanel::new(tickets, window, cx));
        macro_rules! subscribe { ($pane:ident, $index:expr) => { cx.subscribe(&$pane, |this, _, request: &BusinessRequest, cx| {
            this.pending.insert(request.ticket, (this.scope.epoch, $index)); cx.emit(request.clone());
        }) }; }
        let subscriptions = vec![subscribe!(models, 0), subscribe!(capabilities, 1), subscribe!(tasks, 2), subscribe!(git, 3),
            subscribe!(workflows, 4), subscribe!(sessions, 5), subscribe!(usage, 6), subscribe!(commands, 7),
            cx.subscribe(&tasks, |_, _, event: &crate::p4_tasks::child_session_view::ChildSurfaceEvent, cx| { cx.emit(event.clone()); }),
            cx.subscribe(&sessions, |_, _, event: &crate::p4_sessions::SessionOperationReceipt, cx| { cx.emit(event.clone()); }),
            cx.subscribe(&capabilities, |this, _, event: &ModeChanged, cx| {
                if this.tab == 1 && this.scope.active && event.scope == this.scope { cx.emit(event.clone()); }
            })];
        Self { models, capabilities, tasks, git, workflows, sessions, usage, commands, tab: 0, navigation_revision: 0,
            scope: BusinessScope { target: None, epoch: 0, selection: 0, active: false },
            palette: NativePalette::default(), pending: BTreeMap::new(), command: None, _subscriptions: subscriptions }
    }
    pub fn scope(&self) -> &BusinessScope { &self.scope }
    pub fn navigation_revision(&self) -> u64 { self.navigation_revision }
    /// Closed existing-pane routing; opening a pane never refreshes or mutates it.
    pub fn open_command_page(&mut self, domain: &str, cx: &mut Context<Self>) -> bool {
        let Some(tab) = DOMAINS.iter().position(|d| *d == domain) else { return false; };
        self.command = None;
        self.navigation_revision = self.navigation_revision.saturating_add(1);
        self.tab = tab; self.sync(cx); cx.notify(); true
    }
    /// Root already admitted the original private owner/target/UI/tab command receipt.
    /// Fresh reads are explicit command work; passive page navigation stays IO-free.
    pub fn command_action(&mut self, kind: &str, argument: &str, cx: &mut Context<Self>) {
        self.command = None;
        if !self.scope.active { return; }
        let ticket = match (self.tab, kind) {
            // ModelsPanel entrypoint contract: snapshot ticket + exact runtime choice application.
            (0, "models" | "thinking") => self.models.update(cx, |pane, cx| pane.command_snapshot(cx)),
            (1, "plan" | "yolo") => self.capabilities.update(cx, |pane, cx| pane.command_snapshot(cx)),
            (5, "clone-session") => self.sessions.update(cx, |pane, cx| pane.command_snapshot(cx)),
            _ => None,
        };
        if let Some(ticket) = ticket {
            self.command = Some(PendingCommand { ticket, navigation: self.navigation_revision, scope: self.scope.clone(), kind: kind.into(), argument: argument.into() });
        }
    }
    pub fn cancel_command_action(&mut self) { self.command = None; }
    /// Explicit sidebar settings intent; resident entities and drafts stay mounted.
    pub fn open_settings(&mut self, cx: &mut Context<Self>) { self.command = None; self.navigation_revision = self.navigation_revision.saturating_add(1); self.tab = 1; self.sync(cx); cx.notify(); }
    pub fn set_scope(&mut self, scope: BusinessScope, cx: &mut Context<Self>) {
        if self.scope == scope { return; }
        self.command = None; self.scope = scope; self.sync(cx); cx.notify();
    }
    fn sync(&mut self, cx: &mut Context<Self>) {
        macro_rules! scope { ($field:ident, $tab:expr) => {{
            let mut scope = self.scope.clone(); scope.active &= self.tab == $tab;
            self.$field.update(cx, |pane, cx| pane.set_scope(scope, cx));
        }}; }
        scope!(models, 0); scope!(capabilities, 1); scope!(tasks, 2); scope!(git, 3);
        scope!(workflows, 4); scope!(sessions, 5); scope!(usage, 6); scope!(commands, 7);
    }
    pub fn accepts(&self, request: &BusinessRequest, cx: &gpui::App) -> bool {
        request_matches(&self.scope, self.tab, request) && match self.tab {
            0 => self.models.read(cx).can_dispatch(request), 1 => self.capabilities.read(cx).can_dispatch(request),
            2 => self.tasks.read(cx).can_dispatch(request), 3 => self.git.read(cx).can_dispatch(request),
            4 => self.workflows.read(cx).can_dispatch(request), 5 => self.sessions.read(cx).can_dispatch(request),
            6 => self.usage.read(cx).can_dispatch(request), _ => self.commands.read(cx).can_dispatch(request),
        }
    }
    pub fn set_palette(&mut self, palette: NativePalette, cx: &mut Context<Self>) {
        self.palette = palette; each!(self, cx, pane, cx, { pane.set_palette(palette, cx); }); cx.notify();
    }
    pub fn receive(&mut self, response: &Response, cx: &mut Context<Self>) {
        if !self.pending.get(&response.ticket).is_some_and(|(epoch, _)| *epoch == response.connection_epoch) { return; }
        let Some((_, tab)) = self.pending.remove(&response.ticket) else { return; };
        macro_rules! receive { ($pane:ident) => { self.$pane.update(cx, |pane, cx| { pane.receive(response, cx); }) }; }
        match tab { 0 => receive!(models), 1 => receive!(capabilities), 2 => receive!(tasks), 3 => receive!(git),
            4 => receive!(workflows), 5 => receive!(sessions), 6 => receive!(usage), _ => receive!(commands) };
        if let Some(command) = take_command(&mut self.command, response.ticket) {
            // Taking before invocation prevents same-parameter/reentrant duplicate dispatch.
            if command.matches(response.ticket, self.navigation_revision, &self.scope) && response.result.is_ok() {
                match tab {
                    0 => self.models.update(cx, |pane, cx| pane.command_apply(&command.kind, &command.argument, cx)),
                    1 => self.capabilities.update(cx, |pane, cx| pane.command_apply(&command.kind, &command.argument, cx)),
                    5 => self.sessions.update(cx, |pane, cx| pane.command_apply(&command.kind, &command.argument, cx)),
                    _ => {},
                }
            }
        }
        cx.notify();
    }
    pub fn rejected(&mut self, ticket: u64, cx: &mut Context<Self>) {
        if self.command.as_ref().is_some_and(|command| command.ticket == ticket) { self.command = None; }
        let Some((_, tab)) = self.pending.remove(&ticket) else { return; };
        macro_rules! rejected { ($pane:ident) => { self.$pane.update(cx, |pane, cx| pane.rejected(ticket, cx)) }; }
        match tab { 0 => rejected!(models), 1 => rejected!(capabilities), 2 => rejected!(tasks), 3 => rejected!(git),
            4 => rejected!(workflows), 5 => rejected!(sessions), 6 => rejected!(usage), _ => rejected!(commands) };
        cx.notify();
    }
    pub fn owner_closed(&mut self, epoch: u64, cx: &mut Context<Self>) {
        if self.command.as_ref().is_some_and(|command| command.scope.epoch == epoch) { self.command = None; }
        self.pending.retain(|_, (pending_epoch, _)| *pending_epoch != epoch);
        self.models.update(cx, |p, cx| p.owner_closed(epoch, cx));
        self.capabilities.update(cx, |p, cx| p.owner_closed(epoch, cx));
        self.tasks.update(cx, |p, cx| p.closed(epoch, cx));
        self.git.update(cx, |p, cx| p.closed(epoch, cx));
        self.workflows.update(cx, |p, cx| p.closed(epoch, cx));
        self.sessions.update(cx, |p, cx| p.closed(epoch, cx));
        self.usage.update(cx, |p, cx| p.closed(epoch, cx));
        self.commands.update(cx, |p, cx| p.closed(epoch, cx)); cx.notify();
    }
}
impl Render for BusinessWorkbench {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = self.palette.colors();
        let mut tabs = div().flex().flex_wrap().gap_2().p_3().flex_shrink_0();
        for (index, label) in TABS.iter().enumerate() {
            tabs = tabs.child(theme::button(("business-tab", index), *label, self.palette)
                .border_color(rgb(if self.tab == index { colors.accent } else { colors.border }))
                .on_click(cx.listener(move |this, _, _, cx| { this.command = None; this.navigation_revision = this.navigation_revision.saturating_add(1); this.tab = index; this.sync(cx); cx.notify(); })));
        }
        let pane = match self.tab { 0 => self.models.clone().into_any_element(), 1 => self.capabilities.clone().into_any_element(),
            2 => self.tasks.clone().into_any_element(), 3 => self.git.clone().into_any_element(),
            4 => self.workflows.clone().into_any_element(), 5 => self.sessions.clone().into_any_element(),
            6 => self.usage.clone().into_any_element(), _ => self.commands.clone().into_any_element() };
        div().id("business-workbench").size_full().min_h_0().flex().flex_col().bg(rgb(colors.panel))
            .child(tabs).child(div().id("business-pane-scroll").flex_1().min_h_0().overflow_y_scroll().p_3().text_size(px(12.)).child(pane))
    }
}
