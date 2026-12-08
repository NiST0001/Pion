//! Binds the glass workspace to the existing private G1 owner. No SDK work
//! happens in this adapter; explicit UI intents enter the typed host protocol.
use std::{cell::RefCell, collections::{BTreeMap, BTreeSet}, rc::Rc, time::{Duration, Instant}};

use gpui::{App, Bounds, Entity, Pixels, Point, Window};
use pion_native_dev::{
    agent_client::ReadOnlyPaths,
    agent_wire::{AgentMethod as Method, AgentMode, Incoming},
    chat_state::{Entry, EntryId, Role},
    conversation_time::{MessageTime, absolute},
    conversation_state::{DraftReceipt, SendOutcome, SendReceipt, desktop_command_name, retired_slash_command, RETIRED_SLASH_NOTICE},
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
mod catalog_navigation;
mod session_menu;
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
#[cfg(test)]
mod model_handoff_tests;
mod clone_slash;
use history::{HistoryNavigation, PageGuard};
use slash_business::{CommandIntent, CommandView};

use crate::{
    backend_auth::{AuthAction, BackendAuth, TextChallenge},
    backend_chat::{BackendChat, BackendEvent, QueueEditRecovery, QueueRemoveTarget, Selection, SendFailure, StopOutcome, ToolImageSource, TrustStatus},
    backend_commands::{BackendCommands, CommandNavigation, CommandOutcome, CommandPane, CommandSubmission},
    backend_drafts::{BackendDrafts, DraftEvent, SendAck},
    backend_media::{BackendMedia, MediaContext, MediaEvent, MediaKind, ReleaseOutcome},
    backend_models::{BackendModels, ModelAction, ModelSearchKind},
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
    reading_session::{ReadingRows, ReadingSession},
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
        let references = BackendReferences::new(self.owner.clone(), self.chat.tickets());
        let commands = BackendCommands::new(self.owner.clone(), self.chat.tickets());
        let slash_modes = slash_modes::SlashModes::new(self.chat.tickets());
        let models = BackendModels::new(self.owner.clone(), self.chat.tickets());
        let auth = BackendAuth::new(self.owner.clone(), self.chat.tickets());
        let sidebar_organizer = SidebarOrganizer::load(&self.paths.user_data, if self.chat.has_workspace() { self.chat.cwd() } else { "" });
        Workspace { terminal, sidebar_organizer, session_menu: None, owner: self.owner, paths: Some(self.paths), chat: self.chat, panel, reading, drafts, draft_catalog,
            workbench: WorkbenchHost::default(), workbench_navigation: WorkbenchNavigation::default(), clone_drawer: None,
            project_picker: Default::default(), project_catalog: Default::default(), published_catalog_revision: 0,
            pending_sidebar_open: None,
            markdown_flight: None, markdown_notice: None,
            tool_image_intents: Default::default(), tool_image_display: BTreeMap::new(),
            auth, auth_panel, auth_revision: 0, auth_notice: None, auth_surface: false, displayed_auth_text: None,
            media, rich_paste: None, references, reference_scope: None, reference_media: None, reference_generation: 0, reference_surface: false,
            reference_cancelled: false, reference_request: None, reference_notice: None,
            media_dialog, preview: None, removed: None, models, model_scope: None, model_recovery: None, model_command: None, draft_authority_renewal: None, commands, command_draft: None, slash_modes,
            resume_picker: Default::default(),
            command_notice: None, command_reading_visibility: None, pending_command_pane: None, recovered_drafts: None, consumed_drafts: BTreeSet::new(), discarded_drafts: BTreeMap::new(), draft_debounce: BTreeMap::new(),
            snapshots: BTreeMap::new(), pending_jump: None, unread: Default::default(), unread_selection: None, favorites: Default::default(), favorites_published: None, panel_scope: None, queue_page: None, queue_actions: QueueActions::default(),
            queue_input_blocked: false, queue_error: None, queue_edit_capture: None, rows: Vec::new(), notice: None,
            projected_draft_routes: BTreeSet::new(), accepted_drafts: Vec::new(),
            active: true, dirty: true, page: BTreeMap::new(), placement: None, history_navigation: HistoryNavigation::default(),
            layout_port: Default::default(), show_duration: true, projected_chat: None }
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
        if matches!(entry.role, Role::User | Role::Assistant)
            && (!entry.text.is_empty() || reasoning_summary.is_some() || (user && matches!(&entry.id, EntryId::Sdk(_)))
                || error.is_some())
        {
            last_in_turn = Some(rows.len());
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
            Rc::new(Group::new(scope.clone(), calls).with_image_intents(intents.clone())
                .with_user_key(group.user_key))))
    }).collect()
}

