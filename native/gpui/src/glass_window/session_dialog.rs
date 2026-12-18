//! Sidebar edits use the project picker's popup layer. The workspace stays mounted.
use pion_native_dev::scroll::SmoothViewport;
use super::{App, BusinessScope, Context, Entity, FocusHandle, KeyDownEvent, RootView, Window,
    project_picker::popup_button};
use crate::{controls::{content_glass::SurfaceLevel, primary_activation}, p4_models::panel_style,
    p4_sessions::{self, RustSessionsPanel}, sidebar::{ProjectAction, ProjectIntent, ProjectTarget,
        organizer::{FolderAction, FolderTarget, OrganizerFolder, RowOrganizerAction, SidebarPatch}}, theme::NativePalette};
use gpui::{AnyElement, Div, EntityInputHandler, Focusable, Role, div, prelude::*, px, rgba};
use gpui_base::{Dialog, DialogBackdrop, input::InputState};
use serde_json::json;
use std::collections::BTreeMap;

mod project_removal;

pub(super) struct SessionModal {
    trap: FocusHandle,
    close: FocusHandle,
    opener: FocusHandle,
    title: &'static str,
    input: Option<Entity<InputState>>,
    body: Body,
}

enum Body {
    Rename(ProjectTarget),
    Remove { target: ProjectTarget, unlist: bool },
    Folder { cwd: String, folder: Option<OrganizerFolder>, action: FolderAction, target: Option<FolderTarget> },
    Session { scope: BusinessScope, panel: Entity<RustSessionsPanel> },
}

// Traverse from the root, pruning the moving folder's entire subtree. Show full
// paths so that identically named children in different folders remain distinct.
pub(crate) fn destinations(folders: &[OrganizerFolder], moving: Option<&str>, parent: Option<&str>) -> Vec<FolderTarget> {
    let mut children = BTreeMap::<_, Vec<_>>::new();
    for folder in folders {
        if Some(folder.id.as_str()) != moving {
            children.entry(folder.parent.as_deref()).or_default().push(folder);
        }
    }
    let mut result = Vec::new();
    if parent.is_some() { result.push(FolderTarget { id: None, label: "根目录".into() }); }
    let mut stack = vec![(None, String::new())];
    while let Some((id, prefix)) = stack.pop() {
        if id.is_some() && id != parent {
            result.push(FolderTarget { id: id.map(str::to_owned), label: prefix.clone() });
        }
        if let Some(rows) = children.get(&id) {
            for row in rows.iter().rev() {
                let path = if prefix.is_empty() { row.name.clone() } else { format!("{prefix} / {}", row.name) };
                stack.push((Some(row.id.as_str()), path));
            }
        }
    }
    result
}

pub(crate) fn folder_choices<V: 'static>(folders: &[OrganizerFolder], moving: Option<&str>, parent: Option<&str>,
    palette: NativePalette, window: &mut Window, cx: &mut Context<V>,
    choose: impl Fn(&mut V, FolderTarget, &mut Context<V>) + Clone + 'static) -> Div {
    let mut list = div().flex().flex_col().gap_2();
    let rows = destinations(folders, moving, parent);
    if rows.is_empty() { return list.child("暂无其他可移入的文件夹"); }
    for target in rows {
        let id = format!("folder-target-{:?}", target.id);
        let choose = choose.clone();
        list = list.child(popup_button(id, target.label.clone(), true, palette, window, cx)
            .w_full().justify_start().overflow_hidden().on_click(cx.listener(move |this, click, _, cx| {
                if primary_activation(click) { choose(this, target.clone(), cx); }
            })));
    }
    list
}

pub(crate) fn name_field(input: &Entity<InputState>, palette: NativePalette) -> Div {
    panel_style::input_with(input, palette, Some(|radius, lift|
        SurfaceLevel::PopupRaised.button(radius, lift).into_any_element()))
}

impl RootView {
    pub(super) fn session_action_scope(&self) -> Option<&BusinessScope> {
        match &self.session_modal.as_ref()?.body {
            Body::Session { scope, .. } => Some(scope),
            Body::Folder { .. } | Body::Rename(_) | Body::Remove { .. } => None,
        }
    }

    pub(super) fn session_action_allowed(&self, window: &Window, cx: &App) -> bool {
        self.session_action_scope().is_some_and(|scope| window.is_window_active() && self.backend_owner_visible(window, cx)
            && self.backend.as_ref().is_some_and(|b| b.workbench_scope_matches(Some(scope), true))
            && gpui_base::active_focus_trap(window, cx).is_none_or(|trap| self.session_modal.as_ref().is_some_and(|m| m.trap == trap)))
    }

