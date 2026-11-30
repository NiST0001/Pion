use super::{App, Entity, MainView, Method, OwnerEvent, Window, Workspace};
use crate::chat_view::{MarkdownLinkIntent, MarkdownLinkScope};
use pion_native_dev::chat_state::{EntryId, Role};
use serde_json::{Value, json};

pub(super) struct Flight {
    ticket: u64,
    intent: MarkdownLinkIntent,
    publish: bool,
}

impl Workspace {
    pub(super) fn markdown_link_scope(&self) -> Option<MarkdownLinkScope> {
        let selection = self.chat.selection().filter(|s| self.active && self.chat.interactive()
            && s.target.session_path.is_some() && self.chat.draft_selection_ready())?;
        let history = self.chat.history().filter(|history| history.loaded() && !history.pending())?;
        Some(MarkdownLinkScope { epoch: self.chat.epoch(), selection: selection.clone(),
            history_revision: history.source_revision().map(str::to_owned),
            branch_leaf: history.cursor().and_then(|cursor| cursor.leaf_id.clone()) })
    }

    fn markdown_source_current(&self, intent: &MarkdownLinkIntent) -> bool {
        if self.markdown_link_scope().as_ref() != Some(intent.scope()) { return false; }
        let source = intent.source();
        let Some(key) = source.render_key.filter(|_| !source.user) else { return false; };
        self.chat.history().is_some_and(|history| {
            let mut rows = history.entries().iter().filter(|entry| history.render_key(&entry.id) == Some(key));
            rows.next().is_some_and(|entry| entry.role == Role::Assistant && entry.text == source.text
                && match &entry.id {
                    EntryId::Sdk(id) => source.sdk_id.as_ref() == Some(id),
                    _ => source.sdk_id.is_none(),
                }) && rows.next().is_none()
        })
    }

    fn markdown_link_notice(&mut self, intent: &MarkdownLinkIntent, message: &'static str) {
        self.markdown_notice = Some((intent.scope().clone(), message));
        self.dirty = true;
    }

    pub(crate) fn copy_markdown_code(&self, intent: &MarkdownLinkIntent, content: &Entity<MainView>, window: &mut Window, cx: &mut App) {
        let Some(code) = intent.code() else { return; };
        if !content.read(cx).markdown_click_current(intent) || !self.markdown_source_current(intent)
            || self.queue_input_unavailable(content, window, cx) { return; }
        cx.write_to_clipboard(gpui::ClipboardItem::new_string(code.to_owned()));
    }

    pub(crate) fn open_markdown_link(&mut self, intent: &MarkdownLinkIntent, content: &Entity<MainView>, window: &mut Window, cx: &mut App) {
        let Some(url) = intent.url() else { return; };
        if !content.read(cx).markdown_click_current(intent) || !self.markdown_source_current(intent)
            || self.queue_input_unavailable(content, window, cx) { return; }
        if !cfg!(target_os = "linux") && self.paths.as_ref().is_none_or(|p| p.external_opener.is_none()) {
            self.markdown_link_notice(intent, "系统外链不可用");
            return;
        }
        if self.markdown_flight.is_some() {
            self.markdown_link_notice(intent, "上一条外链仍在处理");
            return;
        }
        let tickets = self.chat.tickets();
        // Match the shared ticket allocator convention: reserve the next ticket before enqueue.
        let Some(ticket) = tickets.get().checked_add(1) else { return; };
        tickets.set(ticket);
        let result = self.owner.borrow_mut().request(Method::RemoteOpen,
            json!({"target": target(intent), "url": url}), ticket);
        if result.is_err() {
            self.markdown_link_notice(intent, "系统外链未打开");
        } else {
            self.markdown_flight = Some(Flight { ticket, intent: intent.clone(), publish: true });
            self.markdown_notice = None;
            self.dirty = true;
        }
    }

    pub(super) fn recheck_markdown_link(&mut self, allowed: bool, content: &Entity<MainView>, window: &mut Window, cx: &mut App) {
        let blocked = self.markdown_flight.as_ref().is_some_and(|flight| flight.publish && (!allowed
            || !self.markdown_source_current(&flight.intent) || self.queue_input_unavailable(content, window, cx)));
        if blocked { self.retire_markdown_link_display(); }
    }

    pub(crate) fn retire_markdown_link_display(&mut self) {
        if let Some(flight) = &mut self.markdown_flight { flight.publish = false; }
    }

    pub(super) fn markdown_link_event(&mut self, event: &OwnerEvent) {
        let Some(flight) = &self.markdown_flight else { return; };
        let scope = flight.intent.scope();
        let opened = match event {
            OwnerEvent::Closed { epoch } if *epoch == scope.epoch => { self.markdown_flight = None; return; }
            OwnerEvent::Response(response) if response.method == Method::RemoteOpen
                && response.connection_epoch == scope.epoch && response.ticket == flight.ticket => {
                response.result.as_ref().is_ok_and(|v| v["opened"].as_bool() == Some(true)
                    && v["target"] == target(&flight.intent) && v["url"].as_str() == flight.intent.url())
            }
            OwnerEvent::Rejected { ticket } if *ticket == flight.ticket => false,
            _ => return,
        };
        let Some(flight) = self.markdown_flight.take() else { return; };
        if flight.publish && self.markdown_source_current(&flight.intent) {
            if !opened { self.markdown_link_notice(&flight.intent, "系统外链未打开"); }
            else { self.markdown_notice = None; self.dirty = true; }
        }
    }
}

fn target(intent: &MarkdownLinkIntent) -> Value {
    let selection = &intent.scope().selection;
    selection.target.wire(selection.revision)
}
