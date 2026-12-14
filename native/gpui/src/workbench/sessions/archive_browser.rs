//! Archive navigation and edits are local to this view; only the organizer publishes membership.
use super::*;

#[derive(Default)]
pub(super) struct Browser {
    pub folder: Option<String>,
    pub managing: bool,
    pub action: Option<Action>,
}

#[derive(Clone, PartialEq)]
pub(super) enum Action { Create, Rename, Delete, Move(Item) }

impl Browser {
    pub(super) fn reset_action(&mut self) {
        self.action = None;
        self.managing = false;
    }

    pub(super) fn sync(&mut self, snapshot: &Snapshot, previous: Option<&Snapshot>) {
        if let Some(id) = &self.folder && !snapshot.archive_folders.contains_key(id) {
            self.folder = previous.and_then(|s| s.archive_folders.get(id)?.parent.clone())
                .filter(|parent| snapshot.archive_folders.contains_key(parent));
        }
        self.action = None;
    }
}

pub(super) struct Rows {
    folder: Option<String>,
    query: String,
    indices: Rc<[usize]>,
}

impl Snapshot {
    pub(super) fn archive_location<'a>(&'a self, mut folder: Option<&'a str>) -> String {
        let mut parts = Vec::new();
        while let Some(f) = folder.and_then(|id| self.archive_folders.get(id)) {
            parts.push(f.name.as_str());
            folder = f.parent.as_deref();
        }
        parts.push("已归档");
        parts.reverse();
        parts.join(" / ")
    }

    pub(super) fn archive_rows(&self, folder: Option<&str>, query: &str) -> Rc<[usize]> {
        let mut cache = self.archive.borrow_mut();
        if let Some(rows) = &*cache && rows.folder.as_deref() == folder && rows.query == query {
            return rows.indices.clone();
        }
        let indices: Rc<[_]> = self.sessions.iter().enumerate().filter(|(_, row)| row.archived &&
            if query.is_empty() { row.archive_folder.as_deref() == folder }
            else { row.title.to_lowercase().contains(query) || row.path.to_lowercase().contains(query) })
            .map(|(index, _)| index).collect();
        *cache = Some(Rows { folder: folder.map(str::to_owned), query: query.to_owned(), indices: indices.clone() });
        indices
    }

    pub(super) fn archive_parent(&self, item: &Item) -> Option<String> {
        match item {
            Item::Folder(id) => self.archive_folders.get(id)?.parent.clone(),
            Item::Session(path) => self.session(path)?.archive_folder.clone(),
        }
    }
}

impl Session {
    pub(super) fn archive_id(&self) -> Option<&String> {
        self.identity.as_ref().filter(|_| self.archived && self.discovered && !self.temporary && !self.deleting)
    }

    pub(super) fn archive_title(&self) -> &str {
        if self.title.trim().is_empty() || self.title == self.path { "未命名会话" } else { &self.title }
    }
}

impl RustSessionsPanel {
    pub(super) fn visit(&mut self, folder: Option<String>, cx: &mut Context<Self>) {
        self.browser.folder = folder;
        self.confirmation = None;
        self.scroll.set_offset(Default::default());
        cx.notify();
    }

    pub(super) fn start_edit(&mut self, action: Action, window: &mut Window, cx: &mut Context<Self>) {
        if self.archive_composing(window, cx) { return; }
        let Some(s) = self.current() else { return; };
        match &action {
            Action::Create | Action::Rename => {
                let name = if action == Action::Rename {
                    self.browser.folder.as_ref().and_then(|id| s.archive_folders.get(id)).map(|f| f.name.clone())
                } else { None };
                self.archive_name.update(cx, |input, cx| input.set_value(name.unwrap_or_default(), window, cx));
                self.archive_name.focus_handle(cx).focus(window, cx);
            }
            Action::Move(item) => {
                let parent = s.archive_parent(item);
                self.visit(parent, cx);
            }
            Action::Delete => {}
        }
        self.confirmation = None;
        self.browser.action = Some(action);
        cx.notify();
    }

    pub(super) fn save_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.archive_composing(window, cx) { return; }
        let Some(s) = self.current() else { return; };
        let folder = &self.browser.folder;
        let change = match &self.browser.action {
            Some(Action::Create | Action::Rename) => {
                let name = self.archive_name.read(cx).value();
                let name = name.trim();
                if name.is_empty() || name.contains('\0') { return; }
                if self.browser.action == Some(Action::Create) {
                    let Some(value) = s.create_folder(name, folder.as_deref(), true) else { return; };
                    value
                } else { json!({"type":"renameFolder","id":folder,"name":name}) }
            }
            Some(Action::Delete) => json!({"type":"deleteFolder","id":folder}),
            Some(Action::Move(Item::Session(path))) =>
                json!({"type":"setSession","cwd":s.cwd,"path":path,"archiveFolderId":folder}),
            Some(Action::Move(Item::Folder(id))) => {
                let mut value = json!({"type":"moveFolder","id":id});
                if let Some(parent) = folder { value["parentId"] = json!(parent); }
                value
            }
            None => return,
        };
        self.patch(change, false, cx);
    }
}
