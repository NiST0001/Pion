use super::*;
use gpui::ExternalPaths;
use std::path::Path;

pub(super) const START: &[(&str, &str)] = &[("create", "新建工程"), ("import", "导入工程"), ("unpack", "解包工程")];
const MANAGE: &[(&str, &str)] = &[("rename", "重命名"), ("copy", "复制工程"), ("relocate", "重定位"), ("pack", "打包工程"), ("deleteProject", "删除工程…")];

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

impl CreationPanel {
    pub(in crate::creation) fn edit_project(&mut self, project: Option<&str>, op: Option<&str>) {
        self.fields.retain(|key, _| key == "homeQuery");
        self.form["homeProject"] = json!(project);
        self.form["homeAction"] = json!(op);
        self.error = None;
    }

    pub(super) fn cancel_project_edit(&mut self) {
        let back = self.form["homeProject"].as_str().filter(|&id| self.form["homeAction"].is_string()
            && rows(&self.data["entries"]).iter().any(|e| e["id"] == id)).map(str::to_owned);
        self.edit_project(back.as_deref(), None);
    }

    fn manage_project(&self, entry: &Value, option: &Option<studio::Surface>, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let id = label(&entry["id"]);
        let file = label(&entry["file"]).to_owned();
        let mut actions = style::actions().child(self.project_button(format!("home-directory-{id}"), "打开工程目录", option, window, cx,
            move |_, _, cx| cx.reveal_path(Path::new(&file))));
        for &(op, title) in MANAGE {
            let project = id.to_owned();
            actions = actions.child(self.project_button(format!("home-{op}-{id}"), title, option, window, cx, move |this, _, cx| {
                this.edit_project(Some(&project), Some(op));
                if op == "deleteProject" {
                    this.data["deletion"] = Value::Null;
                    this.send("deletePreview", json!({"projectId":project}), cx);
                } else if op != "relocate" { this.open_project(&project, CreationPage::Home, "", cx); }
            }));
        }
        if entry["openedAt"].as_u64().unwrap_or_default() > 0 {
            let project = id.to_owned();
            actions = actions.child(self.project_button(format!("home-forget-{id}"), "从最近移除", option, window, cx, move |this, _, cx| {
                this.edit_project(None, None);
                this.send("forgetRecent", json!({"projectId": project}), cx);
            }));
        }
        actions
    }

    pub(super) fn project_edit_title(&self) -> &'static str {
        let op = label(&self.form["homeAction"]);
        START.iter().chain(MANAGE).find(|(key, _)| *key == op).map_or("工程管理", |(_, title)| *title)
    }

    pub(super) fn project_editor(&mut self, option: &Option<studio::Surface>, previous: Option<gpui::FocusHandle>,
        window: &mut Window, cx: &mut Context<Self>) -> Div {
        let p = self.palette;
        let id = label(&self.form["homeProject"]).to_owned();
        let op = label(&self.form["homeAction"]).to_owned();
        let entry = rows(&self.data["entries"]).iter().find(|e| e["id"] == id);
        let name = entry.map_or("", |e| label(&e["name"])).to_owned();
        let title = self.project_edit_title();
        let back = if op.is_empty() { "返回" } else { "取消" };
        let mut footer = style::actions().justify_end().child(self.project_button("home-back", back, option, window, cx,
            move |this, window, cx| this.back_from_project(&previous, window, cx)));
        let mut body = div().w_full().min_w_0().flex().flex_col().gap_4();
        if let Some(entry) = entry {
            body = body.child(studio::heading(&name).w_full().truncate())
                .child(studio::caption(label(&entry["file"]), p).w_full().whitespace_normal());
            if op.is_empty() { return body.child(self.manage_project(entry, option, window, cx)).child(footer); }
            if op == "deleteProject" {
                let plan = &self.data["deletion"];
                if plan["projectId"] != id || plan["file"] != entry["file"] { return body.child(footer); }
                let args = plan.clone();
                let confirm = self.project_button("home-delete-confirm", "永久删除工程", option, window, cx,
                    move |this, _, cx| this.send("deleteProject", args.clone(), cx));
                return body.child(div().w_full().whitespace_normal().child(format!(
                    "永久删除工程文件、{} 个视频项目、{} 项库内素材、任务引用的工程原件及编辑历史？",
                    plan["videos"], plan["assets"])))
                    .child(studio::caption("外部源文件保留。此操作无法撤销，也不会取消服务商已受理的任务。", p))
                    .child(footer.child(studio::accent(confirm, p, window, cx)));
            }
            // A failed initial read leaves no form; a failed save keeps the current inputs.
            let read_failed = self.error.is_some() && inputs(&op).iter().all(|&(key, _, _)| !self.fields.contains_key(key));
            if op != "relocate" && (self.opening.is_some() || self.data["project"]["id"] != id || read_failed) {
                return body.child(footer);
            }
        } else if !id.is_empty() {
            return body.child(creation_hint("此工程已从列表移除。", p)).child(footer);
        }
        let initial = if op == "copy" { format!("{name} 副本") } else { name };
        for &(key, arg, label) in inputs(&op) {
            let input = self.line_state(key, if arg == "name" { &initial } else { "" }, window, cx);
            let field = div().min_w_0().flex().flex_col().gap_1().child(label)
                .child(crate::glass_window::session_dialog::name_field(input, p).text_size(type_px(18.)));
            body = if arg == "name" || op == "pack" { body.child(field) }
                else { body.child(self.project_path(field, key, arg == "directory", option, window, cx)) };
        }
        let submit = match op.as_str() {
            "rename" => "保存名称", "relocate" => "更新位置", "copy" => "创建副本", "pack" => "导出工程包", _ => title,
        };
        footer = footer.child(self.project_button(format!("home-submit-{op}-{id}"), submit, option, window, cx, move |this, _, cx| {
            let mut args = json!({});
            if !id.is_empty() { args["projectId"] = json!(id); }
            for &(key, arg, _) in inputs(&op) { args[arg] = json!(this.value(key, cx)); }
            this.send(&op, args, cx);
        }).text_color(rgb(p.selection_ink())));
        body.child(footer)
    }

    fn project_path(&self, field: Div, key: &'static str, directory: bool, option: &Option<studio::Surface>,
        window: &mut Window, cx: &mut Context<Self>) -> Div {
        let editor = self.fields[key].entity_id();
        let row = style::actions().items_end().child(field.w(px(260.)).flex_grow(1.))
            .on_drop(cx.listener(move |this, paths: &ExternalPaths, window, cx| {
                if this.ready() && this.fields.get(key).is_some_and(|f| f.entity_id() == editor) {
                    this.fill_path(key, paths.paths(), window, cx);
                    cx.notify();
                }
            }));
        let choice = if directory { Choose::Directory(key) } else { Choose::File(key) };
        row.child(self.picker_button(choice, option, window, cx))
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
}
