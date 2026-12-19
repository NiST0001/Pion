//! Transcript snapshots, activity separation and identity lookup for measured rows.

use std::{collections::HashMap, rc::Rc};
use gpui::SharedString;
use super::{history_image_strip, reasoning_summary_view, tool_group_view, turn_file_card};
#[cfg(test)]
use super::{ChatView, RefCell, history_rows};

/// Availability of the parent-owned history window, independent of runtime activity.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) enum BackendHistory {
    #[default]
    Unloaded,
    Loading,
    Ready,
    Error(String),
    /// Display notes travel atomically with their scoped history publication.
    WithNotes(Box<BackendHistory>, HashMap<u64, BackendNote>),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum BackendNote { AssistantError(&'static str), ChildActivity(SharedString) }

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct BackendRow {
    /// Route-local display identity, independent of SDK navigation/persistence.
    pub render_key: Option<u64>,
    /// All rows in the projection share the physical window's latest-page flag.
    pub latest_page: bool,
    /// Real SDK entry identity. Live rows without an SDK ID still render.
    pub sdk_id: Option<String>,
    pub user: bool,
    pub text: String,
    pub message_time: Option<String>,
    pub turn_time: Option<String>,
    pub turn_files: Option<Rc<turn_file_card::Card>>,
    pub user_images: Option<history_image_strip::Strip>,
    pub tool_group: Option<Rc<tool_group_view::Group>>,
    pub reasoning_summary: Option<reasoning_summary_view::Summary>,
}

/// Keep the publisher's row buffer when freezing the display snapshot.
/// Structural rows never change during a text stream. Only the last assistant
/// body is overlaid; each revision still has its own immutable click witness.
#[derive(Default)]
pub(crate) struct Transcript {
    pub(crate) base: Rc<Vec<BackendRow>>,
    pub(super) tail: Option<BackendRow>,
}

#[derive(Clone, Default)]
pub(super) struct TranscriptRows(pub(super) Rc<Transcript>);

impl std::ops::Deref for TranscriptRows {
    type Target = Rc<Transcript>;
    fn deref(&self) -> &Self::Target { &self.0 }
}

impl From<Vec<BackendRow>> for TranscriptRows {
    fn from(rows: Vec<BackendRow>) -> Self {
        Self(Rc::new(Transcript { base: Rc::new(rows), tail: None }))
    }
}

impl Transcript {
    pub(crate) fn len(&self) -> usize { self.base.len() }
    pub(super) fn is_empty(&self) -> bool { self.base.is_empty() }
    pub(super) fn first(&self) -> Option<&BackendRow> { self.get(0) }
    pub(super) fn get(&self, i: usize) -> Option<&BackendRow> {
        if i + 1 == self.len() && let Some(tail) = &self.tail { return Some(tail); }
        self.base.get(i)
    }
    pub(super) fn iter(&self) -> impl ExactSizeIterator<Item = &BackendRow> {
        (0..self.len()).map(|i| &self[i])
    }
}

impl std::ops::Index<usize> for Transcript {
    type Output = BackendRow;
    fn index(&self, i: usize) -> &Self::Output { self.get(i).unwrap() }
}

pub(super) fn activity_identity(row: &BackendRow) -> (Option<(u64, Option<u64>)>, Option<(u64, &reasoning_summary_view::Scope)>) {
    (row.tool_group.as_ref().map(|group| (group.key, group.user_key())),
        row.render_key.zip(row.reasoning_summary.as_ref().map(|summary| summary.scope())))
}

pub(super) fn split_backend_activity(rows: &mut Vec<BackendRow>, notes: &HashMap<u64, BackendNote>) -> Vec<BackendRow> {
    let mut activities = Vec::new();
    let mut kept = 0;
    for read in 0..rows.len() {
        let row = &mut rows[read];
        if row.tool_group.is_some() || row.reasoning_summary.is_some() {
            let tool_group = row.tool_group.take();
            // Share the question with the transcript. Disclosure state belongs
            // only to the drawer's copy, reconciled after this split.
            row.tool_group = tool_group.as_ref().filter(|g| g.has_questions()).cloned();
            activities.push(BackendRow { user: false, text: String::new(), latest_page: row.latest_page,
                render_key: row.render_key, sdk_id: None, message_time: None, turn_time: None,
                turn_files: None, user_images: None, tool_group,
                reasoning_summary: row.reasoning_summary.take() });
            if !row.user && !row.has_body() && row.user_images.is_none()
                && row.render_key.and_then(|key| notes.get(&key)).is_none()
            {
                // Timing and #99 were assigned on the full timeline. Move
                // their placement only, never their owner or receipt.
                if kept > 0 {
                    let (time, files) = (row.turn_time.take(), row.turn_files.take());
                    let tail = &mut rows[kept - 1];
                    if time.is_some() { tail.turn_time = time; }
                    if files.is_some() { tail.turn_files = files; }
                    continue;
                }
                if row.turn_time.is_none() && row.turn_files.is_none() { continue; }
            }
        }
        // The retained prefix stays in display order; swap only after a hole.
        if kept != read { rows.swap(kept, read); }
        kept += 1;
    }
    rows.truncate(kept);
    activities
}

impl BackendRow {
    // After the activity split, only inline questions retain their group.
    pub(super) fn has_body(&self) -> bool { !self.text.is_empty() || self.tool_group.is_some() }

    pub(super) fn same_body(&self, other: &Self) -> bool {
        self.user == other.user && self.text == other.text && self.tool_group == other.tool_group
    }

    pub(super) fn merge_key(&self) -> Option<MergeRowKey> {
        self.render_key.map(MergeRowKey::Message)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum MergeRowKey { Message(u64) }

/// Derived from the exact ordered transcript snapshot, including rows that
/// never receive an Entity. An ambiguous key stays ambiguous after any repeat.
#[derive(Default, PartialEq, Eq)]
pub(super) struct MergeRowIndex {
    render: HashMap<MergeRowKey, Option<usize>>,
    sdk: HashMap<String, Option<usize>>,
    users: Vec<usize>,
    turn_breaks: Vec<usize>,
}

impl MergeRowIndex {
    pub(super) fn new(rows: &[BackendRow]) -> Self {
        let mut index = Self::default();
        for (i, row) in rows.iter().enumerate() {
            if let Some(key) = row.merge_key() {
                index.render.entry(key).and_modify(|slot| *slot = None).or_insert(Some(i));
            }
            if let Some(id) = &row.sdk_id {
                index.sdk.entry(id.clone()).and_modify(|slot| *slot = None).or_insert(Some(i));
            }
            if row.user { index.users.push(i); }
            if row.user || (row.tool_group.is_none() && !row.latest_page && row.sdk_id.is_none()) {
                index.turn_breaks.push(i);
            }
        }
        index
    }

    pub(super) fn unique(&self, key: MergeRowKey) -> Option<usize> {
        self.render.get(&key).copied().flatten()
    }

    // Exact lookup for relay bookkeeping; user/navigation callers apply their own ID gates.
    pub(super) fn unique_sdk(&self, id: &str) -> Option<usize> {
        self.sdk.get(id).copied().flatten()
    }

    pub(super) fn unique_render_user(&self, rows: &[BackendRow], key: u64) -> Option<usize> {
        self.unique(MergeRowKey::Message(key)).filter(|&i| rows[i].user)
    }

    pub(super) fn unique_sdk_user(&self, rows: &[BackendRow], id: &str) -> Option<usize> {
        if id.is_empty() { return None; }
        self.unique_sdk(id).filter(|&i| rows[i].user)
    }

    pub(super) fn users_before(&self, end: usize) -> &[usize] {
        &self.users[..self.users.partition_point(|&i| i < end)]
    }

    pub(super) fn next_turn_break(&self, start: usize) -> Option<usize> {
        self.turn_breaks.get(self.turn_breaks.partition_point(|&i| i < start)).copied()
    }
}

#[test]
fn transcript_publication_reuses_row_buffer_without_losing_order_or_turn_timing() {
    use pion_native_dev::chat_state::{ThinkingSummary, ThinkingSummarySource};
    let summary = reasoning_summary_view::Summary::new(Rc::new(reasoning_summary_view::Scope {
        epoch: 1, selection: 2, source: None, leaf: None,
    }), &ThinkingSummary { source: ThinkingSummarySource::OpenAiResponses, text: "Public".into(), partial: false });
    assert!(summary.is_some());
    let row = BackendRow { render_key: Some(1), latest_page: true, sdk_id: Some("user".into()),
        user: true, text: "prompt".into(), message_time: None, turn_time: None, turn_files: None,
        user_images: None, tool_group: None, reasoning_summary: None };
    let activity = |key, time| BackendRow { render_key: Some(key), sdk_id: None, user: false,
        text: String::new(), reasoning_summary: summary.clone(), turn_time: time, ..row.clone() };
    let rows = vec![activity(2, None), row.clone(), activity(3, Some("timing".into())),
        BackendRow { render_key: Some(4), text: "reply".into(), ..activity(4, None) }];
    let buffer = rows.as_ptr();
    let mut chat = ChatView::default();
    chat.set_route(false, "a");
    assert!(chat.set_backend_chat(false, "a", rows, BackendHistory::Ready, String::new(), false));
    let backend = chat.backend.as_ref().unwrap();
    assert_eq!(backend.rows.base.as_ptr(), buffer);
    assert_eq!(backend.rows[0].turn_time.as_deref(), Some("timing"));
    assert_eq!(backend.rows.iter().map(|row| row.render_key).collect::<Vec<_>>(), [Some(1), Some(4)]);
    assert_eq!(backend.activities.iter().map(|row| row.render_key).collect::<Vec<_>>(), [Some(2), Some(3), Some(4)]);
    assert!(backend.rows.iter().all(|row| row.reasoning_summary.is_none()));
    let summary = backend.activities[0].reasoning_summary.as_ref().unwrap();
    let fold = Rc::new(RefCell::new(reasoning_summary_view::Fold::default()));
    chat.reasoning_summaries.borrow_mut().insert(2, (Rc::new(summary.scope().clone()), fold.clone()));
    let (mounted, stage) = chat.backend_publication("a").unwrap();
    assert_eq!(stage, &BackendHistory::Ready);
    assert!(chat.set_backend_status("a", "正在打开原会话…", true));
    assert!(!chat.set_backend_status("a", "正在打开原会话…", true));
    assert!(mounted.ptr_eq(&chat.backend_publication("a").unwrap().0));
    chat.set_route(false, "b");
    assert!(chat.backend_publication("a").is_none());
    assert!(chat.reasoning_summaries.borrow().is_empty());
    assert!(!chat.set_backend_status("a", "迟到状态", false));
    chat.set_route(false, "a");
    let (returned, stage) = chat.backend_publication("a").unwrap();
    assert!(mounted.ptr_eq(&returned), "switching back must not publish an empty document");
    assert_eq!(stage, &BackendHistory::Ready);
    let backend = chat.backend.as_ref().unwrap();
    assert_eq!(backend.activities.len(), 3);
    assert!(Rc::ptr_eq(&fold, &chat.reasoning_summaries.borrow()[&2].1));
    assert!(!backend.busy && backend.status_label.is_empty());
}

#[test]
fn returning_to_unchanged_rows_reuses_the_route_layout_before_and_after_publication() {
    let mut chat = ChatView::default();
    let row = |text| BackendRow { render_key: Some(1), sdk_id: Some("id".into()), latest_page: true,
        ..history_rows::content_row(text, false) };
    let publish = |chat: &mut ChatView, route, text| {
        chat.set_route(false, route);
        chat.backend_scroll.entry((false, route.to_owned())).or_default();
        chat.set_backend_chat(false, route, vec![row(text)], BackendHistory::Ready, String::new(), false);
        let b = chat.backend.as_ref().unwrap();
        (b.rows.clone(), b.merge_index.clone())
    };
    let (rows, index) = publish(&mut chat, "a", "**first**");
    let (b, _) = publish(&mut chat, "b", "**second**");
    assert!(!Rc::ptr_eq(&rows, &b));
    chat.set_route(true, "a");
    assert!(chat.backend.is_none());
    chat.set_route(false, "a");
    assert!(Rc::ptr_eq(&rows, &chat.backend.as_ref().unwrap().rows));
    let (returned, keys) = publish(&mut chat, "a", "**first**");
    assert!(Rc::ptr_eq(&rows, &returned) && Rc::ptr_eq(&index, &keys));
    publish(&mut chat, "b", "**second**");
    let (changed, _) = publish(&mut chat, "a", "**first** plus more");
    assert!(!Rc::ptr_eq(&rows, &changed));
}
