//! Publishes transcript rows and the composer/status drawer for the selected route.
use super::{Workspace, empty_draft};
use crate::{
    backend_chat::{BackendChat, OutputDetail, ToolImageSource},
    backend_drafts::BackendDrafts,
    backend_interactions::{WorkspaceAction, WorkspaceControls},
    chat_view::{BackendHistory, BackendNote, BackendRow, history_image_strip, reasoning_summary_view,
        tool_group_view, turn_file_card::{Card as TurnCard, Scope as TurnCardScope}},
    composer_view::{BackendComposerAdmission as Admit, MainView},
    reading_session::ReadingRows,
};
use gpui::{App, Entity};
use pion_native_dev::{
    chat_state::{Entry, EntryId, Role},
    conversation_time::{MessageTime, absolute},
    read_only_owner::OwnerState,
    tool_activity::{ToolActivityGroup, ToolStatus},
    turn_file_changes::TurnFileChanges,
};
use std::{collections::{BTreeMap, BTreeSet}, rc::Rc};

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
    previews: Vec<u64>,
    active: bool,
    interactive: bool,
    panel_active: bool,
    ready: bool,
    show_duration: bool,
    show_cost: bool,
    loaded: bool,
    has_newer: bool,
    source: Option<String>,
    leaf: Option<String>,
    start: Option<u64>,
    // Last change to the file receipts, plus settlement under the current root.
    // display_revision separately covers the published rows and their anchors.
    turn_files: Option<(u64, bool)>,
    outputs: Option<(u64, usize)>,
    images: Vec<(ToolImageSource, bool, bool)>,
    image_display: Vec<(u64, Option<usize>)>,
    intents: tool_group_view::ImageIntents,
}

pub(super) struct ProjectedChat {
    key: ChatRowsKey,
    // The view owns the projected text. Track its buffer without retaining a
    // second transcript, and reproject after route/entity replacement.
    rows: std::rc::Weak<crate::chat_view::Transcript>,
}

/// The timeline determines footer placement; only the opener's own admitted
/// clock and receipt can supply the label. Hidden rows still delimit the turn.
fn project_timed_chat_rows<'a>(entries: &[Entry], latest_page: bool, has_newer: bool, show_duration: bool,
    render_key: impl Fn(&EntryId) -> Option<u64>, message_time: impl Fn(&EntryId) -> Option<&'a MessageTime>,
    tools: &[(u64, EntryId, Rc<tool_group_view::Group>)],
    metadata: impl Fn(&EntryId) -> Option<(Option<reasoning_summary_view::Summary>, Option<&'static str>)>,
    show_cost: bool, message_cost: impl Fn(&EntryId) -> Option<pion_native_dev::chat_state::MessageCost>,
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
    let mut turn_cost: Option<f64> = None;
    let mut partial_cost = false;
    let mut opened_turn = false;
    for (index, entry) in entries.iter().enumerate() {
        let user = entry.role == Role::User;
        let time = if user && !matches!(&entry.id, EntryId::Synthetic(_)) { message_time(&entry.id) } else { None };
        if user {
            opened_turn = !matches!(&entry.id, EntryId::Synthetic(_));
            turn_cost = None;
            partial_cost = false;
            footer = time.and_then(|time| time.turn.as_ref()?.as_ref());
            last_in_turn = None;
        }
        let key = render_key(&entry.id);
        if show_cost && opened_turn && entry.role == Role::Assistant && !matches!(&entry.id, EntryId::Synthetic(_))
            && key.is_some_and(|key| key_counts[&key] == 1) {
            if let Some(cost) = message_cost(&entry.id) {
                turn_cost = Some(turn_cost.unwrap_or(0.) + cost.0);
            } else { partial_cost = true; }
        }
        let (reasoning_summary, error) = if entry.role == Role::Assistant && !matches!(&entry.id, EntryId::Synthetic(_))
            && key.is_some_and(|key| key_counts[&key] == 1)
        { metadata(&entry.id).unwrap_or_default() } else { (None, None) };
        let group = key.and_then(|key| tool_slots.get(&key).copied().flatten())
            .filter(|(id, _)| entry.role == Role::Assistant && *id == &entry.id)
            .map(|(_, group)| group);
        // A question belongs to its assistant, even on a tool-only turn. The
        // answer is display text, not another user entry or navigation target.
        let inline = group.filter(|group| group.has_questions());
        if matches!(entry.role, Role::User | Role::Assistant)
            && (!entry.text.is_empty() || reasoning_summary.is_some() || (user && matches!(&entry.id, EntryId::Sdk(_)))
                || error.is_some() || inline.is_some())
        {
            last_in_turn = Some(rows.len());
            rows.push(BackendRow {
                user, text: entry.text.clone(), latest_page, render_key: key,
                sdk_id: match &entry.id { EntryId::Sdk(id) => Some(id.clone()), _ => None },
                message_time: time.and_then(|time| time.timestamp).map(absolute),
                turn_time: None, turn_files: None, user_images: None, tool_group: inline.cloned(), reasoning_summary,
            });
        }
        if let Some(group) = group.filter(|_| inline.is_none()) {
            // The slot participates in measured layout with its own display
            // key. SDK jumps and reading relays still address message rows.
            last_in_turn = Some(rows.len());
            rows.push(BackendRow { user: false, text: String::new(), latest_page, render_key: None, sdk_id: None,
                message_time: None, turn_time: None, turn_files: None, user_images: None, tool_group: Some(Rc::clone(group)),
                reasoning_summary: None });
        }
        let turn_end = entries.get(index + 1).map_or(!has_newer, |next| next.role == Role::User);
        if turn_end && let Some(tail) = last_in_turn {
            rows[tail].turn_time = footer.map(|timing| timing.label_with_duration(show_duration));
            if let Some(cost) = turn_cost.filter(|cost| cost.is_finite()) {
                let label = format!("SDK 估算{} · ${cost:.6}", if partial_cost { "（已知部分）" } else { "" });
                let footer = rows[tail].turn_time.get_or_insert_with(String::new);
                if !footer.is_empty() { footer.push_str(" · "); }
                footer.push_str(&label);
            }
        }
    }
    rows
}

