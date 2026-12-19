//! Binds the glass workspace to the existing private G1 owner. No SDK work
//! happens in this adapter; explicit UI intents enter the typed host protocol.
use std::{cell::RefCell, collections::{BTreeMap, BTreeSet}, rc::Rc, time::{Duration, Instant}};

use gpui::{App, Bounds, Entity, Pixels, Point, Window};
use pion_native_dev::{
    agent_client::ReadOnlyPaths,
    agent_wire::{AgentMethod as Method, AgentMode, Incoming},
    conversation_state::{DraftReceipt, SendOutcome, desktop_command_name},
    history_browser::HistoryAction,
    read_only_owner::{OwnerEvent, OwnerState, ReadOnlyOwner},
};
use serde_json::Value;

// The existing model handoff fixture imports these from the workspace.
#[cfg(test)]
use crate::{backend_chat::BackendEvent, composer_view::{BackendComposerAdmission as Admit, BackendPickedFiles}};

mod auth_surface;
mod catalog_navigation;
mod chat_projection;
mod clone_slash;
pub(crate) mod command_reading;
mod composer_media;
mod display_recovery;
mod draft_sync;
mod history;
mod history_bottom;
mod keyword;
mod markdown_links;
mod model_handoff;
mod model_runtime;
mod organizer_projection;
mod owner_pump;
mod project_picker;
mod queue_interaction;
mod resume;
mod session_menu;
mod settings_commands;
mod sidebar_projection;
mod slash_business;
mod slash_dispatch;
mod slash_modes;
mod status_controls;
mod workbench_host;
mod workbench_navigation;

#[cfg(test)]
mod display_snapshot_recovery_tests;
#[cfg(test)]
mod model_handoff_tests;

use chat_projection::ProjectedChat;
use composer_media::{ReferenceScope, RemovedMedia};
use display_recovery::InteractionRecovery;
use history::{HistoryNavigation, PageGuard};
use model_handoff::DraftAuthorityRenewal;
use organizer_projection::SidebarOrganizer;
use queue_interaction::{QueueActions, QueueEditCapture};
use slash_business::{CommandIntent, CommandView};
use workbench_host::WorkbenchHost;
use workbench_navigation::WorkbenchNavigation;

use crate::{
    backend_auth::{BackendAuth, TextChallenge},
    backend_chat::{BackendChat, QueueRemoveTarget, QueueThumbnails, Selection, TrustStatus},
    backend_commands::{BackendCommands, CommandNavigation, CommandPane},
    backend_drafts::{BackendDrafts, SendAck},
    backend_media::{BackendMedia, MediaContext},
    backend_models::{BackendModels, ModelAction, ModelSearchKind},
    backend_references::BackendReferences,
    backend_interactions::{InlineReferenceAction, InteractionKind, InteractionPanel, InteractionRequest,
        InteractionSnapshotReceipt, WorkspaceAction, WorkspaceRequest},
    chat_view::{HistoryEdge, HistoryPlacement, tool_group_view},
    composer_view::{BackendComposerEvent, BackendPasteTarget, MainView},
    draft_catalog::DraftCatalog,
    draft_media::DraftMedia,
    media_dialog::{MediaDialog, MediaDialogRequest},
    reading_session::ReadingSession,
    sidebar::{SidebarView, pending_navigation::{PendingJump, PendingRow}},
};