    fn show_session_modal(&mut self, title: &'static str, input: Option<Entity<InputState>>, body: Body,
        window: &mut Window, cx: &mut Context<Self>) {
        let opener = window.focused(cx).unwrap_or_else(|| self.panel_focus.clone());
        let close = cx.focus_handle();
        if let Some(input) = &input { input.focus_handle(cx).focus(window, cx); } else { window.focus(&close, cx); }
        self.session_modal = Some(SessionModal { trap: cx.focus_handle(), close, opener, input, title, body });
        self.sync_workbench(window, cx);
        cx.notify();
    }

    pub(super) fn open_project_action(&mut self, intent: &ProjectIntent, window: &mut Window, cx: &mut Context<Self>) {
        if self.full_page() || self.topbar_navigation_blocked(window, cx, true) { return; }
        self.flush_sidebar_folds(cx);
        let Some(backend) = self.backend.as_mut().filter(|b| b.project_picker_available() && !b.project_picker.pending()) else { return; };
        backend.project_picker.notice = None;
        backend.project_picker.deletion = None;
        let target = &intent.target;
        let title = intent.action.title();
        if matches!(intent.action, ProjectAction::Remove | ProjectAction::DeleteProject | ProjectAction::DeleteBranch) {
            let unlist = intent.action == ProjectAction::Remove;
            if !unlist { backend.review_project_deletion(target); }
            self.show_session_modal(title, None, Body::Remove { target: target.clone(), unlist }, window, cx);
            return;
        }
        let Some(folder) = std::path::Path::new(&target.cwd).file_name().and_then(|s| s.to_str()) else { return; };
        let name = target.branch.as_deref().unwrap_or(folder).to_owned();
        let input = cx.new(|cx| InputState::new(window, cx).placeholder("新名称").default_value(name));
        cx.subscribe(&input, |_: &mut Self, _, event: &gpui_base::input::InputEvent, cx| {
            if matches!(event, gpui_base::input::InputEvent::Change) { cx.notify(); }
        }).detach();
        self.show_session_modal(title, Some(input), Body::Rename(target.clone()), window, cx);
    }

    pub(super) fn finish_project_action(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if matches!(self.session_modal.as_ref().map(|m| &m.body), Some(Body::Rename(_) | Body::Remove { .. })) {
            self.close_session_modal(window, cx);
        }
    }

