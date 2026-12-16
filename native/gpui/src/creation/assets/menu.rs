//! Asset commands use the hit card for single-item actions and the selection for batches.
use super::*;
use gpui::{AnyElement, FocusHandle, Focusable, KeyDownEvent, MouseDownEvent, Pixels, Point, Stateful};
use std::path::Path;

#[cfg(all(test, target_os = "linux"))]
mod tests;

const QUICK: &str = "asset-quick-edit";

pub(in crate::creation) struct Menu {
    target: String,
    anchor: Point<Pixels>,
    focus: FocusHandle,
    trigger: FocusHandle,
    editing: Option<Edit>,
}

#[derive(Clone, Copy)]
enum Command { Edit(Edit), Image, References, Reveal, Previews, Transfer }

impl CreationPanel {
    pub(super) fn close_asset_menu(&mut self) {
        self.asset_menu = None;
        self.fields.remove(QUICK);
    }

    pub(super) fn open_asset_menu(&mut self, target: &str, trigger: &FocusHandle, anchor: Point<Pixels>,
        rename: bool, window: &mut Window, cx: &mut Context<Self>) {
        if !self.ready() || self.settings_composing(window, cx) { return; }
        self.target_asset(target);
        self.close_transfer();
        self.close_asset_menu();
        window.prevent_default();
        let menu = Menu { target: target.to_owned(), anchor, focus: cx.focus_handle(), trigger: trigger.clone(), editing: None };
        if rename { self.quick_edit(menu, Edit::Name, window, cx); }
        else {
            window.focus(&menu.focus, cx);
            self.asset_menu = Some(menu);
        }
        cx.stop_propagation();
        cx.notify();
    }

    fn asset_command(&mut self, command: Command, window: &mut Window, cx: &mut Context<Self>) {
        let Some(menu) = self.asset_menu.take() else { return };
        let project = &self.data["project"];
        match command {
            Command::Image => self.open_project(&studio::id(project).to_owned(), CreationPage::Images, &menu.target, cx),
            Command::References => {
                self.reset_asset_editor();
                self.form["assetPanel"] = json!("references");
                self.form["assetReference"] = json!(menu.target);
                self.scroll.set_offset(Default::default());
            }
            Command::Reveal => {
                if let Some(asset) = studio::find(&project["assets"], &menu.target)
                    && let Some(root) = Path::new(label(&self.data["entry"]["file"])).parent() {
                    cx.reveal_path(&root.join(label(&asset["path"])));
                }
            }
            Command::Previews => self.send("previews.rebuild", json!({"ids":self.selected_assets()}), cx),
            Command::Transfer => return self.open_transfer(json!({"assetIds":self.selected_assets()}), window, cx),
            Command::Edit(edit) => return self.quick_edit(menu, edit, window, cx),
        }
        window.focus(&menu.trigger, cx);
    }

    fn asset_commands(&self, menu: &Menu, asset: &Value, count: usize, window: &mut Window, cx: &mut Context<Self>) -> Stateful<Div> {
        let p = self.palette;
        let viewport = window.viewport_size();
        let body = style::context_menu("asset-menu", &menu.focus, p, window, cx)
            .w((viewport.width - px(16.)).clamp(px(1.), px(248.))).text_color(rgb(p.colors().text));
        let mut item = |id: &str, title: &str, command| {
            let focus = menu.focus.clone();
            self.menu_item(format!("asset-menu-{id}"), title.to_owned(), window, cx)
                .when(matches!(command, Command::Edit(Edit::Name)), |b| b.child(studio::caption("F2", p)))
                .on_click(cx.listener(move |this, event, window, cx| {
                    if !primary_activation(event) || !this.ready()
                        || this.asset_menu.as_ref().is_none_or(|m| m.focus != focus || m.editing.is_some()) { return; }
                    this.asset_command(command, window, cx);
                    cx.stop_propagation();
                    cx.notify();
                }))
        };
        let mut list = div().id("asset-commands").w_full().flex().flex_col().gap_1().overflow_y_scroll()
            .max_h((viewport.height - px(32.)).max(px(36.)))
            .child(studio::caption(label(&asset["name"]), p).truncate().px_3().py_1().flex_none())
            .child(item("name", "重命名", Command::Edit(Edit::Name)));
        if asset["kind"] == "image" { list = list.child(item("image", "在图像页打开", Command::Image)); }
        list = list.child(item("references", "查看引用", Command::References))
            .child(item("reveal", "在文件夹中显示", Command::Reveal))
            .child(item("relink", "重新链接…", Command::Edit(Edit::Relink)));
        if count > 1 {
            list = list.child(studio::caption(&format!("已选 {count} 项"), p).px_3().py_1().flex_none());
        }
        body.child(list.child(item("folder", "移动到目录…", Command::Edit(Edit::Folder)))
            .child(item("tags", if count > 1 { "替换标签…" } else { "编辑标签…" }, Command::Edit(Edit::Tags)))
            .child(item("previews", "补齐预览", Command::Previews))
            .child(item("transfer", "发送到其他工程…", Command::Transfer)))
    }

