//! Resident business panes. Destination changes retire publication, never the transport slot.
use pion_native_dev::scroll::SmoothViewport;
use std::{cell::Cell, collections::BTreeMap, rc::Rc};
use gpui::{div, prelude::*, px, rgb, Context, Entity, EventEmitter, FocusHandle, Pixels, ScrollHandle, Subscription, Window};
use pion_native_dev::{agent_wire::{AgentMethod, Response}, p4_tasks::RustTasksPanel, p4_verification::{VerificationPanel, DOMAIN as VERIFICATION_DOMAIN}, theme::NativePalette};
use pion_native_dev::{p4_models::{ModelsPanel, ModelsPage}, p4_preferences::{PreferencesPanel, PreferencesPage}};
pub use pion_native_dev::p4_preferences::PreferencesEvent;
use crate::{p4_capabilities::CapabilitiesPanel, p4_git::GitPanel,
    p4_sessions::{CloneChoice, RustSessionsPanel}, p4_usage::UsagePanel, p5_plugins::PluginsPanel,
    controls::content_glass::{surface, SurfaceLevel}};

// Public Root event interface. Use the library's task entity/event pair (one Rust type identity).
pub use pion_native_dev::{business_wire::{BusinessRequest, BusinessScope}, p4_tasks::child_session_view::ChildSurfaceEvent};
pub use crate::{p4_capabilities::ModeChanged, p4_git::GitWorktreeSwitch,
    p4_sessions::{OrganizerProjection, SessionOpenIntent, SessionOperationReceipt}};
pub(crate) use crate::p4_sessions::{RewindAction, RewindDisplay};

const PLUGINS: usize = 7;
const PREFERENCES: usize = 8;
const BOTS: usize = 9;
const MEMORY: usize = 10;
const BOT_STATUS: usize = 11;
const CREATION: usize = 12;
mod creation;
use creation::CreationDock;
pub(crate) use creation::CreationLink;
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Destination { General, Session, Appearance, Shortcuts, About, Diagnostics, Models, Providers, Subagents, Capabilities, Security, Questions, Notifications, TaskHistory, Verification, SessionAction, Archive, Clone, Usage, Plugins, Creation }

impl Destination {
    fn pane(self) -> usize {
        match self {
            Self::Models | Self::Providers | Self::Subagents => 0,
            Self::Capabilities | Self::Security | Self::Questions | Self::Notifications => 1,
            Self::General | Self::Session | Self::Appearance | Self::Shortcuts | Self::About | Self::Diagnostics => PREFERENCES,
            Self::TaskHistory => 2, Self::Verification => 4, Self::Creation => CREATION,
            Self::SessionAction | Self::Archive | Self::Clone => 5, Self::Usage => 6, Self::Plugins => PLUGINS,
        }
    }
}
const DOMAINS: [&str; 13] = ["models", "capabilities", "tasks", "git", VERIFICATION_DOMAIN, "sessions", "usage", "plugins", "preferences", "bots", "bots", "bots", "creation"];
/// Global operations keep their wire identity independent of the selected conversation.
pub(crate) fn global_request(request: &BusinessRequest) -> bool {
    match request.params["domain"].as_str() {
        Some("models") => request.params["target"].is_null(),
        Some("usage" | "plugins" | "notifications" | "bots" | "creation") => true,
        Some("capabilities") => matches!(request.params["operation"].as_str(), Some("question.get" | "question.set"))
            || (matches!(request.params["operation"].as_str(), Some("snapshot" | "update")) && request.params["target"].is_null()),
        Some("preferences") => matches!(request.params["operation"].as_str(), Some("read" | "theme.set" | "display.set" | "migration.set" | "tools.set" | "tools.check" | "about" | "about.page" | "diagnostics.read")),
        _ => false,
    }
}
pub(crate) fn settings_read(request: &BusinessRequest) -> bool {
    matches!((request.params["domain"].as_str(), request.params["operation"].as_str()),
        (Some("creation"), Some("settings"))
        | (Some("bots"), Some("list" | "banks" | "read" | "local" | "status" | "memory" | "detail"))
        | (Some("models"), Some("snapshot" | "pageSnapshot" | "authState"))
        | (Some("preferences"), Some("read" | "session.read" | "about" | "about.page" | "diagnostics.read"))
        | (Some("capabilities"), Some("snapshot" | "policy.get" | "trust.get" | "question.get" | "mode.get"))
        | (Some("notifications"), Some("settings"))
        | (Some("usage"), Some("settings" | "overview"))
        | (Some("plugins"), Some("snapshot" | "installed" | "operation")))
        || (request.params["domain"] == "plugins" && request.params["operation"] == "catalog"
            && request.params["args"]["refresh"] == false)
}
fn models_settings_scope(scope: &BusinessScope) -> BusinessScope {
    BusinessScope { target: None, selection: 1, ..scope.clone() }
}
fn request_matches(scope: &BusinessScope, tab: usize, request: &BusinessRequest) -> bool {
    if !scope.active || scope.epoch == 0 || request.method != AgentMethod::BusinessRequest { return false; }
    if request.params["domain"] == "notifications" {
        return DOMAINS.get(tab) == Some(&"capabilities") && request.params.get("target") == Some(&serde_json::Value::Null);
    }
    if !DOMAINS.get(tab).is_some_and(|domain| request.params["domain"].as_str() == Some(*domain)) { return false; }
    if global_request(request) {
        return request.params.get("target") == Some(&serde_json::Value::Null);
    }
    request.params["target"] == scope.target.as_ref().map(|t| t.wire(scope.selection)).unwrap_or(serde_json::Value::Null)
}
#[cfg(test)]
#[path = "business_workbench_settings_tests.rs"]
mod settings_mount_tests;
#[cfg(test)]
mod tests {
    use super::*;
    use pion_native_dev::{business_wire::BusinessPanelState, conversation_state::ConversationTarget};
    #[test]
    fn only_current_tab_exact_target_and_selection_can_admit() {
        let mut state = BusinessPanelState::new("sessions", Rc::new(Cell::new(0)));
        let scope = BusinessScope { target: Some(ConversationTarget::new_session("/project".into())), epoch: 2, selection: 4, active: true };
        state.set_scope(scope.clone());
        let request = state.request("snapshot", serde_json::json!({})).unwrap();
        assert!(request_matches(&scope, 5, &request));
        for tab in (0..DOMAINS.len()).filter(|tab| *tab != 5) { assert!(!request_matches(&scope, tab, &request)); }
        let mut changed = scope.clone(); changed.active = false; assert!(!request_matches(&changed, 5, &request));
        changed = scope.clone(); changed.selection += 1; assert!(!request_matches(&changed, 5, &request));
        changed = scope.clone(); changed.target = Some(ConversationTarget::new_session("/other".into()));
        assert!(!request_matches(&changed, 5, &request));
        changed = scope; changed.target = None; assert!(!request_matches(&changed, 5, &request));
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
        assert!(request_matches(&chat, 0, &request));
        let mut targeted = request.clone();
        targeted.params["target"] = chat.target.unwrap().wire(chat.selection);
        assert!(!request_matches(&settings, 0, &targeted));
    }

