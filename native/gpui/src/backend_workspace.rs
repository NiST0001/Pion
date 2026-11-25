//! Binds the glass workspace to the existing private G1 owner. No SDK work
//! happens in this adapter; explicit UI intents enter the typed host protocol.
use std::{cell::RefCell, collections::{BTreeMap, BTreeSet}, rc::Rc, time::{Duration, Instant}};

use gpui::{App, Bounds, Entity, Pixels, Point, Window};
use pion_native_dev::{
    agent_client::ReadOnlyPaths,
    agent_wire::{AgentMethod as Method, AgentMode, Incoming},
    chat_state::{Entry, EntryId, Role},
    conversation_time::{MessageTime, absolute},
    conversation_state::{ConversationMode, DraftReceipt, SendOutcome, desktop_command_name, retired_slash_command, RETIRED_SLASH_NOTICE},
    history_browser::HistoryAction,
    p7_display::Metadata,
    read_only_owner::{OwnerEvent, OwnerState, ReadOnlyOwner},
    tool_activity::{ToolActivityGroup, ToolStatus},
    turn_file_changes::TurnFileChanges,
};
use serde_json::Value;

mod history;
mod history_bottom;
mod workbench_host;
mod markdown_links;
mod workbench_navigation;
mod project_picker;
mod organizer_projection;
mod resume;
use organizer_projection::SidebarOrganizer;
use workbench_host::WorkbenchHost;
use workbench_navigation::WorkbenchNavigation;
mod slash_business;
pub(crate) mod command_reading;
mod slash_modes;
mod status_controls;
mod model_runtime;
mod clone_slash;
use history::{HistoryNavigation, PageGuard};
use slash_business::{CommandIntent, CommandView};

use crate::{
    backend_auth::{AuthAction, BackendAuth, TextChallenge},
    backend_chat::{BackendChat, BackendEvent, QueueEditRecovery, QueueRemoveTarget, Selection, SendFailure, StopOutcome, ToolImageSource, TrustStatus},
    backend_commands::{BackendCommands, CommandNavigation, CommandOutcome, CommandPane, CommandSubmission},
    backend_drafts::{BackendDrafts, DiscardProof, DraftEvent, SendAck},
    backend_media::{BackendMedia, MediaContext, MediaEvent, MediaKind, ReleaseOutcome},
    backend_models::{BackendModels, ModelAction},
    backend_references::BackendReferences,
    backend_interactions::{InlineReferenceAction, InlineReferenceControls, InlineReferenceRequest, InteractionKind, InteractionPanel, InteractionRequest,
        InteractionSnapshotReceipt, QueueDetail, QueueOperation, WorkspaceAction, WorkspaceControls, WorkspaceRequest, queue_status},
    chat_view::{BackendHistory, BackendNote, BackendRow, HistoryEdge, HistoryPlacement, history_image_strip, reasoning_summary_view, tool_group_view, turn_file_card::{Card as TurnCard, Scope as TurnCardScope}},
    composer_view::{BackendComposerAdmission as Admit, BackendComposerEvent, BackendPasteTarget, BackendPickedFiles, MainView},
    glass_window::clipboard_attachment::PastePayload,
    draft_catalog::DraftCatalog,
    draft_media::DraftMedia,
    inline_trigger::InlineTrigger,
    media_dialog::{MediaDialog, MediaDialogAction, MediaDialogRequest},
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
    pub fn attach(self, panel: Entity<InteractionPanel>, media_dialog: Entity<MediaDialog<Selection>>, auth_panel: Entity<InteractionPanel>,
        terminal: Entity<crate::terminal_pane::TerminalPane>, cx: &mut App) -> Workspace {
        panel.update(cx, |view, _| view.set_tickets(self.chat.tickets()));
        let reading = ReadingSession::new(self.chat.epoch(), self.owner.clone(), self.chat.tickets());
        let drafts = BackendDrafts::new(self.chat.epoch());
        let draft_catalog = DraftCatalog::new(self.chat.epoch(), self.chat.cwd().to_owned());
        let media = BackendMedia::new(self.chat.epoch());
        let references = BackendReferences::new(self.owner.clone(), self.chat.tickets());
        let commands = BackendCommands::new(self.owner.clone(), self.chat.tickets());
        let slash_modes = slash_modes::SlashModes::new(self.chat.tickets());
        let models = BackendModels::new(self.owner.clone(), self.chat.tickets());
        let auth = BackendAuth::new(self.owner.clone(), self.chat.tickets());
        let sidebar_organizer = SidebarOrganizer::load(&self.paths.user_data, if self.chat.has_workspace() { self.chat.cwd() } else { "" });
        Workspace { terminal, sidebar_organizer, owner: self.owner, paths: Some(self.paths), chat: self.chat, panel, reading, drafts, draft_catalog,
            workbench: WorkbenchHost::default(), workbench_navigation: WorkbenchNavigation::default(), clone_drawer: None,
            project_picker: Default::default(),
            markdown_flight: None, markdown_notice: None,
            tool_image_intents: Default::default(), tool_image_display: BTreeMap::new(),
            auth, auth_panel, auth_revision: 0, auth_notice: None, auth_surface: false, displayed_auth_text: None,
            media, rich_paste: None, references, reference_scope: None, reference_media: None, reference_generation: 0, reference_surface: false,
            reference_cancelled: false, reference_request: None, reference_notice: None,
            media_dialog, preview: None, removed: None, models, model_scope: None, model_recovery: None, commands, command_draft: None, slash_modes,
            resume_picker: Default::default(),
            command_notice: None, command_reading_visibility: None, pending_command_pane: None, recovered_drafts: None, consumed_drafts: BTreeSet::new(), draft_debounce: BTreeMap::new(),
            snapshots: BTreeMap::new(), pending_jump: None, unread: Default::default(), unread_selection: None, favorites: Default::default(), favorites_published: None, panel_scope: None, queue_page: None, queue_actions: QueueActions::default(),
            queue_input_blocked: false, queue_error: None, queue_edit_capture: None, rows: Vec::new(), notice: None,
            projected_draft_routes: BTreeSet::new(), close_notice: None, close_token: 0,
            close_offer: None, close_approvals: BTreeMap::new(),
            active: true, dirty: true, page: BTreeMap::new(), placement: None, history_navigation: HistoryNavigation::default(),
            layout_port: Default::default(), show_duration: true }
    }
}

/// The timeline determines footer placement; only the opener's own admitted
/// clock and receipt can supply the label. Hidden rows still delimit the turn.
fn project_timed_chat_rows<'a>(entries: &[Entry], latest_page: bool, has_newer: bool, show_duration: bool,
    render_key: impl Fn(&EntryId) -> Option<u64>, message_time: impl Fn(&EntryId) -> Option<&'a MessageTime>,
    tools: &[(u64, EntryId, Rc<tool_group_view::Group>)],
    metadata: impl Fn(&EntryId) -> Option<(Option<reasoning_summary_view::Summary>, Option<&'static str>)>,
) -> Vec<BackendRow> {
    let mut tool_slots = BTreeMap::new();
    for (key, id, group) in tools {
        tool_slots.entry(*key).and_modify(|slot| *slot = None).or_insert(Some((id, group)));
    }
    let mut key_counts = BTreeMap::<_, usize>::new();
    for key in entries.iter().filter_map(|entry| render_key(&entry.id)) {
        *key_counts.entry(key).or_default() += 1;
    }
    let mut rows: Vec<BackendRow> = Vec::new();
    let mut footer = None;
    let mut last_in_turn = None;
    for (index, entry) in entries.iter().enumerate() {
        let user = entry.role == Role::User;
        let time = if user && !matches!(&entry.id, EntryId::Synthetic(_)) { message_time(&entry.id) } else { None };
        if user {
            footer = time.and_then(|time| time.turn.as_ref()?.as_ref());
            last_in_turn = None;
        }
        let key = render_key(&entry.id);
        let (reasoning_summary, error) = if entry.role == Role::Assistant && !matches!(&entry.id, EntryId::Synthetic(_))
            && key.is_some_and(|key| key_counts[&key] == 1)
        { metadata(&entry.id).unwrap_or_default() } else { (None, None) };
        if entry.role == Role::Compaction || (matches!(entry.role, Role::User | Role::Assistant)
            && (!entry.text.is_empty() || reasoning_summary.is_some() || (user && matches!(&entry.id, EntryId::Sdk(_)))
                || error.is_some()))
        {
            if entry.role != Role::Compaction { last_in_turn = Some(rows.len()); }
            rows.push(BackendRow {
                user, text: entry.text.clone(), latest_page, render_key: key,
                sdk_id: match &entry.id { EntryId::Sdk(id) => Some(id.clone()), _ => None },
                message_time: time.and_then(|time| time.timestamp).map(absolute),
                turn_time: None, turn_files: None, user_images: None, tool_group: None, reasoning_summary,
            });
        }
        // A tool-only assistant owns its real slot even with no visible bubble.
        if entry.role == Role::Assistant
            && let Some(&Some((id, group))) = key.and_then(|key| tool_slots.get(&key))
            && id == &entry.id
        {
            // The slot participates in measured layout with its own display
            // key. SDK jumps and reading relays still address message rows.
            last_in_turn = Some(rows.len());
            rows.push(BackendRow { user: false, text: String::new(), latest_page, render_key: None, sdk_id: None,
                message_time: None, turn_time: None, turn_files: None, user_images: None, tool_group: Some(Rc::clone(group)),
                reasoning_summary: None });
        }
        let turn_end = entries.get(index + 1).map_or(!has_newer, |next| next.role == Role::User);
        if turn_end && let (Some(timing), Some(tail)) = (footer, last_in_turn) {
            rows[tail].turn_time = Some(timing.label_with_duration(show_duration));
        }
    }
    rows
}

fn project_tool_groups(groups: &[ToolActivityGroup], scope: tool_group_view::Scope,
    intents: &tool_group_view::ImageIntents,
    mut images: impl FnMut(&ToolActivityGroup, &pion_native_dev::tool_activity::ToolActivityCall)
        -> (Option<ToolImageSource>, Option<history_image_strip::ToolStrip>),
) -> Vec<(u64, EntryId, Rc<tool_group_view::Group>)> {
    use tool_group_view::{Call, Detail, Group, Status};
    groups.iter().filter_map(|group| {
        let calls: Vec<_> = group.calls.iter().map(|call| {
            let status = match call.status {
                ToolStatus::Unconfirmed => Status::Unknown, ToolStatus::Running => Status::Running,
                ToolStatus::Succeeded => Status::Success, ToolStatus::Failed => Status::Failed,
            };
            let detail = match &call.summary {
                _ if call.name == "pion_generate_image" => Detail::ImagePreviewSeparate,
                Some(text) if !text.is_empty() && text.len() <= pion_native_dev::history_projection::TOOL_DETAIL_BYTES =>
                    Detail::Summary(Rc::from(text.as_str())),
                // Summary absence does not distinguish withholding, budget
                // omission, and an unobserved result. Status is independent.
                _ => Detail::Unavailable,
            };
            let (image_source, images) = images(group, call);
            Call { id: Some(call.call_id.clone()), name: call.name.clone(), path: call.path.clone(), status, detail,
                images, image_source }
        }).collect();
        (!calls.is_empty()).then(|| (group.assistant_key, group.assistant_id.clone(),
            Rc::new(Group::new(scope.clone(), calls).with_image_intents(intents.clone()))))
    }).collect()
}

/// The history model admits settled turns and supplies their exact private row
/// keys. Verify both anchors survived the visible projection without aliasing.
fn attach_turn_cards(rows: &mut [BackendRow], scope: Rc<TurnCardScope>, changes: Vec<TurnFileChanges>) {
    let mut slots = BTreeMap::new();
    for (index, row) in rows.iter().enumerate() {
        if let Some(key) = row.render_key {
            slots.entry(key).and_modify(|slot| *slot = None).or_insert(Some(index));
        }
    }
    let mut owners = BTreeMap::<_, usize>::new();
    let mut tails = BTreeMap::<_, usize>::new();
    for change in &changes {
        *owners.entry(change.user_key).or_default() += 1;
        *tails.entry(change.tail_key).or_default() += 1;
    }
    for change in changes {
        if change.files.is_empty() || owners[&change.user_key] != 1 || tails[&change.tail_key] != 1 { continue; }
        let (Some(&Some(user)), Some(&Some(tail))) = (slots.get(&change.user_key), slots.get(&change.tail_key)) else { continue; };
        if !rows[user].user || user > tail || rows[user..=tail].iter().skip(1).any(|row| row.user)
        { continue; }
        // If the admitted visible message tail is followed only by tool rows,
        // the existing card still belongs below that same turn's final item.
        let tail = tail + rows[tail + 1..].iter().take_while(|row| row.tool_group.is_some()).count();
        if rows.get(tail + 1).is_some_and(|row| !row.user) { continue; }
        rows[tail].turn_files = Some(Rc::new(TurnCard { scope: scope.clone(), changes: change }));
    }
}

#[test]
fn turn_card_projection_requires_unique_loaded_owner_and_exact_tail() {
    use pion_native_dev::turn_file_changes::ChangedFile;
    let row = |key, user| BackendRow { render_key: Some(key), sdk_id: Some(format!("sdk-{key}")),
        latest_page: true, user, text: String::new(), message_time: None, turn_time: None, turn_files: None, user_images: None,
        tool_group: None, reasoning_summary: None };
    let change = |user_key, tail_key| TurnFileChanges { user_key, tail_key,
        files: vec![ChangedFile { path: "a.txt".into(), operations: Vec::new(), additions: Some(1), deletions: Some(0) }] };
    let scope = Rc::new(TurnCardScope { epoch: 1, selection: 1, revision: "source".into(),
        leaf: "leaf".into(), window_start: 0, cwd: "/work".into() });
    let rows = [row(1, true), row(2, false), row(3, false), row(4, true)];
    let mut exact = rows.clone();
    attach_turn_cards(&mut exact, scope.clone(), vec![change(1, 3)]);
    assert_eq!(exact.iter().position(|row| row.turn_files.is_some()), Some(2));
    let mut rejected = rows.clone();
    attach_turn_cards(&mut rejected, scope.clone(), vec![change(1, 2), change(7, 3), change(4, 3)]);
    assert!(rejected.iter().all(|row| row.turn_files.is_none()));
    let mut ambiguous = [row(1, true), row(2, false), row(2, false)];
    attach_turn_cards(&mut ambiguous, scope, vec![change(1, 2)]);
    assert!(ambiguous.iter().all(|row| row.turn_files.is_none()));
}

