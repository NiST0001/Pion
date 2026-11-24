//! Resident business panes. Destination changes retire publication, never the transport slot.
use std::{cell::Cell, collections::BTreeMap, rc::Rc};
use gpui::{div, prelude::*, px, rgb, Context, Entity, EventEmitter, FocusHandle, ScrollHandle, Subscription, Window};
use pion_native_dev::{agent_wire::{AgentMethod, Response}, p4_tasks::RustTasksPanel, p4_verification::{VerificationPanel, DOMAIN as VERIFICATION_DOMAIN}, theme::NativePalette};
use crate::{chat_view::transcript_row_actions::{Confirm as RowConfirm, Source as RowSource},
    p4_models::ModelsPanel, p4_capabilities::CapabilitiesPanel, p4_git::GitPanel,
    p4_sessions::{CloneChoice, RustSessionsPanel}, p4_usage::UsagePanel, p5_plugins::PluginsPanel};

// Public Root event interface. Use the library's task entity/event pair (one Rust type identity).
pub use pion_native_dev::{business_wire::{BusinessRequest, BusinessScope}, p4_tasks::child_session_view::ChildSurfaceEvent};
pub use crate::{p4_capabilities::ModeChanged, p4_git::GitWorktreeSwitch,
    p4_sessions::{OrganizerProjection, SessionOpenIntent, SessionOperationReceipt}};
pub(crate) use crate::p4_sessions::{RewindAction, RewindDisplay};

const PLUGINS: usize = 7;
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Destination { Models, Providers, Capabilities, TaskHistory, Verification, Organizer, RowAction, Clone, Usage, Plugins }

