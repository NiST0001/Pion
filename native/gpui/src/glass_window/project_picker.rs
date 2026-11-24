use super::{App, Context, RootView, SidebarView, Window};
use crate::{chat_view::overlay_glass_layer, controls::primary_activation, system::file_picker::PickerOutcome,
    theme::NativePalette, topbar::TabId, workbench_controls};
use gpui::{AnyElement, ClickEvent, ElementId, FocusHandle, KeyDownEvent, Role, SharedString, div, prelude::*, px, rgb, rgba};
use gpui_base::{Button, Dialog, DialogBackdrop, DialogPopup};

#[derive(Clone)]
pub(crate) struct OpenProjectPicker(pub FocusHandle);
impl gpui::EventEmitter<OpenProjectPicker> for SidebarView {}

pub(super) struct ProjectModal {
    trap: FocusHandle,
    close: FocusHandle,
    opener: FocusHandle,
    chooser: Option<u64>,
    remove: Option<String>,
}

impl RootView {
    fn project_picker_shell(&self, window: &Window, cx: &App) -> bool {
        self.backend_visible(window, cx) && self.context_page.is_none() && !self.dock.resizing()
            && (self.dock.sidebar_chrome() || self.dock.pane_visible(TabId::Projects))
            && !self.graphics.borrow().panel.is_open()
    }

    pub(super) fn open_project_picker(&mut self, event: &OpenProjectPicker, window: &mut Window, cx: &mut Context<Self>) {
        if self.project_modal.is_some() || !self.project_picker_shell(window, cx) || !self.workbench_overlay_clear(window, cx)
            || self.content.update(cx, |view, cx| view.navigation_blocked(window, cx, true)) { return; }
        let Some(backend) = self.backend.as_mut().filter(|b| b.project_picker_available() && !b.project_picker.pending()) else { return; };
        let modal = ProjectModal { trap: cx.focus_handle(), close: cx.focus_handle(), opener: event.0.clone(), chooser: None, remove: None };
        window.focus(&modal.close, cx);
        self.project_modal = Some(modal);
        backend.project_reload();
        cx.notify();
    }

    fn project_picker_owns(&self, trap: &FocusHandle, window: &Window, cx: &App) -> bool {
        self.project_picker_shell(window, cx) && window.is_window_active() && !cx.has_active_drag()
            && self.project_modal.as_ref().is_some_and(|m| &m.trap == trap && m.chooser.is_none())
            && trap.contains_focused(window, cx) && gpui_base::active_focus_trap(window, cx).as_ref() == Some(trap)
    }

