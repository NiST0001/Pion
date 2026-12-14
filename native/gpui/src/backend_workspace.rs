//! Binds the glass workspace to the existing private G1 owner. No SDK work
//! happens in this adapter; explicit UI intents enter the typed host protocol.
use std::{cell::RefCell, collections::{BTreeMap, BTreeSet}, rc::Rc, time::{Duration, Instant}};

use gpui::{App, Bounds, Entity, Pixels, Point, Window};
use pion_native_dev::{
    agent_client::ReadOnlyPaths,
    agent_wire::{AgentMethod as Method, AgentMode, Incoming},
    conversation_state::{DraftReceipt, SendOutcome, SendReceipt, desktop_command_name, retired_slash_command, RETIRED_SLASH_NOTICE},
    history_browser::HistoryAction,
    read_only_owner::{OwnerEvent, OwnerState, ReadOnlyOwner},
};
use serde_json::Value;

// The existing model handoff fixture imports these from the workspace.
#[cfg(test)]
use crate::{backend_chat::BackendEvent, composer_view::{BackendComposerAdmission as Admit, BackendPickedFiles}};

mod chat_projection;
mod composer_media;
mod owner_pump;
mod display_recovery;
use display_recovery::InteractionRecovery;
#[cfg(test)]
mod display_snapshot_recovery_tests;
mod queue_interaction;
mod history;
mod history_bottom;
mod keyword;
mod workbench_host;
mod markdown_links;
mod workbench_navigation;
mod project_picker;
mod catalog_navigation;
mod session_menu;
mod organizer_projection;
mod resume;
use organizer_projection::SidebarOrganizer;
use workbench_host::WorkbenchHost;
use workbench_navigation::WorkbenchNavigation;
mod slash_business;
mod settings_commands;
pub(crate) mod command_reading;
mod slash_modes;
mod status_controls;
mod model_runtime;
#[cfg(test)]
mod model_handoff_tests;
mod clone_slash;
use chat_projection::ProjectedChat;
use composer_media::{ReferenceScope, RemovedMedia};
use history::{HistoryNavigation, PageGuard};
use queue_interaction::{QueueActions, QueueEditCapture};
use slash_business::{CommandIntent, CommandView};

use crate::{
    backend_auth::{AuthAction, BackendAuth, TextChallenge},
    backend_chat::{BackendChat, QueueRemoveTarget, Selection, TrustStatus},
    backend_commands::{BackendCommands, CommandNavigation, CommandOutcome, CommandPane, CommandSubmission},
    backend_drafts::{BackendDrafts, DraftEvent, SendAck},
    backend_media::{BackendMedia, MediaContext},
    backend_models::{BackendModels, ModelAction, ModelSearchKind},
    backend_references::BackendReferences,
    backend_interactions::{InlineReferenceAction, InteractionKind, InteractionPanel, InteractionRequest,
        InteractionSnapshotReceipt, WorkspaceAction, WorkspaceControls, WorkspaceRequest},
    chat_view::{HistoryEdge, HistoryPlacement, tool_group_view},
    composer_view::{BackendComposerEvent, BackendPasteTarget, MainView},
    draft_catalog::DraftCatalog,
    draft_media::DraftMedia,
    media_dialog::{MediaDialog, MediaDialogRequest},
    reading_session::ReadingSession,
    sidebar::{SidebarView, pending_navigation::{PendingJump, PendingRow}},
};

enum DraftAuthorityRenewal {
    Waiting { bound: Selection, backend: Option<String> },
    Registering { bound: Selection, renewed: Selection, backend: String },
}

