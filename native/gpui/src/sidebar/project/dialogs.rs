//! Secondary dialogs in the workspace surface. The focus handle is also the
//! incarnation token for every listener created during that opening.
use pion_native_dev::scroll::SmoothViewport;
use gpui::{
    AnyElement, App, ClickEvent, Context, Div, ElementId, Entity, EntityInputHandler, FocusHandle,
    KeyDownEvent, MouseButton, Pixels, Point, Role, SharedString, Subscription, Window, div,
    prelude::*, px, rgb, rgba,
};
use gpui_base::{Button, Dialog, DialogBackdrop, DialogPopup, input::{Input, InputAccessibility, InputEditorStyle, InputEvent, InputState}};

use crate::{chat_view::{OverlayGlass, overlay_glass_layer}, controls::primary_activation};
use super::{Browse, ROW, SidebarView, label, note, session_route};
use super::super::{SessionKey, Tree};

const CORNER: f32 = 18.;
const SEARCH: &str = "搜索归档会话";

#[derive(Default)]
pub(super) struct ProjectDialogs {
    current: Option<ProjectDialog>,
}

struct ProjectDialog {
    kind: Browse,
    focus: FocusHandle,
    close: FocusHandle,
    opener: FocusHandle,
    armed: Option<(ElementId, Point<Pixels>)>,
    archive: Option<Archive>,
}

struct Archive {
    input: Entity<InputState>,
    query: String,
    _events: Subscription,
    _ime_tab: Subscription,
}

fn archived_match(tree: &Tree, key: &SessionKey, query: &str) -> bool {
    tree.is_archived(key) && tree.session(key).is_some_and(|s| s.matches(query))
}

impl SidebarView {
    pub(crate) fn project_dialog_open(&self) -> bool {
        self.project.modal.current.is_some()
    }

    fn project_dialog_available(&self) -> bool {
        use pion_ui::sidebar::SidebarMode::Sessions;
        !self.tree.is_backend() && !self.panel_open && !self.shared.borrow().project_dialog_blocked
            && self.motion.mode() == Sessions && self.motion.target() == Sessions
    }

    pub(super) fn open_project_dialog(&mut self, kind: Browse, window: &mut Window, cx: &mut Context<Self>) {
        // The opening link already went through Root's normal project-action gate.
        if self.project_dialog_open() || !self.project_dialog_available() { return; }
        let focus = cx.focus_handle();
        let close = cx.focus_handle();
        let archive = (kind == Browse::Archive).then(|| self.new_archive(&focus, window, cx));
        let opener = self.project.triggers[if kind == Browse::Skills { 0 } else { 1 }].clone();
        window.focus(&close, cx);
        self.project.modal.current = Some(ProjectDialog { kind, focus, close, opener, armed: None, archive });
        self.suspend_scroll();
    }

    fn new_archive(&self, token: &FocusHandle, window: &mut Window, cx: &mut Context<Self>) -> Archive {
        let forced = self.forced_colors;
        let input = cx.new(|cx| {
            let mut state = InputState::new(window, cx).placeholder(SEARCH);
            let foreground = rgb(if forced { 0xffffff } else { 0xe8f4f5 }).into();
            state.set_editor_style(InputEditorStyle {
                foreground, caret: foreground,
                muted_foreground: rgb(if forced { 0xffffff } else { 0xb6c8d4 }).into(),
                selection: rgb(if forced { 0x484848 } else { 0x496d80 }).into(),
                ..Default::default()
            });
            state.set_accessibility(InputAccessibility::new(Some(Role::TextInput)).with_label(Some(SEARCH.into())));
            state
        });
        let events = cx.subscribe_in(&input, window, |view, input, event: &InputEvent, window, cx| {
            let Some(modal) = view.project.modal.current.as_mut() else { return; };
            let Some(archive) = modal.archive.as_mut() else { return; };
            if archive.input != *input || !matches!(event, InputEvent::Change) { return; }
            let query = input.read(cx).value().trim().to_lowercase();
            if archive.query != query {
                archive.query = query;
                modal.armed = None;
                cx.notify();
                window.refresh();
            }
        });
        // Root binds Tab as an action (before raw key capture). Keep it with
        // the platform IME during preedit; otherwise Dialog's trap handles it.
        let owner = cx.weak_entity();
        let token = token.clone();
        let host = window.window_handle();
        let ime_tab = cx.intercept_keystrokes(move |event, window, cx| {
            if window.window_handle() != host || event.keystroke.key != "tab" { return; }
            let Some(owner) = owner.upgrade() else { return; };
            owner.update(cx, |view, cx| {
                if view.owns_project_dialog(&token, window, cx) && view.archive_composing(window, cx, true) {
                    cx.stop_propagation();
                }
            });
        });
        Archive { input, query: String::new(), _events: events, _ime_tab: ime_tab }
    }

