use super::*;

pub(in crate::creation::assets) struct Selection {
    project: String,
    folder: Option<String>,
    from: Option<String>,
    ids: Vec<String>,
    cut: bool,
}

impl Grid {
    pub(in crate::creation) fn clear_cut(&mut self) {
        if self.clipboard.as_ref().is_some_and(|s| s.cut) { self.clipboard = None; }
    }
}

impl CreationPanel {
    pub(in crate::creation::assets) fn library_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let mods = event.keystroke.modifiers;
        if !self.ready() || event.is_held || mods.alt || mods.function
            || self.fields.values().any(|f| f.focus_handle(cx).is_focused(window))
            || self.asset_menu.as_ref().is_some_and(|m| m.editing.is_some() || m.deleting.is_some()) { return; }
        let key = event.keystroke.key.as_str();
        let command = mods.control ^ mods.platform;
        let project = &self.data["project"];
        let folder = self.asset_menu.as_ref().and_then(|m| m.folder.as_ref().filter(|(_, link)| !link).map(|(id, _)| id.as_str()))
            .or_else(|| self.form["pickedFolder"].as_str());
        match key {
            "c" | "x" if command && !mods.shift => {
                let ids = self.selected_assets();
                if folder.is_none() && ids.is_empty() { return; }
                self.asset_grid.clipboard = Some(Selection { project: studio::id(project).to_owned(),
                    folder: folder.map(str::to_owned), from: self.asset_folder(), ids, cut: key == "x" });
                if let Some(menu) = self.asset_menu.take() { window.focus(&menu.trigger, cx); }
                self.notice = Some(if key == "x" { "已剪切，进入目标目录后粘贴" } else { "已复制，进入目标目录后粘贴" }.into());
            }
            "v" if command && !mods.shift && !self.form["assetGroup"].is_string() => {
                let Some(s) = self.asset_grid.clipboard.as_ref().filter(|s| s.project == studio::id(project)) else { return };
                let target = self.form["assetFolder"].as_str().unwrap_or("folder:");
                let (op, args) = if let Some(id) = &s.folder {
                    if s.cut { ("folders.edit", json!({"action":"move","id":id,"parent":target})) }
                    else { ("assets.copy", json!({"sourceFolder":id,"folderId":target})) }
                } else {
                    let op = if s.cut { "assets.move" } else { "assets.copy" };
                    let Some(args) = drag::drop_args(project, &s.ids, s.from.as_deref(), target, op) else { return };
                    (op, args)
                };
                if s.cut { self.form["cutPaste"] = json!(op); }
                self.close_asset_menu();
                self.send(op, args, cx);
            }
            "a" if command && !mods.shift => {
                let query = self.value("asset-search", cx).trim().to_lowercase();
                self.select_matching(&query);
            }
            "n" if command && mods.shift && !self.form["assetGroup"].is_string() => {
                let focus = window.focused(cx).unwrap_or_else(|| cx.focus_handle());
                self.open_asset_menu(None, &focus, window.mouse_position(), false, window, cx);
                self.asset_command(Command::Edit(Edit::NewFolder), window, cx);
            }
            "z" if command => self.send(if mods.shift { "redo" } else { "undo" }, json!({}), cx),
            "y" if command && !mods.shift => self.send("redo", json!({}), cx),
            "escape" if self.asset_menu.is_none() => {
                self.form["assetIds"] = Value::Null;
                self.form["pickedFolder"] = Value::Null;
                self.asset_grid.clear_cut();
                self.notice = None;
                self.reset_asset_editor();
            }
            "f2" | "delete" if mods == Default::default() && self.asset_menu.is_none() => {
                let focus = window.focused(cx).unwrap_or_else(|| cx.focus_handle());
                let at = window.mouse_position();
                if let Some(id) = folder.map(str::to_owned) {
                    self.open_folder_menu(&id, false, &focus, at, window, cx);
                } else if key == "delete" && let Some(id) = self.selected_assets().first() {
                    self.open_asset_menu(Some(id), &focus, at, false, window, cx);
                } else { return; }
                let action = if key == "f2" { Command::Edit(Edit::Name) }
                    else if self.selected_links().is_empty() { Command::Delete }
                    else { Command::Unlink };
                self.asset_command(action, window, cx);
            }
            _ => return,
        }
        window.prevent_default();
        cx.stop_propagation();
        cx.notify();
    }
}