pub struct Startup {
    owner: Rc<RefCell<ReadOnlyOwner>>,
    paths: ReadOnlyPaths,
    chat: BackendChat,
}
impl Startup {
    pub(crate) fn terminal(&self, cx: &mut App) -> Entity<crate::terminal_pane::TerminalPane> {
        gpui::AppContext::new(cx, |cx| crate::terminal_pane::TerminalPane::new(self.chat.epoch(), self.chat.interactive(), cx))
    }
    pub fn new(owner: Rc<RefCell<ReadOnlyOwner>>, paths: ReadOnlyPaths, cwd: Option<String>) -> Result<Self, &'static str> {
        let chat = match cwd {
            Some(cwd) => BackendChat::new(owner.clone(), cwd)?,
            None => BackendChat::discovering(owner.clone())?,
        };
        Ok(Self { chat, owner, paths })
    }
    pub fn attach(mut self, panel: Entity<InteractionPanel>, media_dialog: Entity<MediaDialog<Selection>>, auth_panel: Entity<InteractionPanel>,
        terminal: Entity<crate::terminal_pane::TerminalPane>, cx: &mut App) -> Workspace {
        let executor = cx.background_executor().clone();
        let owner = self.owner.clone();
        self.chat.set_history_async_executor(move |task| {
            let wake = owner.borrow().history_wake_notifier();
            executor.spawn(async move {
                task.await;
                if let Some(wake) = wake { wake.notify(); }
            }).detach();
        });
        let executor = cx.background_executor().clone();
        let owner = self.owner.clone();
        self.chat.set_history_executor(move |job| {
            let wake = owner.borrow().history_wake_notifier();
            executor.spawn(async move {
                job();
                if let Some(wake) = wake { wake.notify(); }
            }).detach();
        });
        panel.update(cx, |view, _| view.set_tickets(self.chat.tickets()));
        let children = crate::child_sessions::ChildSessions::new(self.chat.epoch(), self.chat.tickets());
        let reading = ReadingSession::new(self.chat.epoch(), self.owner.clone(), self.chat.tickets());
        let drafts = BackendDrafts::new(self.chat.epoch());
        let draft_catalog = DraftCatalog::new(self.chat.epoch(), self.chat.cwd().to_owned());
        let media = BackendMedia::new(self.chat.epoch());
        let thumbnails = BackendMedia::new(self.chat.epoch());
        let references = BackendReferences::new(self.owner.clone(), self.chat.tickets());
        let commands = BackendCommands::new(self.owner.clone(), self.chat.tickets());
        let slash_modes = slash_modes::SlashModes::new(self.chat.tickets());
        let models = BackendModels::new(self.owner.clone(), self.chat.tickets());
        let auth = BackendAuth::new(self.owner.clone(), self.chat.tickets());
        let sidebar_organizer = SidebarOrganizer::load(&self.paths.user_data, if self.chat.has_workspace() { self.chat.cwd() } else { "" });
        Workspace { terminal, children, sidebar_organizer, session_menu: None, owner: self.owner, paths: Some(self.paths), chat: self.chat, panel, reading, drafts, draft_catalog,
            workbench: WorkbenchHost::default(), workbench_navigation: WorkbenchNavigation::default(), clone_drawer: None,
            project_picker: Default::default(), published_catalog_revision: 0,
            pending_sidebar_open: None, home_prepared: None,
            markdown_flight: None, markdown_notice: None,
            tool_image_intents: Default::default(), tool_image_display: BTreeMap::new(),
            auth, auth_panel, auth_revision: 0, auth_notice: None, auth_surface: false, displayed_auth_text: None,
            media, thumbnails, rich_paste: None, references, reference_scope: None, reference_media: None, reference_generation: 0, reference_surface: false,
            reference_cancelled: false, reference_request: None, reference_notice: None,
            media_dialog, preview: None, removed: None, models, model_scope: None, model_recovery: None, model_command: None, draft_authority_renewal: None, commands, command_draft: None, command_intents: BTreeMap::new(), desktop_review: None, slash_modes,
            resume_picker: Default::default(),
            keyword: None, command_notice: None, command_reading_visibility: None, pending_command_pane: None, recovered_drafts: None, consumed_drafts: BTreeSet::new(), discarded_drafts: BTreeMap::new(), draft_debounce: BTreeMap::new(),
            snapshots: BTreeMap::new(), interaction_recovery: InteractionRecovery::default(), cached_display_dirty: 0, pending_jump: None, unread: Default::default(), unread_selection: None, footer_latest: None, favorites: Default::default(), panel_scope: None, queue_projected: false, queue_actions: QueueActions::default(),
            queue_thumbnails: QueueThumbnails::default(), queue_input_blocked: false, queue_error: None, queue_edit_capture: None, notice: None,
            projected_draft_routes: BTreeSet::new(), accepted_drafts: Vec::new(),
            active: true, dirty: true, page: BTreeMap::new(), placement: None, history_navigation: HistoryNavigation::default(),
            layout_port: Default::default(), show_duration: true, show_cost: true, display_metadata: None, display_preferences: Default::default(), projected_chat: None }
    }
}

fn empty_draft(draft: &DraftReceipt) -> bool {
    draft.text.is_empty() && draft.attachment_ids.is_empty() && draft.reference_ids.is_empty()
}

fn plain_quit(draft: &DraftReceipt) -> bool {
    let space = |c: char| c == '\u{feff}' || (c != '\u{85}' && c.is_whitespace());
    draft.text.trim_matches(space).eq_ignore_ascii_case("/quit")
        && draft.attachment_ids.is_empty() && draft.reference_ids.is_empty()
}