#[test]
fn cost_footer_sums_only_loaded_owned_assistants_and_obeys_preference() {
    use pion_native_dev::chat_state::MessageCost;
    let entry = |id: &str, role, text: &str| Entry { id: EntryId::Sdk(id.into()), role, text: text.into(), final_body: true, truncated: false };
    let entries = [entry("fragment", Role::Assistant, "prefix"), entry("u1", Role::User, "prompt"),
        entry("a1", Role::Assistant, "answer"), entry("a2", Role::Assistant, ""),
        entry("u2", Role::User, "prompt"), entry("a3", Role::Assistant, "zero"),
        entry("u3", Role::User, "prompt"), entry("a4", Role::Assistant, "unknown")];
    let projection = |enabled, has_newer| project_timed_chat_rows(&entries, true, has_newer, false,
        |id| entries.iter().position(|entry| &entry.id == id).map(|index| index as u64), |_| None, &[], |_| None,
        enabled, |id| match id { EntryId::Sdk(id) => match id.as_str() {
            "fragment" => Some(MessageCost(99.)), "a1" => Some(MessageCost(0.1)), "a2" => Some(MessageCost(0.2)),
            "a3" => Some(MessageCost(0.)), _ => None }, _ => None });
    let shown = projection(true, false);
    assert!(shown[0].turn_time.is_none());
    assert_eq!(shown[2].turn_time.as_deref(), Some("SDK 估算 · $0.300000"));
    assert_eq!(shown[4].turn_time.as_deref(), Some("SDK 估算 · $0.000000"));
    assert!(shown.last().unwrap().turn_time.is_none());
    assert!(projection(false, false).iter().all(|row| row.turn_time.is_none()));
    assert_eq!(shown.iter().map(|row| (&row.text, row.render_key)).collect::<Vec<_>>(),
        projection(false, false).iter().map(|row| (&row.text, row.render_key)).collect::<Vec<_>>());
}

