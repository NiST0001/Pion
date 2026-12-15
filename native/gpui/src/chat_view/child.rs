//! A subagent owns its own normal transcript and scroll anchor, but no editor or SDK route.
use super::{BackendHistory, BackendNote, BackendRow, ChatGlassFrame, ChatView, FOREGROUND, MUTED, ink};
use crate::{child_sessions::{ChildSessions, Label}, composer_view::MainView};
use gpui::{App, Div, Pixels, WeakEntity, div, prelude::*, px};
use pion_native_dev::history_projection::display_tool_name;
use std::collections::HashMap;

pub(crate) struct ChildTranscript {
    pub chat: ChatView,
    label: Label,
    selection: u64,
    revision: Option<u64>,
    keys: HashMap<String, u64>,
    truncated: bool,
    failed: bool,
}

impl ChildTranscript {
    pub fn sync(slot: &mut Option<Box<Self>>, source: &ChildSessions, cx: &mut App) -> bool {
        let Some(label) = source.current() else { return slot.take().is_some(); };
        let selection = source.selection();
        let changed = slot.as_ref().is_none_or(|view| view.selection != selection || view.label.key != label.key);
        if changed {
            let mut chat = ChatView::default();
            chat.set_route(false, &label.key.id);
            chat.set_history_input(Some(selection), false, cx);
            *slot = Some(Box::new(Self { chat, selection, label: label.clone(), revision: None,
                keys: HashMap::new(), truncated: false, failed: false }));
        }
        let view = slot.as_mut().unwrap();
        let changed = changed || view.label != *label || view.failed != source.failed;
        view.label = label.clone();
        view.failed = source.failed;
        let Some(body) = source.body.as_ref().filter(|p| view.revision != Some(p.revision)) else { return changed; };
        let mut notes = HashMap::new();
        let mut rows = Vec::with_capacity(body.rows.len());
        for row in &body.rows {
            if row.kind != "tool" && row.text.is_empty() { continue; }
            // Only the widget's real row ID owns a render key. No SDK entry is synthesized.
            let next = view.keys.len() as u64 + 1;
            let key = *view.keys.entry(row.id.clone()).or_insert(next);
            if row.kind == "thinking" {
                notes.insert(key, BackendNote::ChildActivity("思考".into()));
            } else if row.kind == "tool" {
                let tool = row.tool_name.as_deref().map(display_tool_name).unwrap_or("工具");
                let state = match row.state.as_deref() {
                    Some("running") => " · 运行中", Some("completed") => " · 已完成", Some("failed") => " · 失败", _ => "",
                };
                notes.insert(key, BackendNote::ChildActivity(format!("{tool}{state}").into()));
            }
            rows.push(BackendRow { render_key: Some(key), latest_page: true, sdk_id: None, user: false,
                text: row.text.clone(), message_time: None, turn_time: None, turn_files: None, user_images: None,
                tool_group: None, reasoning_summary: None });
        }
        view.truncated = body.truncated;
        view.revision = Some(body.revision);
        view.chat.publish_backend_chat(false, &label.key.id, rows,
            BackendHistory::WithNotes(Box::new(BackendHistory::Ready), notes), String::new(), false, None);
        true
    }

    pub fn render(&mut self, frame: &ChatGlassFrame, forced: bool, blocked: bool, oneiron: bool,
        top: Pixels, owner: WeakEntity<MainView>) -> Div {
        self.chat.set_quiet_status(oneiron);
        let status = if self.failed { "读取子代理记录失败" } else { self.label.status };
        let suffix = if self.truncated { " · 正文已裁剪" } else { "" };
        let header = div().flex_none().flex().items_center().gap_3().px_4().py_2().min_w_0()
            .text_size(px(16.)).text_color(ink(forced, FOREGROUND))
            .child(div().min_w_0().truncate().child(self.label.name.clone()))
            .child(div().flex_none().text_color(ink(forced, MUTED)).child(format!("{status} · 只读{suffix}")));
        let mut body = div().size_full().min_h_0().flex().flex_col().pt(top).child(header);
        if self.chat.backend.as_ref().is_some_and(|snapshot| !snapshot.rows.is_empty()) {
            body = body.child(self.chat.transcript_impl(frame, forced, blocked, owner, None, None, None, px(0.)));
        }
        body
    }
}