#[cfg(test)]
#[test]
fn quit_rejects_arguments_and_media() {
    let mut draft = DraftReceipt { revision: 1, text: "\u{feff}/QUIT \n".into(), attachment_ids: vec![], reference_ids: vec![] };
    assert!(plain_quit(&draft));
    for text in ["/quit now", "/quit\nnow", "/quitter"] {
        draft.text = text.into();
        assert!(!plain_quit(&draft));
    }
    draft.text = "/quit".into();
    draft.attachment_ids.push("image".into());
    assert!(!plain_quit(&draft));
    draft.attachment_ids.clear();
    draft.reference_ids.push("ref".into());
    assert!(!plain_quit(&draft));
}

type PanelScope = (u64, Option<String>);
type Viewport = (Bounds<Pixels>, Point<Pixels>);
struct PageFlight {
    route: String,
    selection: u64,
    viewport: Option<Viewport>,
    placement: HistoryPlacement,
    guard: PageGuard,
}

pub struct Workspace {
    terminal: Entity<crate::terminal_pane::TerminalPane>,
    workbench: WorkbenchHost,
    clone_drawer: Option<clone_slash::DrawerLease>,
    pub(crate) children: crate::child_sessions::ChildSessions,
    sidebar_organizer: SidebarOrganizer,
    session_menu: Option<session_menu::Followup>,
    workbench_navigation: WorkbenchNavigation,
    pub(crate) project_picker: project_picker::ProjectPicker,
    published_catalog_revision: u64,
    home_prepared: Option<u64>,
    pending_sidebar_open: Option<catalog_navigation::PendingSidebarOpen>,
    owner: Rc<RefCell<ReadOnlyOwner>>,
    paths: Option<ReadOnlyPaths>,
    chat: BackendChat,
    panel: Entity<InteractionPanel>,
    reading: ReadingSession,
    drafts: BackendDrafts,
    draft_catalog: DraftCatalog,
    media: BackendMedia,
    thumbnails: BackendMedia,
    rich_paste: Option<BackendPasteTarget>,
    references: BackendReferences,
    reference_scope: Option<ReferenceScope>,
    reference_media: Option<DraftMedia>,
    reference_generation: u64,
    reference_surface: bool,
    reference_cancelled: bool,
    reference_request: Option<(InlineReferenceAction, u64)>,
    reference_notice: Option<&'static str>,
    media_dialog: Entity<MediaDialog<Selection>>,
    preview: Option<MediaDialogRequest<Selection>>,
    removed: Option<RemovedMedia>,
    auth: BackendAuth,
    auth_panel: Entity<InteractionPanel>,
    auth_revision: u64,
    auth_notice: Option<&'static str>,
    auth_surface: bool,
    displayed_auth_text: Option<TextChallenge>,
    models: BackendModels,
    model_scope: Option<Selection>,
    model_recovery: Option<Selection>,
    model_command: Option<CommandIntent>,
    draft_authority_renewal: Option<DraftAuthorityRenewal>,
    commands: BackendCommands,
    command_draft: Option<u64>,
    command_intents: BTreeMap<u64, CommandIntent>,
    desktop_review: Option<(u64, &'static str, CommandIntent)>,
    keyword: Option<keyword::Request>,
    command_notice: Option<String>,
    slash_modes: slash_modes::SlashModes,
    resume_picker: resume::Picker,
    command_reading_visibility: Option<u64>,
    pending_command_pane: Option<(CommandIntent, CommandPane)>,
    recovered_drafts: Option<Vec<String>>,
    consumed_drafts: BTreeSet<String>,
    discarded_drafts: BTreeMap<String, BTreeSet<String>>,
    draft_debounce: BTreeMap<String, (u64, Instant)>,
    snapshots: BTreeMap<u64, InteractionSnapshotReceipt>,
    interaction_recovery: InteractionRecovery,
    cached_display_dirty: u8,
    pending_jump: Option<(u64, u64, PendingJump)>,
    footer_latest: Option<(pion_native_dev::conversation_state::ConversationTarget, Option<crate::chat_view::HistoryReadingGesture>)>,
    unread: crate::sidebar::footer_unread::UnreadSessions,
    unread_selection: Option<(Selection, crate::sidebar::footer_unread::UnreadReceipt, Option<u64>)>,
    favorites: crate::backend_favorites::Favorites,
    panel_scope: Option<PanelScope>,
    queue_projected: bool,
    queue_actions: QueueActions<QueueRemoveTarget>,
    queue_thumbnails: QueueThumbnails,
    queue_input_blocked: bool,
    queue_error: Option<&'static str>,
    queue_edit_capture: Option<QueueEditCapture>,
    projected_chat: Option<ProjectedChat>,
    notice: Option<&'static str>,
    projected_draft_routes: BTreeSet<String>,
    accepted_drafts: Vec<(String, DraftReceipt)>,
    active: bool,
    dirty: bool,
    page: BTreeMap<u64, PageFlight>,
    placement: Option<PageFlight>,
    history_navigation: HistoryNavigation,
    pub(crate) layout_port: crate::dock_host::LayoutPort,
    show_duration: bool,
    show_cost: bool,
    display_metadata: Option<pion_native_dev::p7_display::Metadata>,
    display_preferences: pion_native_dev::p7_display::Preferences,
    tool_image_intents: tool_group_view::ImageIntents,
    // GPUI image identity survives unrelated publications of a ready preview.
    tool_image_display: BTreeMap<u64, Option<std::sync::Arc<gpui::RenderImage>>>,
    markdown_flight: Option<markdown_links::Flight>,
    markdown_notice: Option<(crate::chat_view::MarkdownLinkScope, &'static str)>,
}

impl Workspace {
    pub(crate) fn run_clock_second(&self) -> Option<u64> {
        if !self.show_duration { return None; }
        crate::run_metrics::live_second(self.chat.metrics()?)
    }

    pub(crate) fn run_summary(&self, palette: crate::theme::NativePalette) -> crate::run_metrics::Summary {
        crate::run_metrics::Summary { sample: self.chat.metrics().cloned(), context: self.chat.occupancy(),
            cost: self.show_cost, duration: self.show_duration, palette }
    }

    pub(crate) fn chat_route(&self) -> Option<&str> { self.chat.route() }

    pub(crate) fn attach_history_wake(&self) -> Option<pion_native_dev::agent_client::HistoryWakeReceiver> {
        self.owner.borrow_mut().attach_history_wake()
    }

    pub fn initialize_sidebar(&mut self, sidebar: &Entity<SidebarView>, cx: &mut App) {
        sidebar.update(cx, |view, _| {
            view.start_in_sessions();
            view.set_backend_scope(if self.chat.has_workspace() { self.chat.cwd() } else { "" });
            view.set_backend_interactive(false);
        });
        self.published_catalog_revision = 0;
        self.sync_sidebar_organizer(sidebar, cx);
    }

    pub fn set_active(&mut self, active: bool, cx: &mut App) -> bool {
        if active == self.active { return false; }
        if !active { self.cancel_keyword(); }
        self.active = active;
        if !active {
            self.pending_sidebar_open = None;
            self.retire_session_menu();
            self.retire_recovery_display(cx);
            self.set_auth_surface(false, cx);
            self.retire_inline_references(cx);
            self.retire_queue_actions();
            self.reading.retire(&mut self.chat);
            self.media.retire();
            self.removed = None;
            self.retire_command_display();
        }
        self.placement = None;
        if let Err(reason) = self.chat.set_active(active) { self.notice = Some(reason); }
        self.update_panel(cx);
        self.dirty = true;
        true
    }

    /// A sidebar click is an intent. Metadata responses may select a first row
    /// but never dispatch a Send, approval or other write.
    /// The interactive home page requests the same SDK preparation as a row
    /// click or New. Repainting, policy replies and failed starts never rearm it.
    pub(crate) fn prepare_home(&mut self, cx: &mut App) {
        let revision = self.chat.selection_revision();
        if self.home_prepared == Some(revision) || !self.active || !self.chat.interactive()
            || !self.chat.listed() || self.owner.borrow().state() != OwnerState::Ready
            || self.pending_sidebar_open.is_some() || self.catalog_navigation_pending()
            || self.workbench_destination_pending() || self.pending_jump.is_some() { return; }
        self.home_prepared = Some(revision);
        if self.chat.selection().is_some() {
            self.chat.prepare_selected_session();
        } else if let Some(id) = pion_native_dev::draft_persistence::new_local_id() {
            let route = format!("local-draft:{id}");
            self.select_new_draft(&route, cx);
            if self.chat.route() == Some(&route) {
                self.recovered_drafts.get_or_insert_with(Vec::new).push(route);
                self.home_prepared = Some(self.chat.selection_revision());
            }
        }
    }

    pub fn select(&mut self, requested: Option<&str>, cx: &mut App) {
        self.retire_session_menu();
        let _ = self.select_intent(requested, false, true, cx);
    }

    pub(crate) fn select_new_draft(&mut self, route: &str, cx: &mut App) {
        self.children.select(None);
        self.retire_session_menu();
        let _ = self.select_intent(Some(route), true, true, cx);
    }

    fn local_draft_discarded(&self, cwd: &str, route: &str) -> bool {
        self.discarded_drafts.get(cwd).is_some_and(|routes| routes.contains(route))
    }

    fn select_intent(&mut self, requested: Option<&str>, new_draft: bool, resume: bool, cx: &mut App) -> bool {
        if requested.is_some_and(|route| self.local_draft_discarded(self.chat.cwd(), route)
            || self.drafts.discarding(self.chat.cwd(), route)) {
            self.workbench_notice("草稿已删除或正在删除。");
            return false;
        }
        self.unread_selection = None;
        let history_floor = self.chat.tickets().get();
        self.notice = None;
        self.retire_inline_references(cx);
        if self.chat.route() != requested {
            self.retire_recovery_display(cx);
            self.retire_queue_actions();
            self.reading.retire(&mut self.chat);
            self.media.retire();
            self.removed = None;
            self.retire_command_display();
        }
        let result = match requested {
            Some(route) if new_draft || resume && self.chat.is_unallocated_route(route) => self.chat.select_new_draft(route),
            Some(route) if self.chat.is_unallocated_route(route) => self.chat.select_draft(route),
            Some(route) if resume => self.chat.open_session_row(route),
            Some(route) => self.chat.select(route),
            None => self.chat.clear_selection(),
        };
        if let Err(reason) = result { self.notice = Some(reason); }
        else if let Some(selection) = self.chat.selection()
            .filter(|selection| requested == Some(selection.route.as_str())).cloned()
            && let Some(receipt) = selection.target.session_path.as_deref().and_then(|path|
                self.unread.receipt_for(&selection.target.cwd, path, selection.target.session_id.as_deref()))
            && let Ok(ticket) = self.chat.unread_history_ticket(history_floor)
        {
            self.unread_selection = Some((selection, receipt, ticket));
        }
        self.update_panel(cx);
        self.dirty = true;
        result.is_ok()
    }

    pub fn composer(&mut self, event: &BackendComposerEvent, content: &Entity<MainView>, sidebar: &Entity<SidebarView>,
        window: &mut Window, cx: &mut App,
    ) -> Option<()> {
        self.notice = None;
        self.command_notice = None;
        match event {
            BackendComposerEvent::Command { route, draft } if desktop_command_name(&draft.text) == Some("quit") => {
                if !self.active || !window.is_visible() || !window.is_window_active()
                    || self.chat.route() != Some(route)
                    || content.read(cx).backend_draft_receipt(route, cx).as_ref() != Some(draft) { return None; }
                if plain_quit(draft) { return Some(()); }
                self.command_notice = Some("用法：/quit（无需参数或附件）。草稿已保留。".into());
            }
            BackendComposerEvent::Send { route, draft, queue } => {
                if self.chat.route() != Some(route)
                    || content.read(cx).backend_draft_receipt(route, cx).as_ref() != Some(draft) { return None; }
                let mode = self.chat.current_mode()?;
                let result = if let Some(s) = self.chat.selection().filter(|s| BackendDrafts::scope(s).is_some()).cloned() {
                    let chat = &mut self.chat;
                    self.drafts.send(&s, draft, || chat.submit(route, draft.clone(), mode, *queue))
                } else { Err("missing draft identity") };
                if result.is_ok() {
                    if !queue && let Some(offer) = self.history_bottom_offer(content.read(cx)) {
                        self.return_to_history_bottom(&offer, content, cx);
                    }
                    self.retire_inline_references(cx);
                    self.retire_model_display();
                    self.model_recovery = None;
                } else {
                    self.notice = Some(if !self.chat.trusted() {
                        "项目尚未获得信任 · 草稿已保留"
                    } else if !self.chat.policy_ready() {
                        "权限策略尚未就绪 · 草稿已保留"
                    } else if self.chat.selection().is_some_and(|s| !self.drafts.can_send(s, draft)) {
                        "发送状态待确认 · 草稿已保留"
                    } else {
                        "当前发送请求未提交 · 草稿已保留"
                    });
                }
            }
            BackendComposerEvent::Command { route, draft } => self.command(route, draft, content, sidebar, window, cx),
            BackendComposerEvent::Stop { route } => {
                if self.chat.route() != Some(route) { return None; }
                if self.chat.stop().is_err() { self.notice = Some("无法停止本轮。"); }
            }
        }
        self.recheck_queue_actions();
        self.dirty = true;
        None
    }

    fn retire_model_display(&mut self) {
        self.model_command = None;
        self.models.retire_display();
        self.dirty |= self.model_scope.take().is_some();
    }

    fn retire_selection_display(&mut self, cx: &mut App) {
        self.retire_inline_references(cx);
        self.retire_queue_actions();
        self.reading.retire(&mut self.chat);
        self.reset_history_navigation();
        self.placement = None;
        self.media.retire();
        self.removed = None;
        self.retire_command_display();
        self.notice = None;
    }

    fn sync_selection_hold(&mut self) {
        // Only an actual history-writing transaction retains this barrier.
        // Pure selection, model/command RPCs and parked journal work keep their
        // own captured owners and never pin another conversation's selector.
        self.chat.set_draft_transaction_hold(false);
    }

    fn open_picker(&mut self, navigation: CommandNavigation, route: &str, content: &Entity<MainView>,
        cx: &mut App,
    ) -> Result<(), &'static str> {
        let selection = self.model_selection().filter(|s| s.route == route
            && content.read(cx).active_backend_media_route(cx) == Some(route))
            .cloned().ok_or("当前暂不可打开此面板，草稿已保留。")?;
        self.model_command = None;
        self.observe_models();
        let result = self.models.open(&selection, navigation);
        if result.is_ok() && self.models.search().is_some() {
            // Adopt each admitted opening, including reopening the same picker after a fold.
            content.update(cx, |view, cx| { view.show_model_picker_page(route, cx); });
        }
        // A local pre-dispatch error can still leave a picker with a Refresh action.
        self.model_scope = (result.is_ok() || self.models.controls().is_some()).then_some(selection);
        self.sync_selection_hold();
        self.dirty = true;
        result
    }

    fn interaction_source_current(&self, admitted: bool, epoch: u64, selection: u64) -> bool {
        admitted && self.chat.panel_active() && self.chat.epoch() == epoch && self.chat.selection_revision() == selection
    }

    pub fn interaction(&mut self, request: &InteractionRequest, admitted: bool, cx: &mut App) {
        let current = self.interaction_source_current(admitted, request.connection_epoch, request.selection)
            && self.panel.read(cx).admits(request);
        if !current || self.owner.borrow_mut().request(request.method, request.params.clone(), request.ticket).is_err() {
            self.panel.update(cx, |view, cx| view.rejected(request.ticket, cx));
        }
    }

    pub fn action(&mut self, request: &WorkspaceRequest, content: &Entity<MainView>, window: &mut Window, cx: &mut App) {
        if request.action.is_auth() {
            self.auth_action(request, window, cx);
            return;
        }
        if !self.active || request.revision != self.chat.selection_revision() { return; }
        if let WorkspaceAction::Resume(token, action) = request.action {
            self.resume_drawer_action(token, action, content, window, cx);
            return;
        }
        if request.action.is_queue() {
            self.queue_action(request, content, window, cx);
            return;
        }
        if let WorkspaceAction::DesktopDecision(token, accept, _) = request.action {
            self.desktop_decision(token, accept, content, window, cx);
            return;
        }

        self.command_notice = None;
        let result = match request.action {
            WorkspaceAction::RetrySessions if self.chat.can_retry_list() => self.chat.refresh_list(),
            WorkspaceAction::RetrySessions => return,
            WorkspaceAction::RetryHistory | WorkspaceAction::EarlierHistory | WorkspaceAction::LaterHistory
                => self.page_history(request.action, content, cx),
            WorkspaceAction::RefreshGates => self.chat.refresh_gates().map(|_| 0),
            WorkspaceAction::RetryDraftStart => self.chat.retry_draft_start().map(|_| 0),
            WorkspaceAction::RetryDraft => {
                // A failed rewind draft load keeps the original editor frozen.
                // Its media-input gate cannot authorize this journal read retry.
                self.chat.selection().filter(|_| self.chat.draft_selection_ready())
                    .and_then(|s| content.update(cx, |view, cx| view.completed_backend_draft_receipt(&s.route, window, cx))
                        .map(|editor| (s, editor)))
                    .ok_or("draft editor unavailable")
                    .and_then(|(s, editor)| self.drafts.retry(s, &editor)).map(|_| 0)
            }
            WorkspaceAction::ApproveTrust => self.chat.approve_trust(),
            WorkspaceAction::DesktopDecision(..)
            | WorkspaceAction::CloneSession(..) => return, // Root owns surface input gates.
            WorkspaceAction::Resume(..) => return,
            WorkspaceAction::QueueMove(..) | WorkspaceAction::QueueRow(..) | WorkspaceAction::RecoverQueueEdit(..) => return,
            WorkspaceAction::OpenAuth | WorkspaceAction::CloseAuth | WorkspaceAction::Auth(..)
            | WorkspaceAction::SubmitAuthText => return,
            WorkspaceAction::OpenModels => {
                let Some(route) = self.model_selection().filter(|s| Some(*s) == self.model_recovery.as_ref())
                    .filter(|_| self.models.controls().is_none()).map(|s| s.route.clone()) else { return; };
                self.open_picker(CommandNavigation::Model { provider_id: None }, &route, content, cx).map(|_| 0)
            }
            WorkspaceAction::Model(token, action) => {
                if self.parked_model_selection().is_none() { self.observe_models(); }
                let allowed = match action {
                    ModelAction::Close => self.model_selection().or_else(|| self.parked_model_selection()),
                    ModelAction::Refresh => self.model_selection().filter(|_| !self.models.pending()),
                    ModelAction::Choose(_) | ModelAction::Current(_) => self.model_action_selection(),
                };
                let selection = allowed.filter(|s| Some(*s) == self.model_scope.as_ref()
                    && content.read(cx).active_backend_media_route(cx) == Some(s.route.as_str())).cloned();
                let opening = self.models.search();
                let result = selection.as_ref().ok_or("model controls retired")
                    .and_then(|s| self.models.act(s, token, action));
                if result.is_ok() && matches!(action, ModelAction::Choose(_) | ModelAction::Current(_))
                    && let (Some(opening), Some(selection)) = (opening, selection.as_ref())
                    && opening.kind == ModelSearchKind::Model
                {
                    content.update(cx, |view, cx| view.park_model_choice_focus(&selection.route, opening, window, cx));
                }
                if result.is_ok() && action == ModelAction::Close {
                    self.model_command = None;
                    self.model_scope = None;
                }
                self.sync_selection_hold();
                result.map(|_| 0)
            }
        };
        self.notice = result.err().and_then(|_| match request.action {
            WorkspaceAction::Model(..) => None, // The picker owns its error and Refresh entry.
            WorkspaceAction::OpenModels => Some("无法打开模型选择器。"),
            _ => Some("无法执行此操作。"),
        });
        self.recheck_queue_actions();
        self.dirty = true;
    }

    fn page_history(&mut self, action: WorkspaceAction, content: &Entity<MainView>, cx: &App) -> Result<u64, &'static str> {
        let route = self.chat.route().ok_or("no history route")?.to_owned();
        let selection = self.chat.selection_revision();
        self.reading.cancel_restore(&mut self.chat);
        let browser = self.chat.history().ok_or("no history browser")?;
        if browser.pending() || self.placement.is_some() { return Err("history request pending"); }
        let view = content.read(cx);
        let viewport = view.history_viewport(&route);
        let (action, placement) = match action {
            WorkspaceAction::EarlierHistory | WorkspaceAction::LaterHistory => {
                let earlier = action == WorkspaceAction::EarlierHistory;
                let (edge, overlap, page, entry) = if earlier {
                    (HistoryEdge::Top, HistoryAction::ScrollOlder, HistoryAction::Older, HistoryPlacement::Bottom)
                } else {
                    (HistoryEdge::Bottom, HistoryAction::ScrollNewer, HistoryAction::Newer, HistoryPlacement::Top)
                };
                match view.history_anchor(&route, edge).filter(|(id, _)| self.chat.can_overlap_history(&overlap, id)) {
                    Some((entry_id, relative_y)) => (overlap, HistoryPlacement::Preserve { entry_id, relative_y }),
                    None => (page, entry),
                }
            }
            WorkspaceAction::RetryHistory => (HistoryAction::Latest, HistoryPlacement::Bottom),
            _ => return Err("not a history action"),
        };
        let anchor = match &placement {
            HistoryPlacement::Preserve { entry_id, .. } => Some(entry_id.as_str()),
            _ => None,
        };
        let ticket = self.chat.read_history(action, anchor)?;
        self.history_navigation.index_attempt = None;
        self.page.insert(ticket, PageFlight { route, selection, viewport, placement, guard: PageGuard::Explicit });
        Ok(ticket)
    }