    #[test]
    fn settings_categories_share_panes_and_global_operations_keep_null_targets() {
        assert_eq!(Destination::Subagents.pane(), Destination::Models.pane());
        for page in [Destination::Security, Destination::Questions, Destination::Notifications] {
            assert_eq!(page.pane(), Destination::Capabilities.pane());
        }
        let scope = BusinessScope { target: None, epoch: 7, selection: 0, active: true };
        for (domain, operation, tab) in [("models", "snapshot", 0), ("capabilities", "question.get", 1),
            ("notifications", "read", 1), ("preferences", "read", PREFERENCES), ("preferences", "about", PREFERENCES)] {
            let mut state = BusinessPanelState::new(domain, Rc::new(Cell::new(0)));
            state.set_scope(models_settings_scope(&scope));
            let mut request = state.request(operation, serde_json::json!({})).unwrap();
            assert!(global_request(&request) && request_matches(&scope, tab, &request));
            request.params["target"] = serde_json::json!({"cwd":"/other"});
            assert!(!request_matches(&scope, tab, &request));
        }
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
pub struct BusinessWorkbench {
    models: Entity<ModelsPanel>, capabilities: Entity<CapabilitiesPanel>, tasks: Entity<RustTasksPanel>,
    git: Entity<GitPanel>, verification: Entity<VerificationPanel>, sessions: Entity<RustSessionsPanel>, usage: Entity<UsagePanel>,
    auth: Entity<crate::backend_interactions::InteractionPanel>,
    destination: Option<Destination>, navigation_revision: u64, scope: BusinessScope, palette: NativePalette, pending: BTreeMap<u64, (u64, usize)>,
    _subscriptions: Vec<Subscription>,
    switch_subscribed: bool,
    dock_git: Option<(bool, bool)>,
    dock_tasks: bool,
    dock_usage: bool,
    dock_bots: [bool; 3],
    pub(crate) bots: Entity<crate::bots::BotPanel>,
    pub(crate) memory: Entity<crate::bots::BotPanel>,
    pub(crate) bot_status: Entity<crate::bots::BotPanel>,
    pub(crate) creation: Entity<crate::creation::CreationPanel>,
    creation_scope: BusinessScope,
    creation_dock: CreationDock,
    plugins: Entity<PluginsPanel>,
    preferences: Entity<PreferencesPanel>,
    input_enabled: bool,
    asset_drag: bool,
    refresh_pending: bool,
    focus: FocusHandle, focus_after_navigation: bool,
    topbar_inset: Pixels,
    sessions_scroll: ScrollHandle,
    task_return_to_live: bool,
}
impl EventEmitter<BusinessRequest> for BusinessWorkbench {}
impl EventEmitter<crate::bots::BotOpen> for BusinessWorkbench {}
impl EventEmitter<PreferencesEvent> for BusinessWorkbench {}
impl EventEmitter<ModeChanged> for BusinessWorkbench {}
impl EventEmitter<ChildSurfaceEvent> for BusinessWorkbench {}
impl EventEmitter<GitWorktreeSwitch> for BusinessWorkbench {}
impl EventEmitter<SessionOpenIntent> for BusinessWorkbench {}
impl EventEmitter<OrganizerProjection> for BusinessWorkbench {}
impl EventEmitter<SessionOperationReceipt> for BusinessWorkbench {}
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
        $this.bots.update($cx, |$view, $inner| $body);
        $this.memory.update($cx, |$view, $inner| $body);
        $this.bot_status.update($cx, |$view, $inner| $body);
        $this.creation.update($cx, |$view, $inner| $body);
        $this.preferences.update($cx, |$view, $inner| $body);
    }};
}
impl BusinessWorkbench {
    pub fn new(tickets: Rc<Cell<u64>>, auth: Entity<crate::backend_interactions::InteractionPanel>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        crate::controls::content_glass::install(cx);
        let header = auth.clone();
        let models = cx.new(|cx| ModelsPanel::new(tickets.clone(), window, cx)
            .with_header(move || header.clone().into_any_element()));
        let capabilities = cx.new(|cx| CapabilitiesPanel::new(tickets.clone(), window, cx));
        let tasks = cx.new(|cx| RustTasksPanel::new(tickets.clone(), window, cx));
        let git = cx.new(|cx| GitPanel::new(tickets.clone(), window, cx)
            .with_review_base(|| surface(SurfaceLevel::Base, 0.).into_any_element()));
        let verification = cx.new(|cx| VerificationPanel::new(tickets.clone(), window, cx));
        let sessions = cx.new(|cx| RustSessionsPanel::new(tickets.clone(), window, cx));
        let sessions_scroll = sessions.read(cx).scroll.clone();
        let usage = cx.new(|cx| UsagePanel::new(tickets.clone(), window, cx));
        let plugins = cx.new(|cx| PluginsPanel::new(tickets.clone(), window, cx));
        let bots = cx.new(|_| crate::bots::BotPanel::new(tickets.clone(), false));
        let memory = cx.new(|_| crate::bots::BotPanel::new(tickets.clone(), true));
        let bot_status = cx.new(|_| crate::bots::BotPanel::status_panel(tickets.clone()));
        let creation = cx.new(|_| crate::creation::CreationPanel::new(tickets.clone()));
        let creation_dock = CreationDock::new(tickets.clone(), creation.clone());
        let preferences = cx.new(|cx| PreferencesPanel::new(tickets, NativePalette::default(), window, cx));
        macro_rules! subscribe { ($pane:ident, $index:expr) => { cx.subscribe(&$pane, |this, _, request: &BusinessRequest, cx| {
            if this.pending.contains_key(&request.ticket) { return; }
            this.pending.insert(request.ticket, (this.scope.epoch, $index));
            if this.accepts(request, cx) { cx.emit(request.clone()); }
            else { this.rejected(request.ticket, cx); } // Retired before reaching Root: never submitted.
        }) }; }
        let subscriptions = vec![subscribe!(models, 0), subscribe!(capabilities, 1), subscribe!(tasks, 2), subscribe!(git, 3),
            subscribe!(verification, 4), subscribe!(sessions, 5), subscribe!(usage, 6), subscribe!(plugins, PLUGINS), subscribe!(preferences, PREFERENCES),
            subscribe!(bots, BOTS), subscribe!(memory, MEMORY), subscribe!(bot_status, BOT_STATUS), Self::listen_creation(&creation, 0, cx),
            cx.subscribe(&bots, |_, _, event: &crate::bots::BotOpen, cx| cx.emit(event.clone())),
            cx.subscribe(&preferences, |this, _, event: &PreferencesEvent, cx| {
                // Confirmed display writes are already filtered by the pane's receipt
                // scope. A queued confirmation still applies after category navigation.
                let visible = this.scope.active && this.input_enabled
                    && this.destination.is_some_and(|page| page.pane() == PREFERENCES);
                if matches!(event, PreferencesEvent::Display { .. }) || visible { cx.emit(event.clone()); }
            }),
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
                if this.destination == Some(Destination::Archive) && this.scope.active && event.scope == this.scope { cx.emit(event.clone()); }
            }),
            cx.subscribe(&sessions, |_, _, event: &OrganizerProjection, cx| {
                // A restore may commit after leaving Archive. The sidebar applies
                // the projection by its original epoch, worktree and revision.
                cx.emit(event.clone());
            }),
            cx.subscribe(&sessions, |this, _, event: &RewindAction, cx| {
                if this.rewind_dialog(cx) && event.scope == this.scope { cx.emit(event.clone()); }
            }),
            // Only the explicit Open button emits a created-session receipt.
            cx.subscribe(&sessions, |_, _, event: &SessionOperationReceipt, cx| cx.emit(event.clone())),
            cx.subscribe(&capabilities, |this, _, event: &ModeChanged, cx| {
                if this.destination == Some(Destination::Capabilities) && this.scope.active && event.scope == this.scope { cx.emit(event.clone()); }
            })];
        Self { models, capabilities, tasks, git, verification, sessions, usage, plugins, preferences, input_enabled: true, asset_drag: false, refresh_pending: false, auth, destination: None, navigation_revision: 0,
            scope: BusinessScope { target: None, epoch: 0, selection: 0, active: false },
            creation, creation_dock, creation_scope: BusinessScope { target: None, epoch: 0, selection: 1, active: false },
            palette: NativePalette::default(), pending: BTreeMap::new(), _subscriptions: subscriptions,
            switch_subscribed: false, dock_git: None, dock_tasks: false, dock_usage: false, dock_bots: [false; 3], bots, memory, bot_status,
            focus: cx.focus_handle(),
            focus_after_navigation: false, topbar_inset: px(0.), sessions_scroll, task_return_to_live: false }
    }
    pub(crate) fn tasks(&self) -> Entity<RustTasksPanel> { self.tasks.clone() }
    pub(crate) fn usage(&self) -> Entity<UsagePanel> { self.usage.clone() }
    pub(crate) fn set_bot_panes(&mut self, bots: [bool; 3], cx: &mut Context<Self>) {
        if self.dock_bots == bots { return; }
        self.dock_bots = bots;
        self.sync(cx);
        cx.notify();
    }
    pub(crate) fn set_dock(&mut self, dock: Option<(bool, bool)>, tasks: bool, usage: bool, cx: &mut Context<Self>) {
        if self.dock_git == dock && self.dock_tasks == tasks && self.dock_usage == usage { return; }
        if self.dock_git != dock {
            self.dock_git = dock;
            self.git.update(cx, |pane, cx| pane.set_dock(dock, cx));
        }
        self.dock_tasks = tasks;
        self.dock_usage = usage;
        self.sync(cx);
        cx.notify();
    }
    pub(crate) fn git(&self) -> Entity<GitPanel> { self.git.clone() }
    pub(crate) fn set_appearance_extra(&self, editors: pion_native_dev::p4_preferences::AppearanceExtras, cx: &mut Context<Self>) {
        self.preferences.update(cx, |pane, cx| pane.set_appearance_extra(editors, cx));
    }
    pub fn scope(&self) -> &BusinessScope { &self.scope }
    // The module switch belongs to the connection, independent of Chat and Dock visibility.
    pub(crate) fn creation_scope(&self) -> &BusinessScope { &self.creation_scope }
    pub(crate) fn set_creation_scope(&mut self, scope: BusinessScope, cx: &mut Context<Self>) {
        if self.creation_scope == scope { return; }
        self.creation_scope = scope.clone();
        self.creation_dock.bind(scope, cx);
        cx.notify();
    }
    pub fn navigation_revision(&self) -> u64 { self.navigation_revision }
    pub(crate) fn rewind_dialog(&self, cx: &gpui::App) -> bool {
        self.destination == Some(Destination::SessionAction) && self.scope.active && self.sessions.read(cx).showing_rewind()
    }
    pub(crate) fn set_rewind_display(&mut self, display: Option<RewindDisplay>, cx: &mut Context<Self>) {
        self.sessions.update(cx, |pane, cx| pane.set_rewind_display(display, cx));
    }
    /// Root selects a named destination before granting its presentation lease.
    pub(crate) fn set_destination(&mut self, destination: Option<Destination>, cx: &mut Context<Self>) {
        if self.destination == destination { return; }
        self.navigation_revision = self.navigation_revision.saturating_add(1);
        self.inset_destination(self.destination, px(0.), cx);
        self.destination = destination;
        self.sync_creation_input(cx);
        self.inset_destination(destination, self.topbar_inset, cx);
        self.sync(cx);
        self.refresh_after_activation(cx);
        cx.notify();
    }

    fn refresh_after_activation(&mut self, cx: &mut Context<Self>) {
        // Plugins/Usage read on activation; Creation reads on explicit navigation.
        if matches!(self.destination, Some(Destination::Plugins | Destination::Usage | Destination::Creation)) {
            self.refresh_pending = false;
        } else { self.refresh_current(cx); }
    }

    /// Explicit category clicks refresh once; ordinary scope/input updates never open pages.
    pub(crate) fn refresh_current(&mut self, cx: &mut Context<Self>) {
        if !self.scope.active { self.refresh_pending = self.destination.is_some(); return; }
        self.refresh_pending = false;
        match self.destination {
            Some(Destination::Models | Destination::Providers | Destination::Subagents) => {
                let page = match self.destination { Some(Destination::Providers) => ModelsPage::Providers,
                    Some(Destination::Subagents) => ModelsPage::Subagents, _ => ModelsPage::Models };
                self.models.update(cx, |pane, cx| { pane.set_page(page, cx); pane.refresh(cx); });
            }
            Some(Destination::Capabilities | Destination::Security | Destination::Questions | Destination::Notifications) => {
                let page = match self.destination { Some(Destination::Security) => "security", Some(Destination::Questions) => "questions",
                    Some(Destination::Notifications) => "notifications", _ => "tools" };
                self.capabilities.update(cx, |pane, cx| { pane.set_page(page, cx); pane.refresh(cx); });
            }
            Some(Destination::General | Destination::Session | Destination::Appearance | Destination::Shortcuts | Destination::About | Destination::Diagnostics) => {
                let page = match self.destination { Some(Destination::Session) => PreferencesPage::Session,
                    Some(Destination::Appearance) => PreferencesPage::Appearance, Some(Destination::About) => PreferencesPage::About,
                    Some(Destination::Shortcuts) => PreferencesPage::Shortcuts, Some(Destination::Diagnostics) => PreferencesPage::Diagnostics, _ => PreferencesPage::General };
                self.preferences.update(cx, |pane, cx| pane.set_page(page, cx));
            }
            Some(Destination::Archive) => {
                self.sessions_scroll.set_offset(gpui::Point::default());
                self.sessions.update(cx, |pane, cx| pane.open_archive(cx));
            }
            Some(Destination::Plugins) => self.plugins.update(cx, |pane, cx| pane.refresh(cx)),
            Some(Destination::Usage) => self.usage.update(cx, |pane, cx| pane.refresh(cx)),
            Some(Destination::Creation) => self.creation.update(cx, |pane, cx| pane.refresh(cx)),
            _ => {},
        }
    }

    /// Temporary keyboard/pointer availability is separate from the mounted page lease.
    pub(crate) fn set_input_enabled(&mut self, enabled: bool, cx: &mut Context<Self>) {
        if self.input_enabled == enabled { return; }
        self.input_enabled = enabled;
        self.plugins.update(cx, |pane, cx| pane.set_input_enabled(enabled, cx));
        self.bots.update(cx, |pane, cx| pane.set_input_enabled(enabled, cx));
        self.memory.update(cx, |pane, cx| pane.set_input_enabled(enabled, cx));
        self.bot_status.update(cx, |pane, cx| pane.set_input_enabled(enabled, cx));
        self.sync_creation_input(cx);
        cx.notify();
    }

    #[cfg(feature = "creation")]
    pub(crate) fn set_asset_drag(&mut self, active: bool, cx: &mut Context<Self>) {
        if self.asset_drag != active {
            self.asset_drag = active;
            self.sync_creation_input(cx);
        }
    }

    fn sync_creation_input(&self, cx: &mut Context<Self>) {
        self.creation_dock.input(self.input_enabled || self.asset_drag, self.destination == Some(Destination::Creation), cx);
    }

    /// Pass the overlay height for Settings, or zero when the topbar reserves its own space.
    pub fn set_topbar_inset(&mut self, inset: Pixels, cx: &mut Context<Self>) {
        if self.topbar_inset == inset { return; }
        self.topbar_inset = inset;
        self.inset_destination(self.destination, inset, cx);
    }

    fn inset_destination(&self, destination: Option<Destination>, inset: Pixels, cx: &mut Context<Self>) {
        match destination {
            Some(Destination::Models | Destination::Providers | Destination::Subagents) => self.models.update(cx, |pane, cx| pane.set_topbar_inset(inset, cx)),
            Some(Destination::Capabilities | Destination::Security | Destination::Questions | Destination::Notifications) => self.capabilities.update(cx, |pane, cx| pane.set_topbar_inset(inset, cx)),
            Some(Destination::Usage) => self.usage.update(cx, |pane, cx| pane.set_topbar_inset(inset, cx)),
            Some(Destination::Plugins) => self.plugins.update(cx, |pane, cx| pane.set_topbar_inset(inset, cx)),
            Some(Destination::General | Destination::Session | Destination::Appearance | Destination::Shortcuts | Destination::About | Destination::Diagnostics) =>
                self.preferences.update(cx, |pane, cx| pane.set_topbar_inset(inset, cx)),
            // Context pages and Composer's Clone drawer are not Settings destinations.
            Some(Destination::TaskHistory | Destination::Verification | Destination::SessionAction | Destination::Archive | Destination::Clone | Destination::Creation) | None => {}
        }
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
    /// A sidebar write may finish while the archive is open. Keep its query, folder and scroll.
    pub(crate) fn refresh_visible_archive(&self, cx: &mut Context<Self>) {
        if self.destination == Some(Destination::Archive) && self.scope.active {
            self.sessions.update(cx, |pane, cx| pane.refresh(cx));
        }
    }
    pub(crate) fn sessions(&self) -> Entity<RustSessionsPanel> { self.sessions.clone() }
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
    /// Only the mounted destination may hold navigation for preedit.
    pub(crate) fn settings_composing(&self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.scope.active { return false; }
        match self.destination {
            Some(Destination::Models | Destination::Subagents) => self.models.update(cx, |pane, cx| pane.settings_composing(window, cx)),
            Some(Destination::Providers) => self.models.update(cx, |pane, cx| pane.settings_composing(window, cx))
                || self.auth.update(cx, |pane, cx| pane.auth_composing(window, cx)),
            Some(Destination::General | Destination::Session | Destination::Appearance | Destination::Shortcuts | Destination::About | Destination::Diagnostics) =>
                self.preferences.update(cx, |pane, cx| pane.settings_composing(window, cx)),
            Some(Destination::Questions) => self.capabilities.update(cx, |pane, cx| pane.settings_composing(window, cx)),
            Some(Destination::Plugins) => self.plugins.update(cx, |pane, cx| pane.settings_composing(window, cx)),
            Some(Destination::Creation) => self.creation.update(cx, |pane, cx| pane.settings_composing(window, cx)),
            Some(Destination::Archive) => self.sessions.update(cx, |pane, cx| pane.archive_composing(window, cx)),
            _ => false,
        }
    }
    pub fn contains_focus(&self, window: &Window, cx: &gpui::App) -> bool {
        self.focus.contains_focused(window, cx)
    }
    pub fn focus_page(&self, window: &mut Window, cx: &mut Context<Self>) {
        if self.scope.active && self.destination.is_some() && !self.child_surface_open(cx) { self.focus.focus(window, cx); }
    }
    pub fn cached_display_invalidated(&mut self, epoch: u64, domains: u8, cx: &mut Context<Self>) {
        if epoch != self.scope.epoch { return; }
        if domains & 16 != 0 { self.git.update(cx, |pane, _| pane.display_invalidated(epoch)); }
        if domains & 32 != 0 { self.verification.update(cx, |pane, cx| pane.display_invalidated(epoch, cx)); }
        self.verification.update(cx, |pane, cx| pane.advance_display_recovery(cx));
    }
    pub fn verification_runs(&mut self, epoch: u64, value: &serde_json::Value, cx: &mut Context<Self>) {
        self.verification.update(cx, |pane, cx| pane.runs_event(epoch, value, cx));
    }
    /// Root passes active=false on hide/close, retaining this entity and its outstanding routing.
    pub fn set_scope(&mut self, scope: BusinessScope, cx: &mut Context<Self>) {
        if self.scope == scope { return; }
        self.task_return_to_live = false;
        if !scope.active {
            self.focus_after_navigation = false;
            self.refresh_pending = self.destination.is_some();
        }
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
        let mut models = if self.destination == Some(Destination::Models) {
            BusinessScope { selection: self.scope.selection.max(1), ..self.scope.clone() }
        } else { models_settings_scope(&self.scope) };
        models.active &= self.destination.is_some_and(|page| page.pane() == 0);
        self.models.update(cx, |pane, cx| {
            pane.set_scope(models, cx);
        });
        let mut capabilities = self.scope.clone();
        if capabilities.target.is_none() { capabilities.selection = capabilities.selection.max(1); }
        capabilities.active &= self.destination.is_some_and(|page| page.pane() == 1);
        self.capabilities.update(cx, |pane, cx| pane.set_scope(capabilities, cx));
        let mut tasks = self.scope.clone();
        let dock = self.dock_tasks && self.destination != Some(Destination::TaskHistory);
        tasks.active &= if dock { tasks.target.is_some() } else { self.destination == Some(Destination::TaskHistory) };
        self.tasks.update(cx, |pane, cx| pane.set_presentation(tasks, dock, cx));
        for (view, visible) in [&self.bots, &self.memory, &self.bot_status].into_iter().zip(self.dock_bots) {
            let mut scope = models_settings_scope(&self.scope);
            scope.active &= visible;
            view.update(cx, |pane, cx| pane.set_scope(scope, cx));
        }
        scope!(git, 3);
        scope!(verification, 4); scope!(sessions, 5); scope!(plugins, PLUGINS);
        let mut usage = self.scope.clone();
        usage.active &= self.dock_usage || self.destination == Some(Destination::Usage);
        self.usage.update(cx, |pane, cx| pane.set_presentation(usage, self.dock_usage, cx));
        let mut preferences = if self.destination == Some(Destination::Session) { self.scope.clone() }
            else { models_settings_scope(&self.scope) };
        preferences.active &= self.destination.is_some_and(|page| page.pane() == PREFERENCES);
        self.preferences.update(cx, |pane, cx| pane.set_scope(preferences, cx));
        if self.refresh_pending && self.scope.active { self.refresh_after_activation(cx); }
    }
    pub fn accepts(&self, request: &BusinessRequest, cx: &gpui::App) -> bool {
        if self.destination == Some(Destination::Clone) && request_matches(&self.scope, 5, request) {
            return self.sessions.read(cx).owns_clone_request(request);
        }
        if let Some((review, tree)) = self.dock_git.filter(|_| request.params["domain"] == "git") {
            return (if crate::p4_git::history_request(request) { tree } else { review })
                && request_matches(&self.scope, 3, request) && self.git.read(cx).can_dispatch(request);
        }
        if request.params["domain"] == "creation" {
            return request_matches(&self.creation_scope, CREATION, request)
                && self.creation_dock.accepts(request, self.destination == Some(Destination::Creation), cx);
        }
        if request.params["domain"] == "bots" {
            return request_matches(&self.scope, BOTS, request) &&
                (self.bots.read(cx).can_dispatch(request) || self.memory.read(cx).can_dispatch(request)
                    || self.bot_status.read(cx).can_dispatch(request));
        }
        if self.dock_usage && request.params["domain"] == "usage" {
            return settings_read(request) && request_matches(&self.scope, 6, request) && self.usage.read(cx).can_dispatch(request);
        }
        if self.dock_tasks && request.params["domain"] == "tasks" && matches!(request.params["operation"].as_str(), Some("snapshot" | "edit")) {
            return request_matches(&self.scope, 2, request) && self.tasks.read(cx).can_dispatch(request);
        }
        let Some(tab) = self.destination.map(Destination::pane) else { return false; };
        if tab == 0 {
            let scope = if self.destination == Some(Destination::Models) { self.scope.clone() } else { models_settings_scope(&self.scope) };
            return request_matches(&scope, tab, request) && self.models.read(cx).can_dispatch(request);
        }
        request_matches(&self.scope, tab, request) && match tab {
            0 => self.models.read(cx).can_dispatch(request), 1 => self.capabilities.read(cx).can_dispatch(request),
            2 => self.task_route_current(cx) && self.tasks.read(cx).can_dispatch(request),
            4 => self.verification.read(cx).can_dispatch(request), 5 => self.sessions.read(cx).can_dispatch(request),
            6 => self.usage.read(cx).can_dispatch(request),
            PLUGINS => self.plugins.read(cx).can_dispatch(request), PREFERENCES => self.preferences.read(cx).can_dispatch(request), _ => false,
        }
    }
    pub fn set_palette(&mut self, palette: NativePalette, cx: &mut Context<Self>) {
        self.palette = palette; each!(self, cx, pane, cx, { pane.set_palette(palette, cx); });
        for panel in self.creation_dock.extra() { panel.update(cx, |pane, cx| pane.set_palette(palette, cx)); }
        cx.notify();
    }
    pub fn receive(&mut self, response: &Response, cx: &mut Context<Self>) {
        if response.method != AgentMethod::BusinessRequest
            || !self.pending.get(&response.ticket).is_some_and(|(epoch, _)| *epoch == response.connection_epoch) { return; }
        let Some((_, tab)) = self.pending.remove(&response.ticket) else { return; };
        macro_rules! receive { ($pane:ident) => { self.$pane.update(cx, |pane, cx| { pane.receive(response, cx); }) }; }
        match tab { 0 => receive!(models), 1 => receive!(capabilities), 2 => receive!(tasks), 3 => receive!(git),
            4 => receive!(verification), 5 => receive!(sessions), 6 => receive!(usage),
            PLUGINS => receive!(plugins), PREFERENCES => receive!(preferences),
            BOTS => receive!(bots), MEMORY => receive!(memory), BOT_STATUS => receive!(bot_status),
            CREATION.. => self.creation_dock.receive(tab - CREATION, response, cx) };
        cx.notify();
    }
    pub fn rejected(&mut self, ticket: u64, cx: &mut Context<Self>) {
        let Some((_, tab)) = self.pending.remove(&ticket) else { return; };
        macro_rules! rejected { ($pane:ident) => { self.$pane.update(cx, |pane, cx| { pane.rejected(ticket, cx); }) }; }
        match tab { 0 => rejected!(models), 1 => rejected!(capabilities), 2 => rejected!(tasks), 3 => rejected!(git),
            4 => rejected!(verification), 5 => rejected!(sessions), 6 => rejected!(usage),
            PLUGINS => rejected!(plugins), PREFERENCES => rejected!(preferences),
            BOTS => rejected!(bots), MEMORY => rejected!(memory), BOT_STATUS => rejected!(bot_status),
            CREATION.. => self.creation_dock.rejected(tab - CREATION, ticket, cx) };
        cx.notify();
    }
    pub fn owner_closed(&mut self, epoch: u64, cx: &mut Context<Self>) {
        self.pending.retain(|_, (pending_epoch, _)| *pending_epoch != epoch);
        self.models.update(cx, |p, cx| p.owner_closed(epoch, cx));
        self.capabilities.update(cx, |p, cx| p.owner_closed(epoch, cx));
        self.tasks.update(cx, |p, cx| p.closed(epoch, cx));
        self.git.update(cx, |p, cx| p.closed(epoch, cx));
        self.verification.update(cx, |p, cx| p.closed(epoch, cx));
        self.sessions.update(cx, |p, cx| p.closed(epoch, cx));
        self.usage.update(cx, |p, cx| p.closed(epoch, cx));
        self.plugins.update(cx, |p, cx| p.closed(epoch, cx));
        self.preferences.update(cx, |p, cx| p.owner_closed(epoch, cx));
        self.bots.update(cx, |p, cx| p.owner_closed(epoch, cx));
        self.memory.update(cx, |p, cx| p.owner_closed(epoch, cx));
        self.bot_status.update(cx, |p, cx| p.owner_closed(epoch, cx));
        self.creation_dock.owner_closed(epoch, cx);
        if self.creation_scope.epoch == epoch && self.creation_scope.active {
            self.set_creation_scope(BusinessScope { active: false, ..self.creation_scope.clone() }, cx);
        }
        if self.scope.epoch == epoch && self.scope.active {
            self.set_scope(BusinessScope { active: false, ..self.scope.clone() }, cx);
        }
        cx.notify();
    }
}
impl Render for BusinessWorkbench {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = self.palette.colors();
        let contrast = self.palette == NativePalette::Contrast;
        let root = div().id("business-workbench").relative().size_full().min_w_0().min_h_0().overflow_hidden()
            .occlude().track_focus(&self.focus).tab_group().flex().flex_col()
            .when(contrast, |d| d.bg(rgb(colors.panel)))
            .when(!contrast && matches!(self.destination, Some(Destination::TaskHistory | Destination::Verification)),
                |d| d.child(surface(SurfaceLevel::Base, 0.)))
            .text_color(rgb(colors.text)).text_size(px(12.));
        if !self.scope.active { return root; }
        let Some(destination) = self.destination else { return root; };
        if std::mem::take(&mut self.focus_after_navigation) && window.is_window_active()
            && gpui_base::active_focus_trap(window, cx).is_none()
            && (self.contains_focus(window, cx) || window.focused(cx).is_none()) {
            self.focus_page(window, cx);
        }
        let pane = match destination {
            Destination::Models | Destination::Providers | Destination::Subagents => self.models.clone().into_any_element(),
            Destination::Capabilities | Destination::Security | Destination::Questions | Destination::Notifications => self.capabilities.clone().into_any_element(),
            Destination::General | Destination::Session | Destination::Appearance | Destination::Shortcuts | Destination::About | Destination::Diagnostics => self.preferences.clone().into_any_element(),
            Destination::TaskHistory if self.task_route_current(cx) => self.tasks.clone().into_any_element(),
            Destination::TaskHistory => return root,
            Destination::Verification => self.verification.clone().into_any_element(),
            Destination::SessionAction | Destination::Clone => return root,
            Destination::Archive => div().id("business-sessions-scroll")
                .size_full().smooth_y(window, cx, Some(&self.sessions_scroll))
                .p_3().child(self.sessions.clone()).into_any_element(),
            Destination::Usage => self.usage.clone().into_any_element(),
            Destination::Plugins => self.plugins.clone().into_any_element(),
            Destination::Creation => self.creation.clone().into_any_element(),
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