    fn archive_composing(&mut self, window: &mut Window, cx: &mut App, _admit: bool) -> bool {
        let Some(archive) = self.project.modal.current.as_mut().and_then(|m| m.archive.as_mut()) else { return false; };
        archive.input.update(cx, |editor, cx| editor.marked_text_range(window, cx).is_some())
    }

    fn owns_project_dialog(&self, token: &FocusHandle, window: &Window, cx: &App) -> bool {
        self.project.modal.current.as_ref().is_some_and(|m| m.focus == *token)
            && self.project_dialog_available() && window.is_visible() && window.is_window_active()
            && !cx.has_active_drag() && token.contains_focused(window, cx)
            && gpui_base::active_focus_trap(window, cx).as_ref() == Some(token)
    }

    fn close_project_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>, restore: bool) {
        let Some(modal) = self.project.modal.current.take() else { return; };
        if restore && modal.focus.contains_focused(window, cx) {
            window.focus(&modal.opener, cx);
        }
        cx.notify();
        window.refresh();
    }

    pub(crate) fn project_dialog(&mut self, glass: &OverlayGlass, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !window.is_visible() || !self.project_dialog_available() {
            self.close_project_dialog(window, cx, false);
        }
        if !window.is_window_active()
            && let Some(modal) = self.project.modal.current.as_mut() { modal.armed = None; }
        let Some(modal) = self.project.modal.current.as_ref() else { glass.set(None); return None; };
        let token = modal.focus.clone();
        let forced = self.forced_colors;
        let title = match modal.kind { Browse::Skills => "技能与工具", Browse::Archive => "样本归档" };
        let viewport = window.viewport_size();
        let corner = CORNER.min(f32::from(viewport.width) / 2.).min(f32::from(viewport.height) / 2.);
        let close = self.dialog_button(modal, "close", format!("关闭{title}"), cx, |this, window, cx| {
            this.close_project_dialog(window, cx, true);
        }).track_focus(&modal.close).child("关闭");
        let body = match modal.archive.as_ref() {
            Some(archive) => self.archive_body(modal, archive, window, cx),
            None => div().child("静态本地目录 · 仅供浏览")
                .child(note("技能：旅行记录（样本）"))
                .child(note("工具：读取、搜索（样本）")),
        };
        let mut popup = DialogPopup::new().relative().rounded(px(corner)).overflow_hidden()
            .w((viewport.width - px(32.)).max(px(0.)).min(px(620.)))
            .max_h((viewport.height - px(32.)).max(px(0.)).min(px(580.)))
            .flex().flex_col().text_color(rgb(if forced { 0xffffff } else { 0xe8f4f5 }));
        if forced {
            glass.set(None);
            popup = popup.bg(rgb(0x000000)).border_1().border_color(rgb(0xffffff));
        } else {
            popup = popup.child(overlay_glass_layer(glass, corner));
        }
        let key_token = token.clone();
        popup = popup.child(div().id("project-dialog-content").flex().flex_col().min_h(px(0.)).gap(px(12.)).p(px(16.))
            .capture_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| {
                if event.keystroke.key != "escape" { return; }
                let composing = this.archive_composing(window, cx, true);
                cx.stop_propagation();
                if !composing {
                    window.prevent_default();
                    if !event.is_held && this.owns_project_dialog(&key_token, window, cx) {
                        this.close_project_dialog(window, cx, true);
                    }
                }
            }))
            .child(div().flex_none().flex().items_center().justify_between().gap(px(8.))
                .child(div().id("project-dialog-title").role(Role::Heading).text_size(px(20.)).child(title))
                .child(close))
            .child(body));
        let backdrop_token = token.clone();
        let scrim = div().id("project-dialog-scrim").size_full().occlude()
            .bg(rgba(if forced { 0x00000000 } else { 0x0000000e }))
            .on_scroll(|_, window, cx| { window.prevent_default(); cx.stop_propagation(); })
            .on_click(cx.listener(move |this, event, window, cx| {
                cx.stop_propagation();
                if matches!(event, ClickEvent::Mouse(_) | ClickEvent::Touch(_)) && primary_activation(event)
                    && this.owns_project_dialog(&backdrop_token, window, cx) && !this.archive_composing(window, cx, true) {
                    this.close_project_dialog(window, cx, true);
                }
            }));
        // Built-in press/Confirm dismissal is bypassed: down/up both belong to
        // the same overlay, and Enter can only activate a real focused Button.
        Some(Dialog::new(cx).focus_handle(token).layer(1, true)
            .close_on_escape(false).close_on_backdrop_press(false).on_ok(|_, _, _| false)
            .backdrop(DialogBackdrop::new().size_full().child(scrim)).popup(popup).into_any_element())
    }

    fn dialog_button(&self, modal: &ProjectDialog, id: impl Into<ElementId>, name: impl Into<SharedString>,
        cx: &mut Context<Self>, action: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) -> Button {
        let id = id.into();
        let press_id = id.clone();
        let token = modal.focus.clone();
        let press_token = token.clone();
        let forced = self.forced_colors;
        Button::new(id.clone()).h(px(30.)).px(px(9.)).flex_none().rounded(px(5.))
            .border_0().when(forced, |button| button.border_1().border_color(rgba(0xffffffff)))
            .text_color(rgb(if forced { 0xffffff } else { 0xe8f4f5 }))
            .focus_visible(|s| s.underline()).hover(|s| s.underline()).accessibility_label(name)
            .capture_any_mouse_down(cx.listener(move |this, event: &gpui::MouseDownEvent, window, cx| {
                if !this.owns_project_dialog(&press_token, window, cx) {
                    window.prevent_default(); cx.stop_propagation(); return;
                }
                let armed = (event.button == MouseButton::Left && !this.archive_composing(window, cx, true))
                    .then(|| (press_id.clone(), event.position));
                if armed.is_none() { window.prevent_default(); cx.stop_propagation(); }
                if let Some(modal) = this.project.modal.current.as_mut() { modal.armed = armed; }
            }))
            .on_click(cx.listener(move |this, event, window, cx| {
                cx.stop_propagation();
                if !this.owns_project_dialog(&token, window, cx) { return; }
                let press = this.project.modal.current.as_mut().and_then(|m| m.armed.take());
                if !primary_activation(event) || matches!(event, ClickEvent::Mouse(click)
                    if press.as_ref() != Some(&(id.clone(), click.down.position)))
                    || this.archive_composing(window, cx, true) { return; }
                action(this, window, cx);
            }))
    }

    fn archive_body(&self, modal: &ProjectDialog, archive: &Archive, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let mut rows = div().id("project-archive-rows").min_h(px(0.)).smooth_y(window, cx, None).flex().flex_col();
        let mut visible = false;
        for session in self.tree.sessions().into_iter().filter(|s| archived_match(&self.tree, &s.key, &archive.query)) {
            let SessionKey::Local { cwd, path } = &session.key else { continue; };
            visible = true;
            let key = session.key.clone();
            let route = session_route(&key);
            let open = self.dialog_button(modal, SharedString::from(format!("open:{route}")), format!("打开 {}", session.name), cx, {
                let key = key.clone();
                move |this, window, cx| {
                    if this.archive_target(&key) && this.request_session_chat(&key) {
                        this.close_project_dialog(window, cx, true);
                    }
                }
            }).child("打开");
            let restore = self.dialog_button(modal, SharedString::from(format!("restore:{route}")), format!("恢复 {}", session.name), cx, move |this, window, cx| {
                if !this.archive_target(&key) { return; }
                this.tree.set_archived(&key, false);
                if let Some(modal) = this.project.modal.current.as_ref() { window.focus(&modal.close, cx); }
                cx.notify();
                window.refresh();
            }).child("恢复");
            rows = rows.child(div().id(SharedString::from(route)).flex_none().flex().items_center().gap(px(8.)).py(px(5.))
                .child(div().flex_1().min_w(px(0.)).child(label(session.name.clone()))
                    .child(div().text_size(px(12.)).child(label(format!("{cwd} · {path}").into()))))
                .child(open).child(restore));
        }
        if !visible {
            rows = rows.child(note(if archive.query.is_empty() { "暂无归档会话" } else { "没有匹配的归档" }));
        }
        // The diagnostic tree has no business row menu. Its sample actions stay local to this dialog.
        let selected = self.tree.selected().filter(|key| !self.tree.is_archived(key))
            .and_then(|key| self.tree.session(key));
        div().flex().flex_col().min_h(px(0.)).gap(px(8.))
            .when_some(selected, |body, session| {
                let key = session.key.clone();
                let favorite = self.tree.is_favorite(&key);
                let text = if favorite { "取消收藏" } else { "收藏样本" };
                let star = self.dialog_button(modal, "sample-star", text, cx, move |this, _, cx| {
                    if this.tree.selected() == Some(&key) && this.tree.is_favorite(&key) == favorite {
                        this.tree.toggle_favorite(&key);
                        cx.notify();
                    }
                }).child(text);
                let key = session.key.clone();
                let archive = self.dialog_button(modal, "sample-archive", "归档样本", cx, move |this, window, cx| {
                    if this.tree.selected() != Some(&key) { return; }
                    this.tree.set_archived(&key, true);
                    if let Some(modal) = this.project.modal.current.as_ref() { window.focus(&modal.close, cx); }
                    cx.notify();
                }).child("归档样本");
                body.child(div().flex_none().flex().items_center().gap(px(8.))
                    .child(label(session.name.clone()).flex_1()).child(star).child(archive))
            })
            .child(div().flex_none().rounded(px(5.))
                .when(self.forced_colors, |search| search.border_1().border_color(rgba(0xffffffff)))
                .px(px(8.)).h(px(ROW)).flex().items_center().child(Input::new(&archive.input)))
            .child(div().flex_none().text_size(px(13.)).child(format!("{} 个本地归档会话", self.tree.demo_archive_count())))
            .child(rows)
    }

    fn archive_target(&self, key: &SessionKey) -> bool {
        self.project.modal.current.as_ref().and_then(|m| m.archive.as_ref())
            .is_some_and(|archive| archived_match(&self.tree, key, &archive.query))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn archive_filter_uses_its_query_and_rechecks_membership_after_restore() {
        let mut tree = Tree::demo();
        let key = tree.new_draft().unwrap();
        let query = tree.session(&key).unwrap().name.to_lowercase();
        assert!(!archived_match(&tree, &key, &query));
        tree.set_archived(&key, true);
        assert!(archived_match(&tree, &key, &query));
        assert!(!archived_match(&tree, &key, "no such archive"));
        tree.set_archived(&key, false);
        assert!(!archived_match(&tree, &key, &query));
    }
}