    /// Retire the UI immediately. Only outstanding sidebar edits need another
    /// pump turn before retiring the connection; closing starts no draft work.
    pub fn begin_close(&mut self, cx: &mut App) -> bool {
        self.pending_sidebar_open = None;
        self.retire_session_menu();
        self.retire_inline_references(cx);
        self.media.retire();
        self.draft_catalog.retire();
        self.chat.catalog.retire();
        self.chat.retire_catalog_open(false);
        self.reading.retire(&mut self.chat);
        self.retire_command_display();
        // Window retirement covers every captured display; the original owner
        // still drains all root flights and Copy acknowledgements.
        self.commands.retire_display();
        self.auth.hide();
        self.poll_sidebar_close(cx)
    }

    fn update_panel(&mut self, cx: &mut App) {
        let path = self.chat.session_path().map(str::to_owned);
        let epoch = self.chat.epoch();
        let selection = self.chat.selection_revision();
        let active = self.chat.panel_active();
        self.panel.update(cx, |view, cx| view.set_scope(self.chat.cwd().into(), path.clone(), epoch, selection, active, cx));
        let scope = active.then_some((selection, path));
        if scope == self.panel_scope { return; }
        self.queue_projected = false;
        self.retire_queue_actions();
        self.panel_scope = scope;
    }