#[test]
fn timing_projection_keeps_footers_on_their_visible_turn_tail() {
    let entry = |id, role, text: &str| Entry { id, role, text: text.into(), final_body: true, truncated: false };
    let entries = [
        entry(EntryId::Sdk("fragment".into()), Role::Assistant, "opener off page"),
        entry(EntryId::Sdk("user".into()), Role::User, "user"),
        entry(EntryId::Sdk("answer".into()), Role::Assistant, "answer"),
        entry(EntryId::Sdk("tool".into()), Role::Tool, "hidden"),
        entry(EntryId::Live("steer".into()), Role::User, "steer"),
    ];
    let admitted = |start, outcome| MessageTime::from_message(&serde_json::json!({
        "timestamp": start, "_pionTurnTiming": {
            "startedAt": start, "finishedAt": 3000., "durationMs": 3000. - start, "outcome": outcome,
        },
    }));
    let user = admitted(1000., "completed");
    let steer = admitted(2000., "aborted");
    let retired = MessageTime::from_message(&serde_json::json!({"timestamp": 2000., "_pionTurnTiming": null}));
    let projection = |has_newer: bool, show_duration, live| project_timed_chat_rows(&entries,
        !has_newer, has_newer, show_duration, |_| None, |id| match id {
            EntryId::Sdk(id) if id == "user" => Some(&user),
            EntryId::Live(id) if id == "steer" => Some(live),
            _ => None,
        }, &[], |_| None);
    let older = projection(true, true, &steer);
    assert_eq!(older.len(), 4);
    assert!(older[0].turn_time.is_none() && older[1].turn_time.is_none());
    assert_eq!(older[1].message_time, Some(absolute(1000.)));
    assert!(older[2].message_time.is_none());
    assert_eq!(older[2].turn_time, Some(format!("完成时间 {} · 耗时 2秒", absolute(3000.))));
    assert!(older[3].turn_time.is_none());
    let latest = projection(false, false, &steer);
    assert_eq!(latest[3].turn_time, Some(format!("结束时间 {}", absolute(3000.))));
    let latest = projection(false, true, &retired);
    assert_eq!(latest[3].message_time, Some(absolute(2000.)));
    assert!(latest[3].turn_time.is_none());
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
const QUEUE_PAGE_SIZE: usize = 5;

#[derive(Clone, Copy, Eq, PartialEq)]
struct QueuePageScope { selection: u64, page: usize, input_generation: u64 }

struct QueueEditCapture { ticket: u64, scope: QueuePageScope, draft: DraftReceipt }

struct QueueRowAction<T> { index: usize, operation: QueueOperation, token: u64, target: T }

struct QueueActions<T> {
    scope: Option<QueuePageScope>,
    last_token: u64,
    offers: Vec<QueueRowAction<T>>,
    confirmation: Option<QueueRowAction<T>>,
    edit_draft: Option<DraftReceipt>,
    recovery: Option<(QueueEditRecovery, u64)>,
}

impl<T: Eq> QueueActions<T> {
    fn set_scope(&mut self, scope: Option<QueuePageScope>) -> bool {
        if self.scope == scope { return false; }
        self.scope = scope;
        self.offers.clear();
        self.confirmation = None;
        self.edit_draft = None;
        self.recovery = None;
        true
    }

    fn set_edit_draft(&mut self, draft: Option<DraftReceipt>) -> bool {
        if self.edit_draft == draft { return false; }
        self.edit_draft = draft;
        self.recovery = None;
        self.offers.retain(|row| row.operation != QueueOperation::Edit);
        if self.confirmation.as_ref().is_some_and(|row| row.operation == QueueOperation::Edit) {
            self.confirmation = None;
        }
        true
    }

    fn token(&mut self) -> Option<u64> {
        self.last_token = self.last_token.checked_add(1)?;
        Some(self.last_token)
    }

    fn retain_current(&mut self, send_allowed: bool, mut target_at: impl FnMut(usize) -> Option<T>) {
        let edit_allowed = self.edit_draft.is_some();
        let mut current = |row: &QueueRowAction<T>| {
            (match row.operation { QueueOperation::Remove => true, QueueOperation::Send => send_allowed, QueueOperation::Edit => edit_allowed })
                && target_at(row.index).as_ref() == Some(&row.target)
        };
        self.offers.retain(&mut current);
        if self.confirmation.as_ref().is_some_and(|row| !current(row)) {
            self.confirmation = None;
        }
    }

    fn project_offer(&mut self, operation: QueueOperation, index: usize, target: T) -> Option<u64> {
        if self.confirmation.is_some() { return None; }
        if let Some(row) = self.offers.iter().find(|row| row.operation == operation && row.index == index && row.target == target) {
            return Some(row.token);
        }
        let token = self.token()?;
        self.offers.push(QueueRowAction { index, operation, token, target });
        Some(token)
    }

    fn offer(&mut self, operation: QueueOperation, token: u64) -> Option<()> {
        let i = self.offers.iter().position(|row| (row.operation, row.token) == (operation, token))?;
        let confirm_token = self.token()?;
        let row = self.offers.swap_remove(i);
        self.offers.clear();
        self.confirmation = Some(QueueRowAction { token: confirm_token, ..row });
        Some(())
    }

    fn take_confirmation(&mut self, operation: QueueOperation, token: u64) -> Option<QueueRowAction<T>> {
        let row = self.confirmation.as_ref()?;
        if (row.operation, row.token) != (operation, token) { return None; }
        self.confirmation.take()
    }
}

impl<T> Default for QueueActions<T> {
    fn default() -> Self {
        Self { scope: None, last_token: 0, offers: Vec::new(), confirmation: None, edit_draft: None, recovery: None }
    }
}

#[cfg(test)]
mod queue_action_tests {
    use super::*;
    use QueueOperation::{Remove, Send};

    #[test]
    fn queue_actions_bind_operation_and_absolute_row_and_spend_confirmation_once() {
        let mut actions = QueueActions::default();
        for (operation, other) in [(Send, Remove), (Remove, Send)] {
            let a = actions.project_offer(operation, 5, "run-a").unwrap();
            let b = actions.project_offer(operation, 6, "run-b").unwrap();
            let alternate = actions.project_offer(other, 6, "run-b").unwrap();
            assert_ne!(b, alternate);
            assert!(actions.offer(other, b).is_none());
            actions.offer(operation, b).unwrap();
            assert!(actions.offer(operation, a).is_none());
            assert!(actions.offer(other, alternate).is_none());
            assert!(actions.take_confirmation(operation, b).is_none());
            let token = actions.confirmation.as_ref().unwrap().token;
            assert!(actions.take_confirmation(other, token).is_none());
            let row = actions.take_confirmation(operation, token).unwrap();
            assert_eq!((row.operation, row.index, row.target), (operation, 6, "run-b"));
            assert!(actions.take_confirmation(operation, token).is_none());
        }
    }

    #[test]
    fn queue_edit_confirmation_retires_on_empty_draft_aba() {
        let mut actions = QueueActions::default();
        let empty = |revision| DraftReceipt { revision, text: String::new(), attachment_ids: vec![], reference_ids: vec![] };
        actions.set_edit_draft(Some(empty(1)));
        let offer = actions.project_offer(QueueOperation::Edit, 0, "run-a").unwrap();
        actions.offer(QueueOperation::Edit, offer).unwrap();
        let token = actions.confirmation.as_ref().unwrap().token;
        actions.set_edit_draft(Some(empty(3)));
        assert!(actions.take_confirmation(QueueOperation::Edit, token).is_none());
        assert_ne!(actions.project_offer(QueueOperation::Edit, 0, "run-a"), Some(offer));
    }

    #[test]
    fn queue_actions_retire_on_send_gate_source_or_scope_change() {
        let scope = QueuePageScope { selection: 7, page: 1, input_generation: 3 };
        let mut actions = QueueActions::default();
        actions.set_scope(Some(scope));
        let remove = actions.project_offer(Remove, 5, ("backend-a", 1, "run-a")).unwrap();
        let send = actions.project_offer(Send, 5, ("backend-a", 1, "run-a")).unwrap();
        actions.retain_current(false, |_| Some(("backend-a", 1, "run-a")));
        assert!(actions.offer(Send, send).is_none());
        actions.offer(Remove, remove).unwrap();
        let confirm = actions.confirmation.as_ref().unwrap().token;
        actions.retain_current(true, |_| Some(("backend-a", 2, "run-a")));
        assert!(actions.take_confirmation(Remove, confirm).is_none());

        let send = actions.project_offer(Send, 5, ("backend-a", 2, "run-a")).unwrap();
        actions.offer(Send, send).unwrap();
        let confirm = actions.confirmation.as_ref().unwrap().token;
        actions.retain_current(false, |_| Some(("backend-a", 2, "run-a")));
        assert!(actions.take_confirmation(Send, confirm).is_none());
        for retired_scope in [None, Some(QueuePageScope { page: 0, ..scope }),
            Some(QueuePageScope { selection: 8, ..scope }), Some(QueuePageScope { input_generation: 4, ..scope })]
        {
            let offer = actions.project_offer(Send, 5, ("backend-a", 2, "run-a")).unwrap();
            actions.offer(Send, offer).unwrap();
            let confirm = actions.confirmation.as_ref().unwrap().token;
            actions.set_scope(retired_scope);
            actions.set_scope(Some(scope));
            assert!(actions.offer(Send, offer).is_none());
            assert!(actions.take_confirmation(Send, confirm).is_none());
        }
    }
}

type Viewport = (Bounds<Pixels>, Point<Pixels>);
struct PageFlight {
    route: String,
    selection: u64,
    viewport: Option<Viewport>,
    placement: HistoryPlacement,
    guard: PageGuard,
}
struct RemovedMedia { context: MediaContext, kind: MediaKind, id: String }
struct DraftDiscard { selection: Selection, proof: DiscardProof }

const PASTE_PREPARING: &str = "正在准备剪贴板附件…";
const PASTE_NOT_ADDED: &str = "剪贴板附件未加入 · 已有草稿保留";

type ReferenceScope = (Selection, DraftReceipt, InlineTrigger);
// Backend reference-list tickets start at one. Zero denotes a local draft row.
const LOCAL_REFERENCE_ROWS: u64 = 0;

pub struct Workspace {
    terminal: Entity<crate::terminal_pane::TerminalPane>,
    workbench: WorkbenchHost,
    clone_drawer: Option<clone_slash::DrawerLease>,
    sidebar_organizer: SidebarOrganizer,
    workbench_navigation: WorkbenchNavigation,
    pub(crate) project_picker: project_picker::ProjectPicker,
    owner: Rc<RefCell<ReadOnlyOwner>>,
    paths: Option<ReadOnlyPaths>,
    chat: BackendChat,
    panel: Entity<InteractionPanel>,
    reading: ReadingSession,
    drafts: BackendDrafts,
    draft_catalog: DraftCatalog,
    media: BackendMedia,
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
    commands: BackendCommands,
    command_draft: Option<CommandIntent>,
    command_notice: Option<String>,
    slash_modes: slash_modes::SlashModes,
    resume_picker: resume::Picker,
    command_reading_visibility: Option<u64>,
    pending_command_pane: Option<(CommandIntent, CommandPane)>,
    recovered_drafts: Option<Vec<String>>,
    consumed_drafts: BTreeSet<String>,
    draft_debounce: BTreeMap<String, (u64, Instant)>,
    snapshots: BTreeMap<u64, InteractionSnapshotReceipt>,
    pending_jump: Option<(u64, u64, PendingJump)>,
    unread: crate::sidebar::footer_unread::UnreadSessions,
    unread_selection: Option<(Selection, u64, u64)>,
    favorites: crate::backend_favorites::Favorites,
    favorites_published: Option<(u64, crate::sidebar::favorites::FavoritesProjection)>,
    panel_scope: Option<PanelScope>,
    queue_page: Option<usize>,
    queue_actions: QueueActions<QueueRemoveTarget>,
    queue_input_blocked: bool,
    queue_error: Option<&'static str>,
    queue_edit_capture: Option<QueueEditCapture>,
    rows: Vec<(String, String)>,
    notice: Option<&'static str>,
    projected_draft_routes: BTreeSet<String>,
    close_notice: Option<String>,
    close_token: u64,
    close_offer: Option<(u64, DraftDiscard)>,
    close_approvals: BTreeMap<String, DraftDiscard>,
    active: bool,
    dirty: bool,
    page: BTreeMap<u64, PageFlight>,
    placement: Option<PageFlight>,
    history_navigation: HistoryNavigation,
    pub(crate) layout_port: crate::dock_host::LayoutPort,
    show_duration: bool,
    tool_image_intents: tool_group_view::ImageIntents,
    // GPUI image identity survives unrelated publications of a ready preview.
    tool_image_display: BTreeMap<u64, Option<std::sync::Arc<gpui::RenderImage>>>,
    markdown_flight: Option<markdown_links::Flight>,
    markdown_notice: Option<(crate::chat_view::MarkdownLinkScope, &'static str)>,
}

impl Workspace {
    pub fn initialize_sidebar(&mut self, sidebar: &Entity<SidebarView>, cx: &mut App) {
        sidebar.update(cx, |view, _| {
            view.start_in_sessions();
            view.set_backend_sessions(if self.chat.has_workspace() { self.chat.cwd() } else { "" }, Vec::new());
            view.set_backend_interactive(false);
        });
        self.favorites_published = None;
        self.sidebar_organizer.routes_published.set(None);
        self.sync_sidebar_organizer(sidebar, cx);
    }

    pub fn set_active(&mut self, active: bool, cx: &mut App) -> bool {
        if active == self.active { return false; }
        self.active = active;
        if !active {
            self.retire_recovery_display(cx);
            self.set_auth_surface(false, cx);
            self.retire_inline_references(cx);
            self.retire_queue_actions();
            self.retire_close_offer();
            self.reading.retire(&mut self.chat);
            self.media.retire();
            self.removed = None;
            self.retire_command_display();
        }
        self.placement = None;
        if self.chat.set_active(active).is_err() { self.notice = Some("会话状态更新失败，请重新选择。"); }
        self.update_panel(cx);
        self.dirty = true;
        true
    }

    /// A sidebar click is an intent. Metadata responses may select a first row
    /// but never dispatch a Send, approval or other write.
    pub fn select(&mut self, requested: Option<&str>, cx: &mut App) {
        self.select_intent(requested, None, false, cx);
    }

    pub(crate) fn select_new_draft(&mut self, route: &str, cx: &mut App) {
        self.select_intent(Some(route), None, true, cx);
    }

    pub(crate) fn open_unread(&mut self, jump: &crate::sidebar::footer_unread::UnreadTarget, cx: &mut App) {
        self.select_intent(jump.route.as_deref(), Some(jump), false, cx);
    }

    fn select_intent(&mut self, requested: Option<&str>, unread: Option<&crate::sidebar::footer_unread::UnreadTarget>, new_draft: bool, cx: &mut App) {
        self.unread_selection = None;
        let history_floor = self.chat.tickets().get();
        self.notice = None;
        self.retire_inline_references(cx);
        if self.chat.route() != requested {
            self.retire_recovery_display(cx);
            self.retire_queue_actions();
            self.retire_close_offer();
            self.reading.retire(&mut self.chat);
            self.media.retire();
            self.removed = None;
            self.retire_command_display();
        }
        let result = match (requested, unread) {
            (Some(route), _) if new_draft => self.chat.select_new_draft(route),
            (Some(route), _) if self.chat.is_unallocated_route(route) => self.chat.select_draft(route),
            (Some(route), _) => self.chat.open_session_row(route),
            (None, Some(jump)) => jump.session_id.as_deref().ok_or("unverified unread identity")
                .and_then(|id| self.chat.select_unread_target(&jump.cwd, &jump.path, id)),
            (None, None) => self.chat.clear_selection(),
        };
        if result.is_err() { self.notice = Some("会话暂不可用，请重新选择。"); }
        else if let Some(selection) = self.chat.selection().filter(|selection| {
            unread.map_or(requested == Some(selection.route.as_str()), |jump|
                selection.target.cwd == jump.cwd && selection.target.session_path.as_deref() == Some(jump.path.as_str()))
        }).cloned()
            && let Some(generation) = selection.target.session_path.as_deref().and_then(|path|
                self.unread.generation_for(&selection.target.cwd, path, selection.target.session_id.as_deref()))
            && unread.is_none_or(|jump| jump.generation == generation)
            && let Ok(ticket) = self.chat.unread_history_ticket(history_floor)
        {
            self.unread_selection = Some((selection, generation, ticket));
        }
        self.update_panel(cx);
        self.dirty = true;
    }

    pub fn composer(&mut self, event: &BackendComposerEvent, content: &Entity<MainView>, sidebar: &Entity<SidebarView>,
        window: &mut Window, cx: &mut App,
    ) -> Option<(Selection, DraftReceipt)> {
        self.notice = None;
        self.command_notice = None;
        match event {
            BackendComposerEvent::Command { route, draft } if desktop_command_name(&draft.text) == Some("quit") => {
                let selection = self.composer_close_selection(route, draft, content, window, cx)?;
                if plain_quit(draft) {
                    // The window gate owns draft saving, including this command draft.
                    return Some((selection, draft.clone()));
                }
                self.command_notice = Some("用法：/quit（无需参数或附件）。草稿已保留。".into());
            }
            BackendComposerEvent::Send { route, draft } => {
                if self.slash_modes.busy() || self.commands.pending() || self.models.pending() || self.media.is_busy() || self.reference_preparing() || self.removed.is_some() || self.chat.route() != Some(route)
                    || content.read(cx).backend_draft_receipt(route, cx).as_ref() != Some(draft) { return None; }
                let mode = self.chat.current_mode()?;
                let result = if let Some(s) = self.chat.selection().filter(|s| BackendDrafts::scope(s).is_some()).cloned() {
                    let chat = &mut self.chat;
                    self.drafts.send(&s, draft, || chat.send(route, draft.clone(), mode))
                } else { Err("missing draft identity") };
                if result.is_ok() {
                    self.retire_inline_references(cx);
                    self.retire_model_display();
                    self.model_recovery = None;
                    self.chat.set_draft_transaction_hold(true);
                    content.update(cx, |view, cx| view.set_backend_draft_frozen(true, cx));
                } else {
                    self.notice = Some(if !self.chat.trusted() {
                        "项目尚未获得信任 · 草稿已保留"
                    } else if !self.chat.policy_ready() {
                        "权限策略尚未就绪 · 草稿已保留"
                    } else if self.chat.selection().is_some_and(|s| !self.drafts.can_send(s, draft)) {
                        "草稿保存尚未确认 · 草稿已保留"
                    } else {
                        "当前发送请求未提交 · 草稿已保留"
                    });
                }
            }
            BackendComposerEvent::Command { route, draft } => self.command(route, draft, content, sidebar, window, cx),
            BackendComposerEvent::Stop { route } => {
                if self.chat.route() != Some(route) { return None; }
                if self.chat.stop().is_err() { self.notice = Some("停止请求未发出。"); }
            }
        }
        self.recheck_queue_actions();
        self.dirty = true;
        None
    }

    pub(super) fn composer_close_selection(&self, route: &str, draft: &DraftReceipt, content: &Entity<MainView>,
        window: &mut Window, cx: &mut App,
    ) -> Option<Selection> {
        if !window.is_visible() || !window.is_window_active() { return None; }
        self.media_context(content, window, cx)
            .filter(|context| context.selection.route == route && &context.draft == draft)
            .map(|context| context.selection)
    }

    fn retire_model_display(&mut self) {
        self.models.retire_display();
        self.dirty |= self.model_scope.take().is_some();
    }

    pub(crate) fn retire_command_display(&mut self) {
        self.retire_resume_drawer();
        self.retire_slash_mode_display();
        self.retire_model_display();
        self.commands.retire_display();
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
        if verb == "resume" {
            self.command_notice = if !argument.is_empty() || !draft.attachment_ids.is_empty() || !draft.reference_ids.is_empty() {
                Some("用法：/resume（无需参数或附件）。草稿已保留。".into())
            } else {
                self.open_resume(context, content, cx).err().map(str::to_owned)
            };
            return;
        }
        self.pending_command_pane = None;
        self.retire_slash_mode_display();
        if self.slash_modes.busy() || self.commands.pending() || self.models.pending() || (verb != "debug" && self.chat.mutation_pending()) || self.media.is_busy() || self.reference_preparing() || self.removed.is_some() {
            self.command_notice = Some("正在等待已有操作收口，命令草稿已保留。".into());
            return;
        }
        self.retire_inline_references(cx);
        let local = match verb {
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
                match self.submit_slash_business(&draft.text, context.selection,
                    CommandView::capture(content, window), draft.clone(), cx) {
                    CommandSubmission::Pending(_) if matches!(verb, "changelog" | "debug" | "session" | "hotkeys") => {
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

    fn finish_command(&mut self, outcome: CommandOutcome, content: &Entity<MainView>, window: &mut Window, cx: &mut App) {
        let original = self.command_draft.take();
        let reading_current = self.command_reading_visibility.take() == Some(self.media_dialog.read(cx).reading_generation());
        let outcome = match outcome {
            outcome @ (CommandOutcome::Debug(_) | CommandOutcome::Hotkeys | CommandOutcome::Session(_)) => {
                self.command_notice = None;
                if let Some(intent) = original.filter(|_| reading_current) {
                    let clear = !matches!(&outcome, CommandOutcome::Debug(None));
                    let (title, text) = match outcome {
                        CommandOutcome::Debug(report) => ("Pion 诊断", self.command_diagnostics(&intent.selection, report.as_deref())),
                        CommandOutcome::Hotkeys => ("Pion 快捷键", command_reading::HOTKEYS.to_owned()),
                        CommandOutcome::Session(stats) => ("Pi 会话信息", command_reading::session_text(&intent.selection, &stats)),
                        _ => unreachable!(),
                    };
                    let opened = self.media_dialog.update(cx, |view, cx| view.open_reading(
                        intent.selection.clone(), title.into(), text, false, window, cx));
                    if opened && clear {
                        content.update(cx, |view, cx| view.clear_backend_command(&intent.selection.route, &intent.draft, window, cx));
                    } else if !opened {
                        self.command_notice = Some("命令窗口暂不可用，草稿已保留。".into());
                    }
                }
                return;
            }
            CommandOutcome::Changelog(log) => {
                if let Some(intent) = original.filter(|_| reading_current)
                {
                    let opened = self.media_dialog.update(cx, |view, cx| view.open_changelog(
                        intent.selection, log.version, log.markdown, log.truncated, window, cx));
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
                // This receipt opens a picker; it neither applies a setting nor consumes the draft.
                let Some(intent) = original.filter(|intent| self.chat.selection() == Some(&intent.selection)) else { return; };
                self.command_notice = self.open_picker(navigation, &intent.selection.route, content, cx).err().map(str::to_owned);
                return;
            }
            other => other,
        };
        if matches!(&outcome, CommandOutcome::Name(_) | CommandOutcome::Renamed)
            && let Some(CommandIntent { selection, draft, .. }) = original
        {
            content.update(cx, |view, cx| view.clear_backend_command(&selection.route, &draft, window, cx));
        }
        if matches!(&outcome, CommandOutcome::Renamed) { let _ = self.chat.refresh_list(); }
        self.command_notice = outcome.notice().map(str::to_owned).or_else(|| Some(match outcome {
            CommandOutcome::Name(name) => format!("会话名称：{name}"),
            CommandOutcome::Exported(path) => format!("已导出到：{path}"),
            _ => return None,
        }));
    }

    fn model_selection(&self) -> Option<&Selection> {
        // A confirmed local selection is sufficient for catalog browsing. Do
        // not gate this on draft CAS, trust, mode or an existing SDK backend.
        self.chat.selection().filter(|_| self.active && self.chat.draft_selection_ready())
    }

    fn model_action_selection(&self, cx: &App) -> Option<&Selection> {
        self.model_selection().filter(|_| self.model_controls_idle(cx) && !self.chat.mutation_pending())
    }

    fn model_controls_idle(&self, cx: &App) -> bool {
        !self.commands.pending() && !self.models.pending() && !self.chat.busy()
            && !self.chat.send_unknown() && !self.chat.stop_unknown() && !self.chat.resume_unknown()
            && !self.drafts.transaction_pending() && !self.media_active(cx) && !self.reference_preparing()
            && !self.panel.read(cx).resolution_pending()
    }

    fn sync_selection_hold(&mut self) {
        // Share the existing host-selection barrier with the send/clear lane;
        // changing the visible row must not change the owner of an in-flight operation.
        let hold = self.rewind_holds_selection() || self.drafts.transaction_pending()
            || self.models.pending() || self.commands.pending() || self.slash_modes.busy();
        self.chat.set_draft_transaction_hold(hold);
    }

    fn open_picker(&mut self, navigation: CommandNavigation, route: &str, content: &Entity<MainView>,
        cx: &mut App,
    ) -> Result<(), &'static str> {
        let admitted = if matches!(navigation, CommandNavigation::Model { .. } | CommandNavigation::Thinking { .. }) {
            self.model_read_selection(cx)
        } else { self.model_action_selection(cx) };
        let selection = admitted.filter(|s| s.route == route
            && content.read(cx).active_backend_media_route(cx) == Some(route))
            .cloned().ok_or("当前暂不可打开此面板，草稿已保留。")?;
        self.retire_model_display();
        self.observe_prepared_models(true);
        let result = self.models.open(&selection, navigation, self.model_recovery.as_ref() == Some(&selection),
            self.chat.draft_start_pending());
        if result.is_ok() {
            // Adopt each admitted opening, including reopening the same picker after a fold.
            content.update(cx, |view, cx| { view.open_command_drawer(route, cx); });
        }
        // A local pre-dispatch error can still leave a picker with a Refresh action.
        self.model_scope = (result.is_ok() || self.models.controls().is_some()).then_some(selection);
        self.sync_selection_hold();
        self.dirty = true;
        result
    }

    pub fn interaction(&mut self, request: &InteractionRequest, admitted: bool, cx: &mut App) {
        let current = admitted && !self.models.pending() && self.chat.panel_active() && self.chat.epoch() == request.connection_epoch
            && self.chat.selection_revision() == request.selection && self.panel.read(cx).admits(request);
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
            if !self.chat.panel_active() || !content.read(cx).queue_drawer_current(window, cx) { return; }
            if let WorkspaceAction::RecoverQueueEdit(token) = request.action {
                self.recover_queue_edit(token, content, window, cx);
                return;
            }
            if request.action.queue_row_token().is_some() {
                self.queue_row_action(request.action, content, window, cx);
                return;
            }
            // The folded or emptied drawer may have retired the rendered page.
            let Some(lines) = self.chat.queue_lines() else { return; };
            let last = lines.len().saturating_sub(1) / QUEUE_PAGE_SIZE;
            self.queue_page = match (request.action, self.queue_page) {
                (WorkspaceAction::QueuePrevious(page), Some(current)) if page <= last && page.checked_add(1) == Some(current) => Some(page),
                (WorkspaceAction::QueueNext(page), Some(current)) if page <= last && current.checked_add(1) == Some(page) => Some(page),
                _ => return,
            };
            self.retire_queue_actions();
            self.dirty = true;
            return;
        }
        match request.action {
            WorkspaceAction::AllowDraftClose(token) => {
                self.allow_draft_close(token, content, window, cx);
                return;
            }
            WorkspaceAction::CancelDraftClose(token) => {
                if token == self.close_token {
                    self.close_offer = None;
                    self.close_approvals.clear();
                    self.close_notice = None;
                    self.dirty = true;
                }
                return;
            }
            _ => {}
        }
        if request.action.is_slash_mode() {
            self.slash_mode_action(request.action, content, window, cx);
            return;
        }
        if (self.rewind_holds_selection() || self.slash_modes.busy() || self.commands.pending() || self.models.pending())
            && request.action == WorkspaceAction::ApproveTrust { return; }
        self.command_notice = None;
        let result = match request.action {
            WorkspaceAction::RetrySessions if self.chat.can_retry_list() => self.chat.refresh_list(),
            WorkspaceAction::RetrySessions => return,
            WorkspaceAction::RetryHistory | WorkspaceAction::EarlierHistory | WorkspaceAction::LaterHistory
                => self.page_history(request.action, content, cx),
            WorkspaceAction::RefreshRuntime if self.chat.can_retry_draft_start() => self.chat.retry_draft_start().map(|_| 0),
            WorkspaceAction::RefreshRuntime => self.chat.refresh_state(),
            WorkspaceAction::RefreshGates => self.chat.refresh_gates().map(|_| 0),
            WorkspaceAction::RetryDraft => {
                // A failed rewind draft load keeps the original editor frozen.
                // Its media-input gate cannot authorize this journal read retry.
                self.chat.selection().filter(|_| self.chat.draft_selection_ready() && !self.rewind_holds_selection())
                    .and_then(|s| content.update(cx, |view, cx| view.completed_backend_draft_receipt(&s.route, window, cx))
                        .map(|editor| (s, editor)))
                    .ok_or("draft editor unavailable")
                    .and_then(|(s, editor)| self.drafts.retry(s, &editor)).map(|_| 0)
            }
            WorkspaceAction::ApproveTrust => self.chat.approve_trust(),
            WorkspaceAction::AllowDraftClose(..) | WorkspaceAction::CancelDraftClose(..)
            | WorkspaceAction::ConfirmSlashMode(..) | WorkspaceAction::CancelSlashMode(..)
            | WorkspaceAction::DraftMedia | WorkspaceAction::CloneSession(..) => return, // Root owns surface input gates.
            WorkspaceAction::Resume(..) => return,
            WorkspaceAction::QueuePrevious(..) | WorkspaceAction::QueueNext(..)
            | WorkspaceAction::OfferQueue(..) | WorkspaceAction::ConfirmQueue(..)
            | WorkspaceAction::CancelQueue(..) | WorkspaceAction::RecoverQueueEdit(..) => return,
            WorkspaceAction::OpenAuth | WorkspaceAction::CloseAuth | WorkspaceAction::Auth(..)
            | WorkspaceAction::SubmitAuthText => return,
            WorkspaceAction::OpenModels => {
                let Some(route) = self.model_selection().filter(|s| Some(*s) == self.model_recovery.as_ref())
                    .filter(|_| self.models.controls().is_none()).map(|s| s.route.clone()) else { return; };
                self.open_picker(CommandNavigation::Model { provider_id: None }, &route, content, cx).map(|_| 0)
            }
            WorkspaceAction::Model(token, action) => {
                self.observe_prepared_models(true);
                let allowed = if action == ModelAction::Close { self.model_selection() } else { self.model_action_selection(cx) };
                let selection = allowed.filter(|s| Some(*s) == self.model_scope.as_ref()
                    && content.read(cx).active_backend_media_route(cx) == Some(s.route.as_str())).cloned();
                let result = selection.ok_or("model controls retired")
                    .and_then(|s| self.models.act(&s, token, action));
                if result.is_ok() && action == ModelAction::Close { self.model_scope = None; }
                self.sync_selection_hold();
                result.map(|_| 0)
            }
        };
        self.notice = result.err().map(|error| match request.action {
            WorkspaceAction::OpenModels | WorkspaceAction::Model(..) => error,
            _ => "操作未发出，请核对当前状态。",
        });
        self.recheck_queue_actions();
        self.dirty = true;
    }

    fn media_selection(&self) -> Option<&Selection> {
        self.chat.selection().filter(|s| self.active && self.chat.interactive()
            && self.chat.draft_selection_ready() && !self.drafts.transaction_pending()
            && self.drafts.editor_ready(s) && self.owner.borrow().state() == OwnerState::Ready)
    }

    fn media_context(&self, content: &Entity<MainView>, window: &mut Window, cx: &mut App) -> Option<MediaContext> {
        let selection = self.media_selection()?.clone();
        if content.read(cx).active_backend_media_route(cx) != Some(selection.route.as_str()) { return None; }
        let draft = content.update(cx, |view, cx| view.completed_backend_draft_receipt(&selection.route, window, cx))?;
        Some(MediaContext { selection, draft })
    }

    fn paste_context(&self, target: &BackendPasteTarget, content: &Entity<MainView>, window: &mut Window, cx: &mut App) -> Option<MediaContext> {
        {
            let owner = self.owner.borrow();
            if owner.connection_epoch() != self.chat.epoch() || owner.mode() != AgentMode::Interactive { return None; }
        }
        if self.media_dialog.read(cx).is_open() || self.reference_preparing() || self.removed.is_some()
            || self.models.pending() || self.commands.pending() || self.slash_modes.busy() || self.chat.mutation_pending()
        { return None; }
        let selection = self.media_selection()?.clone();
        if selection.route != target.route || selection.revision != target.selection { return None; }
        let live = content.update(cx, |view, cx| view.capture_clipboard_paste_target(selection.revision, window, cx))?;
        (&live == target).then_some(MediaContext { selection, draft: live.draft })
    }

    pub(super) fn paste_clipboard(&mut self, target: &BackendPasteTarget, payload: PastePayload,
        content: &Entity<MainView>, window: &mut Window, cx: &mut App) {
        let queued = !self.media.is_busy() && self.paste_context(target, content, window, cx).is_some_and(|context| {
            let Some(base) = content.read(cx).backend_media(&context.selection.route, cx) else { return false; };
            match payload {
                PastePayload::Files(paths) => self.media.prepare_pasted_files(context, base, paths),
                PastePayload::Image { mime, bytes } => self.media.prepare_pasted_image(context, base, mime, bytes),
            }.is_ok()
        });
        if queued {
            self.rich_paste = Some(target.clone());
            self.retire_inline_references(cx);
            self.notice = Some(PASTE_PREPARING);
        } else if self.rich_paste.is_none() && self.chat.route() == Some(target.route.as_str())
            && self.chat.selection_revision() == target.selection {
            self.notice = Some(PASTE_NOT_ADDED);
        }
        self.dirty = true;
    }

    pub(super) fn retire_rich_paste(&mut self) {
        if self.rich_paste.take().is_none() { return; }
        self.media.retire();
        if self.notice == Some(PASTE_PREPARING) { self.notice = None; }
        self.dirty = true;
    }

    fn check_rich_paste(&mut self, allowed: bool, content: &Entity<MainView>, window: &mut Window, cx: &mut App) {
        if self.rich_paste.as_ref().is_some_and(|target| !allowed || !self.media.is_busy()
            || self.paste_context(target, content, window, cx).is_none()) {
            self.retire_rich_paste();
        }
    }

    pub fn retire_media_input(&mut self, hidden: bool, window: &mut Window, cx: &mut App) {
        self.retire_rich_paste();
        if hidden { self.media.retire(); } else { self.media.deactivate(); }
        if hidden || self.preview.is_some() {
            self.preview = None;
            self.media_dialog.update(cx, |view, cx| view.retire(window, cx));
        }
    }

    pub fn picked_files(&mut self, event: &BackendPickedFiles, content: &Entity<MainView>, window: &mut Window, cx: &mut App) {
        let Some(context) = self.media_context(content, window, cx).filter(|c|
            c.selection.route == event.route && c.selection.revision == event.selection && c.draft == event.draft)
        else { return; };
        if self.models.pending() || self.commands.pending() || self.reference_preparing() || self.removed.is_some()
            || content.read(cx).backend_media(&context.selection.route, cx).is_none_or(|base| {
                if event.dropped { self.media.prepare_drop(context, base, event.paths.clone()).is_err() }
                else { self.media.prepare(context, base, event.paths.clone()).is_err() }
            }) {
            self.notice = Some("附件未加入 · 已有草稿保留");
        } else {
            self.retire_inline_references(cx);
            self.notice = Some("正在准备所选文件…");
        }
        self.dirty = true;
    }

    pub fn open_media(&mut self, revision: u64, content: &Entity<MainView>, window: &mut Window, cx: &mut App) {
        if self.models.pending() || self.media.is_busy() || self.reference_preparing() || self.removed.is_some() { return; }
        let Some(c) = self.media_context(content, window, cx).filter(|c| c.selection.revision == revision) else { return; };
        let Some(media) = content.read(cx).backend_media(&c.selection.route, cx).filter(|m| !m.is_empty()) else { return; };
        self.retire_model_display();
        self.retire_inline_references(cx);
        content.update(cx, |view, cx| view.dismiss_slash(window, cx));
        self.media_dialog.update(cx, |view, cx| view.open(c.selection, c.draft.revision, media,
            !c.draft.text.is_empty(), window, cx));
    }

    pub fn media_action(&mut self, request: &MediaDialogRequest<Selection>, allowed: bool,
        content: &Entity<MainView>, window: &mut Window, cx: &mut App,
    ) {
        if !self.media_dialog.read(cx).is_current(request) { return; }
        let supersedes_preview = matches!(request.action(), MediaDialogAction::Reference(_))
            && self.preview.as_ref().is_some_and(|p| p.snapshot() == request.snapshot()
                && p.media_version() == request.media_version());
        let current = if allowed && (!self.media.is_busy() || supersedes_preview)
            && !self.reference_preparing() && self.removed.is_none() {
            self.media_context(content, window, cx).filter(|c|
                &c.selection == request.snapshot() && c.draft.revision == request.media_version())
        } else { None };
        if let Some(context) = current {
            match request.action() {
                MediaDialogAction::Preview(id) => {
                    if self.media.preview(context, id).is_ok() {
                        self.preview = Some(request.clone());
                        self.dirty = true;
                        return;
                    }
                }
                MediaDialogAction::Reference(id) => {
                    if supersedes_preview {
                        self.preview = None;
                        self.media.retire(); // Keep the original RPC slot until its own reply.
                    }
                    if content.update(cx, |view, cx| view.insert_backend_media_reference(
                        &context.selection.route, &context.draft, id, None, window, cx))
                    {
                        self.media_dialog.update(cx, |view, cx| view.close(window, cx));
                        self.dirty = true;
                        return;
                    }
                }
                MediaDialogAction::Remove(id) => {
                    let route = &context.selection.route;
                    if let Some(mut next) = content.read(cx).backend_media(route, cx) {
                        let item = if let Some(i) = next.attachments.iter().position(|item| &item.id == id) {
                            next.attachments.remove(i); Some(MediaKind::Attachment)
                        } else if let Some(i) = next.references.iter().position(|item| &item.id == id) {
                            next.references.remove(i); Some(MediaKind::Reference)
                        } else { None };
                        if let Some(kind) = item
                            && let Some(draft) = content.update(cx, |view, cx| {
                                view.replace_backend_media(route, &context.draft, &next, window, cx)
                                    .then(|| view.backend_draft_receipt(route, cx)).flatten()
                            })
                        {
                            self.media_dialog.update(cx, |view, cx| view.set_media(&context.selection, draft.revision, next,
                                !draft.text.is_empty(), window, cx));
                            self.removed = Some(RemovedMedia { context: MediaContext { selection: context.selection, draft }, kind, id: id.clone() });
                            self.notice = None;
                            self.dirty = true;
                            return;
                        }
                    }
                }
            }
        }
        self.media_dialog.update(cx, |view, cx| view.set_error(request, "草稿状态已变化，请核对后重试。", cx));
    }

    fn reference_preparing(&self) -> bool {
        matches!(self.reference_request, Some((InlineReferenceAction::Choose(..), _))) && self.references.pending()
    }

    fn reference_selection(&self, content: &Entity<MainView>, cx: &App) -> Option<&Selection> {
        self.media_selection().filter(|s| !self.commands.pending() && !self.models.pending()
            && !self.media_active(cx) && content.read(cx).active_backend_media_route(cx) == Some(s.route.as_str()))
    }

    pub fn retire_inline_references(&mut self, cx: &mut App) {
        self.references.retire_display();
        self.reference_surface = false;
        self.reference_cancelled = false;
        self.reference_notice = None;
        self.reference_media = None;
        if self.reference_scope.take().is_some() { self.project_inline_references(cx); }
    }

    /// Editor/visibility observations only project local intent. Mouse activation
    /// is the only dispatch path for listing and candidate preparation.
    pub fn sync_inline_references(&mut self, allowed: bool, editor_changed: bool, content: &Entity<MainView>, window: &mut Window, cx: &mut App) {
        let Some(selection) = self.reference_selection(content, cx).filter(|_| allowed) else {
            if self.reference_surface { self.retire_inline_references(cx); }
            return;
        };
        if editor_changed || !self.reference_surface || self.reference_scope.as_ref().is_some_and(|(s, ..)| s != selection) {
            let current = content.update(cx, |view, cx| view.inline_trigger(&selection.route, window, cx))
                .map(|(draft, trigger)| (selection.clone(), draft, trigger));
            self.reference_surface = true;
            if self.reference_scope != current {
                self.references.retire_display();
                self.reference_media = current.as_ref().and_then(|(selection, draft, _)| {
                    content.read(cx).backend_media(&selection.route, cx).filter(|m|
                        m.attachment_ids() == draft.attachment_ids && m.reference_ids() == draft.reference_ids)
                });
                self.reference_scope = current;
                self.reference_cancelled = false;
                self.reference_notice = None;
                self.project_inline_references(cx);
            }
        }
    }

    fn project_inline_references(&mut self, cx: &mut App) {
        self.reference_generation = self.reference_generation.saturating_add(1);
        let generation = self.reference_generation;
        let controls = (generation != u64::MAX && self.reference_scope.is_some() && !self.reference_cancelled).then(|| {
            use InlineReferenceAction as Action;
            let mut status = self.reference_notice.map(Into::into);
            let mut actions = Vec::new();
            if self.references.pending() {
                status = Some(if self.reference_preparing() { "正在准备引用文件…" } else { "正在查找引用文件…" }.into());
            } else if let Some((message, rows)) = self.references.controls() {
                status = Some(message.into());
                actions.extend(rows.into_iter().map(|(token, index, label)| (Action::Choose(token, index), label.into())));
            } else {
                actions.push((Action::List, "查找引用文件".into()));
            }
            if !self.references.pending()
                && let Some((_, draft, trigger)) = &self.reference_scope
                && let Some(media) = &self.reference_media
            {
                let query = trigger.query.to_lowercase();
                let rows = media.attachments.iter().enumerate().filter_map(|(i, item)| {
                    let number = format!("图像 {}", i + 1);
                    (item.name.to_lowercase().contains(&query) || number.contains(&query))
                        .then(|| (Action::Choose(LOCAL_REFERENCE_ROWS, i), format!("{number} · {}", item.name).into()))
                }).chain(media.references.iter().enumerate().filter_map(|(i, item)| {
                    item.name.to_lowercase().contains(&query).then(||
                        (Action::Choose(LOCAL_REFERENCE_ROWS, draft.attachment_ids.len() + i), item.name.clone().into()))
                })).take(8).collect::<Vec<_>>();
                actions.extend(rows);
            }
            let cancel_at = if matches!(actions.first(), Some((Action::List, _))) { 1 } else { 0 };
            actions.insert(cancel_at, (Action::Cancel, "取消".into()));
            InlineReferenceControls { generation, status, actions }
        });
        self.panel.update(cx, |view, cx| view.set_inline_references(controls, cx));
    }

    pub fn inline_reference_action(&mut self, request: &InlineReferenceRequest, content: &Entity<MainView>, window: &mut Window, cx: &mut App) {
        if self.reference_generation != request.generation || self.reference_cancelled { return; }
        self.sync_inline_references(true, true, content, window, cx);
        if self.reference_generation != request.generation { return; }
        let Some((selection, draft, trigger)) = self.reference_scope.as_ref() else { return; };
        if request.action == InlineReferenceAction::Cancel {
            self.references.retire_display();
            self.reference_cancelled = true;
        } else {
            if self.references.pending() { return; }
            if let InlineReferenceAction::Choose(LOCAL_REFERENCE_ROWS, index) = request.action {
                let Some(id) = draft.attachment_ids.iter().chain(&draft.reference_ids).nth(index) else { return; };
                if content.update(cx, |view, cx| view.insert_backend_media_reference(
                    &selection.route, draft, id, Some(trigger), window, cx))
                {
                    self.retire_inline_references(cx);
                } else {
                    self.reference_notice = Some("引用未加入 · 草稿已保留");
                    self.project_inline_references(cx);
                }
                self.dirty = true;
                return;
            }
            let result = match request.action {
                InlineReferenceAction::List => self.references.list(selection, draft, trigger),
                InlineReferenceAction::Choose(token, index) => self.references.choose(token, index, selection, draft, trigger),
                InlineReferenceAction::Cancel => unreachable!(),
            };
            if result.is_ok() {
                self.reference_notice = None;
                self.reference_request = Some((request.action, self.reference_generation.saturating_add(1)));
            } else {
                self.reference_notice = Some("引用操作未提交 · 草稿已保留");
                self.references.retire_display();
            }
        }
        self.project_inline_references(cx);
        self.dirty = true;
    }

    fn reference_owner_event(&mut self, event: &OwnerEvent, allowed: bool, content: &Entity<MainView>, window: &mut Window, cx: &mut App) {
        let was_pending = self.references.pending();
        let context_event = matches!(event, OwnerEvent::Response(r) if matches!(r.method, Method::ReferencesList | Method::ReferencesPrepare))
            || matches!(event, OwnerEvent::Rejected { .. });
        let retired = matches!(event, OwnerEvent::Closed { .. } | OwnerEvent::Fault { .. });
        if retired { self.retire_inline_references(cx); }
        if !retired && (!context_event || !was_pending) { return; }
        self.sync_inline_references(allowed && !retired, true, content, window, cx);
        let current = self.reference_scope.as_ref().filter(|_| !self.reference_cancelled)
            .map(|(selection, draft, trigger)| (selection, draft, trigger));
        let output = self.references.owner_event(event, current);
        if was_pending && !self.references.pending() {
            let request = self.reference_request.take();
            if let Some((selection, draft, trigger, path, added)) = output {
                let applied = content.update(cx, |view, cx| {
                    view.apply_inline_reference(&selection.route, &draft, &trigger, &path, added, window, cx)
                });
                if applied {
                    self.retire_inline_references(cx);
                    return;
                }
                self.reference_notice = Some("引用未加入 · 草稿已保留");
            } else if let Some((action, generation)) = request && generation == self.reference_generation {
                self.reference_notice = Some(match action {
                    InlineReferenceAction::Choose(..) => "引用未加入 · 草稿已保留",
                    _ => "引用文件列表暂不可用",
                });
            }
            self.project_inline_references(cx);
        }
    }

    fn media_active(&self, cx: &App) -> bool {
        self.media.is_busy() || self.removed.is_some() || self.media_dialog.read(cx).is_open()
    }

    fn update_media_view(&mut self, visible: bool, context: Option<&MediaContext>, content: &Entity<MainView>, window: &mut Window, cx: &mut App) -> bool {
        let dialog = self.media_dialog.read(cx);
        if let Some(selection) = dialog.reading_snapshot() {
            // The dialog intentionally blocks the composer. Use the live chat
            // selection and surface visibility, independent of editor admission.
            let current = visible && window.is_visible() && window.is_window_active()
                && self.active && self.chat.draft_selection_ready() && self.chat.selection() == Some(selection)
                && self.owner.borrow().state() == OwnerState::Ready;
            if !current { self.media_dialog.update(cx, |view, cx| view.retire(window, cx)); }
            return !current;
        }
        if let Some(selection) = dialog.snapshot() {
            if let Some(c) = context.filter(|c| &c.selection == selection)
                && let Some(media) = content.read(cx).backend_media(&c.selection.route, cx)
            {
                self.media_dialog.update(cx, |view, cx| view.set_media(&c.selection, c.draft.revision, media,
                    !c.draft.text.is_empty(), window, cx));
            } else { self.media_dialog.update(cx, |view, cx| view.retire(window, cx)); }
        }
        if self.preview.as_ref().is_some_and(|request| !self.media_dialog.read(cx).is_current(request)) {
            self.preview = None;
            self.media.retire();
            return true;
        }
        false
    }

    fn adopt_media_event(&mut self, event: MediaEvent, paste_allowed: bool, content: &Entity<MainView>, window: &mut Window, cx: &mut App) {
        match event {
            MediaEvent::Prepared { context, media, selected, failure, paste, retired, unused } => {
                let route = &context.selection.route;
                let count = media.attachments.len() + media.references.len();
                let authorized = !paste || (!retired && paste_allowed && self.rich_paste.as_ref().is_some_and(|target|
                    self.paste_context(target, content, window, cx).as_ref() == Some(&context)));
                let applied = authorized && count > 0 && content.update(cx, |view, cx| {
                    let Some(mut next) = view.backend_media(route, cx) else { return false; };
                    next.append(media.clone(), &context.draft.text)
                        && view.replace_backend_media(route, &context.draft, &next, window, cx)
                });
                if paste {
                    self.rich_paste = None;
                    let rejected = if applied { DraftMedia::default() } else { media };
                    // These exact receipts were never published to an editor/journal.
                    // Keep them when the original selection no longer authorizes release.
                    if paste_allowed && (!rejected.is_empty() || !unused.is_empty())
                        && let Some(current) = self.media_context(content, window, cx).filter(|c| c.selection == context.selection)
                    {
                        let _ = self.media.release_unadopted(current, rejected, unused);
                    }
                    if authorized || (paste_allowed && self.chat.selection() == Some(&context.selection)) {
                        self.notice = if !applied { Some(PASTE_NOT_ADDED) }
                            else if failure.is_some() || count != selected { Some("已加入部分剪贴板文件 · 其余未加入") }
                            else { None };
                    }
                    self.dirty = true;
                    return;
                }
                self.notice = if !applied { Some("附件未加入 · 已有草稿保留") }
                    else if failure.is_some() || count != selected { Some("已加入部分文件 · 其余文件未加入") }
                    else { None };
            }
            MediaEvent::Preview { context, id, result } => {
                if let Some(request) = self.preview.take().filter(|r| r.snapshot() == &context.selection
                    && r.media_version() == context.draft.revision
                    && matches!(r.action(), MediaDialogAction::Preview(selected) if selected == &id))
                {
                    self.media_dialog.update(cx, |view, cx| match result {
                        Ok(image) => view.set_preview(&request, image, window, cx),
                        Err(_) => view.set_error(&request, "快照预览暂不可用，草稿已保留。", cx),
                    });
                }
            }
            MediaEvent::Released(ReleaseOutcome::Unknown(_)) => {
                eprintln!("[pion-native] draft media cleanup outcome unknown");
            }
            MediaEvent::Released(_) => {} // Private cleanup never changes a draft.
        }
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
        self.page.insert(ticket, PageFlight { route, selection, viewport, placement, guard: PageGuard::Explicit });
        Ok(ticket)
    }

    /// This pump does not depend on rendering, including while the window is
    /// hidden. Use the successful shared-frame receipt only for initial startup.
    pub fn poll(&mut self, frame_submitted: bool, history_visible: bool, history_input_allowed: bool, tool_images_visible: bool, media_visible: bool, references_allowed: bool, clipboard_visible: bool, content: &Entity<MainView>, window: &mut Window, cx: &mut App) -> (bool, bool) {
        // Gate the private media lane before handling any queued disclosure or reply.
        let mut changed = self.chat.set_tool_images_visible(tool_images_visible);
        if !tool_images_visible {
            // The parent transcript can skip layout entirely (e.g. a child
            // takes over), so also retire the private atlas sources here.
            for image in std::mem::take(&mut self.tool_image_display).into_values().flatten() {
                let _ = window.drop_image(image);
            }
        }
        for (source, open) in self.tool_image_intents.take() {
            changed = true;
            if !open {
                self.chat.hide_tool_image(&source);
                self.tool_image_display.remove(&source.key());
            } else if tool_images_visible && history_input_allowed && window.is_window_active()
                && self.chat.request_tool_image(&source).is_ok() {
                self.tool_image_display.entry(source.key()).or_insert(None);
            }
        }
        self.workbench_navigation_tick(content, window, cx);
        self.project_picker_tick(content, window, cx);
        if frame_submitted && let Some(paths) = self.paths.take() {
            let _ = self.owner.borrow_mut().connect(paths);
            changed = true;
        }
        let media_was_busy = self.media.is_busy();
        let paste_allowed = clipboard_visible && history_input_allowed;
        let owner_was_joined = self.owner.borrow().close_observed();
        self.layout_port.pump(&mut self.owner.borrow_mut(), &self.chat.tickets());
        let events = self.owner.borrow_mut().poll();
        let mut pending_target = None;
        // Navigation is a handoff for this poll turn only.
        self.pending_command_pane = None;
        if !history_input_allowed || !window.is_window_active() { self.retire_model_display(); }
        if self.command_reading_visibility.is_some_and(|generation| generation != self.media_dialog.read(cx).reading_generation()) {
            self.retire_command_display();
            changed = true;
        }
        changed |= self.recheck_slash_intent(history_input_allowed, content, window, cx);
        changed |= self.poll_history_input(history_input_allowed, content, window, cx);
        let queue_input_blocked = self.queue_page.is_some()
            && (!history_visible || !media_visible || self.queue_input_unavailable(content, window, cx));
        if self.queue_input_blocked != queue_input_blocked {
            self.queue_input_blocked = queue_input_blocked;
            changed = true;
        }
        if queue_input_blocked && self.queue_actions.scope.is_some() {
            self.retire_queue_actions();
            changed = true;
        }
        self.recheck_markdown_link(history_input_allowed, content, window, cx);
        for event in events {
            self.recheck_markdown_link(history_input_allowed, content, window, cx);
            self.markdown_link_event(&event);
            if self.terminal.update(cx, |pane, cx| pane.owner_event(&event, cx)) { continue; }
            changed = true;
            self.workbench_owner_event(&event, content, window, cx);
            self.project_picker_event(&event, content, window, cx);
            self.slash_mode_event(&event, history_input_allowed, content, window, cx);
            // Reuse the startup display.read flight and its ticket/epoch admission.
            let display_read = self.layout_port.event(&self.owner.borrow(), &event);
            changed |= display_read;
            if display_read && let OwnerEvent::Response(response) = &event
                && response.method == Method::DisplayRead
                && let Some(metadata) = response.result.as_ref().ok().and_then(|value| Metadata::parse(value).ok())
                && metadata.ready
            {
                self.show_duration = metadata.preferences.show_duration.unwrap_or(true);
            }
            self.favorites.event(&mut self.owner.borrow_mut(), &self.chat.tickets(), &event);
            self.reference_owner_event(&event, references_allowed, content, window, cx);
            self.auth.owner_event(&event);
            self.sync_auth_device_code(cx);
            // Process every retirement even if the descriptor would return
            // to the same value later in this batch, before the next paint.
            changed |= self.recheck_auth_text(cx);
            changed |= self.observe_prepared_models(history_visible);
            let current = self.chat.selection().filter(|s| self.active && history_visible && self.chat.draft_selection_ready()
                && Some(*s) == self.model_scope.as_ref());
            self.models.owner_event(&event, current);
            if let Some(outcome) = self.slash_owner_event(&event, history_input_allowed, content, window, cx) {
                self.finish_command(outcome, content, window, cx);
            }
            let current = if media_visible && self.media_active(cx) { self.media_context(content, window, cx) } else { None };
            changed |= self.update_media_view(media_visible, current.as_ref(), content, window, cx);
            self.check_rich_paste(paste_allowed, content, window, cx);
            if let Some(output) = self.media.on_event(self.chat.epoch(), &event, current.as_ref()) {
                self.adopt_media_event(output, paste_allowed, content, window, cx);
            }
            self.reading.wire_event(self.chat.epoch(), &event);
            if let Some(result) = self.draft_catalog.handle_event(self.chat.epoch(), &event) {
                match result {
                    Ok(routes) => self.recovered_drafts = Some(routes),
                    Err(_) => self.notice = Some("草稿列表未载入 · 已有草稿保留"),
                }
            }
            if let Some(output) = self.drafts.handle_event(self.chat.epoch(), &event) {
                self.adopt_draft_event(output, content, window, history_visible, cx);
            }
            if let OwnerEvent::Response(response) = &event
                && matches!(response.method, Method::HistoryPage | Method::HistoryIndex)
            {
                self.reading.guard_history_reply(&mut self.chat, response.ticket, content, history_visible, cx);
                if response.method == Method::HistoryIndex {
                    self.guard_history_index(response.ticket, history_input_allowed, content, cx);
                }
            }
            if let OwnerEvent::Response(response) = &event
                && response.method == Method::HistoryPage
                && let Some(flight) = self.page.get_mut(&response.ticket)
            {
                let current = content.read(cx).history_viewport(&flight.route);
                if matches!(&flight.guard, PageGuard::Edge(_))
                    && let (Some((before, offset)), Some((bounds, now))) = (flight.viewport, current)
                    && before == bounds
                    && let HistoryPlacement::Preserve { relative_y, .. } = &mut flight.placement
                {
                    // Same-direction wheel/touch movement during the actual
                    // read stays attached to the original certified SDK row.
                    *relative_y += now.y - offset.y;
                    flight.viewport = current;
                }
                if !history_input_allowed || self.chat.selection_revision() != flight.selection
                    || !flight.guard.current(content.read(cx), &flight.route)
                    || self.chat.route() != Some(flight.route.as_str()) || current != flight.viewport
                {
                    self.chat.retire_history_page(response.ticket);
                }
            }
            pending_target = self.pending_jump_receipt(&event).or(pending_target);
            let discovering_workspace = !self.chat.has_workspace();
            let output = self.chat.handle_event(event);
            if discovering_workspace && self.chat.has_workspace() {
                self.draft_catalog = DraftCatalog::new(self.chat.epoch(), self.chat.cwd().to_owned());
            }
            if !matches!(&output, Some(BackendEvent::QueueEditFinished { .. }))
                && self.queue_edit_capture.as_ref().is_some_and(|c| {
                    self.queue_scope(cx) != Some(c.scope) || !self.chat.queue_edit_source_current()
                })
            {
                self.queue_edit_capture = None;
            }
            // Retire invalid captures even when several receipts arrive before the next paint.
            self.recheck_queue_actions();
            if let Some(output) = output {
                self.update_panel(cx);
                match output {
                    BackendEvent::Owner(event) => {
                        if matches!(&event, OwnerEvent::Closed { .. }) {
                            self.page.clear();
                            self.reset_history_navigation();
                            self.placement = None;
                        }
                        self.panel_event(event, cx);
                    }
                    BackendEvent::HistoryIndexFinished { ticket, accepted, current } => {
                        self.reading.history_event(&self.chat, ticket, true, accepted, current);
                        self.finish_history_index(ticket, accepted && current, content, cx);
                    }
                    BackendEvent::HistoryFinished { ticket, accepted, current } => {
                        self.reading.history_event(&self.chat, ticket, false, accepted, current);
                        if let Some(flight) = self.page.remove(&ticket)
                            && accepted && current && history_visible
                            && (!flight.guard.is_bottom() || self.chat.history().is_some_and(|b| b.loaded() && !b.can_newer()))
                        {
                            self.placement = Some(flight);
                        }
                    }
                    BackendEvent::QueueEditFinished { ticket, publish } => {
                        if self.queue_edit_capture.as_ref().is_some_and(|c| c.ticket == ticket)
                            && let Some(capture) = self.queue_edit_capture.take()
                            && publish && history_visible && media_visible && self.queue_scope(cx) == Some(capture.scope)
                            && !self.queue_input_unavailable(content, window, cx)
                        {
                            self.restore_queue_edit(ticket, &capture.draft, content, window, cx);
                        }
                    }
                    BackendEvent::SendFinished { route, receipt, outcome, failure, current } => {
                        let editor = content.update(cx, |view, cx| view.completed_backend_draft_receipt(&route, window, cx));
                        let ack = self.drafts.acknowledge_send(&route, &receipt, &outcome, editor.as_ref());
                        if matches!(ack, SendAck::Locked | SendAck::NotOurs) {
                            self.notice = Some("草稿事务待确认 · 原稿已保留");
                        } else if current {
                            if matches!(outcome, SendOutcome::NotSent) && failure == Some(SendFailure::ModelUnavailable) {
                                self.model_recovery = self.chat.selection().filter(|s| s.route == route
                                    && s.revision == receipt.selection && s.target == receipt.target).cloned();
                            }
                            self.notice = match outcome {
                                SendOutcome::Accepted(_) => None,
                                SendOutcome::NotSent => Some(failure.map_or("消息未发出，草稿已保留。", |reason| reason.notice())),
                                SendOutcome::Unknown => Some("发送结果未知，原草稿已保留。请先核对会话历史，避免重复发送。"),
                            };
                        }
                    }
                    BackendEvent::StopFinished { outcome, current: true } => {
                        self.notice = match outcome {
                            // Runtime state owns the ongoing/idle label, not the Stop ACK.
                            StopOutcome::Accepted => None,
                            StopOutcome::NotSent => Some("停止请求未发出。"),
                            StopOutcome::Unknown => Some("停止结果未知，当前会话已暂停再次发送。"),
                        };
                    }
                    _ => {},
                }
            }
        }
        if let Some((selection, generation, ticket)) = self.unread_selection.as_ref() {
            if self.chat.selection() != Some(selection) { self.unread_selection = None; }
            else if self.active && history_visible && window.is_window_active()
                && (!self.chat.interactive() || selection.target.cwd != self.chat.cwd() || self.chat.draft_selection_ready())
                && self.chat.history().is_some_and(|history| history.image_page_ticket() == Some(*ticket))
                && let Some(path) = selection.target.session_path.as_deref() {
                self.unread.read(path, *generation);
                self.unread_selection = None;
                changed = true;
            }
        }
        if let Some((selection, jump, result)) = pending_target
            && history_input_allowed && selection == self.chat.selection_revision()
            && !self.queue_input_unavailable(content, window, cx)
        {
            if self.admits_pending_jump(&jump, cx) && result.is_ok_and(|value|
                self.chat.select_pending_target(&jump.scope.cwd, &jump.scope.path, &value).is_ok()) {
                self.retire_inline_references(cx);
                self.retire_close_offer();
                self.reading.retire(&mut self.chat);
                self.media.retire();
                self.removed = None;
                self.retire_command_display();
                self.update_panel(cx);
                self.notice = None;
            } else {
                self.notice = Some("待处理会话已结束或身份未核验。");
            }
        }
        if self.model_scope.is_some() && self.model_scope.as_ref() != self.model_selection() {
            self.retire_model_display();
            changed = true;
        }
        if self.model_recovery.as_ref() != self.chat.selection() { self.model_recovery = None; }
        if self.owner.borrow().close_observed() {
            if !owner_was_joined {
                self.auth.owner_joined();
                changed = true;
            }
            self.media.owner_joined();
            self.references.owner_joined();
            self.reference_request = None;
            self.commands.owner_joined();
            self.models.owner_joined();
        }
        let queue_draft = self.queue_scope(cx).and_then(|_| self.queue_edit_draft(content, cx));
        changed |= self.queue_actions.set_edit_draft(queue_draft);
        changed |= self.recheck_auth_text(cx);
        changed |= self.draft_cycle(content, window, cx, history_visible, false);
        if history_visible && !self.rewind_holds_selection() && !self.workbench_preclose_pending() {
            changed |= self.chat.advance_draft_start();
        }
        changed |= self.advance_prepared_models(history_visible, cx);
        let current = if media_visible && self.media_active(cx) { self.media_context(content, window, cx) } else { None };
        changed |= self.update_media_view(media_visible, current.as_ref(), content, window, cx);
        if let Some(removed) = self.removed.as_ref() {
            let current = current.as_ref().filter(|c| c.selection == removed.context.selection);
            if current.is_none() || self.drafts.error(&removed.context.selection).is_some() {
                // Keep the Node snapshot if authority or durable publication is uncertain.
                self.removed = None;
                changed = true;
            } else if let Some(c) = current.filter(|c| c.draft.revision >= removed.context.draft.revision
                && self.drafts.saved_exact(&c.selection, &c.draft))
            {
                let RemovedMedia { kind, id, .. } = self.removed.take().unwrap();
                let _ = self.media.release(c.clone(), kind, &id);
                changed = true;
            }
        }
        self.check_rich_paste(paste_allowed, content, window, cx);
        let output = self.media.drive(&mut self.owner.borrow_mut(), &self.chat.tickets(), current.as_ref());
        if let Some(output) = output { self.adopt_media_event(output, paste_allowed, content, window, cx); changed = true; }
        if media_was_busy && !self.media.is_busy() && self.notice == Some("正在准备所选文件…") {
            self.notice = None;
            changed = true;
        }
        if self.active && self.chat.interactive() && self.chat.has_workspace() {
            let tickets = self.chat.tickets();
            if self.draft_catalog.tick(&mut self.owner.borrow_mut(), &tickets).is_err() {
                self.notice = Some("草稿列表未载入 · 已有草稿保留");
                changed = true;
            }
        }
        if history_input_allowed && window.is_window_active() { changed |= self.chat.advance_row_open(); }
        changed |= self.reading.tick(&mut self.chat, content, history_visible, cx);
        changed |= self.prefetch_history_index(history_input_allowed && window.is_window_active(), content, cx);
        self.advance_slash_mode(history_input_allowed, content, window, cx);
        self.sync_inline_references(references_allowed, false, content, window, cx);
        changed |= self.recheck_slash_intent(history_input_allowed, content, window, cx);
        self.dirty |= changed;
        // Use the exact selected target even when chat itself is unmounted.
        // The terminal service independently rechecks cwd membership.
        let scope = self.chat.selection().filter(|s| s.revision == self.chat.selection_revision())
            .map(|s| (s.revision, s.target.cwd.clone()));
        self.terminal.update(cx, |pane, cx| {
            pane.set_scope(scope, window, cx);
            pane.poll(&mut self.owner.borrow_mut(), &self.chat.tickets(), cx);
        });
        let keep = self.paths.is_some() || self.owner.borrow().is_pending();
        (keep, changed)
    }

    fn adopt_draft_event(&mut self, event: DraftEvent, content: &Entity<MainView>, window: &mut Window, visible: bool, cx: &mut App) {
        let (update, clear) = match event {
            DraftEvent::Restore(update) => {
                if !visible || !self.chat.draft_selection_ready() || self.chat.selection() != Some(&update.selection) {
                    let _ = self.drafts.set_selection(None);
                    return;
                }
                (update, false)
            }
            DraftEvent::ClearEditor(update) => (update, true),
        };
        let route = &update.selection.route;
        let current = if !clear && self.drafts.rewind_frozen(&update.selection) && self.rewind_editor_deferred(cx) { None }
            else { content.update(cx, |view, cx| view.completed_backend_draft_receipt(route, window, cx)) };
        if !clear {
            self.drafts.check_rewind_editor(&update.selection, content.read(cx).backend_draft_entity(route, cx), current.as_ref());
        }
        let applied = self.drafts.adopt_editor(&update, current.as_ref(), |text, media| {
            content.update(cx, |view, cx| if clear {
                if !view.clear_backend_draft(route, &update.captured, window, cx) { return None; }
                view.backend_draft_receipt(route, cx)
            } else { view.restore_backend_draft(route, &update.captured, text, media, window, cx) })
        });
        if applied.is_err() { self.notice = Some("草稿恢复暂停 · 原稿已保留"); }
        if matches!(applied, Ok(true)) && let Some(target) = &update.allocated_target {
            self.consumed_drafts.insert(route.clone());
            self.draft_debounce.remove(route);
            // A fresh host selection grants the allocated key authority. The
            // hold remains in force until this reply and editor CAS have drained.
            if self.chat.route() == Some(route.as_str()) {
                let _ = self.chat.renew_allocated_draft_authority(route, target);
            }
        }
    }

    fn draft_cycle(&mut self, content: &Entity<MainView>, window: &mut Window, cx: &mut App, exposed: bool, closing: bool) -> bool {
        if !self.chat.interactive() { return false; }
        let mut changed = false;
        let tickets = self.chat.tickets();
        for s in self.drafts.pending_clears() {
            match self.drafts.flush_clear(&mut self.owner.borrow_mut(), &tickets, &s) {
                Ok(Some(_)) => { changed = true; break; }
                Ok(None) => {}
                Err(reason) => { self.drafts.lock_source(&s, reason); changed = true; }
            }
        }
        let hold = self.drafts.transaction_pending();
        self.sync_selection_hold();
        let visible = self.chat.selection().filter(|s| exposed && !hold && !self.rewind_holds_selection() && self.chat.draft_selection_ready()
            && BackendDrafts::scope(s).is_some()).cloned();
        // A WM preflight only flushes accepted sources. Keep current draft
        // authority intact so an unsuccessful close doesn't retire the editor intent.
        if !closing && (visible.is_some() || !self.preserve_rewind_draft_selection()) {
            let _ = self.drafts.set_selection(visible.as_ref());
        }
        if let Some(s) = visible.as_ref().filter(|_| !hold && !self.drafts.is_pending()) {
            let editor = if self.drafts.rewind_frozen(s) && self.rewind_editor_deferred(cx) { None }
                else { content.update(cx, |view, cx| view.completed_backend_draft_receipt(&s.route, window, cx)) };
            self.drafts.check_rewind_editor(s, content.read(cx).backend_draft_entity(&s.route, cx), editor.as_ref());
            match self.drafts.request_source(&mut self.owner.borrow_mut(), &tickets, s, editor.as_ref()) {
                Ok(Some(_)) => changed = true,
                Ok(None) => {},
                Err(reason) => { self.drafts.lock_source(s, reason); changed = true; }
            }
        }
        if hold { return changed; }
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
            if (!closing && now < deadline.1) || self.drafts.is_pending() { continue; }
            let Some(editor) = content.update(cx, |view, cx| view.completed_backend_draft_receipt(&s.route, window, cx)) else { continue; };
            match self.drafts.flush(&mut self.owner.borrow_mut(), &tickets, &s, &editor) {
                Ok(Some(_)) => { changed = true; break; }
                Ok(None) => {},
                Err(reason) => { self.drafts.lock_source(&s, reason); changed = true; }
            }
        }
        changed
    }

    pub(super) fn close_notice(&self) -> Option<&str> { self.close_notice.as_deref() }

    fn close_pending_action(&mut self, cx: &App) -> Option<&'static str> {
        // Only adapter receipts hold preflight; auth service retirement itself
        // may be needed to cancel and drain the underlying work.
        let (owner_ready, close_observed) = {
            let owner = self.owner.borrow();
            (owner.state() == OwnerState::Ready, owner.close_observed())
        };
        [
            (self.chat.mutation_pending(), "启动、发送、续聊、停止、队列或信任操作"),
            (self.panel.read(cx).resolution_pending(), "权限或提问答复"),
            (self.drafts.is_pending() || self.drafts.transaction_pending(), "草稿读取、保存或清理"),
            (self.workbench_preclose_pending(), "工作台操作"),
            (self.slash_modes.busy(), "模式切换"),
            (owner_ready && self.auth.pending(), "认证操作"),
            (owner_ready && self.layout_port.save_pending(), "布局保存"),
            (!close_observed && self.media.is_pending(), "附件操作"),
            (!close_observed && self.references.pending(), "引用操作"),
            (!close_observed && self.commands.pending(), "命令"),
            (!close_observed && self.models.pending(), "模型操作"),
        ].into_iter().find_map(|(pending, label)| pending.then_some(label))
            .or_else(|| self.reading.close_pending(&self.chat).then_some("阅读位置操作"))
    }

    fn retire_close_offer(&mut self) {
        if self.close_offer.take().is_some() {
            self.close_notice = Some("关窗确认已失效。请回到对应草稿，再次关闭窗口以重新检查。".into());
            self.dirty = true;
        }
    }

    fn allow_draft_close(&mut self, token: u64, content: &Entity<MainView>, window: &mut Window, cx: &mut App) {
        // Root has already checked visibility, focus traps, chooser and composer IME.
        if token != self.close_token { return; }
        let Some((revision, offer)) = self.close_offer.take() else { return; };
        let still_exact = revision == self.chat.selection_revision()
            && self.chat.selection().is_none_or(|s| s.route != offer.selection.route || s == &offer.selection)
            && self.close_pending_action(cx).is_none()
            && content.update(cx, |view, cx| view.completed_backend_draft_receipt(&offer.selection.route, window, cx))
                .is_some_and(|editor| self.drafts.discard_proof(&offer.selection, &editor).as_ref() == Some(&offer.proof));
        self.close_notice = Some(if still_exact {
            self.close_approvals.insert(offer.selection.route.clone(), offer);
            "已确认本次编辑。请再次关闭窗口；其他未保存草稿仍需分别处理。"
        } else {
            "本次确认已失效。草稿仍保留，请再次关闭窗口以重新检查。"
        }.into());
        self.dirty = true;
    }

    fn close_draft_name(&self, route: &str) -> String {
        let title: String = self.rows.iter().find(|(key, _)| key == route).into_iter()
            .flat_map(|(_, title)| title.chars()).filter(|c| !c.is_control()).take(48).collect();
        // The persisted route contains an internal NUL separator and a path.
        // Use the actual session/UUID identity with the sidebar title instead.
        let id = route.split_once('\0').map(|(_, id)| id)
            .or_else(|| route.strip_prefix("local-draft:")).unwrap_or(route);
        if title.is_empty() { id.to_owned() } else { format!("{title} · {id}") }
    }

    fn draft_blocks_close(&mut self, content: &Entity<MainView>, can_offer: bool, cx: &App) -> bool {
        let view = content.read(cx);
        let shown = self.chat.selection().filter(|s| self.active
            && view.active_backend_media_route(cx) == Some(s.route.as_str()));
        let mut sources = self.drafts.sources();
        if let Some(s) = self.chat.selection().filter(|s| BackendDrafts::scope(s).is_some())
            && !sources.contains(s)
        {
            sources.push(s.clone());
        }
        // Each approval belongs to one journal source and one editor revision.
        // Offer parked sources individually too: reselecting one can change its
        // selection generation and invalidate the original rejection proof.
        let mut accepted = BTreeSet::new();
        let registered: BTreeSet<_> = sources.iter().map(|s| s.route.as_str()).collect();
        let mut first_hidden = None;
        let mut current_issue = None;
        let mut offer = None;
        let mut blocked = 0;
        let empty = DraftReceipt { revision: 0, text: String::new(), attachment_ids: Vec::new(), reference_ids: Vec::new() };
        for s in &sources {
            let editor = view.backend_draft_receipt(&s.route, cx);
            // Even if the editor slot is missing, check the journal locks. Only
            // a real cached receipt may authorize discarding unsaved edits.
            if self.drafts.close_safe(s, editor.as_ref().unwrap_or(&empty)) { continue; }
            let fresh_scope = self.chat.selection().is_none_or(|current| current.route != s.route || current == s);
            if fresh_scope && self.close_approvals.get(&s.route).is_some_and(|approval| &approval.selection == s
                && editor.as_ref().is_some_and(|editor| self.drafts.close_safe_after_discard(s, editor, &approval.proof)))
            {
                accepted.insert(s.route.as_str());
                continue;
            }
            blocked += 1;
            let visible = shown == Some(s);
            let issue = self.drafts.close_issue(s).unwrap_or("草稿尚未确认保存");
            if visible { current_issue = Some(issue); }
            else { first_hidden.get_or_insert((s.route.as_str(), issue)); }
            if can_offer && self.active && fresh_scope && (offer.is_none() || visible)
                && let Some(proof) = editor.as_ref().and_then(|editor| self.drafts.discard_proof(s, editor))
            {
                offer = Some(DraftDiscard { selection: s.clone(), proof });
            }
        }
        self.close_approvals.retain(|route, _| accepted.contains(route.as_str()));
        // A draft can be parked before it ever obtains journal authority. It
        // has no discard proof, but its editor content still counts at close.
        for route in self.projected_draft_routes.iter().filter(|route| !registered.contains(route.as_str())) {
            if !view.backend_draft_receipt(route, cx).is_some_and(|editor| !empty_draft(&editor)) { continue; }
            blocked += 1;
            let issue = "草稿尚未取得保存回执";
            if self.active && view.active_backend_media_route(cx) == Some(route.as_str()) { current_issue = Some(issue); }
            else { first_hidden.get_or_insert((route.as_str(), issue)); }
        }
        if blocked == 0 { return false; }
        self.close_notice = Some(if let Some(offer) = offer {
            let visible = shown == Some(&offer.selection);
            let source = if visible { "当前草稿".to_owned() }
                else { format!("未显示的草稿（{}）", self.close_draft_name(&offer.selection.route)) };
            self.close_offer = Some((self.chat.selection_revision(), offer));
            let mut notice = format!("{source}：本次编辑已确认未保存。确认后请再次关闭窗口。");
            if let Some(issue) = current_issue.filter(|_| !visible) {
                notice.push_str(&format!("当前草稿：{issue}。"));
            } else if blocked > 1 {
                notice.push_str("其他草稿仍需分别处理。");
            }
            notice
        } else if let Some(issue) = current_issue {
            format!("当前草稿：{issue}。请保留编辑并检查草稿状态，再次关闭窗口。")
        } else if let Some((route, issue)) = first_hidden {
            format!("未显示的草稿（{}）：{issue}。请回到对话逐一检查，再次关闭窗口。", self.close_draft_name(route))
        } else {
            "草稿尚未确认保存。请保留编辑并检查草稿状态。".into()
        });
        true
    }

    pub fn confirm_close(&mut self, content: &Entity<MainView>, window: &mut Window, cx: &mut App) -> bool {
        self.retire_inline_references(cx);
        self.close_offer = None;
        let next_token = self.close_token.checked_add(1);
        if let Some(token) = next_token { self.close_token = token; }
        if self.chat.interactive() && content.update(cx, |view, cx| view.backend_draft_has_preedit(window, cx)) {
            self.close_notice = Some("请先完成输入法编辑，再关闭窗口。".into());
            self.dirty = true;
            return false;
        }
        self.media.retire();
        self.retire_command_display();
        self.draft_cycle(content, window, cx, false, true);
        if let Some(action) = self.close_pending_action(cx) {
            self.close_notice = Some(format!("关窗正在等待{action}的回执。操作结束后请再次关窗。"));
            self.dirty = true;
            return false;
        }
        if self.chat.interactive() && self.draft_blocks_close(content, next_token.is_some(), cx) {
            self.dirty = true;
            return false;
        }
        if self.reading.write_unknown() {
            eprintln!("[pion-native] reading position write outcome unconfirmed at shutdown");
        }
        self.draft_catalog.retire();
        self.reading.retire(&mut self.chat);
        self.retire_command_display();
        self.auth.hide();
        // The existing owner shutdown and post-window join still cover auth,
        // including requests that need shutdown to begin draining.
        self.chat.close();
        true
    }

    pub(crate) fn admits_pending_jump(&self, jump: &PendingJump, cx: &App) -> bool {
        self.owner.borrow().state() == OwnerState::Ready
            && self.chat.interactive()
            && self.panel.read(cx).pending_navigation().current(jump)
    }

    pub(crate) fn request_pending_jump(&mut self, jump: PendingJump, cx: &mut App) {
        if !self.active || self.pending_jump.is_some() || !self.admits_pending_jump(&jump, cx) { return; }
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

    fn unread_routes(&self) -> impl Iterator<Item = (crate::sidebar::footer_unread::UnreadTarget, String)> {
        use crate::sidebar::footer_unread::UnreadTarget;
        // Only unread arrivals can appear in the projection. Check them before
        // verifying the route or allocating any owned strings.
        self.chat.pending_routes().filter(move |(cwd, path, route, _)| *cwd == self.chat.cwd()
            && self.unread.generation(path).is_some() && self.chat.listed_sidebar_route(route))
            .filter_map(move |(cwd, path, route, title)| Some((UnreadTarget { cwd: cwd.into(), path: path.into(),
                route: Some(route.into()), session_id: Some(self.chat.unread_row_id(route)?.into()), generation: 0 }, title.into())))
    }

    pub(crate) fn admits_unread_jump(&self, jump: &crate::sidebar::footer_unread::UnreadTarget) -> bool {
        if self.owner.borrow().state() != OwnerState::Ready || self.unread.generation(&jump.path) != Some(jump.generation)
            || self.pending_jump.is_some() || self.workbench_destination_pending() || self.project_picker.pending() { return false; }
        self.unread.rows(self.unread_routes().filter(|(target, _)| target.path == jump.path))
            .iter().any(|row| row.target.as_ref() == Some(jump))
    }

    pub fn project_sidebar(&mut self, sidebar: &Entity<SidebarView>, allow_favorite_intent: bool, cx: &mut App) {
        if !self.chat.has_workspace() { return; }
        let intent = sidebar.update(cx, |view, _| view.take_favorite_intent()).filter(|intent| {
            use crate::sidebar::favorites::FavoriteIntent;
            allow_favorite_intent && match intent {
                FavoriteIntent::Reload => true,
                FavoriteIntent::Set { route, cwd, path, .. } => self.chat.route() == Some(route.as_str())
                    && self.chat.pending_routes().any(|(c, p, r, _)| c == cwd && p == path && r == route),
            }
        });
        self.favorites.sync(&mut self.owner.borrow_mut(), &self.chat.tickets(), self.chat.cwd(), intent);
        let catalog_scope_changed = self.sidebar_organizer.catalog_cwd != self.chat.cwd();
        if !catalog_scope_changed {
            let revision = self.chat.route_catalog_revision();
            let favorites = self.favorites.project();
            if revision == u64::MAX || self.favorites_published.as_ref().is_none_or(|(previous, snapshot)|
                *previous != revision || snapshot.cwd != favorites.cwd || snapshot.status != favorites.status
                    || snapshot.writable_snapshot != favorites.writable_snapshot || !Rc::ptr_eq(&snapshot.paths, &favorites.paths))
            {
                sidebar.update(cx, |view, cx| {
                    let targets = self.chat.pending_routes().filter(|(cwd, path, route, _)| *cwd == self.chat.cwd()
                        && !route.starts_with("local-draft:") && crate::backend_favorites::valid_path(path))
                        .map(|(_, path, route, _)| (route.into(), path.into()));
                    if view.project_favorites(favorites.clone(), targets) { cx.notify(); }
                });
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
        let unread = self.unread.rows(self.unread_routes());
        sidebar.update(cx, |view, cx| view.set_unread_rows(unread, ready && self.unread.verified(), cx));
        let route = self.chat.route();
        let recovered = self.recovered_drafts.take().map(|mut routes| {
            routes.retain(|route| !self.consumed_drafts.contains(route) && self.chat.is_unallocated_route(route));
            routes
        });
        if !catalog_scope_changed && !self.dirty && recovered.is_none() && sidebar.read(cx).active_session().as_deref() == route {
            self.sync_sidebar_organizer(sidebar, cx);
            return;
        }
        // The chat dirty bit also covers streaming and draft changes. Compare
        // borrowed labels before allocating a fresh catalog for the sidebar.
        let rows_changed = catalog_scope_changed || self.chat.sidebar_rows()
            .ne(self.rows.iter().map(|(key, name)| (key.as_str(), name.as_str())));
        let interactive = self.chat.has_workspace() && self.chat.interactive() && self.owner.borrow().state() == OwnerState::Ready;
        if rows_changed || recovered.is_some() || sidebar.read(cx).active_session().as_deref() != route {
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
            let facts = self.chat.sidebar_session_facts().map(|(route, running, mtime, tokens)|
                (route.to_owned(), running, mtime, tokens));
            let changed = view.project_session_facts(self.chat.cwd(), facts);
            let gate_changed = view.set_row_task_history_available(self.chat.row_history_available());
            if changed || gate_changed { cx.notify(); }
        });
        self.sync_sidebar_organizer(sidebar, cx);
    }

    fn retire_queue_actions(&mut self) {
        self.queue_actions.set_scope(None);
        self.queue_edit_capture = None;
        self.queue_error = None;
    }

    fn queue_input_unavailable(&self, content: &Entity<MainView>, window: &mut Window, cx: &mut App) -> bool {
        !window.is_visible() || !window.is_window_active() || !content.read(cx).workspace_focus_available()
            || gpui_base::active_focus_trap(window, cx).is_some()
            || content.update(cx, |view, cx| view.navigation_blocked(window, cx, false))
            || self.panel.update(cx, |view, cx| view.question_composing(window, cx))
    }

    fn queue_scope(&self, cx: &App) -> Option<QueuePageScope> {
        let page = self.queue_page?;
        let input_generation = self.panel.read(cx).input_generation();
        (self.active && self.chat.panel_active() && !self.queue_input_blocked && input_generation != u64::MAX).then_some(QueuePageScope {
            selection: self.chat.selection_revision(), page, input_generation,
        })
    }

    fn queue_send_allowed(&self) -> bool {
        !self.commands.pending() && !self.models.pending() && self.chat.queue_send_allowed()
    }

    fn queue_edit_draft(&self, content: &Entity<MainView>, cx: &App) -> Option<DraftReceipt> {
        let selection = self.media_selection()?;
        if self.media_active(cx) || self.reference_preparing() || self.commands.pending() || self.models.pending() {
            return None;
        }
        content.read(cx).queue_edit_draft(&selection.route, cx)
    }

    fn capture_queue_edit(&mut self, ticket: u64, scope: QueuePageScope, draft: DraftReceipt, content: &Entity<MainView>, cx: &mut App) {
        self.queue_edit_capture = Some(QueueEditCapture { ticket, scope, draft });
        content.update(cx, |view, cx| view.set_backend_draft_frozen(true, cx));
        self.queue_actions.set_edit_draft(None);
    }

    fn restore_queue_edit(&mut self, ticket: u64, draft: &DraftReceipt, content: &Entity<MainView>, window: &mut Window, cx: &mut App) {
        if self.queue_edit_draft(content, cx).as_ref() != Some(draft) { return; }
        let Some(route) = self.chat.route() else { return; };
        let Some((text, media)) = self.chat.retained_queue_edit(ticket) else { return; };
        if content.update(cx, |view, cx| view.restore_queue_edit(route, draft, text, media, window, cx)) {
            // The ordinary draft cycle observes the new receipt and journals text + media together.
            self.chat.acknowledge_queue_edit(ticket);
        }
    }

    fn project_queue_edit_recovery(&mut self, actions: &mut Vec<(WorkspaceAction, gpui::SharedString)>) {
        let recovery = self.queue_actions.edit_draft.as_ref().and_then(|_| self.chat.queue_edit_recovery());
        if self.queue_actions.recovery.map(|(previous, _)| previous) != recovery {
            self.queue_actions.recovery = recovery.and_then(|action| Some((action, self.queue_actions.token()?)));
        }
        if let Some((action, token)) = self.queue_actions.recovery {
            let label = match action {
                QueueEditRecovery::Retry(_) => "核对原排队消息",
                QueueEditRecovery::Restore(_) => "恢复已取回草稿",
            };
            actions.push((WorkspaceAction::RecoverQueueEdit(token), label.into()));
        }
    }

    fn recover_queue_edit(&mut self, token: u64, content: &Entity<MainView>, window: &mut Window, cx: &mut App) {
        self.dirty = true;
        let Some(scope) = self.queue_scope(cx) else { return; };
        if self.queue_actions.scope != Some(scope) || self.queue_input_unavailable(content, window, cx) {
            self.retire_queue_actions();
            return;
        }
        let draft = self.queue_edit_draft(content, cx);
        self.queue_actions.set_edit_draft(draft.clone());
        let Some(draft) = draft else { return; };
        let Some((action, _)) = self.queue_actions.recovery.filter(|(a, t)| *t == token && Some(*a) == self.chat.queue_edit_recovery()) else { return; };
        self.queue_actions.recovery = None;
        self.queue_error = None;
        match action {
            QueueEditRecovery::Restore(ticket) => self.restore_queue_edit(ticket, &draft, content, window, cx),
            QueueEditRecovery::Retry(original) => match self.chat.retry_queue_edit(original) {
                Ok(ticket) => self.capture_queue_edit(ticket, scope, draft, content, cx),
                Err(reason) => self.queue_error = Some(reason),
            },
        }
    }

    fn recheck_queue_actions(&mut self) {
        if self.queue_actions.scope.is_none() { return; }
        if self.queue_actions.recovery.is_some_and(|(action, _)| Some(action) != self.chat.queue_edit_recovery()) {
            self.queue_actions.recovery = None;
        }
        let pending = self.chat.queue_remove_pending();
        let send_allowed = self.queue_send_allowed();
        if !self.chat.queue_edit_allowed() {
            self.queue_actions.offers.retain(|row| row.operation != QueueOperation::Edit);
            if self.queue_actions.confirmation.as_ref().is_some_and(|row| row.operation == QueueOperation::Edit) {
                self.queue_actions.confirmation = None;
            }
        }
        self.queue_actions.retain_current(send_allowed, |index| {
            if pending { None } else { self.chat.queue_remove_target(index) }
        });
    }

    fn queue_row_action(&mut self, action: WorkspaceAction, content: &Entity<MainView>, window: &mut Window, cx: &mut App) {
        self.dirty = true;
        let scope = self.queue_scope(cx);
        if scope.is_none() || self.queue_actions.scope != scope || self.queue_input_unavailable(content, window, cx) {
            self.retire_queue_actions();
            return;
        }
        let draft = self.queue_edit_draft(content, cx);
        self.queue_actions.set_edit_draft(draft.clone());
        self.recheck_queue_actions();
        match action {
            WorkspaceAction::OfferQueue(operation, token) => {
                if self.queue_actions.offer(operation, token).is_some() { self.queue_error = None; }
            }
            WorkspaceAction::CancelQueue(operation, token) => {
                let _ = self.queue_actions.take_confirmation(operation, token);
            }
            WorkspaceAction::ConfirmQueue(operation, token) => {
                // Recheck the captured absolute row above, then spend this exact
                // operation's confirmation before handing its target to the backend.
                let Some(row) = self.queue_actions.take_confirmation(operation, token) else { return; };
                self.queue_error = match row.operation {
                    QueueOperation::Remove => self.chat.remove_queued(&row.target),
                    QueueOperation::Send => self.chat.send_queued(&row.target),
                    QueueOperation::Edit => {
                        let (Some(scope), Some(draft)) = (scope, draft) else { return; };
                        match self.chat.edit_queued(&row.target) {
                            Ok(ticket) => { self.capture_queue_edit(ticket, scope, draft, content, cx); Ok(ticket) }
                            Err(reason) => Err(reason),
                        }
                    }
                }.err();
            }
            _ => {}
        }
    }

    fn project_queue(&mut self, actions: &mut Vec<(WorkspaceAction, gpui::SharedString)>, allow_rows: bool, content: &Entity<MainView>, cx: &App) -> Option<QueueDetail> {
        // Only consume the current in-memory receipt; opening and paging never read runtime state.
        let lines = self.chat.queue_lines();
        let count = lines.as_ref().map(Vec::len);
        let page = self.queue_page.get_or_insert(0);
        let total = count.unwrap_or(0);
        *page = (*page).min(total.saturating_sub(1) / QUEUE_PAGE_SIZE);
        let start = *page * QUEUE_PAGE_SIZE;
        let end = (start + QUEUE_PAGE_SIZE).min(total);
        if *page > 0 { actions.push((WorkspaceAction::QueuePrevious(*page - 1), "上一页".into())); }
        if end < total { actions.push((WorkspaceAction::QueueNext(*page + 1), "下一页".into())); }
        let scope = if allow_rows { self.queue_scope(cx) } else { None };
        if self.queue_actions.set_scope(scope) { self.queue_error = None; }
        let draft = scope.and_then(|_| self.queue_edit_draft(content, cx));
        self.queue_actions.set_edit_draft(draft);
        self.project_queue_edit_recovery(actions);
        let pending = self.chat.queue_remove_pending();
        let send_allowed = self.queue_send_allowed();
        let edit_allowed = self.queue_actions.edit_draft.is_some() && self.chat.queue_edit_allowed();
        let chat = &self.chat;
        let target_at = |index| {
            if scope.is_some() && !pending && (start..end).contains(&index) { chat.queue_remove_target(index) } else { None }
        };
        self.queue_actions.retain_current(send_allowed, target_at);
        let rows = lines.into_iter().flatten().enumerate().skip(start).take(end - start).map(|(index, line)| {
            let mut tokens = Vec::new();
            if let Some(row) = &self.queue_actions.confirmation {
                if row.index == index {
                    let label = match row.operation {
                        QueueOperation::Remove => format!("确认移除第 {} 条", index + 1),
                        QueueOperation::Send => "确认发送此条（可能调用模型）".into(),
                        QueueOperation::Edit => "确认取回到草稿".into(),
                    };
                    actions.push((WorkspaceAction::ConfirmQueue(row.operation, row.token), label.into()));
                    actions.push((WorkspaceAction::CancelQueue(row.operation, row.token), "取消".into()));
                    tokens.push(row.token);
                }
            } else if let Some(target) = target_at(index) {
                if send_allowed && let Some(token) = self.queue_actions.project_offer(QueueOperation::Send, index, target.clone()) {
                    actions.push((WorkspaceAction::OfferQueue(QueueOperation::Send, token), "发送此条".into()));
                    tokens.push(token);
                }
                if edit_allowed && let Some(token) = self.queue_actions.project_offer(QueueOperation::Edit, index, target.clone()) {
                    actions.push((WorkspaceAction::OfferQueue(QueueOperation::Edit, token), "取回编辑".into()));
                    tokens.push(token);
                }
                if let Some(token) = self.queue_actions.project_offer(QueueOperation::Remove, index, target) {
                    actions.push((WorkspaceAction::OfferQueue(QueueOperation::Remove, token), format!("移除第 {} 条", index + 1).into()));
                    tokens.push(token);
                }
            }
            (line.into(), tokens)
        }).collect();
        let label = (total > QUEUE_PAGE_SIZE).then(|| format!("{}–{} / {total}", start + 1, end).into());
        let notice = if pending { Some("正在等待队列操作回执…") }
            else { self.queue_error.or_else(|| self.chat.queue_edit_notice()).or_else(|| self.chat.queue_remove_notice()) };
        let status = queue_status(count, notice.is_some() || self.queue_actions.recovery.is_some())?;
        Some(QueueDetail { status, label, start, notice, rows })
    }

    pub fn project_chat(&mut self, content: &Entity<MainView>, route: &str, cx: &mut App) {
        if self.chat.interactive() && !route.is_empty() && !self.projected_draft_routes.contains(route) {
            self.projected_draft_routes.insert(route.to_owned());
        }
        if self.close_offer.as_ref().is_some_and(|(revision, _)| *revision != self.chat.selection_revision()) {
            self.retire_close_offer();
        }
        // Also retire on render: window input and the F12 panel can change
        // between owner polls. A modal/focus transition never carries a confirmation.
        let queue_visible = self.chat.route() == Some(route) && content.read(cx).workspace_focus_available();
        let queue_scope = if queue_visible { self.queue_scope(cx) } else { None };
        if self.queue_actions.scope != queue_scope {
            self.retire_queue_actions();
            self.dirty = true;
        }
        self.recheck_auth_text(cx);
        if !std::mem::take(&mut self.dirty) { return; }
        let history = self.chat.history();
        let history_state = if let Some(browser) = history {
            if browser.loaded() { BackendHistory::Ready }
            else if browser.pending() { BackendHistory::Loading }
            else if browser.error().is_some() { BackendHistory::Error("可以重读当前会话".into()) }
            else { BackendHistory::Unloaded }
        } else if self.chat.route().is_some() || self.chat.listed() {
            BackendHistory::Ready
        } else { BackendHistory::Unloaded };
        let mut admitted_image_keys = BTreeSet::new();
        let mut notes = std::collections::HashMap::new();
        let rows = history.map_or_else(Vec::new, |view| {
            // Both lookups use the published EntryId, including live-only rows.
            let has_newer = view.can_newer();
            let tools = project_tool_groups(self.chat.tool_activity_groups(), tool_group_view::Scope {
                epoch: self.chat.epoch(), selection: self.chat.selection_revision(),
                source: view.source_revision().map(Rc::<str>::from),
                leaf: view.cursor().and_then(|cursor| cursor.leaf_id.as_deref()).map(Rc::<str>::from),
            }, &self.tool_image_intents, |group, call| {
                if !self.active || !self.chat.interactive() || self.chat.route() != Some(route) { return (None, None); }
                if let (EntryId::Sdk(assistant), Some(result), Some(images)) = (&group.assistant_id,
                    call.result_entry_id.as_deref(), self.chat.history_tool_images(group, call)) {
                    // The exact result is already on the page. No private image
                    // source or disclosure intent is issued for these slots.
                    return (None, history_image_strip::ToolStrip::inline(assistant, result, images));
                }
                if call.name != "pion_generate_image" { return (None, None); }
                let Some(source) = self.chat.tool_image_source(group.assistant_key, call) else {
                    let notice = (call.status == ToolStatus::Succeeded)
                        .then(|| "图片预览不可用。".to_owned());
                    return (None, history_image_strip::ToolStrip::new(std::iter::empty(), notice));
                };
                let key = source.key();
                admitted_image_keys.insert(key);
                let preview = self.chat.tool_image_preview(&source);
                let (thumbnail, pending) = match (self.tool_image_display.get_mut(&key), preview) {
                    (Some(cached), Some(pixels)) => {
                        if cached.is_none() { *cached = history_image_strip::render_thumbnail(pixels); }
                        (cached.clone(), false)
                    }
                    (Some(_), None) => (None, !self.chat.tool_image_failed(&source)),
                    (None, _) => (None, false),
                };
                // The old caption describes the preview, never the retained original.
                let dimensions = preview.map(|image| (u64::from(image.width), u64::from(image.height)));
                let strip = history_image_strip::ToolStrip::new(std::iter::once(history_image_strip::ToolSlot {
                    part_index: key, dimensions, thumbnail, pending,
                }), None);
                (Some(source), strip)
            });
            let summary_scope = (self.active && self.chat.route() == Some(route)).then(|| Rc::new(reasoning_summary_view::Scope {
                epoch: self.chat.epoch(), selection: self.chat.selection_revision(),
                source: view.source_revision().map(str::to_owned),
                leaf: view.cursor().and_then(|cursor| cursor.leaf_id.clone()),
            }));
            let mut rows = project_timed_chat_rows(view.entries(), view.loaded() && !has_newer, has_newer,
                self.show_duration, |id| view.render_key(id), |id| view.message_time(id), &tools, |id| {
                    // Cached, already user-visible display data for this exact entry.
                    let summary = summary_scope.as_ref().and_then(|scope| {
                        let summary = self.chat.thinking_summary(id)?;
                        reasoning_summary_view::Summary::new(scope.clone(), summary)
                    });
                    Some((summary, view.assistant_error(id)))
                });
            for entry in view.entries() {
                let Some(key) = view.render_key(&entry.id) else { continue; };
                match entry.role {
                    Role::Compaction => { notes.insert(key, BackendNote::Compaction); }
                    Role::Assistant => {
                        if let Some(detail) = view.assistant_error(&entry.id) { notes.insert(key, BackendNote::AssistantError(detail)); }
                    }
                    _ => {}
                }
            }
            if self.active && self.chat.route() == Some(route) && view.loaded() {
                // Attach the accepted page's slots at the same time as its text.
                // The SDK ID proves ownership; the private key preserves the
                // same bubble when a live row converges to that disk entry.
                let mut key_counts = BTreeMap::<_, usize>::new();
                for key in rows.iter().filter_map(|row| row.render_key) {
                    *key_counts.entry(key).or_default() += 1;
                }
                for row in rows.iter_mut().filter(|row| row.user) {
                    let (Some(key), Some(id)) = (row.render_key, row.sdk_id.as_ref()) else { continue; };
                    if key_counts[&key] != 1 { continue; }
                    if let Some(images) = self.chat.history_user_images(&EntryId::Sdk(id.clone())) {
                        row.user_images = Some(history_image_strip::Strip::new(
                            images.items.iter().map(|item| (item.part_index, item.thumbnail.clone())), images.omitted));
                    }
                }
            }
            if self.active && self.chat.route() == Some(route) && view.loaded()
                && self.owner.borrow().state() == OwnerState::Ready
                && let (Some(revision), Some(cursor)) = (view.source_revision(), view.cursor())
                && let Some(leaf) = &cursor.leaf_id
            {
                let scope = Rc::new(TurnCardScope { epoch: self.chat.epoch(), selection: self.chat.selection_revision(),
                    revision: revision.to_owned(), leaf: leaf.clone(), window_start: cursor.start, cwd: view.target().cwd.clone() });
                attach_turn_cards(&mut rows, scope, self.chat.turn_file_changes());
            }
            rows
        });
        self.tool_image_display.retain(|key, _| admitted_image_keys.contains(key));
        let link_scope = self.markdown_link_scope().filter(|s| s.selection.route == route);
        if self.markdown_notice.as_ref().is_some_and(|(s, _)| Some(s) != link_scope.as_ref()) {
            self.markdown_notice = None;
        }
        let owner_state = self.owner.borrow().state();
        let label = if self.chat.send_unknown() { "发送结果未知 · 草稿已保留" }
        else if self.chat.stop_unknown() { "停止结果未知" }
        else if self.chat.resume_unknown() { "继续会话的结果未知 · 草稿已保留" }
        else if self.chat.resume_pending() { "正在打开原会话…" }
        else if let Some(notice) = self.chat.draft_start_notice() { notice }
        else if let Some((_, notice)) = self.markdown_notice { notice }
        else if let Some(notice) = self.notice { notice }
        else if history.is_some_and(|browser| browser.error().is_some()) { "历史读取失败 · 保留原页" }
        else if history.is_some_and(|browser| browser.pending()) { "正在读取历史…" }
        else if self.chat.error().is_some() { "后端请求失败 · 保留已加载内容" }
        else { match owner_state {
            OwnerState::Dormant | OwnerState::Connecting => "正在连接本地业务后端…",
            OwnerState::Closing | OwnerState::Closed | OwnerState::Failed => "本地业务后端已断开",
            OwnerState::Ready if !self.chat.listed() => "正在读取会话列表…",
            OwnerState::Ready if !self.chat.interactive() => "只读 · 会话历史",
            OwnerState::Ready if self.chat.route().is_none() => "选择会话或新建草稿",
            OwnerState::Ready if self.chat.can_stop() => "本轮进行中",
            OwnerState::Ready if self.chat.busy() => "等待本轮收尾…",
            OwnerState::Ready if self.chat.can_send() => match (self.chat.current_mode(), self.chat.current_yolo()) {
                (Some(ConversationMode::Plan), Some(true)) => "空闲 · 计划模式 · YOLO 开启",
                (Some(ConversationMode::Plan), Some(false)) => "空闲 · 计划模式 · YOLO 关闭",
                (Some(ConversationMode::Build), Some(true)) => "空闲 · 构建模式 · YOLO 开启",
                (Some(ConversationMode::Build), Some(false)) => "空闲 · 构建模式 · YOLO 关闭",
                (Some(ConversationMode::Plan), None) => "空闲 · 计划模式",
                (Some(ConversationMode::Build), None) => "空闲 · 构建模式",
                (None, _) => "尚未确认运行模式",
            },
            OwnerState::Ready if !self.chat.trusted() && self.chat.trust_status() == TrustStatus::Untrusted => "此目录尚未获得信任",
            OwnerState::Ready if self.chat.can_resume() => "点选侧栏会话即可续聊",
            OwnerState::Ready if self.chat.trusted() && self.chat.session_path().is_some() => "尚未确认运行状态与模式 · 可继续阅读",
            OwnerState::Ready => "等待会话与权限策略确认…",
        }};
        let scoped_draft = self.chat.selection().filter(|s| self.chat.interactive() && BackendDrafts::scope(s).is_some());
        let editor = scoped_draft.and_then(|s| content.read(cx).backend_draft_receipt(&s.route, cx));
        let draft_ready = scoped_draft.is_none_or(|s| editor.as_ref().is_some_and(|d|
            self.drafts.can_send(s, d) || (self.drafts.editor_ready(s) && empty_draft(d))));
        let freeze_draft = scoped_draft.is_some_and(|s| self.drafts.rewind_frozen(s)
            || self.chat.current_queue_edit_pending() || self.drafts.transaction_pending()
            || (self.active && owner_state == OwnerState::Ready && self.chat.error().is_none()
                && !self.drafts.editor_ready(s) && self.drafts.error(s).is_none()
                && editor.as_ref().is_none_or(empty_draft)));
        let draft_issue = scoped_draft.and_then(|s| self.drafts.issue_notice(s));
        let label = if self.chat.send_unknown() || self.chat.stop_unknown() || self.chat.resume_unknown()
            || self.chat.draft_start_notice().is_some() { label }
        else if let Some(issue) = draft_issue { issue }
        else if self.notice.is_some() { label }
        else if editor.as_ref().is_some_and(|d| d.text.encode_utf16().count() > 12_000) {
            "草稿超出保存上限"
        } else if !self.chat.busy() && (freeze_draft || (self.chat.can_send() && !draft_ready)) {
            "正在处理草稿…"
        } else { label };
        let media_available = self.media_selection().filter(|s| s.route == route)
            .filter(|_| !self.models.pending() && !self.media.is_busy() && self.removed.is_none()).map(|s| s.revision);
        let label = if draft_issue.is_some() || self.chat.send_unknown() || self.chat.stop_unknown() || self.chat.resume_unknown()
            || self.chat.draft_start_notice().is_some() {
            label
        } else { self.command_notice.as_deref().unwrap_or(label) };
        let label = self.close_notice.as_deref().unwrap_or(label);
        let command_admitted = !self.models.pending() && !self.reference_preparing() && self.media_selection().is_some_and(|s| s.route == route);
        let admission = if !self.active { Admit::Unavailable }
            else if self.chat.can_stop() { Admit::Stop }
            else if self.chat.can_send() && draft_ready && !self.media.is_busy() && !self.reference_preparing() && self.removed.is_none() && !self.commands.pending() && !self.models.pending() && !self.slash_modes.busy() { Admit::Ready }
            else if self.chat.can_send() || freeze_draft { Admit::Waiting }
            else if self.chat.busy() || self.chat.resume_pending() || self.chat.draft_start_pending()
                || owner_state == OwnerState::Connecting { Admit::Waiting }
            else { Admit::Unavailable };
        let placement = self.placement.take().filter(|flight|
            flight.route == route && flight.selection == self.chat.selection_revision());
        content.update(cx, |view, cx| {
            view.set_backend_composer_admission(route, admission, cx);
            view.set_backend_command_admission(route, command_admitted, cx);
            view.set_backend_draft_frozen(freeze_draft, cx);
            view.set_backend_media_scope(media_available, cx);
            view.set_history_input(
                (self.active && history.is_some() && self.chat.route() == Some(route)).then_some(self.chat.selection_revision()),
                history.is_some_and(|b| b.pending()), cx);
            let rail = history.filter(|_| self.active && self.chat.route() == Some(route))
                .and_then(|browser| self.history_navigation.rail(browser, self.chat.selection_revision()));
            let rail_changed = view.set_history_rail(rail);
            let links_changed = view.set_markdown_link_scope(link_scope);
            let history_state = if notes.is_empty() { history_state }
                else { BackendHistory::WithNotes(Box::new(history_state), notes) };
            let chat_changed = view.set_backend_chat(route, rows, history_state, label.into(), self.chat.busy());
            let selection = self.chat.selection().filter(|s| self.active && s.route == route
                && s.revision == self.chat.selection_revision());
            let cwd = selection.map(|s| s.target.cwd.as_str()).or_else(||
                (self.active && route.is_empty() && self.chat.has_workspace()).then(|| self.chat.cwd()));
            let project = cwd.map(|cwd| self.project_picker.rows.as_ref()
                .and_then(|rows| rows.iter().find(|row| row.cwd == cwd)).map_or(cwd, |row| row.name.as_str()))
                .unwrap_or_default().to_owned();
            // Window/composer visibility is checked at activation; the projected
            // freeze state is stable across layout and settings transitions.
            let can_model = selection.is_some() && !freeze_draft
                && !self.slash_modes.busy() && !self.workbench_preclose_pending()
                && !self.rewind_holds_selection() && self.removed.is_none() && self.model_read_selection(cx).is_some();
            let can_pick_draft_mode = can_model && self.chat.status_can_mode()
                && selection.is_some_and(|s| s.target.session_path.is_none());
            let can_mode = can_pick_draft_mode || (can_model && self.chat.status_can_mode()
                && selection.is_some_and(|s| self.slash_idle_saved_session(s, cx)));
            let prepared = selection.and_then(|s| self.prepared_model_status(s));
            let controls_changed = view.set_session_controls(route, crate::chat_view::SessionControls {
                project,
                mode: selection.and_then(|_| self.chat.status_mode()),
                model: prepared.and_then(|p| p.model.as_deref()).or_else(|| selection
                    .filter(|s| s.target.session_path.is_some()).and_then(|_| self.chat.status_model())).unwrap_or_default().into(),
                thinking: prepared.and_then(|p| p.thinking.as_deref()).or_else(|| selection
                    .filter(|s| s.target.session_path.is_some()).and_then(|_| self.chat.status_thinking())).unwrap_or_default().into(),
                can_mode,
                can_model,
                can_think: can_model && selection.is_some_and(|s| self.can_choose_thinking(s)),
                revision: self.chat.selection_revision(),
            });
            if chat_changed || links_changed || rail_changed || controls_changed { cx.notify(); }
            if let Some(flight) = placement
                && view.history_viewport(route) == flight.viewport
                && (!flight.guard.is_bottom() || flight.guard.current(view, route))
            {
                view.queue_history_placement(route, flight.placement, cx);
            }
        });
        self.reading.apply(&self.chat, route, content, cx);
        let mut actions: Vec<(WorkspaceAction, gpui::SharedString)> = Vec::new();
        if self.active && owner_state == OwnerState::Ready {
            let mut slash_actions = Vec::new();
            self.slash_modes.actions(&mut slash_actions);
            actions.extend(slash_actions.into_iter().map(|(action, label)| (action, gpui::SharedString::from(label))));
            if self.chat.can_retry_list() {
                actions.push((WorkspaceAction::RetrySessions, "重试读取会话列表".into()));
            }
            if media_available.is_some() && !self.reference_preparing() && editor.as_ref().is_some_and(|d|
                !d.attachment_ids.is_empty() || !d.reference_ids.is_empty()) {
                actions.push((WorkspaceAction::DraftMedia, "附件与引用".into()));
            }
            if let Some(browser) = history {
                if browser.error().is_some() {
                    if browser.can_older() { actions.push((WorkspaceAction::EarlierHistory, "重试读取更早历史".into())); }
                    if browser.can_newer() { actions.push((WorkspaceAction::LaterHistory, "重试读取更晚历史".into())); }
                    actions.push((WorkspaceAction::RetryHistory, "重读最近历史".into()));
                }
            }
            // Runtime metadata is sampled by the matched selection/start/resume
            // receipts. Publication never schedules retries from a stale/error state.
            if self.chat.draft_selection_ready() && scoped_draft.zip(editor.as_ref())
                .is_some_and(|(s, editor)| s.route == route && self.drafts.can_retry(s, editor))
            {
                actions.push((WorkspaceAction::RetryDraft, "重试草稿操作".into()));
            }
            if self.chat.gates_need_retry() {
                actions.push((WorkspaceAction::RefreshGates, "重读信任与权限状态".into()));
            }
            if !self.models.pending() && !self.commands.pending() && self.chat.can_approve_trust() {
                actions.push((WorkspaceAction::ApproveTrust, format!("信任此目录：{}", self.chat.cwd()).into()));
            }
        }
        let model_scope = self.model_selection().filter(|s| s.route == route);
        let runnable_models = self.model_action_selection(cx).is_some_and(|s| s.route == route);
        let model_controls = model_scope.filter(|s| Some(*s) == self.model_scope.as_ref())
            .and_then(|_| self.models.controls());
        let recovery = model_scope.is_some_and(|s| Some(s) == self.model_recovery.as_ref());
        if recovery && runnable_models && model_controls.is_none() {
            actions.push((WorkspaceAction::OpenModels, "检查可用模型（保留草稿）".into()));
        }
        let mut label = model_controls.map(|(label, options)| {
            actions.extend(options.into_iter().filter(|(_, action, _)| match action {
                ModelAction::Close => true,
                _ => runnable_models,
            }).map(|(token, action, label)| (WorkspaceAction::Model(token, action), label.into())));
            label
        }).unwrap_or_default();
        if recovery {
            if !label.is_empty() { label.push('\n'); }
            label.push_str("消息未发出，草稿仍在。请在模型选择器中确认可用模型。需要登录时前往「设置 → 提供商」。完成后手动重试发送。");
        }
        let model_label = (!label.is_empty()).then(|| label.into());
        let close_label = self.close_notice.as_deref().filter(|_| self.active).map(Into::into);
        if self.active && self.close_offer.is_some() {
            actions.push((WorkspaceAction::AllowDraftClose(self.close_token),
                "已备份或愿意舍弃本次编辑；保留磁盘原稿".into()));
        }
        if self.active && (self.close_offer.is_some() || !self.close_approvals.is_empty()) {
            actions.push((WorkspaceAction::CancelDraftClose(self.close_token), "取消关窗确认，继续编辑".into()));
        }
        let history_pending = history.is_some_and(|b| b.pending());
        let queue_detail = if self.active && self.chat.panel_active() && self.chat.route() == Some(route) {
            self.project_queue(&mut actions, queue_visible, content, cx)
        } else {
            self.queue_page = None;
            self.retire_queue_actions();
            None
        };
        let resume_label = self.project_resume_drawer(route, &mut actions);
        let clone_label = self.project_clone_drawer(&mut actions, cx);
        let controls = (queue_detail.is_some() || !actions.is_empty() || close_label.is_some() || model_label.is_some()).then_some(WorkspaceControls {
            revision: self.chat.selection_revision(),
            auth_revision: u64::MAX,
            history_pending,
            close_label,
            model_label,
            resume_label,
            auth_label: None,
            auth_text: None,
            queue_detail,
            actions,
        });
        self.panel.update(cx, |view, cx| {
            view.set_clone_label(clone_label, cx);
            view.set_controls(controls, cx);
        });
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
            close_label: None,
            model_label: None,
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
        self.queue_page = None;
        self.retire_queue_actions();
        self.panel_scope = scope;
    }

    fn seed_pending_navigation(&mut self, cx: &mut App) {
        let tickets = self.chat.tickets();
        for (kind, method) in [(InteractionKind::Permissions, Method::Permissions), (InteractionKind::Questions, Method::Questions)] {
            let Some(receipt) = self.panel.update(cx, |view, _| view.snapshot_receipt(kind)) else { continue; };
            let Some(ticket) = tickets.get().checked_add(1) else { continue; };
            tickets.set(ticket);
            if self.owner.borrow_mut().read(method, Value::Null, ticket).is_ok() {
                self.snapshots.insert(ticket, receipt);
            }
        }
    }

    fn panel_event(&mut self, event: OwnerEvent, cx: &mut App) {
        // Prime the existing owner-wide snapshots once, even with no selected
        // route or when Chat is hidden. Opening the footer performs no reads.
        if matches!(event, OwnerEvent::Ready { epoch } if epoch == self.chat.epoch()) {
            self.seed_pending_navigation(cx);
        }
        if let OwnerEvent::Domain(Incoming::Event { connection_epoch, channel, value, .. }) = &event
            && *connection_epoch == self.chat.epoch() && channel == "pion:agent-unread-sessions"
        {
            self.unread.observe(value);
            if self.unread_selection.as_ref().is_some_and(|(selection, generation, _)|
                selection.target.session_path.as_deref().and_then(|path| self.unread.generation(path)) != Some(*generation)) {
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