    fn close_project_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(modal) = self.project_modal.take() else { return; };
        if let Some(backend) = &mut self.backend { backend.project_picker.exposed = false; }
        if modal.trap.contains_focused(window, cx) { window.focus(&modal.opener, cx); }
        cx.notify();
    }

    pub(super) fn sync_project_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.project_modal.is_some() && (!self.project_picker_shell(window, cx)
            || self.backend.as_mut().is_some_and(|b| std::mem::take(&mut b.project_picker.committed))) {
            self.close_project_picker(window, cx);
        }
        let exposed = self.project_modal.as_ref().is_some_and(|m| self.project_picker_owns(&m.trap, window, cx));
        if let Some(backend) = &mut self.backend { backend.project_picker.exposed = exposed; }
    }

    fn choose_project_directory(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.backend.as_ref().is_none_or(|b| b.project_picker.pending() || !b.project_picker_available()) { return; }
        let picker = self.graphics.borrow().picker.clone();
        let Some(id) = picker.borrow_mut().start_directory(cx) else { return; };
        self.project_modal.as_mut().unwrap().chooser = Some(id);
        cx.spawn_in(window, async move |this, cx| {
            std::future::poll_fn(|task| picker.borrow_mut().poll(id, task, false)).await;
            let outcome = picker.borrow().outcome(id);
            let _ = this.update_in(cx, |this, window, cx| {
                if !this.project_picker_shell(window, cx) || picker.borrow().closing() { return; }
                let Some(modal) = this.project_modal.as_mut().filter(|m| m.chooser == Some(id)) else { return; };
                modal.chooser = None;
                window.focus(&modal.close, cx);
                if let Some(backend) = &mut this.backend {
                    match outcome {
                        Some(PickerOutcome::Selected(paths)) => {
                            if let [path] = paths.as_slice() && path.is_absolute() && let Some(cwd) = path.to_str() {
                                backend.project_mutate(true, cwd.into());
                            } else { backend.project_picker.notice = Some("目录选择结果无效"); }
                        }
                        Some(PickerOutcome::Cancelled) => {}
                        _ => backend.project_picker.notice = Some("系统目录选择结果未确认"),
                    }
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    pub(super) fn project_picker_overlay(&self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let modal = self.project_modal.as_ref()?;
        let backend = self.backend.as_ref()?;
        let picker = &backend.project_picker;
        let disabled = picker.pending() || modal.chooser.is_some() || !backend.project_picker_available();
        let forced = self.graphics.borrow().preferences.forced_colors;
        let palette = if forced { NativePalette::Contrast } else { NativePalette::default() };
        let trap = modal.trap.clone();
        let close = modal_button("close-project-picker", "关闭", false, modal, palette, cx, |this, window, cx| this.close_project_picker(window, cx))
            .track_focus(&modal.close);
        let mut body = div().id("project-picker-rows").min_h_0().overflow_y_scroll().flex().flex_col().gap(px(4.));
        if let Some(cwd) = &modal.remove {
            let cwd = cwd.clone();
            body = body.child(div().child(format!("从项目列表移除 {}？目录和会话保留。", visible(&cwd))))
                .child(div().flex().gap(px(6.))
                    .child(modal_button("project-picker-remove-cancel", "取消", disabled, modal, palette, cx, |this, _, cx| {
                        this.project_modal.as_mut().unwrap().remove = None; cx.notify();
                    }))
                    .child(modal_button("project-picker-remove-confirm", "移除项目记录", disabled, modal, palette, cx, move |this, _, cx| {
                        let modal = this.project_modal.as_mut().unwrap();
                        if modal.remove.as_deref() != Some(cwd.as_str()) { return; }
                        modal.remove = None;
                        if let Some(backend) = &mut this.backend { backend.project_mutate(false, cwd.clone()); }
                        cx.notify();
                    })));
        } else if let Some(rows) = &picker.rows {
            if rows.is_empty() { body = body.child("暂无已登记项目"); }
            for row in rows {
                let current = row.cwd == backend.project_cwd();
                let detail = visible(&row.cwd);
                let text = format!("{}{}", visible(&row.name), if current { " · 当前" } else { "" });
                let select = row.cwd.clone();
                let remove = row.cwd.clone();
                body = body.child(div().flex().items_center().gap(px(6.))
                    .child(modal_button(SharedString::from(format!("select-project:{}", row.cwd)), text, disabled || current, modal, palette, cx,
                        move |this, window, cx| {
                            let Some(modal) = this.project_modal.as_ref().filter(|m| m.remove.is_none()) else { return; };
                            window.focus(&modal.close, cx);
                            if let Some(backend) = &mut this.backend {
                                backend.project_picker.exposed = true;
                                backend.project_select(select.clone(), &this.content, window, cx);
                            }
                            cx.notify();
                        }).flex_1().min_w_0())
                    .child(div().flex_1().min_w_0().truncate().text_size(px(12.)).child(detail))
                    .child(modal_button(SharedString::from(format!("remove-project:{}", row.cwd)), "移除…", disabled, modal, palette, cx,
                        move |this, _, cx| { this.project_modal.as_mut().unwrap().remove = Some(remove.clone()); cx.notify(); })));
            }
        }
        let viewport = window.viewport_size();
        let corner = 18_f32.min(f32::from(viewport.width) / 2.).min(f32::from(viewport.height) / 2.);
        let mut popup = DialogPopup::new().relative().rounded(px(corner)).overflow_hidden()
            .w((viewport.width - px(32.)).max(px(0.)).min(px(620.)))
            .max_h((viewport.height - px(32.)).max(px(0.)).min(px(540.)))
            .flex().flex_col().text_color(rgb(if forced { 0xffffff } else { 0xe8f4f5 }));
        if forced {
            self.graphics.borrow().project_glass.set(None);
            popup = popup.bg(rgb(0)).border_1().border_color(rgb(0xffffff));
        }
        else { popup = popup.child(overlay_glass_layer(&self.graphics.borrow().project_glass, corner)); }
        let key_trap = trap.clone();
        popup = popup.child(div().id("project-picker-content").min_h_0().flex().flex_col().gap(px(8.)).p(px(16.))
            .capture_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| {
                let key = event.keystroke.key.as_str();
                if key != "escape" && !(event.is_held && matches!(key, "enter" | "space")) { return; }
                window.prevent_default(); cx.stop_propagation();
                if key == "escape" && !event.is_held && this.project_picker_owns(&key_trap, window, cx) {
                    this.close_project_picker(window, cx);
                }
            }))
            .child(div().flex().justify_between().items_center().child(div().id("project-picker-title").role(Role::Heading).text_size(px(20.)).child("项目")).child(close))
            .child(div().truncate().child(format!("当前目录：{}", visible(backend.project_cwd()))))
            .child(div().flex().gap(px(6.))
                .child(modal_button("project-picker-add", "添加目录…", disabled || modal.remove.is_some() || self.graphics.borrow().picker.borrow().is_busy(), modal, palette, cx, RootView::choose_project_directory))
                .child(modal_button("project-picker-refresh", "刷新", disabled || modal.remove.is_some(), modal, palette, cx, |this, _, cx| {
                    if let Some(b) = &mut this.backend { b.project_reload(); } cx.notify();
                })))
            .child(body)
            .when_some(picker.notice.or_else(|| if modal.chooser.is_some() { Some("正在选择目录…") }
                else if picker.pending() { Some("处理中…") } else { None }), |body, notice| body.child(notice)));
        let scrim = div().id("project-picker-scrim").size_full().occlude().bg(rgba(0x0000000e))
            .on_scroll(|_, window, cx| { window.prevent_default(); cx.stop_propagation(); });
        Some(Dialog::new(cx).focus_handle(trap).layer(1, true).close_on_escape(false).close_on_backdrop_press(false)
            .on_ok(|_, _, _| false).backdrop(DialogBackdrop::new().size_full().child(scrim)).popup(popup).into_any_element())
    }
}

fn visible(text: &str) -> String {
    text.chars().map(|ch| if ch.is_control() { ' ' } else { ch }).collect()
}

fn modal_button(id: impl Into<ElementId>, text: impl Into<SharedString>, disabled: bool, modal: &ProjectModal, palette: NativePalette,
    cx: &mut Context<RootView>, action: impl Fn(&mut RootView, &mut Window, &mut Context<RootView>) + 'static) -> Button {
    let trap = modal.trap.clone();
    workbench_controls::button(id, text, palette).disabled(disabled).on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
        cx.stop_propagation();
        if primary_activation(event) && this.project_picker_owns(&trap, window, cx) { action(this, window, cx); }
    }))
}