    fn save_project_rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.modal_composing(window, cx) || !window.is_window_active() { return; }
        let Some(SessionModal { input: Some(input), body: Body::Rename(target), .. }) = &self.session_modal else { return; };
        let name = input.read(cx).value().trim().to_owned();
        if let Some(backend) = &mut self.backend {
            backend.rename_project(target, &name, &self.content, window, cx);
            cx.notify();
        }
    }

    pub(super) fn open_folder_dialog(&mut self, cwd: &str, id: Option<&str>, action: FolderAction,
        window: &mut Window, cx: &mut Context<Self>) {
        use FolderAction::*;
        if self.full_page() || self.topbar_navigation_blocked(window, cx, true) { return; }
        let Some(backend) = self.backend.as_ref().filter(|b| b.organizer_ready()) else { return; };
        let folder = id.and_then(|id| backend.sidebar_folders(cwd).iter().find(|f| f.id == id)).cloned();
        if id.is_some() && folder.is_none() { return; }
        let title = match action {
            Create if id.is_some() => "新建子文件夹", Create => "新建文件夹",
            Rename => "重命名文件夹", Move => "移动文件夹", Delete => "删除文件夹",
        };
        let input = matches!(action, Create | Rename).then(|| {
            let name = folder.as_ref().filter(|_| action == Rename).map(|f| f.name.clone()).unwrap_or_default();
            cx.new(|cx| InputState::new(window, cx).placeholder("文件夹名称").default_value(name))
        });
        self.show_session_modal(title, input, Body::Folder { cwd: cwd.into(), folder, action, target: None }, window, cx);
    }

    pub(super) fn open_session_action(&mut self, action: RowOrganizerAction, label: String, folder: Option<FolderTarget>,
        window: &mut Window, cx: &mut Context<Self>) -> bool {
        use RowOrganizerAction::*;
        if !self.session_menu_exposed(window, cx) || self.sidebar.update(cx, |s, cx| s.project_composing(window, cx, true))
            || !self.content.update(cx, |view, cx| view.can_open_settings(window, cx)) { return false; }
        let Some(backend) = self.backend.as_ref().filter(|b| !b.workbench_destination_pending()) else { return false; };
        let scope = backend.workbench_scope(true);
        if !scope.active || scope.target.as_ref().and_then(|t| t.history_target()).is_none() { return false; }
        let Some(panel) = backend.workbench().map(|w| w.read(cx).sessions()) else { return false; };
        let title = match action {
            Move => "移到文件夹", Rename => "重命名会话", Copy => "复制会话",
            Fork => "从消息分叉", Rewind => "撤销状态", Delete => "删除会话",
        };
        let input = (action == Rename).then(|| cx.new(|cx| InputState::new(window, cx).placeholder("会话名称").default_value(label)));
        self.show_session_modal(title, input.clone(), Body::Session { scope, panel: panel.clone() }, window, cx);
        panel.update(cx, |pane, cx| pane.open_action(action, input, folder, cx));
        true
    }

    pub(super) fn retire_stale_session_modal(&mut self, window: &Window) {
        if let Some(modal) = &self.session_modal && (!window.is_visible() || self.graphics.borrow().closing
            || self.backend.as_ref().is_none_or(|b| match &modal.body {
                Body::Session { scope, .. } => !b.workbench_scope_matches(Some(scope), true),
                Body::Rename(_) | Body::Remove { .. } => false,
                Body::Folder { .. } => !b.organizer_ready(),
            })) {
            self.session_modal = None;
        }
    }

    pub(super) fn close_session_modal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if matches!(self.session_modal.as_ref().map(|m| &m.body), Some(Body::Rename(_) | Body::Remove { .. }))
            && let Some(backend) = &mut self.backend {
            if backend.project_picker.pending() { return; }
            backend.project_picker.deletion = None;
        }
        let Some(modal) = self.session_modal.take() else { return; };
        if modal.trap.contains_focused(window, cx) { window.focus(&modal.opener, cx); }
        self.sync_workbench(window, cx);
        cx.notify();
    }

    fn modal_composing(&self, window: &mut Window, cx: &mut App) -> bool {
        self.session_modal.as_ref().and_then(|modal| modal.input.as_ref())
            .is_some_and(|input| input.update(cx, |input, cx| input.marked_text_range(window, cx).is_some()))
    }

    fn save_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        use FolderAction::*;
        if self.modal_composing(window, cx) { return; }
        let Some(SessionModal { input, body: Body::Folder { cwd, folder, action, target }, .. }) = &self.session_modal else { return; };
        let name = input.as_ref().map(|input| input.read(cx).value().trim().to_owned()).unwrap_or_default();
        if input.is_some() && name.is_empty() { return; }
        let change = match (action, folder) {
            (Create, _) => {
                let Some(change) = p4_sessions::create_folder(cwd, &name, folder.as_ref().map(|f| f.id.as_str()), false) else { return; };
                change
            }
            (Rename, Some(f)) => json!({"type":"renameFolder","id":f.id,"name":name}),
            (Delete, Some(f)) => json!({"type":"deleteFolder","id":f.id}),
            (Move, Some(f)) => {
                let Some(target) = target else { return; };
                p4_sessions::move_folder(&f.id, target.id.as_deref())
            }
            _ => return,
        };
        if let Some(backend) = &mut self.backend {
            backend.save_sidebar_patch(SidebarPatch { cwd: cwd.clone(), change });
        }
        self.close_session_modal(window, cx);
    }

    pub(super) fn session_overlay(&self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        use FolderAction::*;
        let modal = self.session_modal.as_ref()?;
        let palette = if self.graphics.borrow().preferences.forced_colors { NativePalette::Contrast } else { NativePalette::default() };
        let body = match &modal.body {
            Body::Session { panel, .. } => panel.clone().into_any_element(),
            Body::Remove { target, unlist } => self.project_removal_body(target, *unlist, palette, window, cx)?.into_any_element(),
            Body::Rename(target) => {
                let input = modal.input.as_ref()?;
                let picker = &self.backend.as_ref()?.project_picker;
                let value = input.read(cx).value();
                let name = value.trim();
                let next = target.destination(name);
                let same = target.branch.as_deref().or_else(|| std::path::Path::new(&target.cwd).file_name()?.to_str()) == Some(name);
                let effect = match &target.branch {
                    None => "移动项目目录及其中的工作树，保留 Git 分支名。",
                    Some(_) if target.cwd == target.project_cwd => "同时修改本地 Git 分支名和项目根目录名。",
                    Some(_) => "同时修改本地 Git 分支名和工作树目录名。",
                };
                div().flex().flex_col().gap_3()
                    .when_some(target.branch.clone(), |body, branch| body.child(format!("当前本地分支：{branch}")))
                    .child(div().whitespace_normal().child(target.cwd.clone()))
                    .child(name_field(input, palette))
                    .when(!same, |body| body.child(div().whitespace_normal().child(next.as_ref().map(|p| format!("→ {p}"))
                        .unwrap_or_else(|| if target.branch.is_some() { "请输入有效的本地分支名。".into() }
                            else { "请输入单个文件夹名。".into() }))))
                    .child(div().whitespace_normal().child(format!("{effect} 会话、草稿、收藏和归档随目录迁移，远端保持原状。")))
                    .when_some(picker.notice, |body, notice| body.child(notice))
                    .child(popup_button("project-rename", "确认改名", next.is_some() && !picker.pending(), palette, window, cx)
                        .on_click(cx.listener(|this, click, window, cx| {
                            if primary_activation(click) { this.save_project_rename(window, cx); }
                        }))).into_any_element()
            }
            Body::Folder { cwd, folder, action, target } => {
                let mut body = div().flex().flex_col().gap_3();
                if let Some(input) = &modal.input {
                    if *action == Create && let Some(f) = folder { body = body.child(format!("在「{}」中创建", f.name)); }
                    body = body.child(name_field(input, palette));
                }
                if *action == Delete {
                    body = body.child(format!("删除「{}」？其中的会话和子文件夹将移到上一级。", folder.as_ref()?.name));
                }
                if *action == Move && target.is_none() {
                    let f = folder.as_ref()?;
                    body = body.child(folder_choices(self.backend.as_ref()?.sidebar_folders(cwd), Some(&f.id), f.parent.as_deref(),
                        palette, window, cx, |this, choice, cx| {
                            if let Some(Body::Folder { target, .. }) = this.session_modal.as_mut().map(|m| &mut m.body) {
                                *target = Some(choice); cx.notify();
                            }
                        }));
                } else {
                    if let Some(target) = target {
                        body = body.child(format!("将「{}」移到「{}」？", folder.as_ref()?.name, target.label));
                    }
                    let label = match action { Create => "创建", Rename => "确认改名", Move => "确认移动", Delete => "确认删除" };
                    body = body.child(popup_button("folder-save", label, true, palette, window, cx)
                        .on_click(cx.listener(|this, click, window, cx| {
                            if primary_activation(click) { this.save_folder(window, cx); }
                        })));
                }
                body.into_any_element()
            }
        };
        let dismiss = |this: &mut Self, window: &mut Window, cx: &mut Context<Self>| {
            if !this.modal_composing(window, cx) { this.close_session_modal(window, cx); }
        };
        let close = popup_button("session-close", "关闭", true, palette, window, cx).track_focus(&modal.close)
            .on_click(cx.listener(move |this, click, window, cx| {
                if primary_activation(click) { dismiss(this, window, cx); }
            }));
        let review = matches!(modal.body, Body::Remove { unlist: false, .. });
        let (width, height) = if review { (640., 720.) } else { (480., 560.) };
        let popup = self.glass_popup(width, height, window).child(div().id("session-dialog").min_h_0().flex().flex_col().gap_3().p_5()
            .capture_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| {
                if event.keystroke.key != "escape" || this.modal_composing(window, cx) { return; }
                window.prevent_default(); cx.stop_propagation();
                if !event.is_held { this.close_session_modal(window, cx); }
            }))
            .child(div().flex_none().flex().items_center().justify_between()
                .child(div().id("session-dialog-title").role(Role::Heading).text_size(px(22.)).child(modal.title)).child(close))
            .child(if review { body } else { div().id("session-dialog-scroll").min_h_0().smooth_y(window, cx, None).child(body).into_any_element() }));
        let scrim = div().id("session-dialog-scrim").size_full().occlude().bg(rgba(0x00000048))
            .on_scroll(|_, window, cx| { window.prevent_default(); cx.stop_propagation(); })
            .on_click(cx.listener(move |this, click, window, cx| {
                cx.stop_propagation();
                if primary_activation(click) { dismiss(this, window, cx); }
            }));
        Some(Dialog::new(cx).focus_handle(modal.trap.clone()).layer(1, true)
            .close_on_escape(false).close_on_backdrop_press(false).on_ok(|_, _, _| false)
            .backdrop(DialogBackdrop::new().size_full().child(scrim)).popup(popup).into_any_element())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folder_choices_hide_current_parent_and_the_moving_subtree() {
        let row = |id: &str, name: &str, parent: Option<&str>| OrganizerFolder {
            id: id.into(), name: name.into(), parent: parent.map(str::to_owned), collapsed: true, order: None,
        };
        let rows = [row("a", "A", None), row("x", "同名", Some("a")), row("child", "子", Some("x")),
            row("b", "B", None), row("y", "同名", Some("b"))];
        let choices = destinations(&rows, Some("x"), Some("a"));
        assert_eq!(choices.iter().map(|t| (t.id.as_deref(), t.label.as_str())).collect::<Vec<_>>(),
            [(None, "根目录"), (Some("b"), "B"), (Some("y"), "B / 同名")]);
        let choices = destinations(&rows, None, None);
        assert_eq!(choices.len(), 5);
        assert_eq!(choices[1].label, "A / 同名");
        assert_eq!(choices[2].label, "A / 同名 / 子");
    }
}