fn project_tool_groups(groups: &[ToolActivityGroup], scope: tool_group_view::Scope,
    intents: &tool_group_view::ImageIntents,
    chat: Option<&BackendChat>,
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
            let name = pion_native_dev::history_projection::display_tool_name(&call.name);
            let detail = match &call.summary {
                _ if name == "oneiron_generate_image" => Detail::ImagePreviewSeparate,
                Some(text) if !text.is_empty() =>
                    Detail::Summary(text.as_str().into()),
                // Summary absence does not distinguish withholding, budget
                // omission, and an unobserved result. Status is independent.
                _ => Detail::Unavailable,
            };
            let detail = match chat.and_then(|chat| chat.output_detail(group, call)) {
                Some(OutputDetail::Deferred(source)) => Detail::Deferred(source, Box::new(detail)),
                Some(OutputDetail::Text(text)) => Detail::Summary(text),
                _ => detail,
            };
            let (image_source, images) = images(group, call);
            Call { id: Some(call.call_id.clone()), name: name.to_owned(), path: call.path.clone(),
                parameters: call.parameters.clone(), status, detail,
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
        let calls = vec![ToolActivityCall { call_id: call_id.into(), name: "read".into(), path: None, parameters: None,
            result_entry_id: None, status: ToolStatus::Unconfirmed, summary: None, summary_truncated: false }];
        ToolActivityGroup { assistant_key: keys[assistant], assistant_id: entries[assistant].id.clone(),
            user_key: user.map(|i| keys[i]), user_id: user.map(|i| entries[i].id.clone()),
            summary: ToolActivitySummary::from_calls(&calls), calls }
    };
    let mut ask = group(6, Some(5), "live-call");
    ask.calls[0].name = "oneiron_ask_user".into();
    ask.calls[0].parameters = Some("哪个平台？".into());
    let groups = [group(0, None, "prefix-call"), group(2, Some(1), "first-call"),
        group(4, Some(3), "second-call"), ask];
    let scope = tool_group_view::Scope { epoch: 1, selection: 1, source: None, leaf: None };
    let tools = project_tool_groups(&groups, scope, &Default::default(), None, |_, _| (None, None));
    assert_eq!(tools.len(), groups.len());
    for ((key, id, view), group) in tools.iter().zip(&groups) {
        assert_eq!((*key, id, view.user_key()), (group.assistant_key, &group.assistant_id, group.user_key));
    }
    let rows = project_timed_chat_rows(&entries, true, false, false,
        |id| entries.iter().position(|entry| &entry.id == id).map(|i| keys[i]), |_| None, &tools, |_| None, false, |_| None);
    let owners: Vec<_> = rows.iter().map(|row| row.tool_group.as_ref().map(|group| group.user_key())).collect();
    assert_eq!(owners, [Some(None), None, Some(Some(42)), None, Some(Some(28)), None, Some(Some(76))]);
    assert_eq!((rows[5].render_key, rows[5].sdk_id.as_deref()), (Some(76), None));
    assert_eq!(rows[4].render_key, None, "ordinary tools stay drawer-only");
    assert_eq!(rows[6].render_key, Some(309), "the question uses its real assistant slot");
    assert!(!rows[6].user && rows[6].text.is_empty());
}

#[cfg(test)]
#[path = "chat_load_hotspots.rs"]
mod chat_load_hotspots;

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
        }, &[], |_| None, false, |_| None);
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

impl Workspace {
    pub(crate) fn display_metadata(&self) -> Option<pion_native_dev::p7_display::Metadata> {
        self.display_metadata.clone()
    }

    pub(crate) fn adopt_settings_metadata(&mut self, metadata: &pion_native_dev::p7_display::Metadata,
        content: &Entity<MainView>, sidebar: &Entity<crate::sidebar::SidebarView>, cx: &mut App,
    ) {
        if let Some(current) = &mut self.display_metadata {
            current.theme_id = metadata.theme_id.clone();
        } else {
            self.display_metadata = Some(metadata.clone());
        }
        self.adopt_display_preferences(&metadata.preferences, content, sidebar, cx);
    }

    pub(crate) fn adopt_display_preferences(&mut self, preferences: &pion_native_dev::p7_display::Preferences,
        content: &Entity<MainView>, sidebar: &Entity<crate::sidebar::SidebarView>, cx: &mut App,
    ) {
        let duration_changed = self.show_duration != preferences.show_duration.unwrap_or(true)
            || self.show_cost != preferences.show_cost.unwrap_or(true);
        self.show_cost = preferences.show_cost.unwrap_or(true);
        self.show_duration = preferences.show_duration.unwrap_or(true);
        self.display_preferences = preferences.clone();
        if let Some(metadata) = self.display_metadata.as_mut() { metadata.preferences = preferences.clone(); }
        content.update(cx, |view, cx| { if view.set_history_prefs(preferences) { cx.notify(); } });
        sidebar.update(cx, |view, cx| { if view.set_display_preferences(preferences) { cx.notify(); } });
        if duration_changed {
            self.projected_chat = None;
            self.dirty = true;
            if let Some(route) = self.chat.route().map(str::to_owned) { self.project_chat(content, &route, cx); }
        }
    }