    fn seed_pending_navigation(&mut self, cx: &mut App) {
        self.interaction_recovery.synchronize(self.chat.epoch());
        self.interaction_recovery.invalidate(self.chat.epoch(), 2 | 4);
        self.advance_interaction_recovery(cx);
    }

    fn panel_event(&mut self, event: OwnerEvent, cx: &mut App) {
        // Prime the existing owner-wide snapshots once, even with no selected
        // route or when Chat is hidden. The footer performs no reads.
        if matches!(event, OwnerEvent::Ready { epoch } if epoch == self.chat.epoch()) {
            self.seed_pending_navigation(cx);
        }
        match &event {
            OwnerEvent::Response(response) if self.snapshots.contains_key(&response.ticket) =>
                self.interaction_recovery.settled(response.ticket),
            OwnerEvent::Rejected { ticket } if self.snapshots.contains_key(ticket) =>
                self.interaction_recovery.settled(*ticket),
            OwnerEvent::Closed { epoch } => self.interaction_recovery.retire(*epoch),
            _ => {},
        }
        if let OwnerEvent::Domain(Incoming::Event { connection_epoch, channel, value, .. }) = &event
            && *connection_epoch == self.chat.epoch() && channel == "pion:agent-unread-sessions"
        {
            self.unread.observe_at(value, self.chat.tickets().get());
            // A newer completion can extend the selected prefix while history is still in flight.
            if self.unread_selection.as_ref().is_some_and(|(_, receipt, _)| !self.unread.can_read(receipt)) {
                self.unread_selection = None;
            }
            self.dirty = true;
            return;
        }
        if matches!(event, OwnerEvent::Closed { epoch } if epoch == self.chat.epoch()) {
            self.unread = Default::default();
            self.unread_selection = None;
        }
        self.panel.update(cx, |view, cx| match event {
            OwnerEvent::Domain(Incoming::Event { connection_epoch, channel, value, .. }) => match channel.as_str() {
                "pion:tool-permission-requests" => view.update_permissions(connection_epoch, &value, cx),
                "pion:extension-ui-requests" => view.update_questions(connection_epoch, &value, cx),
                _ => {},
            },
            OwnerEvent::Response(response) => {
                if let Some(receipt) = self.snapshots.remove(&response.ticket) {
                    if let Ok(value) = response.result { view.apply_snapshot(&receipt, &value, cx); }
                } else { view.receive(&response, cx); }
            }
            OwnerEvent::Rejected { ticket } => {
                if self.snapshots.remove(&ticket).is_none() { view.rejected(ticket, cx); }
            }
            OwnerEvent::Closed { epoch } => { self.snapshots.clear(); view.owner_closed(epoch, cx); }
            _ => {},
        });
    }
}