impl Destination {
    fn pane(self) -> usize {
        match self {
            Self::Models | Self::Providers => 0, Self::Capabilities => 1, Self::TaskHistory => 2, Self::Verification => 4,
            Self::Organizer | Self::RowAction | Self::Clone => 5, Self::Usage => 6, Self::Plugins => PLUGINS,
        }
    }
}
const DOMAINS: [&str; 8] = ["models", "capabilities", "tasks", "git", VERIFICATION_DOMAIN, "sessions", "usage", "plugins"];
fn models_settings_scope(scope: &BusinessScope) -> BusinessScope {
    BusinessScope { target: None, ..scope.clone() }
}
fn request_matches(scope: &BusinessScope, tab: usize, request: &BusinessRequest) -> bool {
    if !scope.active || scope.epoch == 0 || request.method != AgentMethod::BusinessRequest { return false; }
    if request.params["domain"] == "notifications" {
        return DOMAINS.get(tab) == Some(&"capabilities") && request.params.get("target") == Some(&serde_json::Value::Null);
    }
    if !DOMAINS.get(tab).is_some_and(|domain| request.params["domain"].as_str() == Some(*domain)) { return false; }
    if matches!(DOMAINS[tab], "usage" | "plugins") {
        return request.params.get("target") == Some(&serde_json::Value::Null);
    }
    request.params["target"] == scope.target.as_ref().map(|t| t.wire(scope.selection)).unwrap_or(serde_json::Value::Null)
}
#[cfg(test)]
mod tests {
    use super::*;
    use pion_native_dev::{business_wire::BusinessPanelState, conversation_state::ConversationTarget};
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
        for tab in 1..DOMAINS.len() { assert!(!request_matches(&scope, tab, &request)); }
        let mut changed = scope.clone(); changed.active = false; assert!(!request_matches(&changed, 0, &request));
        changed = scope.clone(); changed.selection += 1; assert!(!request_matches(&changed, 0, &request));
        changed = scope.clone(); changed.target = Some(ConversationTarget::new_session("/other".into()));
        assert!(!request_matches(&changed, 0, &request));
        changed = scope; changed.target = None; assert!(!request_matches(&changed, 0, &request));
    }
    #[test]
    fn command_protocol_requests_are_not_workbench_tab_requests() {
        let scope = BusinessScope { target: Some(ConversationTarget { cwd: "/project".into(),
            session_path: Some("/project/session.jsonl".into()), session_id: Some("session".into()) }),
            epoch: 7, selection: 1, active: true };
        let mut state = BusinessPanelState::new("commands", Rc::new(Cell::new(0)));
        state.set_scope(scope.clone());
        let request = state.request("prepare", serde_json::json!({})).unwrap();
        assert!((0..DOMAINS.len()).all(|tab| !request_matches(&scope, tab, &request)));
    }
    #[test]
    fn plugins_require_explicit_null_even_without_a_selection() {
        let mut scope = BusinessScope { target: None, epoch: 7, selection: 0, active: true };
        let mut state = BusinessPanelState::new("plugins", Rc::new(Cell::new(0)));
        state.set_scope(BusinessScope { selection: 1, ..scope.clone() });
        let mut request = state.request("snapshot", serde_json::json!({})).unwrap();
        assert!(request_matches(&scope, PLUGINS, &request));
        scope.target = Some(ConversationTarget::new_session("/project".into()));
        scope.selection = 12;
        assert!(request_matches(&scope, PLUGINS, &request));
        assert!(!request_matches(&scope, 6, &request));
        request.params["target"] = scope.target.as_ref().unwrap().wire(scope.selection);
        assert!(!request_matches(&scope, PLUGINS, &request));
        request.params.as_object_mut().unwrap().remove("target");
        assert!(!request_matches(&scope, PLUGINS, &request));
    }
    #[test]
    fn model_settings_accept_only_global_requests() {
        let chat = BusinessScope { target: Some(ConversationTarget::new_session("/project".into())), epoch: 2, selection: 4, active: true };
        let mut pane = BusinessPanelState::new("models", Rc::new(Cell::new(0)));
        let settings = models_settings_scope(&chat);
        pane.set_scope(settings.clone());
        let request = pane.request("snapshot", serde_json::json!({})).unwrap();
        assert!(request_matches(&settings, 0, &request) && pane.can_dispatch(&request));
        assert!(!request_matches(&chat, 0, &request));
        let mut targeted = request.clone();
        targeted.params["target"] = chat.target.unwrap().wire(chat.selection);
        assert!(!request_matches(&settings, 0, &targeted));
    }

    #[test]
    fn usage_is_global_but_hiding_retires_its_request_without_releasing_the_slot() {
        use pion_native_dev::p4_usage::global_scope;
        let mut state = BusinessPanelState::new("usage", Rc::new(Cell::new(0)));
        let mut scope = BusinessScope { target: None, epoch: 7, selection: 0, active: true };
        state.set_scope(global_scope(scope.clone()));
        let request = state.request("settings", serde_json::json!({})).unwrap();
        assert!(request_matches(&scope, 6, &request) && state.can_dispatch(&request));
        scope.target = Some(ConversationTarget::new_session("/another-project".into()));
        scope.selection += 12;
        state.set_scope(global_scope(scope.clone()));
        assert!(request_matches(&scope, 6, &request) && state.can_dispatch(&request));
        let mut targeted = request.clone();
        targeted.params["target"] = scope.target.as_ref().unwrap().wire(scope.selection);
        assert!(!request_matches(&scope, 6, &targeted));
        scope.active = false;
        state.set_scope(global_scope(scope.clone()));
        assert!(!request_matches(&scope, 6, &request));
        scope.active = true;
        state.set_scope(global_scope(scope));
        assert!(!state.can_dispatch(&request));
        assert!(state.request("settings", serde_json::json!({})).is_none());
        state.rejected(request.ticket);
        assert!(state.request("settings", serde_json::json!({})).is_some());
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
    git: Entity<GitPanel>, verification: Entity<VerificationPanel>, sessions: Entity<RustSessionsPanel>, usage: Entity<UsagePanel>,
    destination: Option<Destination>, navigation_revision: u64, scope: BusinessScope, palette: NativePalette, pending: BTreeMap<u64, (u64, usize)>,
    command: Option<PendingCommand>, _subscriptions: Vec<Subscription>,
    switch_subscribed: bool,
    dock_git: Option<(bool, bool)>,
    plugins: Entity<PluginsPanel>,
    focus: FocusHandle, focus_after_navigation: bool,
    sessions_scroll: ScrollHandle,
    task_return_to_live: bool,
}
impl EventEmitter<BusinessRequest> for BusinessWorkbench {}
impl EventEmitter<ModeChanged> for BusinessWorkbench {}
impl EventEmitter<ChildSurfaceEvent> for BusinessWorkbench {}
impl EventEmitter<GitWorktreeSwitch> for BusinessWorkbench {}
impl EventEmitter<SessionOpenIntent> for BusinessWorkbench {}
impl EventEmitter<OrganizerProjection> for BusinessWorkbench {}
impl EventEmitter<SessionOperationReceipt> for BusinessWorkbench {}
impl EventEmitter<RowConfirm> for BusinessWorkbench {}
impl EventEmitter<RewindAction> for BusinessWorkbench {}
macro_rules! each {
    ($this:ident, $cx:ident, $view:ident, $inner:ident, $body:block) => {{
        $this.models.update($cx, |$view, $inner| $body);
        $this.capabilities.update($cx, |$view, $inner| $body);
        $this.tasks.update($cx, |$view, $inner| $body);
        $this.git.update($cx, |$view, $inner| $body);
        $this.verification.update($cx, |$view, $inner| $body);
        $this.sessions.update($cx, |$view, $inner| $body);
        $this.usage.update($cx, |$view, $inner| $body);
        $this.plugins.update($cx, |$view, $inner| $body);
    }};
}
impl BusinessWorkbench {
    pub fn new(tickets: Rc<Cell<u64>>, auth: Entity<crate::backend_interactions::InteractionPanel>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let models = cx.new(|cx| ModelsPanel::new(tickets.clone(), window, cx)
            .with_header(move || auth.clone().into_any_element()));
        let capabilities = cx.new(|cx| CapabilitiesPanel::new(tickets.clone(), window, cx));
        let tasks = cx.new(|cx| RustTasksPanel::new(tickets.clone(), window, cx));
        let git = cx.new(|cx| GitPanel::new(tickets.clone(), window, cx));
        let verification = cx.new(|cx| VerificationPanel::new(tickets.clone(), window, cx));
        let sessions = cx.new(|cx| RustSessionsPanel::new(tickets.clone(), window, cx));
        let usage = cx.new(|cx| UsagePanel::new(tickets.clone(), window, cx));
        let plugins = cx.new(|cx| PluginsPanel::new(tickets, window, cx));
        macro_rules! subscribe { ($pane:ident, $index:expr) => { cx.subscribe(&$pane, |this, _, request: &BusinessRequest, cx| {
            if this.pending.contains_key(&request.ticket) { return; }
            this.pending.insert(request.ticket, (this.scope.epoch, $index));
            if this.accepts(request, cx) { cx.emit(request.clone()); }
            else { this.rejected(request.ticket, cx); } // Retired before reaching Root: never submitted.
        }) }; }
        let subscriptions = vec![subscribe!(models, 0), subscribe!(capabilities, 1), subscribe!(tasks, 2), subscribe!(git, 3),
            subscribe!(verification, 4), subscribe!(sessions, 5), subscribe!(usage, 6), subscribe!(plugins, PLUGINS),
            cx.observe(&tasks, |this, _, cx| {
                if this.destination == Some(Destination::TaskHistory) { cx.notify(); }
            }),
            cx.subscribe(&tasks, |this, panel, event: &ChildSurfaceEvent, cx| {
                match event {
                    ChildSurfaceEvent::Retired { epoch, selection } => {
                        if this.destination == Some(Destination::TaskHistory) && this.scope.active && this.scope.epoch == *epoch && this.scope.selection == *selection {
                            this.focus_after_navigation = true;
                        }
                        cx.emit(event.clone());
                    }
                    ChildSurfaceEvent::Open(child) if this.destination == Some(Destination::TaskHistory) && panel.read(cx).child_surface_open()
                        && child.current(&this.scope, std::time::Instant::now()) => cx.emit(event.clone()),
                    _ => {},
                }
                cx.notify();
            }),
            cx.subscribe(&git, |this, _, event: &GitWorktreeSwitch, cx| {
                if this.switch_subscribed && this.dock_git.is_some_and(|(review, _)| review) && this.scope.active { cx.emit(event.clone()); }
            }),
            cx.subscribe(&sessions, |this, _, event: &SessionOpenIntent, cx| {
                if matches!(this.destination, Some(Destination::Organizer | Destination::RowAction)) && this.scope.active && event.scope == this.scope { cx.emit(event.clone()); }
            }),
            cx.subscribe(&sessions, |this, _, event: &OrganizerProjection, cx| {
                if matches!(this.destination, Some(Destination::Organizer | Destination::RowAction)) && this.scope.active && event.epoch == this.scope.epoch
                    && this.scope.target.as_ref().is_some_and(|target| target.cwd == event.cwd) {
                    cx.emit(event.clone());
                }
            }),
            cx.subscribe(&sessions, |this, _, event: &RowConfirm, cx| {
                if this.destination == Some(Destination::RowAction) && this.scope.active { cx.emit(event.clone()); }
            }),
            cx.subscribe(&sessions, |this, _, event: &RewindAction, cx| {
                if this.rewind_page() && event.scope == this.scope { cx.emit(event.clone()); }
            }),
            // Non-current operation receipts can still describe effects on the original source.
            cx.subscribe(&sessions, |_, _, event: &SessionOperationReceipt, cx| cx.emit(event.clone())),
            cx.subscribe(&capabilities, |this, _, event: &ModeChanged, cx| {
                if this.destination == Some(Destination::Capabilities) && this.scope.active && event.scope == this.scope { cx.emit(event.clone()); }
            })];
        Self { models, capabilities, tasks, git, verification, sessions, usage, plugins, destination: None, navigation_revision: 0,
            scope: BusinessScope { target: None, epoch: 0, selection: 0, active: false },
            palette: NativePalette::default(), pending: BTreeMap::new(), command: None, _subscriptions: subscriptions,
            switch_subscribed: false, dock_git: None,
            focus: cx.focus_handle(),
            focus_after_navigation: false, sessions_scroll: ScrollHandle::default(), task_return_to_live: false }
    }
    pub(crate) fn set_dock_git(&mut self, dock: Option<(bool, bool)>, cx: &mut Context<Self>) {
        if self.dock_git == dock { return; }
        self.dock_git = dock;
        self.git.update(cx, |pane, cx| pane.set_dock(dock, cx));
        self.sync(cx);
        cx.notify();
    }
    pub(crate) fn git(&self) -> Entity<GitPanel> { self.git.clone() }
    pub fn scope(&self) -> &BusinessScope { &self.scope }
    pub fn navigation_revision(&self) -> u64 { self.navigation_revision }
    pub(crate) fn rewind_page(&self) -> bool { matches!(self.destination, Some(Destination::Organizer | Destination::RowAction)) && self.scope.active }
    pub(crate) fn set_rewind_display(&mut self, display: Option<RewindDisplay>, cx: &mut Context<Self>) {
        self.sessions.update(cx, |pane, cx| pane.set_rewind_display(display, cx));
    }
    /// Root selects a named destination before granting its presentation lease.
    pub(crate) fn set_destination(&mut self, destination: Option<Destination>, cx: &mut Context<Self>) {
        if self.destination == destination { return; }
        self.command = None;
        self.navigation_revision = self.navigation_revision.saturating_add(1);
        self.destination = destination;
        self.sync(cx);
        cx.notify();
    }

