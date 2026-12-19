//! Canvas management stays in the catalog. Only a confirmed edit enters project history.
use super::*;
use gpui::{AnyElement, EntityId, Focusable, KeyDownEvent, MouseDownEvent};

#[derive(Clone)]
pub(in crate::creation) enum CanvasEdit { New, Manage(String), Copy(String), Remove(String) }

impl CanvasEdit {
    pub(in crate::creation) const FIELD: &'static str = "canvas-name";

    fn title(&self) -> &'static str {
        match self {
            Self::New => "新建画布", Self::Manage(_) => "管理画布",
            Self::Copy(_) => "复制画布", Self::Remove(_) => "删除画布",
        }
    }

    fn name(&self, project: &Value) -> String {
        let canvases = &project["nodeCanvases"];
        let key = match self {
            Self::New => return format!("画布 {}", rows(canvases).len() + 1),
            Self::Copy(key) | Self::Manage(key) | Self::Remove(key) => key,
        };
        let name = find(canvases, key).map_or("", |item| label(&item["name"]));
        if matches!(self, Self::Copy(_)) { format!("{name} 副本") } else { name.to_owned() }
    }
}

impl CreationPanel {
    pub(in crate::creation) fn focus_canvas_form(&mut self, edit: &CanvasEdit, window: &mut Window, cx: &mut Context<Self>) {
        self.fields.remove(CanvasEdit::FIELD);
        if matches!(edit, CanvasEdit::Remove(_)) { return; }
        let name = edit.name(&self.data["project"]);
        self.search_input(CanvasEdit::FIELD, "输入画布名称", window, cx).update(cx, |s, cx| {
            let len = name.len();
            s.set_value(name, window, cx);
            s.set_selected_range(0..len, cx);
            s.focus(window, cx);
        });
    }

    fn commit_canvas(&mut self, edit: &CanvasEdit, editor: EntityId, window: &mut Window, cx: &mut Context<Self>) {
        let value = self.value(CanvasEdit::FIELD, cx);
        let name = value.trim();
        if !self.ready() || name.is_empty() && !matches!(edit, CanvasEdit::Remove(_)) { return; }
        self.close_catalog(editor, true, window, cx);
        if self.page == CreationPage::Video && let CanvasEdit::Remove(key) = edit {
            self.send("sequences.remove", json!({"sequenceId":key}), cx);
            return;
        }
        let change = match edit {
            CanvasEdit::New | CanvasEdit::Copy(_) => {
                let key = uid();
                let mut add = json!({"op":"canvas.add","id":key,"name":name});
                if let CanvasEdit::Copy(source) = edit { add["from"] = json!(source); }
                self.board.opening = Some(key);
                add
            }
            CanvasEdit::Manage(key) => {
                if name == edit.name(&self.data["project"]) { return; }
                json!({"op":"canvas.rename","id":key,"name":name})
            }
            CanvasEdit::Remove(key) => json!({"op":"canvas.remove","id":key}),
        };
        self.node_edit(Some(change), cx);
    }

    pub(in crate::creation) fn canvas_form(&self, edit: CanvasEdit, editor: EntityId, window: &mut Window,
        cx: &mut Context<Self>) -> AnyElement {
        let p = self.palette;
        let size = window.viewport_size();
        let width = (size.width - px(32.)).clamp(px(1.), px(486.));
        let (shell, option) = studio::floating("canvas-management", p, window, cx);
        let video = self.page == CreationPage::Video;
        let title = if video { "删除视频项目" } else { edit.title() };
        let mut body = shell.w(width).role(gpui::Role::Dialog).aria_label(title)
            .child(studio::heading(title))
            .on_mouse_down_out(cx.listener(move |this, _: &MouseDownEvent, window, cx| {
                if !this.settings_composing(window, cx) { this.close_catalog(editor, true, window, cx); }
                window.prevent_default();
                cx.stop_propagation();
            }));
        let mut actions = style::actions().gap_2().justify_end().child(self.project_button("canvas-back", "返回", &option,
            window, cx, |this, window, cx| this.edit_canvas(None, window, cx)));
        if let CanvasEdit::Remove(key) = &edit {
            let focus = window.use_keyed_state("remove-canvas", cx, |_, cx| cx.focus_handle()).read(cx).clone();
            if !focus.contains_focused(window, cx) { window.focus(&focus, cx); }
            let question = if video {
                let name = label(&find(&self.data["project"]["sequences"], key).unwrap_or(&Value::Null)["name"]);
                format!("删除视频「{name}」及其时间线、分镜和剪辑？")
            } else {
                format!("删除「{}」及其中的节点、连线和文件夹？", edit.name(&self.data["project"]))
            };
            body = body.track_focus(&focus).child(div().w_full().whitespace_normal().child(question))
                .child(studio::caption("素材和生成任务会保留。删除后可在工程中撤销。", p));
        } else {
            body = body.child(crate::glass_window::session_dialog::name_field(&self.fields[CanvasEdit::FIELD], p).text_size(type_px(18.)));
        }
        if let CanvasEdit::Manage(key) = &edit {
            for (action, title, next) in [("canvas-copy", "复制…", CanvasEdit::Copy(key.clone())),
                ("canvas-remove", "删除…", CanvasEdit::Remove(key.clone()))] {
                actions = actions.child(self.project_button(action, title, &option, window, cx,
                    move |this, window, cx| this.edit_canvas(Some(next.clone()), window, cx)));
            }
        }
        let confirm = match edit {
            CanvasEdit::New => "创建", CanvasEdit::Manage(_) => "保存名称",
            CanvasEdit::Copy(_) => "创建副本", CanvasEdit::Remove(_) => "确认删除",
        };
        let submit = edit.clone();
        let confirm = self.project_button("canvas-confirm", confirm, &option, window, cx,
            move |this, window, cx| this.commit_canvas(&submit, editor, window, cx));
        actions = actions.child(studio::accent(confirm, p, window, cx));
        let body = body.child(actions).capture_key_down(cx.listener(move |this, e: &KeyDownEvent, window, cx| {
            if e.keystroke.modifiers != Default::default() || e.prefer_character_input || e.is_held
                || this.settings_composing(window, cx) { return; }
            match e.keystroke.key.as_str() {
                "escape" => this.edit_canvas(None, window, cx),
                "enter" if this.fields.get(CanvasEdit::FIELD).is_some_and(|field| field.focus_handle(cx).is_focused(window)) =>
                    this.commit_canvas(&edit, editor, window, cx),
                _ => return,
            }
            window.prevent_default();
            cx.stop_propagation();
        }));
        motion::popup(body, point((size.width - width) / 2., (size.height - px(172.)) / 2.), p, window, cx)
    }
}
