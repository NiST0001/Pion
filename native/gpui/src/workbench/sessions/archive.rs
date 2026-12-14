//! The archive shares the organizer's worktree, revision, scroll host and session actions.
use super::*;
use super::archive_browser::Action;
use crate::controls::{RowBand, StatusHint};
use gpui::{Div, ElementId, FontWeight, MouseButton, SharedString};

impl RustSessionsPanel {
    pub(crate) fn archive_composing(&self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.show_archived && self.state.scope().active && (
            self.archive_query.update(cx, |input, cx| input.marked_text_range(window, cx).is_some())
            || (matches!(self.browser.action, Some(Action::Create | Action::Rename))
                && self.archive_name.update(cx, |input, cx| input.marked_text_range(window, cx).is_some())))
    }

    pub(super) fn archive_page(&self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let p = self.palette;
        let scope = self.state.scope();
        let available = scope.active && !self.state.busy();
        let refresh = panel_style::action("sessions-refresh", "刷新", available, scope.selection, p, window, cx)
            .on_click(cx.listener(|this, _, _, cx| this.refresh(cx)));
        let back = panel_style::action("archive-back", "返回对话", scope.active, scope.selection, p, window, cx)
            .on_click(|click, window, cx| {
                if primary_activation(click) { crate::glass_window::RootView::return_from_archive(window, cx); }
            });
        let mut page = panel_style::settings_page(p)
            .child(panel_style::settings_header("已归档", "当前工作树的已归档会话", p)
                .child(panel_style::actions().child(refresh).child(back)))
            .when_some(self.notice.as_ref(), |page, text| page.child(div().text_color(rgb(p.colors().warm)).child(text.clone())));
        let Some(snapshot) = self.current().cloned() else { return page; };
        let browser = &self.browser;
        let moving = matches!(browser.action, Some(Action::Move(_)));
        let folder = browser.folder.as_deref();
        if browser.action.is_none() { page = page.child(panel_style::input(&self.archive_query, p, cx)); }
        let browsing = moving || self.archive_search.is_empty();
        if browsing && let Some(current) = folder.and_then(|id| snapshot.archive_folders.get(id)) {
            let parent = current.parent.clone();
            let up = panel_style::action("archive-parent", "上一级", available && (moving || browser.action.is_none()),
                snapshot.revision, p, window, cx).on_click(cx.listener(move |this, _, _, cx| this.visit(parent.clone(), cx)));
            page = page.child(panel_style::actions().child(up)
                .child(panel_style::settings_hint(&snapshot.archive_location(folder), p).min_w_0()));
        }
        page = page.child(self.archive_controls(&snapshot, window, cx));
        let mut empty = true;
        if browsing {
            for child in snapshot.archive_folders.values().filter(|f| f.parent.as_deref() == folder) {
                if matches!(&browser.action, Some(Action::Move(Item::Folder(id))) if id == &child.id) { continue; }
                empty = false;
                let id = child.id.clone();
                let action = panel_style::action(format!("archive-folder-{id}"), format!("▸  {}", child.name),
                    available && (moving || browser.action.is_none()), snapshot.revision, p, window, cx)
                    .w_full().justify_start().accessibility_label(format!("打开文件夹，{}", child.name))
                    .on_click(cx.listener(move |this, _, _, cx| this.visit(Some(id.clone()), cx)));
                page = page.child(action);
            }
        }
        if moving { return page; }
        let indices = snapshot.archive_rows(folder, &self.archive_search);
        if indices.is_empty() {
            if !empty { return page; }
            let text = if !browsing { "没有匹配的已归档会话" } else if folder.is_some() { "空文件夹" } else { "暂无已归档会话" };
            return page.child(panel_style::settings_hint(text, p));
        }
        let owner = cx.weak_entity();
        page.child(RowBand::new(indices.len(), 48., 8., move |visible, _, window, cx| {
            owner.update(cx, |view, cx| {
                let Some(snapshot) = view.current().filter(|current| Rc::ptr_eq(current, &snapshot)) else { return Vec::new(); };
                indices[visible].iter().map(|&index| view.archive_row(snapshot, &snapshot.sessions[index], window, cx)
                    .into_any_element()).collect()
            }).unwrap_or_default()
        }))
    }

    fn archive_controls(&self, s: &Snapshot, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let p = self.palette;
        let b = &self.browser;
        let editable = self.writable && self.state.scope().active && !self.state.busy();
        let mut bar = panel_style::actions();
        if let Some(action) = &b.action {
            let mut enabled = editable;
            let label = match action {
                Action::Create | Action::Rename => {
                    bar = bar.child(panel_style::input(&self.archive_name, p, cx).flex_1().min_w(px(128.)));
                    if *action == Action::Create { "创建" } else { "保存" }
                }
                Action::Delete => {
                    bar = bar.child("删除文件夹后，内容将移至上一级。");
                    "确认删除"
                }
                Action::Move(item) => {
                    enabled &= s.archive_parent(item) != b.folder;
                    let name = match item {
                        Item::Session(path) => s.session(path).map(Session::archive_title),
                        Item::Folder(id) => s.archive_folders.get(id).map(|f| f.name.as_str()),
                    };
                    bar = bar.child(div().min_w_0().truncate().child(format!("移动「{}」", name.unwrap_or_default())));
                    "移到这里"
                }
            };
            return bar.child(panel_style::action("archive-save", label, enabled, s.revision, p, window, cx)
                .on_click(cx.listener(|this, _, window, cx| this.save_edit(window, cx))))
                .child(panel_style::action("archive-cancel", "取消", !self.state.busy(), s.revision, p, window, cx)
                    .on_click(cx.listener(|this, _, window, cx| {
                        if !this.archive_composing(window, cx) { this.browser.action = None; cx.notify(); }
                    })));
        }
        let mut edit = |id: &'static str, label: &'static str, action: Action| {
            panel_style::action(id, label, editable, s.revision, p, window, cx)
                .on_click(cx.listener(move |this, _, window, cx| this.start_edit(action.clone(), window, cx)))
        };
        if self.archive_search.is_empty() {
            bar = bar.child(edit("archive-create", "新建文件夹", Action::Create));
            if b.managing && let Some(id) = &b.folder {
                bar = bar.child(edit("archive-rename", "改名", Action::Rename))
                    .child(edit("archive-move", "移动文件夹", Action::Move(Item::Folder(id.clone()))))
                    .child(edit("archive-delete", "删除文件夹", Action::Delete));
            }
        }
        bar.child(panel_style::action("archive-manage", if b.managing { "完成整理" } else { "整理" },
            editable, s.revision, p, window, cx).on_click(cx.listener(|this, _, _, cx| {
                this.browser.managing = !this.browser.managing;
                this.confirmation = None;
                cx.notify();
            })))
    }

