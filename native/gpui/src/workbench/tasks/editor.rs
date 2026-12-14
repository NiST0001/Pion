//! Task commands are submitted against the displayed branch, never an archived row browser.
use super::*;
use crate::activation::primary_activation;
use gpui::{Entity, Focusable, MouseDownEvent, Pixels, Point};
use gpui_base::input::{InputState, Textarea, TextareaState};

pub(super) struct Menu {
    pub(super) id: Option<u64>,
    anchor: Point<Pixels>,
    focus: FocusHandle,
}

pub(super) struct Form {
    id: Option<u64>,
    subject: Entity<InputState>,
    description: Entity<TextareaState>,
}

impl RustTasksPanel {
    fn editable(&self) -> bool {
        self.dock && self.transport.scope().active && self.display.scope.is_some() && !self.transport.busy()
    }

    fn target_task(&self, id: u64) -> Option<&Task> {
        let rows = if self.display.task_unknown { &self.display.persisted_tasks } else { &self.display.tasks };
        rows.as_ref()?.iter().find(|t| t.state != "deleted" && t.id.as_ref().and_then(|s| s.parse().ok()) == Some(id))
    }

    pub(super) fn open_menu(&mut self, id: Option<u64>, anchor: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        if !self.editable() { return; }
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        self.menu = Some(Menu { id, anchor, focus });
        cx.notify();
    }

    pub(super) fn task_command(&mut self, name: &str, id: Option<u64>, window: &mut Window, cx: &mut Context<Self>) {
        self.menu = None;
        cx.notify();
        if name == "cancel" { self.form = None; return; }
        if !self.editable() { return; }
        let change = match name {
            "new" | "create" | "update" => {
                let task = id.and_then(|id| self.target_task(id));
                if name == "update" && task.is_none() { return; }
                let subject = task.map(|t| t.title.clone()).unwrap_or_default();
                let description = task.and_then(|t| t.description.clone()).unwrap_or_default();
                let subject = cx.new(|cx| InputState::new(window, cx).placeholder("任务标题").default_value(subject));
                let description = cx.new(|cx| TextareaState::new(window, cx).auto_grow(1, 6).submit_on_enter(false).placeholder("任务说明（可选）").default_value(description));
                subject.read(cx).focus_handle(cx).focus(window, cx);
                self.form = Some(Form { id, subject, description });
                self.tree_scroll.set_offset(gpui::point(px(0.), px(0.)));
                return;
            }
            "save" => {
                let Some(form) = &self.form else { return; };
                let title = form.subject.read(cx).value();
                if title.trim().is_empty() { self.notice = Some("请填写任务标题。"); return; }
                let mut edit = json!({"action":"create", "subject":title.trim(),
                    "description":form.description.read(cx).value().to_string()});
                if let Some(id) = form.id {
                    edit["action"] = json!("update");
                    edit["id"] = json!(id);
                }
                edit
            }
            "clearCompleted" => json!({"action": name}),
            _ => json!({"action":name, "id":id}),
        };
        self.request(Read::Edit(change), cx);
    }

    fn task_button(&self, name: &'static str, title: &'static str, id: Option<u64>,
        cx: &mut Context<Self>) -> (Button, ElementId, bool) {
        let enabled = self.editable() || name == "cancel";
        let key = ElementId::from(format!("task-{name}"));
        let button = control(key.clone(), title, self.palette, enabled, false)
            .h(px(36.)).px_3().rounded(px(12.)).text_size(px(16.))
            .when(name == "start" && self.palette != NativePalette::Contrast, |b| b.text_color(rgb(crate::theme::SIGNAL_ORANGE)))
            .on_click(cx.listener(move |this, event, window, cx| {
                if primary_activation(event) { this.task_command(name, id, window, cx); }
            }));
        (button, key, enabled)
    }

    pub(super) fn task_action(&self, name: &'static str, title: &'static str, id: Option<u64>,
        window: &mut Window, cx: &mut Context<Self>) -> gpui::AnyElement {
        let (button, key, enabled) = self.task_button(name, title, id, cx);
        panel_style::card_feedback(button, key, self.transport.scope().selection, enabled, 12., self.palette, window, cx).into_any_element()
    }

    pub(super) fn task_form(&self, form: &Form, window: &mut Window, cx: &mut Context<Self>) -> Div {
        panel_style::settings_card(if form.id.is_some() { "修改任务" } else { "新增任务" }, "", self.palette, cx)
            .child(panel_style::input(&form.subject, self.palette, cx))
            .child(panel_style::raised(div().w_full().px_2().py_1().flex_none(), self.palette,
                self.palette.colors().surface, 8., cx).child(Textarea::new(&form.description)))
            .child(div().flex().gap_2().justify_end()
                .child(self.task_action("cancel", "取消", form.id, window, cx))
                .child(self.task_action("save", "保存任务", form.id, window, cx)))
    }

    pub(super) fn task_menu(&self, window: &mut Window, cx: &mut Context<Self>) -> Option<gpui::AnyElement> {
        let menu = self.menu.as_ref()?;
        let forced = self.palette == NativePalette::Contrast;
        let glass = cx.try_global::<panel_style::PanelGlass>().filter(|_| !forced);
        let face = glass.and_then(|g| (g.menu)(window, cx, 16.));
        let raised = glass.map(|g| g.menu_item);
        let body = div().id("task-context-menu").relative().w(px(192.)).p_2().flex().flex_col().gap_1()
            .occlude().track_focus(&menu.focus).rounded(px(16.))
            .when(forced, |d| d.bg(rgb(0)).border_1().border_color(rgb(0xffffff)))
            .children(face)
            .on_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, _, cx| {
                if event.keystroke.key == "escape" {
                    this.menu = None;
                    cx.stop_propagation();
                    cx.notify();
                }
            }))
            .on_mouse_down_out(cx.listener(|this, _: &MouseDownEvent, _, cx| { this.menu = None; cx.notify(); }))
            .on_scroll(|_, _, cx| cx.stop_propagation());
        let mut item = |name, title, id| {
            let (button, key, enabled) = self.task_button(name, title, id, cx);
            let (button, lift) = panel_style::feedback(button, key, self.transport.scope().selection,
                enabled, self.palette, window, cx);
            panel_style::Projected(button.relative().children(raised.filter(|_| lift > 0.).map(|layer| layer(12., lift))))
        };
        let mut body = body.child(item("create", "新增任务", None));
        if let Some(task) = menu.id.and_then(|id| self.target_task(id)) {
            let state = if task.state == "completed" { ("reopen", "重新打开") } else { ("complete", "标为完成") };
            for (name, title) in [("start", "开始任务"), ("update", "修改任务"), state, ("delete", "删除任务")] {
                body = body.child(item(name, title, menu.id));
            }
        }
        Some(gpui::deferred(gpui::anchored().position(menu.anchor).snap_to_window().child(body)).into_any_element())
    }
}
