use super::*;
use crate::system::file_picker::PickerOutcome;
use gpui::ExternalPaths;
use std::path::{Path, PathBuf};

pub(super) const START: &[(&str, &str)] = &[("create", "新建工程"), ("import", "导入工程"), ("unpack", "解包工程")];
const MANAGE: &[(&str, &str)] = &[("rename", "重命名"), ("copy", "复制工程"), ("relocate", "重定位"), ("pack", "打包工程")];

// Rendering and submission use exactly the same fields, independent of earlier actions.
type Field = (&'static str, &'static str, &'static str);
const NAME: Field = ("homeName", "name", "工程名称");
const DIRECTORY: Field = ("homeDir", "directory", "目标父目录（绝对路径）");
fn inputs(op: &str) -> &'static [Field] {
    match op {
        "create" | "copy" => &[NAME, DIRECTORY],
        "rename" => &[NAME],
        "import" => &[("homeFile", "file", "工程文件绝对路径（.oneironproj）")],
        "relocate" => &[("homeFile", "file", "新位置的工程文件绝对路径（.oneironproj）")],
        "pack" => &[("homeFile", "file", "新工程包保存路径（绝对路径，.oneironpack）")],
        "unpack" => &[("homeFile", "file", "工程包绝对路径（.oneironpack）"), DIRECTORY],
        _ => &[],
    }
}

fn chosen_path(paths: &[PathBuf]) -> Result<&str, &'static str> {
    let [path] = paths else { return Err("请一次选择一个文件或目录"); };
    path.to_str().ok_or("文件路径含无法显示的字符")
}

impl CreationPanel {
    pub(super) fn edit_project(&mut self, project: Option<&str>, op: Option<&str>) {
        self.fields.retain(|key, _| key == "homeQuery");
        self.form["homeProject"] = json!(project);
        self.form["homeAction"] = json!(op);
        self.error = None;
        self.scroll.set_offset(Default::default());
    }

    fn cancel_project_edit(&mut self) {
        let back = self.form["homeProject"].as_str().filter(|&id| self.form["homeAction"].is_string()
            && rows(&self.data["entries"]).iter().any(|e| e["id"] == id)).map(str::to_owned);
        self.edit_project(back.as_deref(), None);
    }

    fn manage_project(&self, entry: &Value, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let id = label(&entry["id"]);
        let file = label(&entry["file"]).to_owned();
        let mut actions = style::actions().child(self.action(format!("home-directory-{id}"), "打开工程目录", window, cx,
            move |_, cx| cx.reveal_path(Path::new(&file))));
        for &(op, title) in MANAGE {
            let project = id.to_owned();
            actions = actions.child(self.action(format!("home-{op}-{id}"), title, window, cx, move |this, cx| {
                this.edit_project(Some(&project), Some(op));
                if op != "relocate" { this.open_project(&project, CreationPage::Home, "", cx); }
            }));
        }
        if entry["openedAt"].as_u64().unwrap_or_default() > 0 {
            let project = id.to_owned();
            actions = actions.child(self.action(format!("home-forget-{id}"), "从最近移除", window, cx, move |this, cx| {
                this.edit_project(None, None);
                this.send("forgetRecent", json!({"projectId": project}), cx);
            }));
        }
        actions
    }

