//! A card targets the hit asset or its selection; blank space targets the library.
use pion_native_dev::scroll::SmoothViewport;
use super::*;
use gpui::{AnyElement, FocusHandle, Focusable, KeyDownEvent, MouseDownEvent, Pixels, Point, Stateful};
use std::path::Path;

#[cfg(all(test, target_os = "linux"))]
mod tests;

mod labels;
pub(super) mod clipboard;

const COLOR: &str = "asset-tag-color";
const QUICK: &str = "asset-quick-edit";

pub(in crate::creation) struct Menu {
    target: Option<String>,
    folder: Option<(String, bool)>,
    anchor: Point<Pixels>,
    focus: FocusHandle,
    trigger: FocusHandle,
    editing: Option<Edit>,
    deleting: Option<Value>,
    tags: labels::TagMenu,
}

#[derive(Clone, Copy)]
enum Command { Tags, Edit(Edit), Import, References, Reveal, Fullscreen, Previews, Transfer, Links, Unlink, MoveFolder, Delete, ConfirmDelete, Cancel }

impl CreationPanel {
    pub(super) fn close_asset_menu(&mut self) {
        self.asset_menu = None;
        self.fields.remove(QUICK);
        self.fields.remove(COLOR);
    }

    pub(super) fn asset_grid_area(&self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let focus = window.use_keyed_state("asset-grid-focus", cx, |_, cx| cx.focus_handle()).read(cx).clone();
        div().w_full().min_h(px(64.)).flex().flex_col().flex_grow(1.).flex_shrink_0().track_focus(&focus)
            .on_mouse_down(gpui::MouseButton::Right, cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                this.open_asset_menu(None, &focus, event.position, false, window, cx);
            }))
    }

    pub(super) fn open_asset_menu(&mut self, target: Option<&str>, trigger: &FocusHandle, anchor: Point<Pixels>,
        rename: bool, window: &mut Window, cx: &mut Context<Self>) {
        if !self.ready() || self.settings_composing(window, cx) { return; }
        if let Some(id) = target { self.target_asset(id); }
        self.close_transfer();
        self.close_asset_menu();
        window.prevent_default();
        let menu = Menu { folder: None, target: target.map(str::to_owned), anchor, focus: cx.focus_handle(), trigger: trigger.clone(), editing: None, deleting: None, tags: Default::default() };
        if rename { self.quick_edit(menu, Edit::Name, window, cx); }
        else {
            window.focus(&menu.focus, cx);
            self.asset_menu = Some(menu);
        }
        cx.stop_propagation();
        cx.notify();
    }

    pub(super) fn open_folder_menu(&mut self, id: &str, shortcut: bool, trigger: &FocusHandle,
        anchor: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        if !self.ready() || self.settings_composing(window, cx) { return; }
        self.open_asset_menu(None, trigger, anchor, false, window, cx);
        if let Some(menu) = &mut self.asset_menu { menu.folder = Some((id.to_owned(), shortcut)); }
    }

    fn selected_links(&self) -> Vec<String> {
        let Some(folder) = self.form["assetFolder"].as_str() else { return Vec::new() };
        rows(&self.data["project"]["assets"]).iter()
            .filter(|a| self.form["assetIds"][studio::id(a)] == true && rows(&a["links"]).iter().any(|v| v == folder))
            .map(|a| studio::id(a).to_owned()).collect()
    }

    fn asset_command(&mut self, command: Command, window: &mut Window, cx: &mut Context<Self>) {
        let Some(mut menu) = self.asset_menu.take() else { return };
        let project = &self.data["project"];
        if let Some((id, shortcut)) = &menu.folder {
            match command {
                Command::Edit(Edit::Name) => return self.quick_edit(menu, Edit::Name, window, cx),
                Command::MoveFolder | Command::Links => {
                    let action = if matches!(command, Command::MoveFolder) { "move" } else { "link" };
                    return self.open_destination(json!({"id":id,"action":action}), true, window, cx);
                }
                Command::Unlink if *shortcut => {
                    let parent = self.form["assetFolder"].as_str().unwrap_or("folder:");
                    self.send("folders.edit", json!({"action":"unlink","id":id,"parent":parent}), cx);
                }
                Command::Delete => {
                    menu.deleting = Some(json!({"id":id,"projectId":project["id"],"revision":project["revision"]}));
                    self.asset_menu = Some(menu);
                    return;
                }
                Command::ConfirmDelete => if let Some(args) = menu.deleting { self.send("folders.delete", args, cx); },
                _ => {}
            }
            window.focus(&menu.trigger, cx);
            return;
        }
        match (command, menu.target.as_deref()) {
            (Command::Tags, Some(_)) => {
                menu.tags.since = None;
                menu.tags.open = true;
                menu.tags.manage = None;
                self.asset_menu = Some(menu);
                return;
            }
            (Command::Import, None) => {
                window.focus(&menu.trigger, cx);
                return self.pick_paths(crate::system::file_picker::Mode::Files, None, window, cx);
            }
            (Command::MoveFolder, Some(_)) => return self.open_move(window, cx),
            (Command::Links, Some(_)) => return self.open_links(window, cx),
            (Command::References, Some(id)) => {
                self.reset_asset_editor();
                self.form["assetPanel"] = json!("references");
                self.form["assetReference"] = json!(id);
                self.scroll.set_offset(Default::default());
            }
            (Command::Fullscreen, Some(id)) => self.view_original(id, window, cx),
            (Command::Reveal, Some(id)) => {
                if let Some(path) = studio::find(&project["assets"], id).and_then(|asset| self.original_path(asset)) {
                    cx.reveal_path(&path);
                }
            }
            (Command::Unlink, Some(_)) => {
                let ids = self.selected_links();
                if !ids.is_empty() {
                    self.send("assets.update", json!({"ids":ids,"unlink":self.form["assetFolder"]}), cx);
                }
            }
            (Command::Delete, Some(_)) => {
                menu.tags = Default::default();
                menu.deleting = Some(json!({"projectId":project["id"],"revision":project["revision"],"ids":self.selected_assets()}));
                self.asset_menu = Some(menu);
                return;
            }
            (Command::ConfirmDelete, Some(_)) => {
                if let Some(args) = menu.deleting { self.send("assets.delete", args, cx); }
            }
            (Command::Cancel, _) => {}
            (Command::Previews, Some(_)) => self.send("previews.rebuild", json!({"ids":self.selected_assets()}), cx),
            (Command::Transfer, Some(_)) => return self.open_transfer(json!({"assetIds":self.selected_assets()}), window, cx),
            (Command::Edit(edit), _) => return self.quick_edit(menu, edit, window, cx),
            _ => return,
        }
        window.focus(&menu.trigger, cx);
    }

    fn asset_commands(&self, menu: &Menu, asset: Option<&Value>, count: usize, window: &mut Window, cx: &mut Context<Self>) -> Stateful<Div> {
        let p = self.palette;
        let viewport = window.viewport_size();
        let body = style::context_menu("asset-menu", &menu.focus, p, window, cx)
            .w((viewport.width - px(16.)).clamp(px(1.), px(248.))).text_color(rgb(p.colors().text));
        let list = div().id("asset-commands").w_full().flex().flex_col().gap_1().smooth_y(window, cx, None)
            .max_h((viewport.height - px(32.)).max(px(36.)));
        let mut item = |id: &str, title: &str, command| {
            let focus = menu.focus.clone();
            self.menu_item(format!("asset-menu-{id}"), title.to_owned(), window, cx)
                .when(matches!(command, Command::Tags), |b| b.relative().child("›").child(menu.tags.anchor()))
                .on_mouse_move(cx.listener(move |this, _, _, cx| {
                    if let Some(m) = this.asset_menu.as_mut() {
                        m.tags.hover(matches!(command, Command::Tags), cx);
                    }
                }))
                .when(matches!(command, Command::Edit(Edit::Name)), |b| b.child(studio::caption("F2", p)))
                .on_click(cx.listener(move |this, event, window, cx| {
                    if !primary_activation(event) || !this.ready()
                        || this.asset_menu.as_ref().is_none_or(|m| m.focus != focus || m.editing.is_some()) { return; }
                    this.asset_command(command, window, cx);
                    cx.stop_propagation();
                    cx.notify();
                }))
        };
        if let Some((id, shortcut)) = &menu.folder {
            let folder = studio::find(&self.data["assetTree"], id);
            let name = folder.map(|f| label(&f["name"])).unwrap_or_default();
            let list = list.child(studio::caption(name, p).truncate().px_3());
            if *shortcut {
                return body.child(list.child(item("unlink-folder", "删除链接", Command::Unlink)));
            }
            if menu.deleting.is_some() {
                let branch = folder_branch(&self.data, id);
                let files = rows(&self.data["project"]["assets"]).iter().filter(|a| branch.contains(primary_folder(a).as_str()));
                let mut list = list.child(studio::heading("永久删除整个文件夹？"))
                    .child(studio::caption(&format!("含 {} 个子目录、{} 个工程原件。链接只移除入口。此操作无法撤销。",
                        branch.len() - 1, files.clone().count()), p));
                for asset in files { list = list.child(studio::caption(file_name(asset), p).truncate().flex_none()); }
                return body.child(list.child(item("cancel", "取消", Command::Cancel))
                    .child(item("remove-folder", "确认永久删除", Command::ConfirmDelete)));
            }
            return body.child(list.child(item("rename-folder", "重命名", Command::Edit(Edit::Name)))
                .child(item("move-folder", "移动到目录…", Command::MoveFolder))
                .child(item("link-folder", "链接到目录…", Command::Links))
                .child(item("delete-folder", "删除文件夹…", Command::Delete)));
        }
        let Some(asset) = asset else {
            return body.child(list.child(item("new-folder", "新建文件夹…", Command::Edit(Edit::NewFolder)))
                .child(item("import", "导入素材…", Command::Import)));
        };
        if let Some(args) = &menu.deleting {
            let names = rows(&args["ids"]).iter().filter_map(|id| studio::find(&self.data["project"]["assets"], label(id)))
                .map(|a| studio::caption(file_name(a), p).truncate().px_3().flex_none());
            return body.child(list.child(studio::heading(&format!("删除 {} 个工程文件？", rows(&args["ids"]).len())))
                .children(names)
                .child(studio::caption("永久删除工程原件及全部目录链接，无法撤销。保留外部源文件及时间线、实体和节点等已有引用记录。", p))
                .child(item("cancel", "取消", Command::Cancel))
                .child(item("confirm-delete", "永久删除", Command::ConfirmDelete)));
        }
        let mut list = list.child(studio::caption(file_name(asset), p).truncate().px_3().py_1().flex_none())
            .child(item("name", "重命名", Command::Edit(Edit::Name)))
            .child(item("references", "查看引用", Command::References))
            .child(item("reveal", "在文件夹中显示", Command::Reveal))
            .child(item("relink", "重新链接…", Command::Edit(Edit::Relink)))
            .child(item("fullscreen", "全屏查看", Command::Fullscreen));
        if count > 1 {
            list = list.child(studio::caption(&format!("已选 {count} 项"), p).px_3().py_1().flex_none());
        }
        let linked = self.selected_links().len();
        body.child(list.child(item("links", "链接到目录…", Command::Links))
            .child(item("folder", "移动到目录…", Command::MoveFolder))
            .child(item("tags", "标签", Command::Tags))
            .child(item("previews", "补齐预览", Command::Previews))
            .child(item("transfer", "发送到其他工程…", Command::Transfer))
            .when(linked > 0, |list| {
                let title = if count > 1 { format!("删除链接（{linked} 项）") } else { "删除链接".into() };
                list.child(item("unlink", &title, Command::Unlink))
            })
            .child(item("delete", "删除原件及全部链接…", Command::Delete)))
    }

    pub(super) fn asset_popup(&mut self, count: usize, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.ready() { return None; }
        self.asset_menu.as_mut()?.tags.tick(window, cx);
        let menu = self.asset_menu.as_ref()?;
        let asset = match &menu.target {
            Some(id) => Some(studio::find(&self.data["project"]["assets"], id)?),
            None => None,
        };
        let body = match menu.editing {
            None => self.asset_commands(menu, asset, count, window, cx),
            Some(edit) => self.quick_editor(menu, edit, asset, count, window, cx),
        };
        let focus = menu.focus.clone();
        let body = body.on_mouse_down_out(cx.listener(move |this, event: &MouseDownEvent, _, cx| {
            if this.asset_menu.as_ref().is_some_and(|m| m.focus == focus && !m.tags.contains(event.position)) {
                this.close_asset_menu();
                cx.notify();
            }
        })).capture_key_down(cx.listener(Self::asset_menu_key));
        let main = motion::popup(body, menu.anchor, self.palette, window, cx);
        if !menu.tags.open { return Some(main); }
        let sub = self.tag_popup(menu, window, cx);
        Some(div().absolute().child(main).child(sub).into_any_element())
    }

    fn quick_edit(&mut self, mut menu: Menu, edit: Edit, window: &mut Window, cx: &mut Context<Self>) {
        let asset = menu.target.as_deref().and_then(|id| studio::find(&self.data["project"]["assets"], id));
        menu.tags.open = false;
        menu.tags.since = None;
        let value = if let Some((id, _)) = &menu.folder {
            studio::find(&self.data["assetTree"], id).map(|f| label(&f["name"]).to_owned()).unwrap_or_default()
        } else if edit == Edit::RenameTag { menu.tags.manage.clone().unwrap_or_default() }
            else { asset
            .map(|asset| edit.initial(asset)).unwrap_or_default() };
        // Keep the extension selected separately from the editable stem.
        let name = Path::new(&value);
        let end = if menu.folder.is_none() && edit == Edit::Name && name.extension().is_some() {
            value.rfind('.').unwrap_or(value.len())
        } else { value.len() };
        if matches!(edit, Edit::NewTag | Edit::RenameTag) {
            let color = format!("#{:06X}", self.tag_color(&value));
            self.search_input(COLOR, "#RRGGBB", window, cx).update(cx, |s, cx| s.set_value(color, window, cx));
        }
        let input = self.search_input(QUICK, edit.labels().1, window, cx);
        input.update(cx, |s, cx| {
            s.set_value(value, window, cx);
            s.set_selected_range(0..end, cx);
            s.focus(window, cx);
        });
        menu.editing = Some(edit);
        self.asset_menu = Some(menu);
    }

    fn submit_quick_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.ready() { return; }
        let Some(menu) = &self.asset_menu else { return };
        let Some(edit) = menu.editing else { return };
        let value = self.value(QUICK, cx);
        if value.trim().is_empty() { return; }
        if self.fields.contains_key(COLOR) && self.draft_tag_color(cx).is_none() { return; }
        window.focus(&menu.trigger, cx);
        if let Some((id, _)) = &menu.folder {
            return self.send("folders.edit", json!({"action":"rename","id":id,"name":value.trim()}), cx);
        }
        if edit == Edit::Name && let Some(id) = &menu.target
            && studio::find(&self.data["project"]["assets"], id).is_some_and(|asset| file_name(asset) == value.trim()) {
            self.close_asset_menu();
            return;
        }
        if edit == Edit::NewTag {
            return self.change_tag("add", value.trim(), None, cx);
        }
        if edit == Edit::RenameTag {
            let tag = menu.tags.manage.clone().unwrap();
            return self.change_tag("rename", &tag, Some(value.trim()), cx);
        }
        let ids: Vec<_> = menu.target.iter().cloned().collect();
        let (op, mut args) = edit.request(&ids, &value);
        if edit == Edit::NewFolder && self.form["assetFolder"].is_string() {
            args["parent"] = self.form["assetFolder"].clone();
        }
        self.send(op, args, cx);
    }

    pub(in crate::creation) fn asset_edit_saved(&mut self, created: Option<&str>, cx: &App) {
        if let Some(menu) = &self.asset_menu
            && let Some(tag) = menu.tags.manage.as_deref()
            && self.form["assetTag"] == tag && (menu.editing == Some(Edit::RenameTag) || menu.tags.deleting) {
            self.form["assetTag"] = if menu.tags.deleting { Value::Null } else { json!(self.value(QUICK, cx).trim()) };
        }
        if self.asset_menu.as_ref().is_some_and(|m| m.tags.deleting) { self.close_asset_menu(); }
        if let Some(edit) = self.asset_menu.as_ref().and_then(|m| m.editing) {
            if edit == Edit::NewFolder {
                let folder = created.map(str::to_owned).unwrap_or_else(|| format!("folder:{}", self.value(QUICK, cx).trim()));
                self.visit_asset_folder(&folder);
            } else {
                // Only refresh the matching row if the full editor is also open.
                self.fields.remove(edit.labels().0);
            }
            self.close_asset_menu();
        }
    }

    fn quick_editor(&self, menu: &Menu, edit: Edit, asset: Option<&Value>, count: usize, window: &mut Window,
        cx: &mut Context<Self>) -> Stateful<Div> {
        let p = self.palette;
        let (panel, option) = studio::floating("asset-edit", p, window, cx);
        let input = &self.fields[QUICK];
        let (_, _, action) = edit.labels();
        let title = match edit {
            Edit::NewFolder => "新建文件夹",
            Edit::NewTag => "新建标签", _ => action,
        };
        let header = div().w_full().flex().items_center().gap_3().child(studio::heading(title).flex_none())
            .children(asset.map(|asset| {
                let scope = if edit == Edit::RenameTag { "整个工程".to_owned() }
                    else if edit == Edit::NewTag && count > 1 { format!("已选 {count} 项") } else { file_name(asset).to_owned() };
                studio::caption(&scope, p).truncate()
            }));
        let mut footer = style::actions().justify_end();
        if edit == Edit::Relink { footer = footer.child(self.path_button(Choose::File(QUICK), window, cx)); }
        let color = self.fields.get(COLOR);
        let valid = !input.read(cx).value().trim().is_empty()
            && (color.is_none() || self.draft_tag_color(cx).is_some());
        let button = |id, title, submit: bool, window: &mut Window, cx: &mut Context<Self>| {
            let focus = menu.focus.clone();
            self.floating_action(id, title, !submit || valid, &option, window, cx)
                .when(submit && valid, |b| b.text_color(rgb(p.selection_ink())))
                .on_click(cx.listener(move |this, event, window, cx| {
                    if !primary_activation(event) || this.settings_composing(window, cx) { return; }
                    let Some(menu) = this.asset_menu.as_ref().filter(|m| m.focus == focus) else { return };
                    if submit { this.submit_quick_edit(window, cx); }
                    else { window.focus(&menu.trigger, cx); this.close_asset_menu(); }
                    cx.stop_propagation();
                    cx.notify();
                }))
        };
        let footer = footer.child(button("asset-edit-cancel", "取消", false, window, cx))
            .child(button("asset-edit-submit", action, true, window, cx));
        panel.w((window.viewport_size().width - px(24.)).clamp(px(1.), px(420.))).track_focus(&menu.focus)
            .child(header)
            .child(style::input_with(input, p, None))
            .children(color.map(|field| self.tag_palette(field, &option, window, cx))).child(footer)
    }

    fn asset_menu_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let key = event.keystroke.key.as_str();
        if event.is_held || event.keystroke.modifiers != Default::default()
            || !matches!(key, "escape" | "f2" | "enter") || self.settings_composing(window, cx) { return; }
        let Some(menu) = &self.asset_menu else { return };
        match key {
            "escape" if menu.tags.open => {
                let tags = &mut self.asset_menu.as_mut().unwrap().tags;
                if tags.manage.take().is_none() { tags.open = false; }
            }
            "escape" => {
                window.focus(&menu.trigger, cx);
                self.close_asset_menu();
            }
            "f2" if (menu.target.is_some() || matches!(menu.folder, Some((_, false)))) && menu.deleting.is_none() && menu.editing.is_none() && self.ready() => self.asset_command(Command::Edit(Edit::Name), window, cx),
            "enter" if menu.editing.is_some() && [QUICK, COLOR].iter().any(|key|
                self.fields.get(*key).is_some_and(|field| field.read(cx).focus_handle(cx).is_focused(window))) => {
                self.submit_quick_edit(window, cx);
            }
            _ => return,
        }
        window.prevent_default();
        cx.stop_propagation();
        cx.notify();
    }
}