    pub(super) fn asset_popup(&self, count: usize, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.ready() { return None; }
        let menu = self.asset_menu.as_ref()?;
        let asset = studio::find(&self.data["project"]["assets"], &menu.target)?;
        let body = match menu.editing {
            None => self.asset_commands(menu, asset, count, window, cx),
            Some(edit) => self.quick_editor(menu, edit, asset, count, window, cx),
        };
        let focus = menu.focus.clone();
        let body = body.on_mouse_down_out(cx.listener(move |this, _: &MouseDownEvent, _, cx| {
            if this.asset_menu.as_ref().is_some_and(|m| m.focus == focus) { this.close_asset_menu(); cx.notify(); }
        })).capture_key_down(cx.listener(Self::asset_menu_key));
        Some(motion::popup(body, menu.anchor, self.palette, window, cx))
    }

    fn quick_edit(&mut self, mut menu: Menu, edit: Edit, window: &mut Window, cx: &mut Context<Self>) {
        let Some(asset) = studio::find(&self.data["project"]["assets"], &menu.target) else { return };
        let value = if edit.batch() && self.selected_assets().len() > 1 { String::new() } else { edit.initial(asset) };
        // Select just the stem for imported filenames, but the whole name for custom labels.
        let name = Path::new(&value);
        let end = if edit == Edit::Name && name.extension().is_some()
            && name.extension() == Path::new(label(&asset["path"])).extension() {
            value.rfind('.').unwrap_or(value.len())
        } else { value.len() };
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
        if !edit.batch() && value.trim().is_empty() { return; }
        window.focus(&menu.trigger, cx);
        if edit == Edit::Name && studio::find(&self.data["project"]["assets"], &menu.target)
            .is_some_and(|asset| label(&asset["name"]) == value.trim()) {
            self.close_asset_menu();
            return;
        }
        let ids = if edit.batch() { self.selected_assets() } else { vec![menu.target.clone()] };
        let (op, args) = edit.request(&ids, &value);
        self.send(op, args, cx);
    }

    pub(in crate::creation) fn asset_edit_saved(&mut self) {
        if let Some(edit) = self.asset_menu.as_ref().and_then(|m| m.editing) {
            // Only refresh the matching row if the full editor is also open.
            self.fields.remove(edit.labels().0);
            self.close_asset_menu();
        }
    }

    fn quick_editor(&self, menu: &Menu, edit: Edit, asset: &Value, count: usize, window: &mut Window,
        cx: &mut Context<Self>) -> Stateful<Div> {
        let p = self.palette;
        let (panel, option) = studio::floating("asset-edit", p, window, cx);
        let input = &self.fields[QUICK];
        let (_, hint, action) = edit.labels();
        let title = match edit { Edit::Folder => "移动到目录", Edit::Tags if count == 1 => "编辑标签", _ => action };
        let scope = if edit.batch() && count > 1 { format!("已选 {count} 项") } else { label(&asset["name"]).to_owned() };
        let header = div().w_full().flex().items_center().gap_3().child(studio::heading(title).flex_none())
            .child(studio::caption(&scope, p).truncate());
        let mut footer = style::actions().justify_end();
        if edit == Edit::Relink { footer = footer.child(self.path_button(Choose::File(QUICK), window, cx)); }
        let valid = edit.batch() || !input.read(cx).value().trim().is_empty();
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
            .child(header).when(edit.batch(), |b| b.child(studio::caption(hint, p)))
            .child(style::input_with(input, p, None)).child(footer)
    }

    fn asset_menu_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let key = event.keystroke.key.as_str();
        if event.is_held || event.keystroke.modifiers != Default::default()
            || !matches!(key, "escape" | "f2" | "enter") || self.settings_composing(window, cx) { return; }
        let Some(menu) = &self.asset_menu else { return };
        match key {
            "escape" => {
                window.focus(&menu.trigger, cx);
                self.close_asset_menu();
            }
            "f2" if menu.editing.is_none() && self.ready() => self.asset_command(Command::Edit(Edit::Name), window, cx),
            "enter" if menu.editing.is_some() && self.fields[QUICK].read(cx).focus_handle(cx).is_focused(window) => {
                self.submit_quick_edit(window, cx);
            }
            _ => return,
        }
        window.prevent_default();
        cx.stop_propagation();
        cx.notify();
    }
}