pub struct Startup {
    owner: Rc<RefCell<ReadOnlyOwner>>,
    paths: ReadOnlyPaths,
    chat: BackendChat,
}
impl Startup {
    pub(crate) fn terminal(&self, cx: &mut App) -> Entity<crate::terminal_pane::TerminalPane> {
        let configured = self.paths.node_pty_root.is_some() && self.owner.borrow().mode() == AgentMode::Interactive;
        gpui::AppContext::new(cx, |cx| crate::terminal_pane::TerminalPane::new(self.chat.epoch(), configured, cx))
    }
    pub fn new(owner: Rc<RefCell<ReadOnlyOwner>>, paths: ReadOnlyPaths, cwd: Option<String>) -> Result<Self, &'static str> {
        let discover = cwd.is_none();
        let cwd = match cwd {
            Some(cwd) => pion_native_dev::native_paths::normalize_cwd(&cwd).ok_or("invalid workspace directory")?,
            None => "/".into(),
        };
        let mut chat = BackendChat::new(owner.clone(), cwd)?;
        if discover { chat.discover_startup_project(); }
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
        Workspace { terminal, sidebar_organizer, session_menu: None, owner: self.owner, paths: Some(self.paths), chat: self.chat, panel, reading, drafts, draft_catalog,
            workbench: WorkbenchHost::default(), workbench_navigation: WorkbenchNavigation::default(), clone_drawer: None,
            project_picker: Default::default(), project_catalog: Default::default(), published_catalog_revision: 0,
            pending_sidebar_open: None, home_prepared: None,
            markdown_flight: None, markdown_notice: None,
            tool_image_intents: Default::default(), tool_image_display: BTreeMap::new(),
            auth, auth_panel, auth_revision: 0, auth_notice: None, auth_surface: false, displayed_auth_text: None,
            media, thumbnails, rich_paste: None, references, reference_scope: None, reference_media: None, reference_generation: 0, reference_surface: false,
            reference_cancelled: false, reference_request: None, reference_notice: None,
            media_dialog, preview: None, removed: None, models, model_scope: None, model_recovery: None, model_command: None, draft_authority_renewal: None, commands, command_draft: None, command_intents: BTreeMap::new(), desktop_review: None, slash_modes,
            resume_picker: Default::default(),
            keyword: None, command_notice: None, command_reading_visibility: None, pending_command_pane: None, recovered_drafts: None, consumed_drafts: BTreeSet::new(), discarded_drafts: BTreeMap::new(), draft_debounce: BTreeMap::new(),
            snapshots: BTreeMap::new(), interaction_recovery: InteractionRecovery::default(), cached_display_dirty: 0, pending_jump: None, unread: Default::default(), unread_selection: None, footer_latest: None, favorites: Default::default(), favorites_published: None, panel_scope: None, queue_projected: false, queue_actions: QueueActions::default(),
            queue_input_blocked: false, queue_error: None, queue_edit_capture: None, rows: Vec::new(), notice: None,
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
    sidebar_organizer: SidebarOrganizer,
    session_menu: Option<session_menu::Followup>,
    workbench_navigation: WorkbenchNavigation,
    pub(crate) project_picker: project_picker::ProjectPicker,
    project_catalog: crate::project_catalog::CatalogReader,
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
    unread_selection: Option<(Selection, crate::sidebar::footer_unread::UnreadReceipt, u64)>,
    favorites: crate::backend_favorites::Favorites,
    favorites_published: Option<(u64, crate::sidebar::favorites::FavoritesProjection)>,
    panel_scope: Option<PanelScope>,
    queue_projected: bool,
    queue_actions: QueueActions<QueueRemoveTarget>,
    queue_input_blocked: bool,
    queue_error: Option<&'static str>,
    queue_edit_capture: Option<QueueEditCapture>,
    rows: Vec<(String, String)>,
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
    pub(crate) fn run_summary(&self, palette: crate::theme::NativePalette) -> crate::run_metrics::Summary {
        crate::run_metrics::Summary { sample: self.chat.metrics().cloned(), context: self.chat.occupancy(),
            cost: self.show_cost, duration: self.show_duration, palette }
    }

    pub(crate) fn chat_route(&self) -> Option<&str> { self.chat.route() }

    /// The opening observes the existing list handshake, never SDK preparation.
    pub(crate) fn home_loading(&self) -> bool {
        match self.owner.borrow().state() {
            OwnerState::Dormant | OwnerState::Connecting => true,
            OwnerState::Ready => !self.chat.listed() && !self.chat.can_retry_list() && self.chat.error().is_none(),
            _ => false,
        }
    }

    pub(crate) fn attach_history_wake(&self) -> Option<pion_native_dev::agent_client::HistoryWakeReceiver> {
        self.owner.borrow_mut().attach_history_wake()
    }

    pub fn initialize_sidebar(&mut self, sidebar: &Entity<SidebarView>, cx: &mut App) {
        sidebar.update(cx, |view, _| {
            view.start_in_sessions();
            view.set_backend_sessions(if self.chat.has_workspace() { self.chat.cwd() } else { "" }, Vec::new());
            view.set_backend_interactive(false);
        });
        self.favorites_published = None;
        self.published_catalog_revision = 0;
        self.sidebar_organizer.routes_published.set(None);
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
            self.chat.prepare_home_selection();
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
            Some(route) if new_draft => self.chat.select_new_draft(route),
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

    pub(crate) fn retire_command_display(&mut self) {
        self.retire_model_display();
        self.retire_other_command_display();
    }

    fn retire_other_command_display(&mut self) {
        self.desktop_review = None;
        self.retire_resume_drawer();
        self.retire_slash_mode_display();
        if let Some(ticket) = self.command_draft.take() {
            self.commands.retire_display_for(ticket);
        }
        self.command_reading_visibility = None;
        self.pending_command_pane = None;
        self.command_draft = None;
        self.command_notice = None;
    }

    fn command(&mut self, route: &str, draft: &DraftReceipt, content: &Entity<MainView>, sidebar: &Entity<SidebarView>,
        window: &mut Window, cx: &mut App,
    ) {
        if !window.is_visible() || !window.is_window_active() { return; }
        let Some(context) = self.media_context(content, window, cx)
            .filter(|c| c.selection.route == route && &c.draft == draft) else { return; };
        if retired_slash_command(&draft.text) {
            self.command_notice = Some(RETIRED_SLASH_NOTICE.into());
            return;
        }
        let Some(verb) = desktop_command_name(&draft.text) else { return; };
        let space = |c: char| c == '\u{feff}' || (c != '\u{85}' && c.is_whitespace());
        let body = draft.text.trim_start_matches(space).strip_prefix('/').unwrap_or_default();
        let argument = body.trim_end_matches(space).find(space).map_or("", |i| body[i..].trim_matches(space));
        self.retire_resume_drawer();
        self.desktop_review = None;
        if verb == "resume" {
            self.command_notice = if !argument.is_empty() || !draft.attachment_ids.is_empty() || !draft.reference_ids.is_empty() {
                Some("用法：/resume（无需参数或附件）。草稿已保留。".into())
            } else {
                self.open_resume(context, content, window, cx).err().map(str::to_owned)
            };
            return;
        }
        self.pending_command_pane = None;
        self.retire_slash_mode_display();
        self.retire_inline_references(cx);
        let local = match verb {
            "queue" if argument.is_empty() && draft.attachment_ids.is_empty() && draft.reference_ids.is_empty() => {
                content.update(cx, |view, cx| view.toggle_queue(window, cx));
                Ok("")
            }
            "queue" => Err("用法：/queue（无需参数或附件）。草稿已保留。"),
            "keyword" => self.start_keyword(argument, draft),
            "new" if argument.is_empty() => {
                if sidebar.update(cx, |view, cx| view.create_project_draft(window, cx)) { Ok("") }
                else { Err("当前项目暂不可新建会话。") }
            }
            "plan" | "yolo" => {
                self.mode_command(verb, argument, context.selection, draft, content, window, cx);
                return;
            }
            "new" => Err("此命令无需参数，草稿已保留。"),
            _ => {
                if let Some((token, warning)) = self.commands.review(&draft.text) {
                    self.desktop_review = Some((token, warning, CommandIntent {
                        selection: context.selection, draft: draft.clone(), view: CommandView::capture(content, window),
                        origin: slash_business::CommandOrigin::Composer,
                    }));
                    content.update(cx, |view, cx| view.open_command_drawer(route, cx));
                    self.dirty = true;
                    return;
                }
                match self.submit_slash_business(&draft.text, context.selection,
                    CommandView::capture(content, window), draft.clone(), cx) {
                    CommandSubmission::Pending(_) if matches!(verb, "changelog" | "debug" | "session" | "hotkeys" | "tree" | "scoped-models") => {
                        self.command_reading_visibility = Some(self.media_dialog.read(cx).reading_generation());
                    }
                    CommandSubmission::Pending(_) => {}
                    CommandSubmission::Blocked(notice) => self.command_notice = Some(notice.into()),
                    CommandSubmission::NotCommand => {}, // Never falls through to chat.
                }
                return;
            }
        };
        match local {
            Ok(text) => {
                content.update(cx, |view, cx| view.clear_backend_command(route, draft, window, cx));
                self.command_notice = (!text.is_empty()).then(|| text.to_owned());
            }
            Err(text) => self.command_notice = Some(text.into()),
        }
    }

    fn finish_command(&mut self, intent: CommandIntent, displayed: bool, outcome: CommandOutcome, content: &Entity<MainView>, window: &mut Window, cx: &mut App) {
        if !displayed {
            if matches!(&intent.origin, slash_business::CommandOrigin::Composer)
                && matches!(&outcome, CommandOutcome::Name(_) | CommandOutcome::Renamed) {
                content.update(cx, |view, cx| view.clear_backend_command(&intent.selection.route, &intent.draft, window, cx));
            }
            if matches!(&outcome, CommandOutcome::Renamed) {
                let _ = self.chat.refresh_list();
                self.refresh_workbench(cx);
            }
            return;
        }
        let original = Some(intent);
        if original.as_ref().is_some_and(|intent| matches!(&intent.origin, slash_business::CommandOrigin::Settings(_))) {
            self.command_reading_visibility = None;
            if matches!(&outcome, CommandOutcome::Renamed) {
                let _ = self.chat.refresh_list();
                self.refresh_workbench(cx);
            }
            self.command_notice = command_reading::outcome_notice(&outcome);
            return;
        }
        let reading_current = self.command_reading_visibility.take() == Some(self.media_dialog.read(cx).reading_generation());
        let outcome = match outcome {
            outcome @ (CommandOutcome::Desktop(..) | CommandOutcome::Debug(_) | CommandOutcome::Hotkeys | CommandOutcome::Session(_)) => {
                self.command_notice = None;
                if let Some(intent) = original.filter(|_| reading_current) {
                    let (title, text) = match outcome {
                        CommandOutcome::Desktop(verb, text) => {
                            if verb == "import" {
                                self.refresh_project_catalog();
                                let _ = self.chat.refresh_list();
                            }
                            if verb == "tree" && intent.draft.text.split_whitespace().nth(1).is_some() {
                                let _ = self.page_history(WorkspaceAction::RetryHistory, content, cx);
                            }
                            (verb, text)
                        }
                        CommandOutcome::Debug(report) => ("Oneiron 诊断", self.command_diagnostics(&intent.selection, report.as_deref())),
                        CommandOutcome::Hotkeys => ("Oneiron 快捷键", command_reading::HOTKEYS.to_owned()),
                        CommandOutcome::Session(stats) => ("Pi 会话信息", command_reading::session_text(&intent.selection, &stats)),
                        _ => unreachable!(),
                    };
                    let opened = self.media_dialog.update(cx, |view, cx| view.open_reading(
                        intent.selection.clone(), title.into(), text, false, window, cx));
                    if opened {
                        content.update(cx, |view, cx| view.clear_backend_command(&intent.selection.route, &intent.draft, window, cx));
                    } else {
                        self.command_notice = Some("命令窗口暂不可用，草稿已保留。".into());
                    }
                }
                return;
            }
            CommandOutcome::Changelog(log) => {
                if let Some(intent) = original.filter(|_| reading_current)
                {
                    let opened = self.media_dialog.update(cx, |view, cx| view.open_changelog(
                        intent.selection.clone(), log.version, log.markdown, log.truncated, window, cx));
                    if opened {
                        content.update(cx, |view, cx| view.clear_backend_command(&intent.selection.route, &intent.draft, window, cx));
                    }
                    self.command_notice = (!opened).then(|| "更新日志窗口暂不可用，草稿已保留。".into());
                }
                return;
            }
            CommandOutcome::OpenPane(pane) => {
                self.pending_command_pane = original.map(|intent| (intent, pane));
                self.command_notice = None;
                return;
            }
            CommandOutcome::Navigate(navigation) => {
                let Some(intent) = original.filter(|intent| self.chat.selection() == Some(&intent.selection)) else { return; };
                let exact_parameter = matches!(&navigation,
                    CommandNavigation::Model { provider_id: Some(value) } | CommandNavigation::Thinking { level: Some(value) }
                        if !value.is_empty());
                let result = self.open_picker(navigation, &intent.selection.route, content, cx);
                if result.is_ok() {
                    if exact_parameter { self.model_command = Some(intent); }
                    else { content.update(cx, |view, cx| view.clear_backend_command(&intent.selection.route, &intent.draft, window, cx)); }
                }
                self.command_notice = (result.is_err() && self.model_scope.is_none())
                    .then(|| "无法打开选择器。".into());
                return;
            }
            other => other,
        };
        if matches!(&outcome, CommandOutcome::Name(_) | CommandOutcome::Renamed | CommandOutcome::Copied
            | CommandOutcome::Exported(_) | CommandOutcome::Compacted | CommandOutcome::NoReply)
            && let Some(CommandIntent { selection, draft, .. }) = original
        {
            content.update(cx, |view, cx| view.clear_backend_command(&selection.route, &draft, window, cx));
        }
        if matches!(&outcome, CommandOutcome::Renamed) { let _ = self.chat.refresh_list(); }
        self.command_notice = command_reading::outcome_notice(&outcome);
    }

    fn model_selection(&self) -> Option<&Selection> {
        // A confirmed local selection is sufficient for catalog browsing. Do
        // not gate this on draft CAS, trust, mode or an existing SDK backend.
        self.chat.selection().filter(|_| self.active && self.chat.draft_selection_ready())
    }

    fn parked_model_selection(&self) -> Option<&Selection> {
        let Some(DraftAuthorityRenewal::Registering { bound, renewed, .. }) = &self.draft_authority_renewal else { return None; };
        (self.active && self.chat.allocated_draft_registration_pending(renewed)).then_some(bound)
    }

    fn handoff_model_projection(&mut self, from: &Selection, to: &Selection, backend: &str) -> bool {
        let observed = self.observed_model_backend(to).map(str::to_owned);
        if !self.models.handoff_selection(from, to, backend, observed.as_deref()) { return false; }
        if self.model_scope.as_ref() == Some(from) { self.model_scope = Some(to.clone()); }
        if let Some(command) = self.model_command.as_mut().filter(|cmd| &cmd.selection == from) {
            command.selection.clone_from(to);
        }
        true
    }

    fn handoff_send_allocation(&mut self, route: &str, receipt: &SendReceipt, backend: &str) -> Option<String> {
        let bound = self.model_selection().filter(|s| s.route == route && s.revision == receipt.selection)?.clone();
        let original = Selection { target: receipt.target.clone(), ..bound.clone() };
        self.handoff_model_projection(&original, &bound, backend).then(|| backend.to_owned())
    }

    fn settle_send_draft(&mut self, route: &str, receipt: &SendReceipt, outcome: &SendOutcome,
        allocated_backend: Option<&str>, editor: Option<&DraftReceipt>,
    ) -> SendAck {
        let backend = allocated_backend.and_then(|id| self.handoff_send_allocation(route, receipt, id));
        let ack = self.drafts.acknowledge_send(route, receipt, outcome, editor);
        if matches!(ack, SendAck::ClearPending) {
            self.accepted_drafts.push((route.to_owned(), receipt.draft.clone()));
            if receipt.target.session_path.is_none() && let SendOutcome::Accepted(Some(target)) = outcome {
                self.consumed_drafts.insert(route.to_owned());
                self.draft_debounce.remove(route);
                if let Some(bound) = self.chat.selection().filter(|s| s.route == route && s.target == *target).cloned() {
                    self.draft_authority_renewal = Some(DraftAuthorityRenewal::Waiting { bound, backend });
                }
            }
        }
        ack
    }

    fn advance_draft_authority_renewal(&mut self) -> bool {
        match self.draft_authority_renewal.take() {
            Some(DraftAuthorityRenewal::Waiting { bound, backend }) if self.chat.selection() == Some(&bound)
                && self.chat.selection_revision() == bound.revision => {
                if self.models.pending_at(bound.revision) {
                    self.draft_authority_renewal = Some(DraftAuthorityRenewal::Waiting { bound, backend });
                    return false;
                }
                if self.chat.renew_allocated_draft_authority(&bound.route, &bound.target).is_ok()
                    && let Some(backend) = backend
                    && let Some(renewed) = self.chat.selection().filter(|s| *s != &bound).cloned()
                {
                    self.draft_authority_renewal = Some(DraftAuthorityRenewal::Registering { bound, renewed, backend });
                }
                true
            }
            Some(renewal @ DraftAuthorityRenewal::Registering { .. }) => {
                self.draft_authority_renewal = Some(renewal);
                false
            }
            _ => false,
        }
    }

    fn reconcile_draft_authority_renewal(&mut self) {
        let Some(DraftAuthorityRenewal::Registering { bound, renewed, backend }) = &self.draft_authority_renewal else { return; };
        if self.model_selection() == Some(renewed) {
            let (bound, renewed, backend) = (bound.clone(), renewed.clone(), backend.clone());
            self.draft_authority_renewal = None;
            self.handoff_model_projection(&bound, &renewed, &backend);
        } else if self.parked_model_selection().is_none() {
            self.draft_authority_renewal = None;
        }
    }

    fn model_owner_event(&mut self, event: &OwnerEvent, visible: bool) {
        self.reconcile_draft_authority_renewal();
        let parked = visible && self.parked_model_selection().is_some();
        if !parked { self.observe_models(visible); }
        let current = match &self.draft_authority_renewal {
            Some(DraftAuthorityRenewal::Registering { bound, .. }) if parked => Some(bound),
            _ => self.chat.selection().filter(|_| self.active && visible && self.chat.draft_selection_ready()),
        };
        self.models.owner_event(event, current);
    }

    fn model_action_selection(&self) -> Option<&Selection> {
        self.model_selection().filter(|selection| self.models.choice_backend(selection).is_some_and(|backend| {
                self.observed_model_backend(selection).is_none_or(|current| current == backend)
            }))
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
        self.observe_models(true);
        let result = self.models.open(&selection, navigation);
        if result.is_ok() {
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

    pub(super) fn auth_panel(&self) -> &Entity<InteractionPanel> { &self.auth_panel }

    fn auth_ready(&self) -> bool {
        let owner = self.owner.borrow();
        owner.state() == OwnerState::Ready && owner.mode() == AgentMode::Interactive
            && owner.connection_epoch() == self.chat.epoch()
    }

    /// Retire only the UI admission. The global adapter still pumps the same
    /// owner and operation even when this surface is absent.
    pub fn set_auth_surface(&mut self, visible: bool, cx: &mut App) -> bool {
        if self.auth_surface == visible { return false; }
        self.auth_surface = visible;
        self.retire_auth_display(cx);
        true
    }

    pub fn retire_auth_display(&mut self, cx: &mut App) {
        self.auth_revision = self.auth_revision.saturating_add(1);
        self.displayed_auth_text = None;
        self.auth.conceal_device_code();
        self.auth_panel.update(cx, |view, cx| {
            view.clear_auth_text(cx);
            view.set_auth_device_code(None, cx);
            view.set_controls(None, cx);
        });
        self.dirty = true;
    }

    fn sync_auth_device_code(&self, cx: &mut App) {
        let code = if self.auth_surface && self.auth_revision != u64::MAX && self.auth_ready() {
            self.auth.revealed_device_code()
        } else { None };
        self.auth_panel.update(cx, |view, cx| view.set_auth_device_code(code, cx));
    }

    fn current_auth_text(&self) -> Option<TextChallenge> {
        if !self.auth_surface || self.auth_revision == u64::MAX || !self.auth.visible() || !self.auth_ready() {
            return None;
        }
        self.auth.text_challenge()
    }

    fn recheck_auth_text(&mut self, cx: &mut App) -> bool {
        if self.displayed_auth_text.is_some() && self.displayed_auth_text != self.current_auth_text() {
            self.retire_auth_display(cx);
            return true;
        }
        false
    }

    fn auth_action(&mut self, request: &WorkspaceRequest, window: &mut Window, cx: &mut App) {
        if !self.auth_surface || !window.is_visible() || !window.is_window_active()
            || self.auth_revision == u64::MAX || request.revision != self.auth_revision { return; }
        self.auth_notice = match request.action {
            WorkspaceAction::OpenAuth if !self.auth.visible() && self.auth_ready() => {
                self.retire_auth_display(cx);
                self.auth.open().err().map(|_| "暂时无法打开提供商登录管理。")
            }
            WorkspaceAction::CloseAuth if self.auth.visible() => {
                self.clear_auth_provider_hint();
                self.retire_auth_display(cx);
                self.auth.hide();
                None
            }
            WorkspaceAction::SubmitAuthText => {
                let Some(challenge) = self.current_auth_text() else { return; };
                if self.displayed_auth_text.as_ref() != Some(&challenge) { return; }
                // The panel checks its own IME state and gives up the value
                // synchronously; no event or workspace state carries the text.
                let Some(value) = self.auth_panel.update(cx, |view, cx| view.take_auth_text(&challenge, window, cx)) else { return; };
                self.retire_auth_display(cx);
                self.auth.submit_text(&challenge, value).err().map(|_| "登录管理操作未能执行，请核对当前状态。")
            }
            WorkspaceAction::Auth(token, action) if action != AuthAction::Close && self.auth.visible() && self.auth_ready()
                && self.auth.controls().is_some_and(|(_, controls)| controls.iter().any(|(t, a, _)| (*t, *a) == (token, action))) => {
                let result = self.auth.act(token, action);
                self.sync_auth_device_code(cx);
                self.recheck_auth_text(cx);
                result.err().map(|_| "登录管理操作未能执行，请核对当前状态。")
            }
            _ => return,
        };
        self.dirty = true;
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
                if self.parked_model_selection().is_none() { self.observe_models(true); }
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

    fn adopt_draft_event(&mut self, event: DraftEvent, content: &Entity<MainView>, window: &mut Window, visible: bool, cx: &mut App) {
        let update = match event {
            DraftEvent::Restore(update) => update,
            DraftEvent::DiscardLocal { cwd, route, result } => {
                if result.is_err() {
                    self.workbench_notice("草稿删除未确认，已保留侧栏项目。");
                    return;
                }
                let current = self.chat.selection().is_some_and(|s| s.route == route && s.target.cwd == cwd);
                if !self.chat.retire_local_draft(&cwd, &route) { return; }
                self.discarded_drafts.entry(cwd).or_default().insert(route.clone());
                self.draft_debounce.remove(&route);
                content.update(cx, |view, cx| view.discard_backend_draft_editor(&route, window, cx));
                if current {
                    self.retire_inline_references(cx);
                    self.media.retire();
                    self.retire_command_display();
                    self.update_panel(cx);
                }
                self.dirty = true;
                return;
            }
        };
        // A catalog reservation retains the exact original editor until its
        // receipt. An already admitted draft read can still restore there;
        // a changed draft then retires the catalog display intent.
        if !visible || !(self.chat.draft_selection_ready() || self.chat.preserves_catalog_draft())
            || self.chat.selection() != Some(&update.selection) {
            let _ = self.drafts.set_selection(None);
            return;
        }
        let route = &update.selection.route;
        let current = if self.drafts.rewind_frozen(&update.selection) && self.rewind_editor_deferred(cx) { None }
            else { content.update(cx, |view, cx| view.completed_backend_draft_receipt(route, window, cx)) };
        self.drafts.check_rewind_editor(&update.selection, content.read(cx).backend_draft_entity(route, cx), current.as_ref());
        let applied = self.drafts.adopt_editor(&update, current.as_ref(), |text, media| {
            content.update(cx, |view, cx| view.restore_backend_draft(route, &update.captured, text, media, window, cx))
        });
        if applied.is_err() { self.notice = Some("草稿恢复暂停 · 原稿已保留"); }
    }

    fn settle_accepted_drafts(&mut self, content: &Entity<MainView>, window: &mut Window, cx: &mut App) -> bool {
        let before = self.accepted_drafts.len();
        self.accepted_drafts.retain(|(route, sent)| content.update(cx, |view, cx|
            view.accept_backend_draft(route, sent, window, cx)).is_none());
        self.accepted_drafts.len() != before
    }

    fn draft_cycle(&mut self, content: &Entity<MainView>, window: &mut Window, cx: &mut App, exposed: bool) -> bool {
        if !self.chat.interactive() { return false; }
        let mut changed = false;
        let tickets = self.chat.tickets();
        // Chat has already correlated the selection ACK, even if this cycle
        // will not adopt a visible editor. Keep the unconfirmed intent too so
        // cleanup does not race a newly submitted allocation selection.
        let selection = self.chat.selection().map(|s| (s, self.chat.draft_selection_ready()));
        for s in self.drafts.pending_clears() {
            if matches!(&self.draft_authority_renewal, Some(DraftAuthorityRenewal::Waiting { bound, .. })
                if s.route == bound.route && s.target.cwd == bound.target.cwd) { continue; }
            match self.drafts.flush_clear(&mut self.owner.borrow_mut(), &tickets, &s, selection) {
                Ok(Some(_)) => { changed = true; break; }
                Ok(None) => {}
                Err(reason) => { self.drafts.lock_source(&s, reason); changed = true; }
            }
        }
        self.sync_selection_hold();
        // Transaction holds protect editing/selection, while their own ACKed
        // bind or staged rewind load must continue on the normal draft lane.
        let visible = self.chat.selection().filter(|s| exposed && self.chat.draft_selection_ready()
            && BackendDrafts::scope(s).is_some()).cloned();
        if visible.is_some() || !(self.preserve_rewind_draft_selection() || exposed && self.chat.preserves_catalog_draft()) {
            let _ = self.drafts.set_selection(visible.as_ref());
        }
        if let Some(s) = visible.as_ref().filter(|_| !self.drafts.is_pending()) {
            let editor = if self.drafts.rewind_frozen(s) && self.rewind_editor_deferred(cx) { None }
                else { content.update(cx, |view, cx| view.completed_backend_draft_receipt(&s.route, window, cx)) };
            self.drafts.check_rewind_editor(s, content.read(cx).backend_draft_entity(&s.route, cx), editor.as_ref());
            match self.drafts.request_source(&mut self.owner.borrow_mut(), &tickets, s, editor.as_ref()) {
                Ok(Some(_)) => changed = true,
                Ok(None) => {},
                Err(reason) => { self.drafts.lock_source(s, reason); changed = true; }
            }
        }
        for s in self.drafts.sources() {
            let Some(editor) = content.read(cx).backend_draft_receipt(&s.route, cx) else { continue; };
            if !self.drafts.needs_save(&s, &editor) {
                self.draft_debounce.remove(&s.route);
                continue;
            }
            let now = Instant::now();
            let deadline = self.draft_debounce.entry(s.route.clone()).or_insert((0, now));
            if deadline.0 != editor.revision {
                *deadline = (editor.revision, now + Duration::from_millis(280));
                changed = true;
            }
            if now < deadline.1 || self.drafts.is_pending() { continue; }
            let Some(editor) = content.update(cx, |view, cx| view.completed_backend_draft_receipt(&s.route, window, cx)) else { continue; };
            match self.drafts.flush(&mut self.owner.borrow_mut(), &tickets, &s, &editor) {
                Ok(Some(_)) => { changed = true; break; }
                Ok(None) => {},
                Err(reason) => { self.drafts.lock_source(&s, reason); changed = true; }
            }
        }
        changed
    }

    /// Retire the UI immediately. Only outstanding sidebar edits need another
    /// pump turn before retiring the connection; closing starts no draft work.
    pub fn begin_close(&mut self, cx: &mut App) -> bool {
        self.pending_sidebar_open = None;
        self.retire_session_menu();
        self.retire_inline_references(cx);
        self.media.retire();
        self.draft_catalog.retire();
        self.project_catalog.retire();
        self.chat.retire_catalog_open(false);
        self.reading.retire(&mut self.chat);
        self.retire_command_display();
        // Window retirement covers every captured display; the original owner
        // still drains all root flights and Copy acknowledgements.
        self.commands.retire_display();
        self.auth.hide();
        self.poll_sidebar_close(cx)
    }

    pub(crate) fn admits_pending_jump(&self, jump: &PendingJump, cx: &App) -> bool {
        self.owner.borrow().state() == OwnerState::Ready
            && self.chat.interactive()
            && self.panel.read(cx).pending_navigation().current(jump)
    }

    pub(crate) fn request_pending_jump(&mut self, jump: PendingJump, cx: &mut App) {
        if !self.active || self.pending_jump.is_some() || !self.admits_pending_jump(&jump, cx) { return; }
        self.pending_sidebar_open = None;
        self.retire_session_menu();
        let tickets = self.chat.tickets();
        let Some(ticket) = tickets.get().checked_add(1) else { return; };
        tickets.set(ticket);
        let params = serde_json::json!({"kind": jump.kind.wire(), "requestId": jump.request_id,
            "cwd": jump.scope.cwd, "sessionPath": jump.scope.path});
        if self.owner.borrow_mut().request(Method::PendingTarget, params, ticket).is_ok() {
            self.pending_jump = Some((ticket, self.chat.selection_revision(), jump));
        }
    }

    fn pending_jump_receipt(&mut self, event: &OwnerEvent) -> Option<(u64, PendingJump, Result<Value, String>)> {
        let ticket = self.pending_jump.as_ref()?.0;
        let result = match event {
            OwnerEvent::Response(r) if r.ticket == ticket && r.connection_epoch == self.chat.epoch()
                && r.method == Method::PendingTarget => r.result.clone(),
            OwnerEvent::Rejected { ticket: rejected } if *rejected == ticket => Err("not dispatched".into()),
            OwnerEvent::Closed { epoch } if *epoch == self.chat.epoch() => { self.pending_jump = None; return None; }
            _ => return None,
        };
        let (_, selection, jump) = self.pending_jump.take()?;
        Some((selection, jump, result))
    }

    pub fn project_sidebar(&mut self, sidebar: &Entity<SidebarView>, allow_sidebar_intent: bool, cx: &mut App) {
        self.publish_sidebar_patches(sidebar, cx);
        let refresh_enabled = self.chat.interactive() && self.active && self.owner.borrow().state() == OwnerState::Ready;
        if sidebar.update(cx, |view, _| view.take_project_catalog_refresh()) && allow_sidebar_intent && refresh_enabled {
            self.refresh_project_catalog();
        }
        let revision = self.project_catalog.revision();
        let diff = (revision != self.published_catalog_revision).then(|| self.project_catalog.take_diff());
        sidebar.update(cx, |view, cx| {
            let mut changed = view.sync_project_catalog_notice(self.project_catalog.notice(), refresh_enabled);
            if revision != self.published_catalog_revision && let Some(catalog) = self.project_catalog.snapshot() {
                // Initial organizer snapshots only enter with newly discovered
                // branches. Existing display organizers retain their Rc and Store authority.
                let mut organizer_catalog = crate::project_catalog::ProjectCatalog::default();
                if let Some(diff) = &diff && !diff.added_cwds.is_empty() {
                    organizer_catalog.projects.push(crate::project_catalog::CatalogProject {
                        cwd: String::new(), name: String::new(), topology_unavailable: false,
                        branches: diff.added_cwds.iter().map(|cwd| crate::project_catalog::CatalogBranch {
                            cwd: cwd.clone(), name: String::new(), sessions: Vec::new(), unavailable: false,
                        }).collect(),
                    });
                }
                let layouts = self.sidebar_organizer.catalog_layouts(self.chat.epoch(), &organizer_catalog);
                changed |= view.apply_project_catalog(catalog, &layouts, diff.as_ref());
                self.published_catalog_revision = revision;
            }
            if changed { cx.notify(); }
        });
        if !self.chat.has_workspace() { return; }
        let intent = sidebar.update(cx, |view, _| view.take_favorite_intent()).filter(|intent| {
            use crate::sidebar::favorites::FavoriteIntent;
            allow_sidebar_intent && match intent {
                FavoriteIntent::Reload => true,
                FavoriteIntent::Set { route, cwd, path, session_id, .. } => self.chat.registered_session_targets().any(|(r, target)|
                    r == route && target.cwd == *cwd && target.session_path.as_ref() == Some(path)
                        && target.session_id.as_ref() == Some(session_id)),
            }
        });
        if intent.is_some() { self.retire_session_menu(); }
        self.favorites.sync(&mut self.owner.borrow_mut(), &self.chat.tickets(), self.chat.cwd(), intent);
        let catalog_scope_changed = self.sidebar_organizer.catalog_cwd != self.chat.cwd();
        let mut row_targets = None;
        if !catalog_scope_changed {
            let revision = self.chat.route_catalog_revision();
            let favorites = self.favorites.project();
            if revision == u64::MAX || self.favorites_published.as_ref().is_none_or(|(previous, snapshot)|
                *previous != revision || snapshot.cwd != favorites.cwd || snapshot.status != favorites.status
                    || snapshot.writable_snapshot != favorites.writable_snapshot || !Rc::ptr_eq(&snapshot.paths, &favorites.paths))
            {
                sidebar.update(cx, |view, cx| {
                    let targets = self.chat.registered_session_targets()
                        .filter(|(route, _)| !route.starts_with("local-draft:"))
                        .filter_map(|(route, target)| target.session_path.as_ref()
                            .filter(|path| crate::backend_favorites::valid_path(path)).map(|path| (route.to_owned(), path.clone())));
                    if view.project_favorites(favorites.clone(), targets) { cx.notify(); }
                });
                row_targets = Some(self.chat.allocated_local_draft_targets().chain(self.chat.registered_session_targets())
                    .map(|(route, target)| (route.to_owned(), target.clone())).collect());
                self.favorites_published = Some((revision, favorites));
            }
        }
        let ready = self.owner.borrow().state() == OwnerState::Ready;
        let nav = self.panel.read(cx).pending_navigation();
        let mut routes = None;
        let pending = nav.groups().map(|group| {
            let scope = &group.scope;
            let routes = routes.get_or_insert_with(|| self.chat.pending_routes()
                .map(|(cwd, path, route, title)| ((cwd, path), (route, title))).collect::<BTreeMap<_, _>>());
            let target = routes.get(&(scope.cwd.as_str(), scope.path.as_str()));
            PendingRow {
                group: group.clone(),
                jump: nav.jump(group),
                route: target.map(|(route, _)| (*route).into()),
                title: target.map_or_else(|| scope.path.clone(), |(_, title)| (*title).into()),
                unavailable: if !ready || !self.chat.interactive() { " · 连接未就绪" }
                    else if self.pending_jump.is_some() { " · 正在核验" } else { "" },
            }
        }).collect();
        let verified = ready && nav.verified();
        sidebar.update(cx, |view, cx| view.set_pending_rows(pending, verified, cx));
        let unread = if ready { self.unread.summary() } else { None };
        sidebar.update(cx, |view, cx| view.set_session_indicators(unread, self.chat.sidebar_running(), cx));
        let route = self.chat.route();
        let recovered = self.recovered_drafts.take().map(|mut routes| {
            routes.retain(|route| !self.consumed_drafts.contains(route) && self.chat.is_unallocated_route(route)
                && !self.local_draft_discarded(self.chat.cwd(), route));
            routes
        });
        let selection_matches = sidebar.read(cx).matches_backend_selection(route);
        if !catalog_scope_changed && !self.dirty && recovered.is_none() && selection_matches {
            sidebar.update(cx, |view, cx| {
                if view.set_backend_sessions_listed(self.chat.cwd(), self.chat.listed()) { cx.notify(); }
            });
            self.sync_sidebar_organizer(sidebar, cx);
            return;
        }
        // The chat dirty bit also covers streaming and draft changes. Compare
        // borrowed labels before allocating a fresh catalog for the sidebar.
        let rows_changed = catalog_scope_changed || self.chat.sidebar_rows()
            .ne(self.rows.iter().map(|(key, name)| (key.as_str(), name.as_str())));
        let interactive = self.chat.has_workspace() && self.chat.interactive() && self.owner.borrow().state() == OwnerState::Ready;
        if rows_changed || recovered.is_some() || !selection_matches {
            if rows_changed {
                self.rows = self.chat.sidebar_rows().map(|(key, name)| (key.into(), name.into())).collect();
            }
            sidebar.update(cx, |view, cx| {
                if rows_changed { view.set_backend_sessions(self.chat.cwd(), self.rows.clone()); }
                if let Some(recovered) = recovered { view.merge_backend_local_drafts(&recovered); }
                view.set_backend_interactive(interactive);
                view.select_backend_route(route);
                cx.notify();
            });
            if catalog_scope_changed {
                self.sidebar_organizer.catalog_cwd = self.chat.cwd().into();
                self.sidebar_organizer.routes_published.set(None);
                self.favorites_published = None;
            }
        } else {
            sidebar.update(cx, |view, _| view.set_backend_interactive(interactive));
        }
        sidebar.update(cx, |view, cx| {
            if let Some(discarded) = self.discarded_drafts.get(self.chat.cwd())
                && view.remove_backend_local_drafts(self.chat.cwd(), discarded) {
                cx.notify();
            }
            // A successful empty list can leave all labels unchanged. Keep its authority
            // separate from rows and from the independent read-only directory.
            let listed_changed = view.set_backend_sessions_listed(self.chat.cwd(), self.chat.listed());
            let facts = self.chat.sidebar_session_facts().map(|(route, running, mtime, tokens)|
                (route.to_owned(), running, mtime, tokens));
            let changed = view.project_session_facts(self.chat.cwd(), facts);
            let gate_changed = view.set_row_task_history_available(self.chat.row_history_available());
            let (selected, epoch, selection, active) = self.workbench_scope_parts(true);
            let row_changed = view.project_row_menu_sources(interactive.then_some(epoch), self.chat.cwd(),
                selected.filter(|_| active).map(|target| (selection, target.clone())), row_targets);
            if changed || listed_changed || gate_changed || row_changed { cx.notify(); }
        });
        self.sync_sidebar_organizer(sidebar, cx);
    }

    pub(super) fn project_auth(&mut self, cx: &mut App) {
        let mut actions = Vec::new();
        let mut auth_label = None;
        let auth_text = self.current_auth_text();
        if self.auth_surface && self.auth_revision != u64::MAX {
            let ready = self.auth_ready();
            if self.auth.visible() {
                actions.push((WorkspaceAction::CloseAuth, "关闭登录管理".into()));
                let mut status = if !ready {
                    "提供商登录管理 · 本地业务后端已断开".to_owned()
                } else if let Some((status, options)) = self.auth.controls() {
                    actions.extend(options.into_iter().filter(|(_, action, _)| *action != AuthAction::Close)
                        .map(|(token, action, label)| (WorkspaceAction::Auth(token, action), label.into())));
                    status
                } else {
                    "提供商登录管理 · 状态暂不可用".to_owned()
                };
                if let Some(provider) = self.auth_provider_hint() {
                    status.push_str("\n所请求的提供商：");
                    status.push_str(provider);
                }
                if let Some(notice) = self.auth_notice {
                    status.push('\n');
                    status.push_str(notice);
                }
                auth_label = Some(status.into());
            } else if ready {
                actions.push((WorkspaceAction::OpenAuth, "提供商登录管理".into()));
                auth_label = self.auth_notice.map(Into::into);
            }
        }
        self.displayed_auth_text = auth_text.clone();
        let controls = (!actions.is_empty() || auth_label.is_some()).then_some(WorkspaceControls {
            revision: 0,
            auth_revision: self.auth_revision,
            history_pending: false,
            model_label: None,
            model_actions_enabled: false,
            model_choices_enabled: false,
            resume_label: None,
            auth_label,
            auth_text,
            queue_detail: None,
            actions,
        });
        self.auth_panel.update(cx, |view, cx| view.set_controls(controls, cx));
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
            self.unread.observe(value);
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