    pub(crate) fn open_row_history(&mut self, target: pion_native_dev::conversation_state::ConversationTarget, title: String, cx: &mut Context<Self>) -> bool {
        if !self.scope.active || self.destination != Some(Destination::TaskHistory)
            || self.scope.target.as_ref().is_none_or(|source| source.cwd != target.cwd) { return false; }
        let live = self.scope.target.as_ref() == Some(&target);
        let opened = self.tasks.update(cx, |pane, cx| pane.open_row_history(target, title, cx));
        self.task_return_to_live = opened && live;
        opened
    }

    pub(crate) fn task_route_current(&self, cx: &gpui::App) -> bool {
        self.scope.active && (self.task_return_to_live || self.row_history_target(cx).is_some())
    }

    pub(crate) fn row_history_target<'a>(&self, cx: &'a gpui::App) -> Option<&'a pion_native_dev::conversation_state::ConversationTarget> {
        self.tasks.read(cx).row_history_target()
    }

    pub(crate) fn retire_row_history(&mut self, cx: &mut Context<Self>) {
        self.task_return_to_live = false;
        self.tasks.update(cx, |pane, cx| pane.retire_row_history(cx));
    }

    /// Root calls this after installing the real worktree selection handler. Defaults off.
    pub fn set_switch_available(&mut self, available: bool, cx: &mut Context<Self>) {
        self.switch_subscribed = available;
        self.git.update(cx, |pane, cx| pane.set_switch_available(available, cx));
    }
    pub fn take_switch(&mut self, event: &GitWorktreeSwitch, cx: &mut Context<Self>) -> Option<String> {
        if !self.switch_subscribed || !self.dock_git.is_some_and(|(review, _)| review) || !self.scope.active { return None; }
        self.git.update(cx, |pane, cx| pane.take_switch(event, &self.scope, cx))
    }
    pub(crate) fn organizer_projection<'a>(&self, epoch: u64, cwd: &str, cx: &'a gpui::App) -> Option<&'a OrganizerProjection> {
        self.sessions.read(cx).organizer_projection(epoch, cwd)
    }
    pub(crate) fn select_organizer_session(&mut self, path: &str, cx: &mut Context<Self>) {
        if self.destination != Some(Destination::Organizer) || !self.scope.active { return; }
        self.sessions.update(cx, |pane, cx| pane.select_organizer_session(path, cx));
    }
    pub fn open_archive(&mut self, cx: &mut Context<Self>) {
        if self.destination != Some(Destination::Organizer) || !self.scope.active { return; }
        self.sessions_scroll.set_offset(gpui::Point::default());
        self.sessions.update(cx, |pane, cx| pane.open_archive(cx));
    }
    pub fn focus_folder_name(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.destination != Some(Destination::Organizer) || !self.scope.active { return; }
        self.sessions_scroll.set_offset(gpui::Point::default());
        self.focus_after_navigation = false;
        if self.scope.active { self.sessions.update(cx, |pane, cx| pane.focus_folder_name(window, cx)); }
    }
    // Clone is a transport lease for the Composer drawer, never a mounted page.
    pub(crate) fn clone_available(&self, cx: &gpui::App) -> bool { self.sessions.read(cx).clone_available() }
    pub(crate) fn clone_present(&self, cx: &gpui::App) -> bool {
        self.scope.active && self.destination == Some(Destination::Clone) && self.sessions.read(cx).clone_present()
    }
    pub(crate) fn begin_clone(&mut self, cx: &mut Context<Self>) -> Option<BusinessRequest> {
        if !self.scope.active || self.destination != Some(Destination::Clone) { return None; }
        let request = self.sessions.update(cx, |pane, _| pane.begin_clone())?;
        self.pending.insert(request.ticket, (self.scope.epoch, 5));
        Some(request)
    }
    pub(crate) fn clone_controls(&self, cx: &gpui::App) -> Option<(String, u64, Vec<(CloneChoice, &'static str)>)> {
        if !self.scope.active || self.destination != Some(Destination::Clone) { return None; }
        self.sessions.read(cx).clone_controls()
    }
    pub(crate) fn clone_copy(&mut self, token: u64, cx: &mut Context<Self>) -> Option<BusinessRequest> {
        if !self.scope.active || self.destination != Some(Destination::Clone) { return None; }
        let request = self.sessions.update(cx, |pane, _| pane.clone_copy(token))?;
        self.pending.insert(request.ticket, (self.scope.epoch, 5));
        Some(request)
    }
    pub(crate) fn clone_open(&mut self, token: u64, cx: &mut Context<Self>) -> Option<SessionOperationReceipt> {
        if !self.scope.active || self.destination != Some(Destination::Clone) { return None; }
        self.sessions.update(cx, |pane, _| pane.clone_open(token))
    }
    pub(crate) fn prepare_row_confirmation(&mut self, confirm: RowConfirm, cx: &mut Context<Self>) -> Option<u64> {
        if !self.scope.active || self.destination != Some(Destination::RowAction) { return None; }
        self.sessions_scroll.set_offset(gpui::Point::default());
        self.sessions.update(cx, |pane, cx| pane.prepare_row_confirmation(confirm, cx)).then_some(self.navigation_revision)
    }
    pub(crate) fn submit_row_fork(&mut self, source: &RowSource, generation: u64, cx: &mut Context<Self>) -> Option<BusinessRequest> {
        if self.destination != Some(Destination::RowAction) || !self.scope.active || self.navigation_revision != generation { return None; }
        let request = self.sessions.update(cx, |pane, cx| pane.submit_row_fork(source, cx))?;
        self.pending.insert(request.ticket, (self.scope.epoch, 5));
        Some(request)
    }
    pub fn open_not_admitted(&mut self, event: &SessionOperationReceipt, cx: &mut Context<Self>) {
        self.sessions.update(cx, |pane, cx| pane.open_not_admitted(event, cx));
    }
    pub fn child_surface_open(&self, cx: &gpui::App) -> bool {
        self.destination == Some(Destination::TaskHistory) && self.scope.active && self.tasks.read(cx).child_surface_open()
    }
    pub fn dismiss_child(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.child_surface_open(cx) { return false; }
        self.tasks.update(cx, |pane, cx| pane.dismiss_child(cx));
        self.focus_page(window, cx);
        cx.notify();
        true
    }
    pub fn contains_focus(&self, window: &Window, cx: &gpui::App) -> bool {
        self.focus.contains_focused(window, cx)
    }
    pub fn focus_page(&self, window: &mut Window, cx: &mut Context<Self>) {
        if self.scope.active && self.destination.is_some() && !self.child_surface_open(cx) { self.focus.focus(window, cx); }
    }
    pub fn verification_runs(&mut self, epoch: u64, value: &serde_json::Value, cx: &mut Context<Self>) {
        self.verification.update(cx, |pane, cx| pane.runs_event(epoch, value, cx));
    }
    /// Root already admitted the original private owner/target/UI/tab command receipt.
    /// Fresh reads are explicit command work; passive page navigation stays IO-free.
    pub fn command_action(&mut self, kind: &str, argument: &str, cx: &mut Context<Self>) {
        self.command = None;
        if !self.scope.active { return; }
        let ticket = match (self.destination, kind) {
            // ModelsPanel entrypoint contract: snapshot ticket + exact runtime choice application.
            (Some(Destination::Models), "models" | "thinking") => self.models.update(cx, |pane, cx| pane.command_snapshot(cx)),
            (Some(Destination::Capabilities), "plan" | "yolo") => self.capabilities.update(cx, |pane, cx| pane.command_snapshot(cx)),
            _ => None,
        };
        if let Some(ticket) = ticket {
            self.command = Some(PendingCommand { ticket, navigation: self.navigation_revision, scope: self.scope.clone(), kind: kind.into(), argument: argument.into() });
        }
    }
    /// Root passes active=false on hide/close, retaining this entity and its outstanding routing.
    pub fn set_scope(&mut self, scope: BusinessScope, cx: &mut Context<Self>) {
        if self.scope == scope { return; }
        self.command = None;
        self.task_return_to_live = false;
        if !scope.active { self.focus_after_navigation = false; }
        self.navigation_revision = self.navigation_revision.saturating_add(1);
        self.scope = scope; self.sync(cx); cx.notify();
    }
    fn sync(&mut self, cx: &mut Context<Self>) {
        macro_rules! scope { ($field:ident, $tab:expr) => {{
            let mut scope = self.scope.clone();
            scope.active &= if $tab == 3 { self.dock_git.is_some_and(|(review, history)| review || history) }
                else { self.destination.is_some_and(|page| page.pane() == $tab) };
            self.$field.update(cx, |pane, cx| pane.set_scope(scope, cx));
        }}; }
        let providers = self.destination == Some(Destination::Providers);
        let mut models = if providers { models_settings_scope(&self.scope) } else { self.scope.clone() };
        models.active &= self.destination.is_some_and(|page| page.pane() == 0);
        self.models.update(cx, |pane, cx| {
            pane.set_provider_settings(providers, cx);
            pane.set_scope(models, cx);
        });
        scope!(capabilities, 1); scope!(tasks, 2); scope!(git, 3);
        scope!(verification, 4); scope!(sessions, 5); scope!(usage, 6); scope!(plugins, PLUGINS);
    }
    pub fn accepts(&self, request: &BusinessRequest, cx: &gpui::App) -> bool {
        if self.destination == Some(Destination::Clone) && request_matches(&self.scope, 5, request) {
            return self.sessions.read(cx).owns_clone_request(request);
        }
        if let Some((review, tree)) = self.dock_git {
            return (if request.params["operation"] == "history" { tree } else { review })
                && request_matches(&self.scope, 3, request) && self.git.read(cx).can_dispatch(request);
        }
        let Some(tab) = self.destination.map(Destination::pane) else { return false; };
        if self.destination == Some(Destination::Providers) {
            return request_matches(&models_settings_scope(&self.scope), tab, request) && self.models.read(cx).can_dispatch(request);
        }
        request_matches(&self.scope, tab, request) && match tab {
            0 => self.models.read(cx).can_dispatch(request), 1 => self.capabilities.read(cx).can_dispatch(request),
            2 => self.task_route_current(cx) && self.tasks.read(cx).can_dispatch(request),
            4 => self.verification.read(cx).can_dispatch(request), 5 => self.sessions.read(cx).can_dispatch(request),
            6 => self.usage.read(cx).can_dispatch(request),
            PLUGINS => self.plugins.read(cx).can_dispatch(request), _ => false,
        }
    }
    pub fn set_palette(&mut self, palette: NativePalette, cx: &mut Context<Self>) {
        self.palette = palette; each!(self, cx, pane, cx, { pane.set_palette(palette, cx); }); cx.notify();
    }
    pub fn receive(&mut self, response: &Response, cx: &mut Context<Self>) {
        if response.method != AgentMethod::BusinessRequest
            || !self.pending.get(&response.ticket).is_some_and(|(epoch, _)| *epoch == response.connection_epoch) { return; }
        let Some((_, tab)) = self.pending.remove(&response.ticket) else { return; };
        macro_rules! receive { ($pane:ident) => { self.$pane.update(cx, |pane, cx| { pane.receive(response, cx); }) }; }
        match tab { 0 => receive!(models), 1 => receive!(capabilities), 2 => receive!(tasks), 3 => receive!(git),
            4 => receive!(verification), 5 => receive!(sessions), 6 => receive!(usage),
            PLUGINS => receive!(plugins), _ => {} };
        if let Some(command) = take_command(&mut self.command, response.ticket) {
            // Taking before invocation prevents same-parameter/reentrant duplicate dispatch.
            if command.matches(response.ticket, self.navigation_revision, &self.scope) && response.result.is_ok() {
                match tab {
                    0 => self.models.update(cx, |pane, cx| pane.command_apply(&command.kind, &command.argument, cx)),
                    1 => self.capabilities.update(cx, |pane, cx| pane.command_apply(&command.kind, &command.argument, cx)),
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
            4 => rejected!(verification), 5 => rejected!(sessions), 6 => rejected!(usage),
            PLUGINS => rejected!(plugins), _ => {} };
        cx.notify();
    }
    pub fn owner_closed(&mut self, epoch: u64, cx: &mut Context<Self>) {
        if self.command.as_ref().is_some_and(|command| command.scope.epoch == epoch) { self.command = None; }
        self.pending.retain(|_, (pending_epoch, _)| *pending_epoch != epoch);
        self.models.update(cx, |p, cx| p.owner_closed(epoch, cx));
        self.capabilities.update(cx, |p, cx| p.owner_closed(epoch, cx));
        self.tasks.update(cx, |p, cx| p.closed(epoch, cx));
        self.git.update(cx, |p, cx| p.closed(epoch, cx));
        self.verification.update(cx, |p, cx| p.closed(epoch, cx));
        self.sessions.update(cx, |p, cx| p.closed(epoch, cx));
        self.usage.update(cx, |p, cx| p.closed(epoch, cx));
        self.plugins.update(cx, |p, cx| p.closed(epoch, cx));
        if self.scope.epoch == epoch && self.scope.active {
            self.set_scope(BusinessScope { active: false, ..self.scope.clone() }, cx);
        }
        cx.notify();
    }
}
impl Render for BusinessWorkbench {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = self.palette.colors();
        let root = div().id("business-workbench").size_full().min_w_0().min_h_0().overflow_hidden()
            .occlude().track_focus(&self.focus).tab_group().flex().flex_col()
            .bg(rgb(colors.panel)).text_color(rgb(colors.text)).text_size(px(12.));
        if !self.scope.active { return root; }
        let Some(destination) = self.destination else { return root; };
        if std::mem::take(&mut self.focus_after_navigation) && window.is_window_active()
            && gpui_base::active_focus_trap(window, cx).is_none()
            && (self.contains_focus(window, cx) || window.focused(cx).is_none()) {
            self.focus_page(window, cx);
        }
        let pane = match destination {
            Destination::Models | Destination::Providers => self.models.clone().into_any_element(),
            Destination::Capabilities => self.capabilities.clone().into_any_element(),
            Destination::TaskHistory if self.task_route_current(cx) => self.tasks.clone().into_any_element(),
            Destination::TaskHistory => return root,
            Destination::Verification => self.verification.clone().into_any_element(),
            Destination::Clone => return root,
            Destination::Organizer | Destination::RowAction => div().id("business-sessions-scroll")
                .size_full().overflow_y_scroll().track_scroll(&self.sessions_scroll)
                .p_3().child(self.sessions.clone()).into_any_element(),
            Destination::Usage => self.usage.clone().into_any_element(),
            Destination::Plugins => self.plugins.clone().into_any_element(),
        };
        root
            .on_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, window, cx| {
                // Bubble after each pane's editor/picker bindings. Do not forward an
                // unhandled navigation key to the underlying conversation.
                if !this.scope.active || !this.contains_focus(window, cx)
                    || gpui_base::active_focus_trap(window, cx).is_some() { return; }
                let keys = &event.keystroke;
                if keys.modifiers.modified() || keys.modifiers.function { return; }
                let child_open = this.child_surface_open(cx);
                match keys.key.as_str() {
                    "escape" if child_open && !keys.modifiers.shift => {
                        if !event.is_held { this.dismiss_child(window, cx); }
                    }
                    "tab" if child_open => {},
                    "tab" => if keys.modifiers.shift { window.focus_prev(cx); } else { window.focus_next(cx); },
                    _ => return,
                }
                cx.stop_propagation();
            }))
            .child(div().flex_1().w_full().min_w_0().min_h_0().relative().child(div().absolute().inset_0().child(pane)))
    }
}