#[test]
fn tool_projection_preserves_user_keys_and_assistant_slots() {
    use pion_native_dev::tool_activity::{ToolActivityCall, ToolActivitySummary};
    let entry = |id, role, text: &str| Entry { id, role, text: text.into(), final_body: true, truncated: false };
    let entries = [
        entry(EntryId::Sdk("prefix-assistant".into()), Role::Assistant, ""),
        entry(EntryId::Sdk("first-user".into()), Role::User, "same text"),
        entry(EntryId::Sdk("first-assistant".into()), Role::Assistant, ""),
        entry(EntryId::Sdk("second-user".into()), Role::User, "same text"),
        entry(EntryId::Sdk("second-assistant".into()), Role::Assistant, ""),
        entry(EntryId::Live("live-user".into()), Role::User, "same text"),
        entry(EntryId::Live("live-assistant".into()), Role::Assistant, ""),
    ];
    let keys = [91, 42, 103, 28, 205, 76, 309];
    let group = |assistant: usize, user: Option<usize>, call_id: &str| {
        let calls = vec![ToolActivityCall { call_id: call_id.into(), name: "read".into(), path: None,
            result_entry_id: None, status: ToolStatus::Unconfirmed, summary: None, summary_truncated: false }];
        ToolActivityGroup { assistant_key: keys[assistant], assistant_id: entries[assistant].id.clone(),
            user_key: user.map(|i| keys[i]), user_id: user.map(|i| entries[i].id.clone()),
            summary: ToolActivitySummary::from_calls(&calls), calls }
    };
    let groups = [group(0, None, "prefix-call"), group(2, Some(1), "first-call"),
        group(4, Some(3), "second-call"), group(6, Some(5), "live-call")];
    let scope = tool_group_view::Scope { epoch: 1, selection: 1, source: None, leaf: None };
    let tools = project_tool_groups(&groups, scope, &Default::default(), |_, _| (None, None));
    assert_eq!(tools.len(), groups.len());
    for ((key, id, view), group) in tools.iter().zip(&groups) {
        assert_eq!((*key, id, view.user_key()), (group.assistant_key, &group.assistant_id, group.user_key));
    }
    let rows = project_timed_chat_rows(&entries, true, false, false,
        |id| entries.iter().position(|entry| &entry.id == id).map(|i| keys[i]), |_| None, &tools, |_| None);
    let owners: Vec<_> = rows.iter().map(|row| row.tool_group.as_ref().map(|group| group.user_key())).collect();
    assert_eq!(owners, [Some(None), None, Some(Some(42)), None, Some(Some(28)), None, Some(Some(76))]);
    assert_eq!((rows[5].render_key, rows[5].sdk_id.as_deref()), (Some(76), None));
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
    rows: Vec<QueueRowAction<T>>,
    edit_draft: Option<DraftReceipt>,
    recovery: Option<(QueueEditRecovery, u64)>,
}

impl<T: Eq> QueueActions<T> {
    fn set_scope(&mut self, scope: Option<QueuePageScope>) -> bool {
        if self.scope == scope { return false; }
        self.scope = scope;
        self.rows.clear();
        self.edit_draft = None;
        self.recovery = None;
        true
    }

    fn set_edit_draft(&mut self, draft: Option<DraftReceipt>) -> bool {
        if self.edit_draft == draft { return false; }
        self.edit_draft = draft;
        self.recovery = None;
        self.rows.retain(|row| row.operation != QueueOperation::Edit);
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
        self.rows.retain(&mut current);
    }

    fn project_row(&mut self, operation: QueueOperation, index: usize, target: T) -> Option<u64> {
        if let Some(row) = self.rows.iter().find(|row| row.operation == operation && row.index == index && row.target == target) {
            return Some(row.token);
        }
        let token = self.token()?;
        self.rows.push(QueueRowAction { index, operation, token, target });
        Some(token)
    }

    fn take_row(&mut self, operation: QueueOperation, token: u64) -> Option<QueueRowAction<T>> {
        let index = self.rows.iter().position(|row| (row.operation, row.token) == (operation, token))?;
        let row = self.rows.swap_remove(index);
        self.rows.clear();
        Some(row)
    }
}

impl<T> Default for QueueActions<T> {
    fn default() -> Self {
        Self { scope: None, last_token: 0, rows: Vec::new(), edit_draft: None, recovery: None }
    }
}

#[cfg(test)]
mod queue_action_tests {
    use super::*;
    use QueueOperation::{Remove, Send};

    #[test]
    fn queue_rows_execute_once_with_exact_operation_and_absolute_row() {
        let mut actions = QueueActions::default();
        for operation in [Send, Remove, QueueOperation::Edit] {
            let a = actions.project_row(operation, 5, "run-a").unwrap();
            let b = actions.project_row(operation, 6, "run-b").unwrap();
            let other = if operation == Remove { Send } else { Remove };
            let alternate = actions.project_row(other, 6, "run-b").unwrap();
            assert_ne!(b, alternate);
            assert!(actions.take_row(other, b).is_none());
            let row = actions.take_row(operation, b).unwrap();
            assert_eq!((row.operation, row.index, row.target), (operation, 6, "run-b"));
            assert!(actions.take_row(operation, b).is_none());
            assert!(actions.take_row(operation, a).is_none());
            assert!(actions.take_row(other, alternate).is_none());
        }
    }

    #[test]
    fn queue_edit_row_retires_on_empty_draft_aba() {
        let mut actions = QueueActions::default();
        let empty = |revision| DraftReceipt { revision, text: String::new(), attachment_ids: vec![], reference_ids: vec![] };
        actions.set_edit_draft(Some(empty(1)));
        let token = actions.project_row(QueueOperation::Edit, 0, "run-a").unwrap();
        actions.set_edit_draft(None);
        actions.set_edit_draft(Some(empty(3)));
        assert!(actions.take_row(QueueOperation::Edit, token).is_none());
        assert_ne!(actions.project_row(QueueOperation::Edit, 0, "run-a"), Some(token));
    }

    #[test]
    fn queue_rows_reject_changed_send_gate_backend_revision_or_run() {
        let mut actions = QueueActions::default();
        let send = actions.project_row(Send, 5, ("backend-a", 1, "run-a")).unwrap();
        actions.retain_current(false, |_| Some(("backend-a", 1, "run-a")));
        assert!(actions.take_row(Send, send).is_none());
        for current in [("backend-b", 1, "run-a"), ("backend-a", 2, "run-a"), ("backend-a", 1, "run-b")] {
            let token = actions.project_row(Remove, 5, ("backend-a", 1, "run-a")).unwrap();
            actions.retain_current(true, |_| Some(current));
            assert!(actions.take_row(Remove, token).is_none());
        }
    }

