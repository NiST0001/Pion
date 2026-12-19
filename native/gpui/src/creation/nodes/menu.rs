//! Canvas commands share the workbench menu, name editor and folder destinations.
use pion_native_dev::scroll::SmoothViewport;
use super::*;
use crate::{controls::primary_activation, glass_window::session_dialog, sidebar::organizer::OrganizerFolder};
use gpui::{AnyElement, FocusHandle, Focusable, KeyDownEvent, MouseDownEvent, Stateful};

const NAME: &str = "node-item-name";

pub(super) struct Menu {
    focus: FocusHandle,
    trigger: FocusHandle,
    anchor: Point<Pixels>,
    world: Point<Pixels>,
    page: Page,
}

#[derive(Clone, Copy)]
enum Page { Commands, Name { create: bool }, Destinations }

#[derive(Clone)]
enum Action { Add(&'static str), Open, Folder, Rename, Move, Place(String), Remove, History }

impl CreationPanel {
    pub(super) fn visit_folder(&mut self, key: &str) {
        self.select_node("");
        self.board.folder = key.to_owned();
        self.board.frame_all = true;
    }

    pub(super) fn node_path(&self, window: &mut Window, cx: &mut Context<Self>) -> Option<Div> {
        if self.board.folder.is_empty() { return None; }
        let folders = rows(&self.data["project"]["nodeFolders"]);
        let mut path = vec![];
        let mut key = self.board.folder.as_str();
        for _ in folders {
            let Some(folder) = folders.iter().find(|f| id(f) == key) else { break };
            path.push(folder);
            key = label(&folder["folderId"]);
        }
        let mut bar = style::actions().gap_1().flex_none()
            .child(self.action("node-root", "根目录", window, cx, |this, _| this.visit_folder("")));
        for folder in path.into_iter().rev() {
            let key = id(folder).to_owned();
            let current = key == self.board.folder;
            let button = self.action(format!("node-path-{key}"), label(&folder["name"]), window, cx,
                move |this, _| this.visit_folder(&key)).max_w(px(220.)).overflow_hidden();
            bar = bar.child("›").child(studio::active(button, current, self.palette, window, cx));
        }
        Some(bar)
    }

    pub(super) fn open_node_menu(&mut self, trigger: &FocusHandle, anchor: Point<Pixels>, world: Point<Pixels>,
        window: &mut Window, cx: &mut Context<Self>) {
        self.picker.retire();
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        self.board.menu = Some(Menu { focus, trigger: trigger.clone(), anchor, world, page: Page::Commands });
        window.prevent_default();
        cx.stop_propagation();
        cx.notify();
    }

    pub(super) fn close_node_menu(&mut self) {
        self.board.menu = None;
        self.fields.remove(NAME);
    }

    pub(super) fn rename_selected(&mut self, trigger: &FocusHandle, window: &mut Window, cx: &mut Context<Self>) {
        if self.selected_ids().count() != 1 || self.settings_composing(window, cx) { return; }
        let Some((_, item)) = self.visible_items().find(|(_, item)| id(item) == self.selected) else { return };
        let Some(card) = self.board.editor_anchor(item) else { return };
        self.open_node_menu(trigger, self.board.rect.get().origin + card.center(), Point::default(), window, cx);
        self.node_action(Action::Rename, window, cx);
    }

    fn node_action(&mut self, action: Action, window: &mut Window, cx: &mut Context<Self>) {
        let Some(mut menu) = self.board.menu.take() else { return };
        match action {
            Action::Rename | Action::Folder => {
                let create = matches!(action, Action::Folder);
                let initial = if create { "新建文件夹".to_owned() } else {
                    let Some((i, item)) = self.visible_items().find(|(_, n)| id(n) == self.selected) else { return };
                    title(item, i)
                };
                let field = self.search_input(NAME, "输入名称", window, cx);
                field.update(cx, |s, cx| {
                    let len = initial.len();
                    s.set_value(initial, window, cx);
                    s.set_selected_range(0..len, cx);
                    s.focus(window, cx);
                });
                menu.page = Page::Name { create };
                self.board.menu = Some(menu);
                return;
            }
            Action::Move => {
                window.focus(&menu.focus, cx);
                menu.page = Page::Destinations;
                self.board.menu = Some(menu);
                return;
            }
            Action::Place(key) => self.place_items(&key, cx),
            Action::Add(kind) => self.insert_item(kind, menu.world, None, cx),
            Action::History => {
                window.focus(&menu.trigger, cx);
                self.open_node_history(window, cx);
                return;
            }
            Action::Open => self.visit_folder(&self.selected.clone()),
            Action::Remove => self.remove_node(cx),
        }
        window.focus(&menu.trigger, cx);
    }

    fn finish_node_menu(&mut self, submit: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(menu) = &self.board.menu else { return };
        let trigger = menu.trigger.clone();
        if submit {
            let Page::Name { create } = menu.page else { return };
            let value = self.value(NAME, cx);
            let name = value.trim();
            if !self.ready() || name.is_empty() { return; }
            if create { self.insert_item("folder", menu.world, Some(name), cx); }
            else if self.visible_items().any(|(_, n)| id(n) == self.selected && n["name"] != name) {
                self.node_edit(Some(json!({"op":"set","id":self.selected,"name":name})), cx);
            }
        }
        window.focus(&trigger, cx);
        self.close_node_menu();
        cx.notify();
    }

    fn node_commands(&self, menu: &Menu, window: &mut Window, cx: &mut Context<Self>) -> Stateful<Div> {
        let p = self.palette;
        let size = window.viewport_size();
        let body = style::context_menu("node-menu", &menu.focus, p, window, cx)
            .w((size.width - px(16.)).clamp(px(1.), px(270.))).text_color(rgb(p.colors().text));
        let mut list = div().id("node-commands").w_full().flex().flex_col().gap_1().smooth_y(window, cx, None)
            .max_h((size.height - px(32.)).max(px(36.)));
        let mut item = |key: &str, text: &str, action: Action| {
            let focus = menu.focus.clone();
            self.menu_item(format!("node-command-{key}"), text.to_owned(), window, cx)
                .on_click(cx.listener(move |this, event, window, cx| {
                    if !primary_activation(event) || !this.ready() || this.board.menu.as_ref().is_none_or(|m| m.focus != focus) { return; }
                    this.node_action(action.clone(), window, cx);
                    cx.stop_propagation();
                    cx.notify();
                }))
        };
        if matches!(menu.page, Page::Destinations) {
            // Prune every moving subtree before walking the same destination tree as the sidebar.
            let folders = members(&self.data["project"]["nodeFolders"], &self.board.canvas).filter(|f| !self.picked(id(f)))
                .map(|f| OrganizerFolder { id: id(f).into(), name: label(&f["name"]).into(),
                    parent: f["folderId"].as_str().map(str::to_owned), collapsed: false, order: None }).collect::<Vec<_>>();
            let parent = (!self.board.folder.is_empty()).then_some(self.board.folder.as_str());
            let targets = session_dialog::destinations(&folders, None, parent);
            list = list.child(studio::caption(if targets.is_empty() { "暂无其他文件夹" } else { "移到文件夹" }, p).px_3().py_1());
            for target in targets {
                let id = target.id.unwrap_or_default();
                list = list.child(item(&format!("to-{id}"), &target.label, Action::Place(id)));
            }
        } else if self.selected.is_empty() && self.board.group.is_empty() {
            for (kind, name) in MEDIA {
                list = list.child(item(kind, name, Action::Add(kind)));
            }
            list = list.child(item("folder", "新建文件夹…", Action::Folder));
        } else {
            let folder = find(&self.data["project"]["nodeFolders"], &self.selected).is_some();
            let count = self.board.group.len();
            if folder { list = list.child(item("open", "打开文件夹", Action::Open)); }
            if count == 0 {
                if !folder { list = list.child(item("history", "节点历史", Action::History)); }
                list = list.child(item("rename", if folder { "重命名文件夹…" } else { "重命名节点…" }, Action::Rename));
            } else { list = list.child(studio::caption(&format!("已选 {count} 项"), p).px_3().py_1()); }
            let remove = if count > 0 { "删除所选项" } else if folder { "删除文件夹，保留内容" } else { "删除节点" };
            list = list.child(item("group", "将所选移入新文件夹…", Action::Folder))
                .child(item("move", "移到文件夹…", Action::Move)).child(item("remove", remove, Action::Remove));
        }
        body.child(list)
    }

    fn node_name_editor(&self, menu: &Menu, create: bool, window: &mut Window, cx: &mut Context<Self>) -> Stateful<Div> {
        let p = self.palette;
        let (body, option) = studio::floating("node-name", p, window, cx);
        let mut footer = style::actions().justify_end();
        for (key, title, submit) in [("node-cancel", "取消", false), ("node-submit", "确定", true)] {
            let enabled = !submit || self.ready() && !self.fields[NAME].read(cx).value().trim().is_empty();
            let focus = menu.focus.clone();
            footer = footer.child(self.floating_action(key, title, enabled, &option, window, cx)
                .when(submit && enabled, |b| studio::accent(b, p, window, cx))
                .on_click(cx.listener(move |this, event, window, cx| {
                    if !primary_activation(event) || this.board.menu.as_ref().is_none_or(|m| m.focus != focus)
                        || this.settings_composing(window, cx) { return; }
                    this.finish_node_menu(submit, window, cx);
                    cx.stop_propagation();
                })));
        }
        body.w((window.viewport_size().width - px(24.)).clamp(px(1.), px(380.))).track_focus(&menu.focus)
            .child(studio::heading(if create { "新建文件夹" } else { "重命名" }))
            .child(session_dialog::name_field(&self.fields[NAME], p).text_size(type_px(18.))).child(footer)
    }

    pub(super) fn node_popup(&self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let menu = self.board.menu.as_ref()?;
        let focus = menu.focus.clone();
        let editing = matches!(menu.page, Page::Name { .. });
        let body = match menu.page {
            Page::Name { create } => self.node_name_editor(menu, create, window, cx),
            _ => self.node_commands(menu, window, cx),
        }.on_mouse_down_out(cx.listener(move |this, _: &MouseDownEvent, _, cx| {
            if this.board.menu.as_ref().is_some_and(|m| m.focus == focus) {
                this.close_node_menu();
                cx.notify();
            }
        })).capture_key_down(cx.listener(move |this, e: &KeyDownEvent, window, cx| {
            if e.is_held || e.prefer_character_input || e.keystroke.modifiers != Default::default()
                || !matches!(e.keystroke.key.as_str(), "escape" | "enter") || this.settings_composing(window, cx) { return; }
            let submit = editing && e.keystroke.key == "enter" && this.fields.get(NAME).is_some_and(|s| s.read(cx).focus_handle(cx).is_focused(window));
            if !submit && e.keystroke.key != "escape" { return; }
            this.finish_node_menu(submit, window, cx);
            window.prevent_default();
            cx.stop_propagation();
        }));
        Some(motion::popup(body, menu.anchor, self.palette, window, cx))
    }
}