    pub(super) fn status_captions(&self, selection: &super::Selection) -> (String, String) {
        let status = self.model_runtime_status(selection);
        let model = status.and_then(|s| s.model.as_deref()).or_else(|| self.chat.status_model());
        let level = status.and_then(|s| s.thinking.as_deref()).or_else(|| self.chat.status_thinking());
        if model.is_none() && let Some((revision, _, model, level)) = &self.project_picker.handoff
            && *revision == selection.revision { return (model.clone(), level.clone()); }
        (model.unwrap_or_default().into(), level.unwrap_or_default().into())
    }

    // A tab switch disarms the editor even if the selected session stays unchanged.
    pub(crate) fn resume_chat_projection(&mut self) { self.dirty = true; }

    pub fn project_chat(&mut self, content: &Entity<MainView>, route: &str, cx: &mut App) -> Option<Admit> {
        // Includes the original startup display.read adoption, without another read.
        self.show_cost = self.display_preferences.show_cost.unwrap_or(true);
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
        if let Some((revision, tab, ..)) = &mut self.project_picker.handoff {
            if *revision != self.chat.selection_revision() {
                self.project_picker.handoff = None;
            } else if self.active && self.chat.route() == Some(route) && self.chat.draft_selection_ready()
                && content.read(cx).active_backend_media_route(cx) == Some(route)
                && let Some(kind) = tab.take() {
                use crate::{backend_models::ModelSearchKind, backend_commands::CommandNavigation};
                let navigation = match kind {
                    ModelSearchKind::Model => CommandNavigation::Model { provider_id: None },
                    ModelSearchKind::Thinking => CommandNavigation::Thinking { level: None },
                };
                let _ = self.open_picker(navigation, route, content, cx);
            }
        }
        self.chat.reconcile_send_previews();
        let history = self.chat.history();
        let previews = if self.chat.route() == Some(route) && !history.is_some_and(|h| h.can_newer()) {
            self.chat.send_previews()
        } else { &[] };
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
            previews: previews.iter().map(|(ticket, _)| *ticket).collect(),
            interactive: self.chat.interactive(), panel_active: self.chat.panel_active(),
            ready: self.owner.borrow().state() == OwnerState::Ready,
            show_duration: self.show_duration, show_cost: self.show_cost, loaded: history.is_some_and(|view| view.loaded()),
            has_newer: history.is_some_and(|view| view.can_newer()),
            source: history.and_then(|view| view.source_revision().map(str::to_owned)),
            leaf: history.and_then(|view| view.cursor()?.leaf_id.clone()),
            start: history.and_then(|view| view.cursor().map(|cursor| cursor.start)),
            turn_files: history.and_then(|view| view.turn_file_changes_key(|| self.chat.turn_file_changes_settled())),
            outputs: self.chat.output_key(),
            images: self.chat.tool_image_states(),
            image_display: self.tool_image_display.iter().map(|(key, image)|
                (*key, image.as_ref().map(|image| std::sync::Arc::as_ptr(image) as usize))).collect(),
            intents: self.tool_image_intents.clone(),
        };
        let publication = content.read(cx).backend_publication(route);
        // Rebinding retires tickets before it renews images, tools and file cards.
        // Keep the displayed document intact through that gap, including its heights.
        let retained = previews.is_empty() && history.is_some_and(|h| h.showing_retained_page())
            && !publication.as_ref().and_then(|(rows, _)| rows.upgrade())
                .is_some_and(|rows| rows.base.last().is_some_and(|r| r.user && r.render_key.is_none()))
            && matches!(publication, Some((_, BackendHistory::Ready)));
        let mounted = self.projected_chat.as_mut().filter(|cache|
            publication.is_some_and(|(rows, stage)| cache.rows.ptr_eq(&rows) && stage == &history_state));
        let rows_changed = !retained && mounted.as_ref().is_none_or(|cache| cache.key != row_key);
        let mut patched = false;
        if rows_changed && let (Some(cache), Some(history)) = (mounted, history)
            && let Some((key, text)) = cache.key.display_revision.and_then(|rev| history.assistant_delta(rev))
        {
            let previous = std::mem::replace(&mut cache.key.display_revision, row_key.display_revision);
            if cache.key == row_key && content.update(cx, |view, _| view.patch_assistant_tail(key, text)) {
                cache.rows = content.read(cx).backend_publication(route).unwrap().0;
                patched = true;
            } else {
                cache.key.display_revision = previous;
            }
        }
        let document = if rows_changed && !patched {
        let mut admitted_image_keys = BTreeSet::new();
        let mut notes = std::collections::HashMap::new();
        let mut rows = history.map_or_else(Vec::new, |view| {
            // Both lookups use the published EntryId, including live-only rows.
            let has_newer = view.can_newer();
            // Local folds follow the document, while input and RPCs use the current selection.
            let selection = view.document_selection;
            let tools = project_tool_groups(self.chat.tool_activity_groups(), tool_group_view::Scope {
                epoch: self.chat.epoch(), selection,
                source: view.source_revision().map(Rc::<str>::from),
                leaf: view.cursor().and_then(|cursor| cursor.leaf_id.as_deref()).map(Rc::<str>::from),
            }, &self.tool_image_intents, Some(&self.chat), |group, call| {
                if !self.active || !self.chat.interactive() || self.chat.route() != Some(route) { return (None, None); }
                if let (EntryId::Sdk(assistant), Some(result), Some(images)) = (&group.assistant_id,
                    call.result_entry_id.as_deref(), self.chat.history_tool_images(group, call)) {
                    // The page owns the slots; disclosure supplies their pixels
                    // independently of the private generated-image store.
                    return (None, history_image_strip::ToolStrip::inline(assistant, result, images));
                }
                if pion_native_dev::history_projection::display_tool_name(&call.name) != "oneiron_generate_image" { return (None, None); }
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
                epoch: self.chat.epoch(), selection,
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
                }, self.show_cost, |id| view.message_cost(id));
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
                    let scope = Rc::new(TurnCardScope { epoch: self.chat.epoch(), selection,
                        revision: revision.to_owned(), leaf: leaf.clone(), window_start: cursor.start, cwd: view.target().cwd.clone() });
                    attach_turn_cards(&mut rows, scope, changes);
                }
            }
            rows
        });
        // Presentation only: no SDK key, clock, history actions or fabricated receipts.
        rows.extend(previews.iter().map(|(_, text)| BackendRow {
            user: true, text: text.clone(), latest_page: true, render_key: None, sdk_id: None,
            message_time: None, turn_time: None, turn_files: None, user_images: None,
            tool_group: None, reasoning_summary: None,
        }));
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
        let retry_start = self.chat.can_retry_draft_start() && scoped_draft != self.model_recovery.as_ref();
        // Publish specific recovery or command output. Pending and idle are
        // business state, not announcements for this display lane.
        let label = if send_unconfirmed { "发送结果未确认，原草稿已保留；请检查历史和队列后再发送。" }
        else if let Some((_, notice)) = self.markdown_notice { notice }
        else if retry_start { "无法打开新会话。" }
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
        let send_ready = self.chat.can_send() && draft_ready;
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
        let project = cwd.unwrap_or_default().to_owned();
        // Window/composer visibility is checked at activation; the projected
        // freeze state is stable across layout and settings transitions.
        let (can_mode, can_model, can_think, can_yolo) = self.status_control_admission(route);
        if let Some(scope) = selection && self.project_picker.handoff.as_ref().is_some_and(|(_, tab, ..)| tab.is_none())
            && (self.chat.status_model().is_some() || self.model_runtime_status(scope).is_some_and(|s| s.model.is_some())) {
            self.project_picker.handoff = None;
        }
        let (model, thinking) = selection.map(|s| self.status_captions(s)).unwrap_or_default();
        let levels = if let Some(s) = selection {
            self.models.runtime_status(s, self.observed_model_backend(s))
                .map_or_else(|| self.chat.status_levels(), |runtime| runtime.slash_levels.as_slice())
        } else { &[] };
        let bot_name = self.active_bot().and_then(|bot|
            self.workbench()?.read(cx).bots.read(cx).chat_name(&bot.id)).map(str::to_owned);
        let session_controls = crate::chat_view::SessionControls {
            project, bot_name,
            can_project: selection.is_some() && self.chat.draft_selection_ready(),
            mode: selection.and_then(|_| self.chat.status_mode()),
            switch_preview: selection.and_then(|s| self.status_preview(s)),
            model, thinking,
            can_mode,
            can_model,
            can_think,
            can_yolo,
            subagents: selection.and_then(|_| self.chat.status_subagents()),
            can_subagents: can_mode && self.chat.can_toggle_subagents() && !self.slash_modes.busy(),
            context: self.chat.occupancy(),
            phase: selection.map(|_| self.chat.run_phase()).unwrap_or_default(),
            last_reply_at: selection.and_then(|_| self.chat.last_reply_at()),
            palette: self.display_metadata.as_ref().and_then(|m| m.palette()).unwrap_or_default(),
            yolo: selection.and_then(|_| self.chat.status_yolo()),
            revision: self.chat.selection_revision(),
        };
        let placement = self.placement.take().filter(|flight|
            flight.route == route && flight.selection == self.chat.selection_revision());
        let reading_rows = if self.active && self.chat.route() == Some(route) { ReadingRows::current(&self.chat) } else { None };
        content.update(cx, |view, cx| {
            view.set_backend_composer_admission(route, admission, cx);
            view.set_backend_command_admission(route, command_admitted, levels, cx);
            if let Some(entity) = draft_entity {
                view.set_backend_draft_frozen_for(route, entity, freeze_draft, cx);
            }
            view.set_backend_media_scope(media_available, cx);
            view.set_history_input(
                (self.active && history.is_some() && self.chat.route() == Some(route)).then_some(self.chat.selection_revision()),
                history.is_some_and(|b| b.navigation_pending()), cx);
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
                view.set_backend_status(route, label, self.chat.busy()) || reading_changed || patched
            };
            view.set_keyword(self.keyword.as_mut().filter(|q| q.ready && self.active
                && q.selection == self.chat.selection_revision() && self.chat.route() == Some(route))
                .map(|q| (q.text.clone(), std::mem::take(&mut q.steps))), cx);
            let controls_changed = view.set_session_controls(route, session_controls);
            if chat_changed || links_changed || rail_changed || controls_changed { cx.notify(); }
            if let Some(flight) = placement {
                let deliver = if flight.guard.is_complete_jump() {
                    // Row measurement can move the handle between the click and this publication.
                    // The new layout resolves the SDK ID; real user input still supersedes it.
                    self.active && flight.guard.current(view, route)
                        && flight.guard.complete_jump_current(history.map(|h| &**h), &flight.placement)
                } else {
                    view.history_viewport(route) == flight.viewport
                        && (!flight.guard.is_bottom() || flight.guard.current(view, route))
                };
                if deliver {
                    view.queue_history_placement(route, flight.placement, cx);
                    if let Some(input) = history.and_then(|h| flight.guard.fill_edge(h)) {
                        view.continue_history_edge(route, input);
                    }
                }
            }
        });
        self.reading.apply(&self.chat, route, content, cx);
        let mut actions: Vec<(WorkspaceAction, gpui::SharedString)> = Vec::new();
        if self.active && owner_state == OwnerState::Ready {
            if let Some((token, warning, _)) = &self.desktop_review {
                actions.push((WorkspaceAction::DesktopDecision(*token, true, warning), "确认执行".into()));
                actions.push((WorkspaceAction::DesktopDecision(*token, false, warning), "取消".into()));
            }
            if self.chat.can_retry_list() {
                actions.push((WorkspaceAction::RetrySessions, "重试读取会话列表".into()));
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
            if self.chat.draft_selection_ready()
                && let Some((s, editor)) = scoped_draft.zip(editor.as_ref())
                && s.route == route
                && let Some(label) = self.drafts.recovery_action(s, editor)
            {
                actions.push((WorkspaceAction::RetryDraft, label.into()));
            }
            if retry_start {
                actions.push((WorkspaceAction::RetryDraftStart, "重新打开会话".into()));
            }
            if self.chat.gates_need_retry() {
                actions.push((WorkspaceAction::RefreshGates, "重读信任与权限状态".into()));
            }
            if self.chat.can_approve_trust() {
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
            self.queue_projected = false;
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
}