    pub(super) fn project_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let p = self.palette;
        let id = label(&self.form["homeProject"]).to_owned();
        let op = label(&self.form["homeAction"]).to_owned();
        let entry = rows(&self.data["entries"]).iter().find(|e| e["id"] == id);
        let name = entry.map_or("", |e| label(&e["name"])).to_owned();
        let title = START.iter().chain(MANAGE).find(|(key, _)| *key == op).map_or("工程管理", |(_, title)| *title);
        let back = if op.is_empty() { "返回首页" } else { "取消" };
        let mut footer = style::actions().child(self.action("home-back", back, window, cx, |this, _| this.cancel_project_edit()));
        let mut body = style::settings_card(title, "", p, cx)
            .on_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, window, cx| {
                if event.keystroke.key == "escape" && !event.is_held && this.ready() && !this.settings_composing(window, cx) {
                    this.cancel_project_edit();
                    cx.stop_propagation();
                    cx.notify();
                }
            }));
        if let Some(entry) = entry {
            body = body.child(style::settings_row(&name, label(&entry["file"]), p));
            if op.is_empty() { return body.child(self.manage_project(entry, window, cx)).child(footer); }
            // A failed initial read leaves no form; a failed save keeps the current inputs.
            let read_failed = self.error.is_some() && inputs(&op).iter().all(|&(key, _, _)| !self.fields.contains_key(key));
            if op != "relocate" && (self.opening.is_some() || self.data["project"]["id"] != id || read_failed) {
                return body.child(footer);
            }
        } else if !id.is_empty() {
            return body.child(style::settings_hint("此工程已从列表移除。", p)).child(footer);
        }
        let initial = if op == "copy" { format!("{name} 副本") } else { name };
        for &(key, arg, label) in inputs(&op) {
            let field = self.field(key, label, if arg == "name" { &initial } else { "" }, window, cx);
            body = if arg == "name" || op == "pack" { body.child(field) }
                else { body.child(self.project_path(field, key, arg == "directory", window, cx)) };
        }
        let submit = match op.as_str() {
            "rename" => "保存名称", "relocate" => "更新位置", "copy" => "创建副本", "pack" => "导出工程包", _ => title,
        };
        footer = footer.child(self.action(format!("home-submit-{op}-{id}"), submit, window, cx, move |this, cx| {
            let mut args = json!({});
            if !id.is_empty() { args["projectId"] = json!(id); }
            for &(key, arg, _) in inputs(&op) { args[arg] = json!(this.value(key, cx)); }
            this.send(&op, args, cx);
        }).text_color(rgb(p.selection_ink())));
        body.child(footer)
    }

    fn fill_project_path(&mut self, key: &str, paths: &[PathBuf], window: &mut Window, cx: &mut Context<Self>) {
        match chosen_path(paths) {
            Ok(path) => {
                self.fields[key].update(cx, |input, cx| input.set_value(path.to_owned(), window, cx));
                self.error = None;
            }
            Err(message) => self.error = Some(message.into()),
        }
    }

    fn project_path(&self, field: Div, key: &'static str, directory: bool, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let editor = self.fields[key].entity_id();
        let row = style::actions().items_end().child(field.w(px(260.)).flex_grow(1.))
            .on_drop(cx.listener(move |this, paths: &ExternalPaths, window, cx| {
                if this.ready() && this.fields.get(key).is_some_and(|f| f.entity_id() == editor) {
                    this.fill_project_path(key, paths.paths(), window, cx);
                    cx.notify();
                }
            }));
        let Some(picker) = cx.try_global::<CreationPicker>().map(|p| p.0.clone()) else { return row; };
        let title = if directory { "选择目录…" } else { "选择文件…" };
        row.child(style::action(format!("home-choose-{key}"), title, self.ready(), self.wire.scope().epoch, self.palette, window, cx)
            .on_click(cx.listener(move |this, event, window, cx| {
                if !this.ready() || !primary_activation(event) || this.settings_composing(window, cx) { return; }
                let mut request = picker.borrow_mut();
                let Some(id) = (if directory { request.start_directory(cx) } else { request.start(cx) }) else { return; };
                drop(request);
                cx.stop_propagation();
                let picker = picker.clone();
                cx.spawn_in(window, async move |this, cx| {
                    std::future::poll_fn(|task| picker.borrow_mut().poll(id, task, false)).await;
                    if picker.borrow().closing() { return; }
                    let outcome = picker.borrow().outcome(id);
                    let _ = this.update_in(cx, |this, window, cx| {
                        // The portal owns focus while open. Match the original field, not transient window activation.
                        if this.fields.get(key).is_none_or(|f| f.entity_id() != editor) { return; }
                        match outcome {
                            Some(PickerOutcome::Selected(paths)) => this.fill_project_path(key, &paths, window, cx),
                            Some(PickerOutcome::Unknown(message)) => this.error = Some(message),
                            Some(PickerOutcome::Cancelled) | None => {}
                        }
                        cx.notify();
                    });
                }).detach();
                cx.notify();
            })))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_visible_fields_belong_to_each_request() {
        let fields = |op| inputs(op).iter().map(|f| f.1).collect::<Vec<_>>();
        assert_eq!(fields("create"), ["name", "directory"]);
        assert_eq!(fields("copy"), ["name", "directory"]);
        assert_eq!(fields("rename"), ["name"]);
        assert_eq!(fields("unpack"), ["file", "directory"]);
        for op in ["import", "relocate", "pack"] { assert_eq!(fields(op), ["file"]); }
    }

    #[test]
    fn cancelling_discards_only_the_active_action_and_keeps_the_picker_view() {
        let mut pane = CreationPanel::new(Default::default());
        pane.data = json!({"entries":[{"id":"one"}]});
        pane.form = json!({"projectsOpen":true, "homeAll":true});
        pane.edit_project(Some("one"), Some("copy"));
        pane.cancel_project_edit();
        assert_eq!(pane.form["homeProject"], "one");
        assert!(pane.form["homeAction"].is_null());
        pane.cancel_project_edit();
        assert!(pane.form["homeProject"].is_null());
        pane.edit_project(None, Some("import"));
        pane.cancel_project_edit();
        assert!(pane.form["homeProject"].is_null() && pane.form["homeAction"].is_null());
        assert!(pane.form["projectsOpen"] == true && pane.form["homeAll"] == true);
    }

    #[test]
    fn project_path_uses_one_exact_local_selection() {
        let path = PathBuf::from("/目录 一/片.oneironproj");
        assert_eq!(chosen_path(std::slice::from_ref(&path)), Ok("/目录 一/片.oneironproj"));
        assert!(chosen_path(&[path.clone(), path]).is_err());
    }
}