    #[test]
    fn one_click_queue_rows_reject_stale_selection_including_aba() {
        let scope = QueuePageScope { selection: 7, page: 1, input_generation: 3 };
        let mut actions = QueueActions::default();
        actions.set_scope(Some(scope));
        for retired_scope in [None, Some(QueuePageScope { page: 0, ..scope }),
            Some(QueuePageScope { selection: 8, ..scope }), Some(QueuePageScope { input_generation: 4, ..scope })]
        {
            for operation in [Send, Remove, QueueOperation::Edit] {
                let token = actions.project_row(operation, 5, ("backend-a", 2, "run-a")).unwrap();
                actions.set_scope(retired_scope);
                actions.set_scope(Some(scope));
                assert!(actions.take_row(operation, token).is_none());
                let fresh = actions.project_row(operation, 5, ("backend-a", 2, "run-a")).unwrap();
                assert_ne!(fresh, token);
                assert!(actions.take_row(operation, fresh).is_some());
            }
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

const PASTE_NOT_ADDED: &str = "剪贴板附件未加入 · 已有草稿保留";

type ReferenceScope = (Selection, DraftReceipt, InlineTrigger);
// Backend reference-list tickets start at one. Zero denotes a local draft row.
const LOCAL_REFERENCE_ROWS: u64 = 0;

/// Row projection excludes viewport/hover state. Those keep their real per-frame
/// geometry in ChatView; immutable backend snapshots survive those input frames.
#[derive(PartialEq, Eq)]
struct ChatRowsKey {
    content: gpui::EntityId,
    viewport_scope: Option<u64>,
    route: String,
    current_route: Option<String>,
    epoch: u64,
    selection: u64,
    display_revision: Option<u64>,
    active: bool,
    interactive: bool,
    panel_active: bool,
    ready: bool,
    show_duration: bool,
    loaded: bool,
    has_newer: bool,
    source: Option<String>,
    leaf: Option<String>,
    start: Option<u64>,
    // Last change to the file receipts, plus settlement under the current root.
    // display_revision separately covers the published rows and their anchors.
    turn_files: Option<(u64, bool)>,
    images: Vec<(ToolImageSource, bool, bool)>,
    image_display: Vec<(u64, Option<usize>)>,
    intents: tool_group_view::ImageIntents,
}

struct ProjectedChat {
    key: ChatRowsKey,
    // The view owns the projected text. Track its buffer without retaining a
    // second transcript, and reproject after route/entity replacement.
    rows: std::rc::Weak<Vec<BackendRow>>,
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
    pending_sidebar_open: Option<catalog_navigation::PendingSidebarOpen>,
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
    model_command: Option<CommandIntent>,
    draft_authority_renewal: Option<DraftAuthorityRenewal>,
    commands: BackendCommands,
    command_draft: Option<CommandIntent>,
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
    pending_jump: Option<(u64, u64, PendingJump)>,
    unread: crate::sidebar::footer_unread::UnreadSessions,
    unread_selection: Option<(Selection, crate::sidebar::footer_unread::UnreadReceipt, u64)>,
    favorites: crate::backend_favorites::Favorites,
    favorites_published: Option<(u64, crate::sidebar::favorites::FavoritesProjection)>,
    panel_scope: Option<PanelScope>,
    queue_page: Option<usize>,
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
    tool_image_intents: tool_group_view::ImageIntents,
    // GPUI image identity survives unrelated publications of a ready preview.
    tool_image_display: BTreeMap<u64, Option<std::sync::Arc<gpui::RenderImage>>>,
    markdown_flight: Option<markdown_links::Flight>,
    markdown_notice: Option<(crate::chat_view::MarkdownLinkScope, &'static str)>,
}

impl Workspace {
    pub(crate) fn chat_route(&self) -> Option<&str> { self.chat.route() }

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
            BackendComposerEvent::Send { route, draft } => {
                if self.slash_modes.busy() || self.commands.pending() || self.media.is_busy() || self.reference_preparing() || self.removed.is_some() || self.chat.route() != Some(route)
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
        self.retire_resume_drawer();
        self.retire_slash_mode_display();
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
        let picker_navigation = matches!(verb, "model" | "thinking");
        if self.slash_modes.busy() || self.commands.pending() || (matches!(verb, "plan" | "yolo") && self.models.pending())
            || (!picker_navigation && verb != "debug" && self.chat.mutation_pending())
            || self.media.is_busy() || self.reference_preparing() || self.removed.is_some() {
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
                let Some(intent) = original.filter(|intent| self.chat.selection() == Some(&intent.selection)) else { return; };
                let exact_parameter = matches!(&navigation,
                    CommandNavigation::Model { provider_id: Some(value) } | CommandNavigation::Thinking { level: Some(value) }
                        if !value.is_empty());
                let result = self.open_picker(navigation, &intent.selection.route, content, cx);
                if result.is_ok() && exact_parameter { self.model_command = Some(intent); }
                self.command_notice = (result.is_err() && self.model_scope.is_none())
                    .then(|| "无法打开选择器。".into());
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
        self.model_selection().filter(|selection| !self.rewind_holds_selection()
            && self.models.choice_backend(selection).is_some_and(|backend| {
                self.observed_model_backend(selection).is_none_or(|current| current == backend)
            }))
    }

    fn mode_action_selection(&self, cx: &App) -> Option<&Selection> {
        self.model_selection().filter(|_| self.mode_controls_context_idle(cx) && !self.chat.mutation_pending()
            && !self.chat.model_runtime_pending() && !self.slash_modes.busy() && !self.workbench_preclose_pending()
            && !self.rewind_holds_selection() && self.removed.is_none() && !self.chat.current_queue_edit_pending())
    }

    fn mode_controls_context_idle(&self, cx: &App) -> bool {
        !self.commands.pending() && !self.chat.busy() && !self.drafts.transaction_pending() && !self.media_active(cx) && !self.reference_preparing()
            && !self.panel.read(cx).resolution_pending()
    }

    fn sync_selection_hold(&mut self) {
        // Only an actual history-writing transaction retains this barrier.
        // Pure selection, model/command RPCs and parked journal work keep their
        // own captured owners and never pin another conversation's selector.
        let hold = self.rewind_holds_selection();
        self.chat.set_draft_transaction_hold(hold);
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
        if request.action.is_slash_mode() {
            self.slash_mode_action(request.action, content, window, cx);
            return;
        }
        if (self.rewind_holds_selection() || self.slash_modes.busy() || self.commands.pending())
            && request.action == WorkspaceAction::ApproveTrust { return; }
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
                self.chat.selection().filter(|_| self.chat.draft_selection_ready() && !self.rewind_holds_selection())
                    .and_then(|s| content.update(cx, |view, cx| view.completed_backend_draft_receipt(&s.route, window, cx))
                        .map(|editor| (s, editor)))
                    .ok_or("draft editor unavailable")
                    .and_then(|(s, editor)| self.drafts.retry(s, &editor)).map(|_| 0)
            }
            WorkspaceAction::ApproveTrust => self.chat.approve_trust(),
            WorkspaceAction::ConfirmSlashMode(..) | WorkspaceAction::CancelSlashMode(..)
            | WorkspaceAction::DraftMedia | WorkspaceAction::CloneSession(..) => return, // Root owns surface input gates.
            WorkspaceAction::Resume(..) => return,
            WorkspaceAction::QueuePrevious(..) | WorkspaceAction::QueueNext(..)
            | WorkspaceAction::QueueRow(..) | WorkspaceAction::RecoverQueueEdit(..) => return,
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
            || self.commands.pending() || self.slash_modes.busy() || self.chat.mutation_pending()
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
            self.notice = None;
        } else if self.rich_paste.is_none() && self.chat.route() == Some(target.route.as_str())
            && self.chat.selection_revision() == target.selection {
            self.notice = Some(PASTE_NOT_ADDED);
        }
        self.dirty = true;
    }

    pub(super) fn retire_rich_paste(&mut self) {
        if self.rich_paste.take().is_none() { return; }
        self.media.retire();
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
        if self.commands.pending() || self.reference_preparing() || self.removed.is_some()
            || content.read(cx).backend_media(&context.selection.route, cx).is_none_or(|base| {
                if event.dropped { self.media.prepare_drop(context, base, event.paths.clone()).is_err() }
                else { self.media.prepare(context, base, event.paths.clone()).is_err() }
            }) {
            self.notice = Some("附件未加入 · 已有草稿保留");
        } else {
            self.retire_inline_references(cx);
            self.notice = None;
        }
        self.dirty = true;
    }

    pub fn open_media(&mut self, revision: u64, content: &Entity<MainView>, window: &mut Window, cx: &mut App) {
        if self.media.is_busy() || self.reference_preparing() || self.removed.is_some() { return; }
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
        self.media_selection().filter(|s| !self.commands.pending()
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
                status = None;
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
    pub fn poll(&mut self, frame_submitted: bool, history_visible: bool, model_visible: bool, history_input_allowed: bool, catalog_input_allowed: bool, tool_images_visible: bool, media_visible: bool, references_allowed: bool, clipboard_visible: bool, content: &Entity<MainView>, window: &mut Window, cx: &mut App) -> (bool, bool) {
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
        self.catalog_navigation_tick(catalog_input_allowed, content, window, cx);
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
        self.observe_model_visibility(model_visible);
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
            changed |= self.project_catalog.observe(&event);
            self.catalog_navigation_tick(catalog_input_allowed, content, window, cx);
            self.catalog_navigation_event(&event, catalog_input_allowed, cx);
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
            self.model_owner_event(&event, model_visible);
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
                    Ok(routes) if self.draft_catalog.cwd() == self.chat.cwd() => self.recovered_drafts = Some(routes),
                    Err(_) if self.draft_catalog.cwd() == self.chat.cwd() => self.notice = Some("草稿列表未载入 · 已有草稿保留"),
                    _ => {},
                }
            }
            if let Some(output) = self.drafts.handle_event(self.chat.epoch(), &event) {
                self.adopt_draft_event(output, content, window, history_visible || catalog_input_allowed, cx);
            }
            if let OwnerEvent::Response(response) = &event
                && matches!(response.method, Method::HistoryPage | Method::HistoryIndex)
            {
                let root = self.chat.history_root_ticket(response.ticket);
                self.guard_history_completion(root, response.method == Method::HistoryIndex,
                    history_visible, history_input_allowed, content, cx);
            }
            pending_target = self.pending_jump_receipt(&event).or(pending_target);
            let discovering_workspace = !self.chat.has_workspace();
            let output = self.chat.handle_event_with_sidebar_open(event, self.pending_sidebar_open.is_some());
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
            self.recheck_session_menu_selection();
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
                        self.finish_history_completion(ticket, true, accepted, current, history_visible, content, cx);
                    }
                    BackendEvent::HistoryFinished { ticket, accepted, current } => {
                        self.finish_history_completion(ticket, false, accepted, current, history_visible, content, cx);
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
                    BackendEvent::SendFinished { route, receipt, outcome, failure, current, allocated_backend } => {
                        let editor = content.update(cx, |view, cx| view.completed_backend_draft_receipt(&route, window, cx));
                        let ack = self.settle_send_draft(&route, &receipt, &outcome, allocated_backend.as_deref(), editor.as_ref());
                        if current {
                            if matches!(outcome, SendOutcome::NotSent) && failure == Some(SendFailure::ModelUnavailable) {
                                self.model_recovery = self.chat.selection().filter(|s| s.route == route
                                    && s.revision == receipt.selection && s.target == receipt.target).cloned();
                            }
                            self.notice = match (outcome, ack) {
                                (SendOutcome::Unknown, _) | (_, SendAck::Unknown) =>
                                    Some("发送结果未确认，原草稿已保留。请先核对会话历史，避免重复发送。"),
                                (_, SendAck::NotOurs) => Some("草稿回执待确认 · 原稿已保留"),
                                (SendOutcome::Accepted(_), _) => None,
                                (SendOutcome::NotSent, _) => Some(failure.map_or("消息未发出，草稿已保留。", |reason| reason.notice())),
                            };
                        }
                    }
                    BackendEvent::StopFinished { outcome, current: true } => {
                        self.notice = match outcome {
                            StopOutcome::Accepted => None,
                            StopOutcome::NotSent => Some("无法停止本轮。"),
                            StopOutcome::Unknown => Some("若会话仍在运行，可再次停止。"),
                        };
                    }
                    _ => {},
                }
            }
        }
        if let Some((selection, _, ticket)) = self.unread_selection.as_ref() {
            if self.chat.selection() != Some(selection) { self.unread_selection = None; }
            else if self.active && history_visible && window.is_window_active()
                && (!self.chat.interactive() || selection.target.cwd != self.chat.cwd() || self.chat.draft_selection_ready())
                && self.chat.history().is_some_and(|history| history.completed_read_ticket() == Some(*ticket))
                && let Some((_, receipt, _)) = self.unread_selection.take() {
                changed |= self.unread.read(receipt);
            }
        }
        if let Some((selection, jump, result)) = pending_target
            && history_input_allowed && selection == self.chat.selection_revision()
            && !self.queue_input_unavailable(content, window, cx)
        {
            if self.admits_pending_jump(&jump, cx) && result.is_ok_and(|value|
                self.chat.select_pending_target(&jump.scope.cwd, &jump.scope.path, &value).is_ok()) {
                self.retire_inline_references(cx);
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
        changed |= self.advance_draft_authority_renewal();
        self.reconcile_draft_authority_renewal();
        if self.model_scope.is_some() && self.model_scope.as_ref() != self.model_selection().or_else(|| self.parked_model_selection()) {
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
        // Gesture/scope checks apply to logical roots, including work that
        // completed after the last wire chunk and before this host frame.
        for (ticket, index) in self.chat.history_read_roots() {
            self.guard_history_completion(ticket, index, history_visible, history_input_allowed, content, cx);
        }
        if let Some(output) = self.chat.advance_history_load() {
            match output {
                BackendEvent::HistoryFinished { ticket, accepted, current } =>
                    self.finish_history_completion(ticket, false, accepted, current, history_visible, content, cx),
                BackendEvent::HistoryIndexFinished { ticket, accepted, current } =>
                    self.finish_history_completion(ticket, true, accepted, current, history_visible, content, cx),
                _ => {},
            }
            changed = true;
        }
        let queue_draft = self.queue_scope(cx).and_then(|_| self.queue_edit_draft(content, cx));
        changed |= self.queue_actions.set_edit_draft(queue_draft);
        changed |= self.recheck_auth_text(cx);
        changed |= self.settle_accepted_drafts(content, window, cx);
        changed |= self.draft_cycle(content, window, cx, history_visible);
        if history_visible && !self.rewind_holds_selection() && !self.workbench_preclose_pending()
            && !self.chat.selection().is_some_and(|s| self.drafts.discarding(&s.target.cwd, &s.route)) {
            changed |= self.chat.advance_draft_start();
        }
        // A queued click already passed the original drawer input/IME path.
        // Exact slash parameters still need the shown input path before adopting a choice.
        let exact_input = self.model_command.is_some() && model_visible && history_input_allowed
            && !content.update(cx, |view, cx| view.navigation_blocked(window, cx, false));
        if !(model_visible && self.parked_model_selection().is_some()) {
            changed |= self.advance_models(model_visible, exact_input);
        }
        if let Some(selection) = self.model_command.as_ref().map(|intent| intent.selection.clone())
            && self.chat.selection() == Some(&selection) && self.models.take_applied_parameter(&selection)
        {
            let intent = self.model_command.take().unwrap();
            content.update(cx, |view, cx| view.clear_backend_command(&intent.selection.route, &intent.draft, window, cx));
            changed = true;
        }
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
        changed |= media_was_busy && !self.media.is_busy();
        changed |= self.project_catalog.tick(&mut self.owner.borrow_mut(), &self.chat.tickets(), self.active && self.chat.interactive());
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
        let hold = self.drafts.transaction_pending();
        self.sync_selection_hold();
        // Transaction holds protect editing/selection, while their own ACKed
        // bind or staged rewind load must continue on the normal draft lane.
        let visible = self.chat.selection().filter(|s| exposed && !self.rewind_holds_selection() && self.chat.draft_selection_ready()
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

    /// Window close retires the UI and the existing owner directly.
    /// Autosave stays on the normal edit cycle; closing starts no draft work.
    pub fn begin_close(&mut self, cx: &mut App) {
        self.pending_sidebar_open = None;
        self.retire_session_menu();
        self.retire_inline_references(cx);
        self.media.retire();
        self.draft_catalog.retire();
        self.project_catalog.retire();
        self.chat.retire_catalog_open(false);
        self.reading.retire(&mut self.chat);
        self.retire_command_display();
        self.auth.hide();
        self.chat.close();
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
        let refresh_enabled = self.chat.interactive() && self.active && self.owner.borrow().state() == OwnerState::Ready;
        if sidebar.update(cx, |view, _| view.take_project_catalog_refresh()) && allow_sidebar_intent && refresh_enabled {
            self.refresh_project_catalog();
        }
        let revision = self.project_catalog.revision();
        sidebar.update(cx, |view, cx| {
            let mut changed = view.sync_project_catalog_notice(self.project_catalog.notice(), refresh_enabled);
            if revision != self.published_catalog_revision && let Some(catalog) = self.project_catalog.snapshot() {
                let layouts = self.sidebar_organizer.catalog_layouts(self.chat.epoch(), catalog);
                changed |= view.set_project_catalog(catalog, &layouts);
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
        sidebar.update(cx, |view, cx| view.set_unread_summary(unread, cx));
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
        !self.commands.pending() && self.chat.queue_send_allowed()
    }

    fn queue_edit_draft(&self, content: &Entity<MainView>, cx: &App) -> Option<DraftReceipt> {
        let selection = self.media_selection()?;
        if self.media_active(cx) || self.reference_preparing() || self.commands.pending() {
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
            self.queue_actions.rows.retain(|row| row.operation != QueueOperation::Edit);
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
            WorkspaceAction::QueueRow(operation, token) => {
                // Spend the exact rendered operation once after rechecking its captured source.
                let Some(row) = self.queue_actions.take_row(operation, token) else { return; };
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
            if let Some(target) = target_at(index) {
                if send_allowed && let Some(token) = self.queue_actions.project_row(QueueOperation::Send, index, target.clone()) {
                    actions.push((WorkspaceAction::QueueRow(QueueOperation::Send, token), "发送此条".into()));
                    tokens.push(token);
                }
                if edit_allowed && let Some(token) = self.queue_actions.project_row(QueueOperation::Edit, index, target.clone()) {
                    actions.push((WorkspaceAction::QueueRow(QueueOperation::Edit, token), "取回编辑".into()));
                    tokens.push(token);
                }
                if let Some(token) = self.queue_actions.project_row(QueueOperation::Remove, index, target) {
                    actions.push((WorkspaceAction::QueueRow(QueueOperation::Remove, token), format!("移除第 {} 条", index + 1).into()));
                    tokens.push(token);
                }
            }
            (line.into(), tokens)
        }).collect();
        let label = (total > QUEUE_PAGE_SIZE).then(|| format!("{}–{} / {total}", start + 1, end).into());
        let notice = self.queue_error.or_else(|| self.chat.queue_edit_notice()).or_else(|| self.chat.queue_remove_notice());
        let status = queue_status(count);
        if status.is_none() && notice.is_none() && self.queue_actions.recovery.is_none() { return None; }
        Some(QueueDetail { status, label, start, notice, rows })
    }

    pub fn project_chat(&mut self, content: &Entity<MainView>, route: &str, cx: &mut App) -> Option<Admit> {
        if self.chat.interactive() && !route.is_empty() && !self.projected_draft_routes.contains(route) {
            self.projected_draft_routes.insert(route.to_owned());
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
        if !std::mem::take(&mut self.dirty) { return None; }
        let history = self.chat.history();
        let history_state = if let Some(browser) = history {
            if browser.loaded() || browser.is_context_preview() { BackendHistory::Ready }
            else if browser.pending() { BackendHistory::Loading }
            else if browser.error().is_some() { BackendHistory::Error("可以重读当前会话".into()) }
            else { BackendHistory::Unloaded }
        } else if self.chat.route().is_some() || self.chat.listed() {
            BackendHistory::Ready
        } else { BackendHistory::Unloaded };
        let row_key = ChatRowsKey {
            content: content.entity_id(),
            // Scope changes on route replacement (including Bot→ordinary).
            // Gesture generation changes on scroll and deliberately stays out.
            viewport_scope: content.read(cx).history_reading_gesture(route).map(|gesture| gesture.scope),
            route: route.to_owned(), current_route: self.chat.route().map(str::to_owned),
            epoch: self.chat.epoch(), selection: self.chat.selection_revision(),
            display_revision: history.map(|view| view.display_revision()), active: self.active,
            interactive: self.chat.interactive(), panel_active: self.chat.panel_active(),
            ready: self.owner.borrow().state() == OwnerState::Ready,
            show_duration: self.show_duration, loaded: history.is_some_and(|view| view.loaded()),
            has_newer: history.is_some_and(|view| view.can_newer()),
            source: history.and_then(|view| view.source_revision().map(str::to_owned)),
            leaf: history.and_then(|view| view.cursor()?.leaf_id.clone()),
            start: history.and_then(|view| view.cursor().map(|cursor| cursor.start)),
            turn_files: history.and_then(|view| view.turn_file_changes_key(|| self.chat.turn_file_changes_settled())),
            images: self.chat.tool_activity_groups().iter().flat_map(|group| group.calls.iter().filter_map(|call| {
                let source = self.chat.tool_image_source(group.assistant_key, call)?;
                let ready = self.chat.tool_image_preview(&source).is_some();
                let failed = self.chat.tool_image_failed(&source);
                Some((source, ready, failed))
            })).collect(),
            image_display: self.tool_image_display.iter().map(|(key, image)|
                (*key, image.as_ref().map(|image| std::sync::Arc::as_ptr(image) as usize))).collect(),
            intents: self.tool_image_intents.clone(),
        };
        let rows_changed = self.projected_chat.as_ref().is_none_or(|cache| cache.key != row_key
            || !content.read(cx).backend_publication(route).is_some_and(|(rows, stage)|
                cache.rows.ptr_eq(&rows) && stage == &history_state));
        let document = if rows_changed {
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
            let mut rows = project_timed_chat_rows(view.entries(), (view.loaded() || view.is_context_preview()) && !has_newer, has_newer,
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
                && let Some((_, latest_settled)) = row_key.turn_files
            {
                let changes = view.turn_file_changes(latest_settled);
                if !changes.is_empty() {
                    let scope = Rc::new(TurnCardScope { epoch: self.chat.epoch(), selection: self.chat.selection_revision(),
                        revision: revision.to_owned(), leaf: leaf.clone(), window_start: cursor.start, cwd: view.target().cwd.clone() });
                    attach_turn_cards(&mut rows, scope, changes);
                }
            }
            rows
        });
        self.tool_image_display.retain(|key, _| admitted_image_keys.contains(key));
        // Rendering a newly ready thumbnail fills this cache during projection.
        let mut row_key = row_key;
        row_key.image_display = self.tool_image_display.iter().map(|(key, image)|
            (*key, image.as_ref().map(|image| std::sync::Arc::as_ptr(image) as usize))).collect();
        Some((row_key, rows, notes))
        } else { None };
        let link_scope = self.markdown_link_scope().filter(|s| s.selection.route == route);
        if self.markdown_notice.as_ref().is_some_and(|(s, _)| Some(s) != link_scope.as_ref()) {
            self.markdown_notice = None;
        }
        let owner_state = self.owner.borrow().state();
        let scoped_draft = self.chat.selection().filter(|s| self.chat.interactive() && BackendDrafts::scope(s).is_some());
        let send_unconfirmed = scoped_draft.is_some_and(|s| self.drafts.send_unconfirmed(s));
        // Publish specific recovery or command output. Pending and idle are
        // business state, not announcements for this display lane.
        let label = if send_unconfirmed { "发送结果未确认，原草稿已保留；请检查历史和队列后再发送。" }
        else if let Some((_, notice)) = self.markdown_notice { notice }
        else if self.chat.can_retry_draft_start() { "无法打开新会话。" }
        else if let Some(issue) = scoped_draft.and_then(|s| self.drafts.issue_notice(s)) { issue }
        else if let Some(result) = &self.command_notice { result.as_str() }
        else if let Some(notice) = self.notice { notice }
        else if !self.chat.resume_pending() && matches!(self.chat.error(), Some("resume not submitted" | "resume not submitted: backend busy"
            | "resume rejected before activation" | "resume outcome unconfirmed")) {
            "请从侧栏重新打开会话。"
        }
        else if self.chat.history().is_some_and(|history| history.error().is_some()) {
            "读取对话失败，可在详情重试；已显示的消息保留。"
        }
        else { "" };
        let editor = scoped_draft.and_then(|s| content.read(cx).backend_draft_receipt(&s.route, cx));
        let draft_ready = scoped_draft.is_none_or(|s| editor.as_ref().is_some_and(|d|
            self.drafts.can_send(s, d) || (self.drafts.editor_ready(s) && empty_draft(d))));
        let freeze_draft = scoped_draft.is_some_and(|s| self.drafts.discarding(&s.target.cwd, &s.route)
            || self.drafts.transaction_pending_for(s) || self.chat.current_queue_edit_pending());
        let draft_entity = content.read(cx).backend_draft_entity(route, cx);
        let media_available = self.media_selection().filter(|s| s.route == route)
            .filter(|_| !self.media.is_busy() && self.removed.is_none()).map(|s| s.revision);
        let command_admitted = !self.reference_preparing() && self.media_selection().is_some_and(|s| s.route == route);
        let send_ready = self.chat.can_send() && draft_ready && !self.media.is_busy()
            && !self.reference_preparing() && self.removed.is_none() && !self.commands.pending()
            && !self.slash_modes.busy();
        let admission = if !self.active { Admit::Unavailable }
            else if self.chat.can_stop() && send_ready { Admit::StopAndSend }
            else if self.chat.can_stop() { Admit::Stop }
            else if send_ready { Admit::Ready }
            else if self.chat.can_send() || freeze_draft { Admit::Waiting }
            else if self.chat.busy() || self.chat.resume_pending() || self.chat.draft_start_pending()
                || owner_state == OwnerState::Connecting { Admit::Waiting }
            else { Admit::Unavailable };
        // Compute business status before the view update borrows the mutable projection.
        let selection = self.chat.selection().filter(|s| self.active && s.route == route
            && s.revision == self.chat.selection_revision());
        let cwd = selection.map(|s| s.target.cwd.as_str()).or_else(||
            (self.active && route.is_empty() && self.chat.has_workspace()).then(|| self.chat.cwd()));
        let project = cwd.map(|cwd| self.project_picker.rows.as_ref()
            .and_then(|rows| rows.iter().find(|row| row.cwd == cwd)).map_or(cwd, |row| row.name.as_str()))
            .unwrap_or_default().to_owned();
        // Window/composer visibility is checked at activation; the projected
        // freeze state is stable across layout and settings transitions.
        let (can_mode, can_model, can_think, can_yolo) = self.status_control_admission(route, freeze_draft, cx);
        let model_status = selection.and_then(|s| self.model_runtime_status(s));
        let session_controls = crate::chat_view::SessionControls {
            project,
            mode: selection.and_then(|_| self.chat.status_mode()),
            model: model_status.map_or_else(|| selection.filter(|s| s.target.session_path.is_some())
                .and_then(|_| self.chat.status_model()), |p| p.model.as_deref()).unwrap_or_default().into(),
            thinking: model_status.map_or_else(|| selection.filter(|s| s.target.session_path.is_some())
                .and_then(|_| self.chat.status_thinking()), |p| p.thinking.as_deref()).unwrap_or_default().into(),
            can_mode,
            can_model,
            can_think,
            can_yolo,
            yolo: selection.and_then(|_| self.chat.status_yolo()),
            revision: self.chat.selection_revision(),
        };
        let placement = self.placement.take().filter(|flight|
            flight.route == route && flight.selection == self.chat.selection_revision());
        let reading_rows = if self.active && self.chat.route() == Some(route) { ReadingRows::current(&self.chat) } else { None };
        content.update(cx, |view, cx| {
            view.set_backend_composer_admission(route, admission, cx);
            view.set_backend_command_admission(route, command_admitted, cx);
            if let Some(entity) = draft_entity {
                view.set_backend_draft_frozen_for(route, entity, freeze_draft, cx);
            }
            view.set_backend_media_scope(media_available, cx);
            view.set_history_input(
                (self.active && history.is_some() && self.chat.route() == Some(route)).then_some(self.chat.selection_revision()),
                history.is_some_and(|b| b.pending() && (!b.is_complete_mode() || (!b.loaded() && !b.is_context_preview()))), cx);
            let rail = history.filter(|_| self.active && self.chat.route() == Some(route))
                .and_then(|browser| self.history_navigation.rail(browser, self.chat.selection_revision()));
            let rail_changed = view.set_history_rail(rail);
            let links_changed = view.set_markdown_link_scope(link_scope);
            let chat_changed = if let Some((key, rows, notes)) = document {
                let history_state = if notes.is_empty() { history_state }
                    else { BackendHistory::WithNotes(Box::new(history_state), notes) };
                let changed = view.set_backend_chat(route, rows, history_state, label.into(), self.chat.busy(), reading_rows);
                self.projected_chat = view.backend_publication(route).map(|(rows, _)| ProjectedChat { key, rows });
                changed
            } else {
                let reading_changed = view.set_history_reading_rows(route, reading_rows);
                view.set_backend_status(route, label, self.chat.busy()) || reading_changed
            };
            let controls_changed = view.set_session_controls(route, session_controls);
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
            if !self.commands.pending() && self.chat.can_approve_trust() {
                actions.push((WorkspaceAction::ApproveTrust, format!("信任此目录：{}", self.chat.cwd()).into()));
            }
        }
        let readable_models = self.model_selection().is_some_and(|s| s.route == route);
        let model_scope = self.model_selection().or_else(|| self.parked_model_selection()).filter(|s| s.route == route);
        let runnable_models = self.model_action_selection().is_some_and(|s| s.route == route);
        let model_controls = model_scope.filter(|s| Some(*s) == self.model_scope.as_ref())
            .and_then(|_| self.models.controls());
        let model_search = model_scope.filter(|s| Some(*s) == self.model_scope.as_ref())
            .and_then(|_| self.models.search());
        let completed_search = model_scope.filter(|s| Some(*s) == self.model_scope.as_ref())
            .and_then(|_| self.models.completed_search());
        let thinking_scale = model_scope.filter(|s| Some(*s) == self.model_scope.as_ref())
            .and_then(|_| self.models.thinking_scale());
        let recovery = model_scope.is_some_and(|s| Some(s) == self.model_recovery.as_ref());
        if recovery && readable_models && !self.models.pending() && model_controls.is_none() {
            actions.push((WorkspaceAction::OpenModels, "检查可用模型（保留草稿）".into()));
        }
        let model_label = model_controls.map(|(label, options)| {
            actions.extend(options.into_iter().map(|(token, action, label)| (WorkspaceAction::Model(token, action), label.into())));
            label.into()
        }).or_else(|| recovery.then(|| "请先选择可用模型；登录入口在「设置 → 提供商」。".into()));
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
        let controls = (queue_detail.is_some() || !actions.is_empty() || model_label.is_some()).then_some(WorkspaceControls {
            revision: self.chat.selection_revision(),
            auth_revision: u64::MAX,
            history_pending,
            model_label,
            model_actions_enabled: readable_models && !self.models.pending(),
            model_choices_enabled: runnable_models && self.models.choices_enabled(),
            resume_label,
            auth_label: None,
            auth_text: None,
            queue_detail,
            actions,
        });
        self.panel.update(cx, |view, cx| {
            view.set_clone_label(clone_label, cx);
            view.set_model_search(route, model_search, cx);
            view.set_controls(controls, cx);
            view.set_thinking_scale(thinking_scale, cx);
        });
        content.update(cx, |view, cx| view.set_model_search_completion(route, completed_search, cx));
        Some(admission)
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
        // route or when Chat is hidden. The footer performs no reads.
        if matches!(event, OwnerEvent::Ready { epoch } if epoch == self.chat.epoch()) {
            self.seed_pending_navigation(cx);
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