    fn archive_row(&self, snapshot: &Snapshot, session: &Session, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let p = self.palette;
        let c = p.colors();
        let forced = p == NativePalette::Contrast;
        let scope = self.state.scope();
        let available = scope.active && !self.state.busy() && self.browser.action.is_none();
        let path = &session.path;
        let title = session.archive_title();
        let hint = SharedString::from(title.to_owned());
        let key = ElementId::from(format!("sessions-archived-open-{path}"));
        let enabled = available && session.archive_id().is_some();
        let mut button = Button::new(key.clone()).disabled(!enabled).h_full().flex_1().min_w_0()
            .rounded(px(15.)).px_4().flex().items_center().text_color(rgb(c.text))
            .when(forced, |b| b.border_1().border_color(rgb(c.border)))
            .when(enabled, |b| b.cursor_pointer()).focus_visible(|s| s.underline())
            .accessibility_label(hint.clone())
            .tooltip(move |_, cx| cx.new(|_| StatusHint(hint.clone(), forced)).into())
            .child(div().min_w_0().flex_1().text_left().truncate().text_size(px(19.)).line_height(px(25.))
                .font_weight(FontWeight::SEMIBOLD).child(title.to_owned()));
        if let Some(id) = session.archive_id() {
            let intent = SessionOpenIntent { scope: scope.clone(), target: ConversationTarget {
                cwd: snapshot.cwd.clone(), session_path: Some(path.clone()), session_id: Some(id.clone()),
            } };
            button = button.accessibility_label(format!("打开归档，{title}"))
                .on_click(cx.listener(move |this, click, _, cx| {
                    if primary_activation(click) && this.show_archived && this.state.scope() == &intent.scope && !this.state.busy()
                        && this.current().and_then(|s| s.session(intent.target.session_path.as_deref()?)).and_then(Session::archive_id)
                            == intent.target.session_id.as_ref() {
                        cx.emit(intent.clone());
                    }
                }));
        }
        let card = panel_style::selection_feedback(button, key, scope.selection, enabled, 15., p, window, cx);
        let editable = available && self.writable && !session.temporary && !session.deleting;
        let row = div().size_full().min_w_0().flex().items_center().gap_2().child(card)
            .when(editable, |d| d.on_mouse_down(MouseButton::Right, cx.listener(|this, _, _, cx| {
                this.browser.managing = true;
                cx.stop_propagation();
                cx.notify();
            })));
        if !self.browser.managing || self.browser.action.is_some() { return row; }
        let restore = Confirmation { scope: scope.clone(), revision: snapshot.revision,
            operation: "patch", change: session.archive_change(&snapshot.cwd) };
        let confirming = self.confirmation.as_ref() == Some(&restore);
        let label = if confirming { "确认恢复" } else { "恢复" };
        let action = panel_style::action(format!("sessions-archived-restore-{path}"), label, editable,
            snapshot.revision, p, window, cx).accessibility_label(format!("{label}，{title}"))
            .when(confirming, |b| b.text_color(rgb(p.selection_ink())))
            .on_click(cx.listener(move |this, click, _, cx| {
                if primary_activation(click) { this.restore_archive(&restore, confirming, cx); }
            }));
        if confirming {
            return row.child(action).child(panel_style::action("sessions-cancel", "取消", true, snapshot.revision, p, window, cx)
                .on_click(cx.listener(|this, _, _, cx| { this.confirmation = None; cx.notify(); })));
        }
        let item = Item::Session(path.clone());
        row.when(!snapshot.archive_folders.is_empty(), |d| d.child(panel_style::action(format!("archive-move-{path}"),
            "移动", editable, snapshot.revision, p, window, cx).on_click(cx.listener(move |this, _, window, cx| {
                this.start_edit(Action::Move(item.clone()), window, cx);
            })))).child(action)
    }

    pub(super) fn restore_archive(&mut self, restore: &Confirmation, confirming: bool, cx: &mut Context<Self>) {
        if self.show_archived && self.state.scope() == &restore.scope
            && self.current().is_some_and(|snapshot| snapshot.revision == restore.revision)
            && (!confirming || self.confirmation.as_ref() == Some(restore)) {
            self.patch(restore.change.clone(), !confirming, cx);
        }
    }
}
