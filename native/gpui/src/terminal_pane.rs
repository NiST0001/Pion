//! Retained dock leaf. Mount/unmount only changes the projection and input lease.
use std::{cell::Cell, ops::Range, rc::Rc, time::Instant};

use gpui::{prelude::*, Bounds, ClipboardItem, ElementInputHandler, EntityInputHandler, FocusHandle,
    KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent, Pixels, Point, ScrollEvent, Task,
    UTF16Selection, Window, canvas, div, px, rgb};
use pion_native_dev::{agent_wire::{AgentMethod, AgentMode}, read_only_owner::{OwnerEvent, OwnerState, ReadOnlyOwner}};

use crate::{backend_terminal::{Availability, TerminalModel}, p6_terminal_state::key, theme::NativePalette};

#[path = "terminal_paint.rs"]
mod paint;

pub(crate) struct TerminalPane {
    model: TerminalModel,
    focus: FocusHandle,
    scope: Option<(u64, String)>,
    exposed: bool,
    enabled: bool,
    forced: bool,
    viewport: Rc<Cell<Option<paint::Viewport>>>,
    selecting: bool,
    clipboard_read: Option<Task<()>>,
    marked: String,
    wheel: f32,
}

impl TerminalPane {
    pub(crate) fn new(epoch: u64, interactive: bool, cx: &mut Context<Self>) -> Self {
        Self { model: TerminalModel::new(epoch, interactive), focus: cx.focus_handle().tab_stop(true),
            scope: None, exposed: false, enabled: false, forced: false,
            viewport: Default::default(), selecting: false, clipboard_read: None, marked: String::new(), wheel: 0. }
    }

    /// Called by the window each time the dock projects its real leaves.
    pub(crate) fn set_surface(&mut self, exposed: bool, enabled: bool, forced: bool, cx: &mut Context<Self>) {
        let enabled = enabled && exposed;
        if (self.exposed, self.enabled, self.forced) == (exposed, enabled, forced) { return; }
        if self.exposed != exposed { self.viewport.set(None); }
        if !enabled { self.retire_input(); }
        (self.exposed, self.enabled, self.forced) = (exposed, enabled, forced);
        cx.notify();
    }
    pub(crate) fn set_scope(&mut self, scope: Option<(u64, &str)>, window: &mut Window, cx: &mut Context<Self>) {
        if self.scope.as_ref().map(|(revision, cwd)| (*revision, cwd.as_str())) == scope { return; }
        self.retire_input();
        if self.focus.is_focused(window) { window.blur(cx); }
        self.scope = scope.map(|(revision, cwd)| (revision, cwd.to_owned()));
        cx.notify();
    }
    fn retire_input(&mut self) {
        self.model.retire_input();
        self.selecting = false;
        self.clipboard_read = None;
        self.marked.clear();
        self.wheel = 0.;
    }
    fn cwd(&self) -> Option<&str> { self.scope.as_ref().map(|(_, cwd)| cwd.as_str()) }
    pub(crate) fn poll(&mut self, owner: &mut ReadOnlyOwner, tickets: &Cell<u64>, cx: &mut Context<Self>) {
        if owner.state() != OwnerState::Ready || owner.mode() != AgentMode::Interactive { return; }
        let view = self.scope.as_ref().zip(self.viewport.get()).filter(|_| self.enabled)
            .map(|((_, cwd), viewport)| (cwd.as_str(), viewport.size));
        if self.model.drive(self.exposed, view, Instant::now(), &mut |mut params| {
            let ticket = tickets.get().checked_add(1)?;
            tickets.set(ticket);
            params["intentRevision"] = ticket.into();
            owner.request(AgentMethod::BusinessRequest, params, ticket).ok()?;
            Some(ticket)
        }) { cx.notify(); }
    }
    pub(crate) fn owner_event(&mut self, event: &OwnerEvent, cx: &mut Context<Self>) -> bool {
        let consumed = self.model.owns_event(event);
        if self.model.event(event) && self.exposed { cx.notify(); }
        consumed
    }
    fn focused(&self, window: &Window) -> bool {
        self.enabled && self.focus.is_focused(window) && window.is_window_active()
    }
    fn can_input(&self, window: &Window) -> bool {
        self.focused(window) && self.cwd().is_some_and(|cwd| self.model.accepts_input(cwd))
    }
    fn select_text(&mut self, at: Point<Pixels>, clicks: Option<usize>, cx: &mut Context<Self>) {
        let Some(((_, cwd), viewport)) = self.scope.as_ref().zip(self.viewport.get()) else { return; };
        let Some(session) = self.model.current_mut(cwd) else { return; };
        session.vt.select(viewport.hit(at, session.vt.size), clicks);
        cx.notify();
    }
    fn input(&mut self, text: &str, window: &Window, cx: &mut Context<Self>) {
        if !self.can_input(window) { return; }
        let cwd = self.cwd().unwrap().to_owned();
        self.model.input(&cwd, text);
        cx.notify();
    }
    fn paste_clipboard(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        if self.clipboard_read.is_some() { return; }
        let Some(read) = gpui_linux::request_terminal_paste() else { return; };
        self.clipboard_read = Some(cx.spawn_in(window, async move |this, cx| {
            let paste = read.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.clipboard_read = None;
                if let Some(gpui_linux::ComposerPaste::Text(text)) = paste
                    && this.marked.is_empty() && this.cwd().and_then(|cwd| this.model.current(cwd))
                        .is_some_and(|s| s.vt.meta.terminal_id == id) {
                    this.paste(ClipboardItem::new_string(text), window, cx);
                }
            });
        }));
    }
    fn key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if !self.focused(window) || !self.marked.is_empty() { return; }
        let pressed = &event.keystroke;
        let mods = pressed.modifiers;
        if mods.platform || pressed.key == "f12" { return; }
        let Some(session) = self.cwd().and_then(|cwd| self.model.current(cwd)) else { return; };
        if mods.control && mods.shift && !mods.alt && matches!(pressed.key.as_str(), "c" | "v") {
            if !event.is_held && pressed.key == "c" {
                if let Some(text) = session.vt.term.selection_to_string().filter(|s| !s.is_empty()) {
                    cx.write_to_clipboard(ClipboardItem::new_string(text));
                }
            } else if !event.is_held && self.can_input(window) {
                self.paste_clipboard(session.vt.meta.terminal_id.clone(), window, cx);
            }
        } else if self.can_input(window)
            && let Some(bytes) = key(&pressed.key, mods.control, mods.alt, mods.shift, session.vt.app_cursor()) {
            self.input(&bytes, window, cx);
        } else { return; }
        cx.stop_propagation();
        window.prevent_default();
    }
}

impl Render for TerminalPane {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let cwd = self.cwd();
        let session = cwd.and_then(|cwd| self.model.current(cwd));
        let status = match self.model.availability {
            Availability::Unavailable => Some("当前工作区的终端服务不可用".to_owned()),
            Availability::Checking => None,
            Availability::Failed => Some("终端服务未获确认".to_owned()),
            Availability::Ready if cwd.is_none() => Some("请先选择项目或工作树".to_owned()),
            Availability::Ready if self.model.open_error.as_deref().is_some_and(|path| Some(path) == cwd) =>
                Some("终端打开失败 · 请检查工作目录、Shell 和 node-pty".to_owned()),
            Availability::Ready => Some(match session {
                Some(s) if s.vt.closed => "终端已关闭".to_owned(),
                Some(s) if s.notice.is_some() => s.notice.unwrap().to_owned(),
                Some(s) if s.vt.meta.exit_code.is_some() => format!("进程已退出 ({})", s.vt.meta.exit_code.unwrap()),
                Some(s) if s.vt.lost => "部分输出已丢失 · 已重放可用内容".to_owned(),
                Some(s) => format!("{} · {} × {}", s.vt.meta.shell, s.vt.size.columns, s.vt.size.rows),
                None => "终端以当前系统用户权限运行".to_owned(),
            }),
        };
        let palette = if self.forced { NativePalette::Contrast } else { Default::default() };
        let available = self.enabled && matches!(self.model.availability, Availability::Ready | Availability::Failed) && cwd.is_some();
        let active = session.is_some_and(|s| !s.finished());
        let expected = self.scope.clone();
        let mut header = div().flex().gap_2().items_center().px_2().flex_none()
            .child(div().flex_1().min_w(px(0.)).truncate().child(session.map(|s| s.vt.meta.cwd.as_str())
                .or(cwd).unwrap_or("终端").to_owned()));
        if active {
            header = header.child(crate::workbench_controls::button("terminal-close", "结束终端", palette)
                .disabled(!available || session.is_some_and(|s| s.vt.close_requested))
                .on_click(cx.listener(move |this, _, _, cx| {
                    if this.enabled && this.scope == expected && let Some(cwd) = this.cwd().map(str::to_owned) {
                        this.model.request_close(&cwd);
                        this.clipboard_read = None;
                        this.marked.clear();
                        cx.notify();
                    }
                })));
        } else if matches!(self.model.availability, Availability::Ready | Availability::Failed) {
            let label = if session.is_some() { "重新打开终端" } else { "打开终端" };
            header = header.child(crate::workbench_controls::button("terminal-open", label, palette)
                .disabled(!available || self.model.opening())
                .on_click(cx.listener(move |this, _, window, cx| {
                    if this.enabled && this.scope == expected && let Some(cwd) = this.cwd().map(str::to_owned)
                        && let Some(viewport) = this.viewport.get() {
                        this.model.request_open(&cwd, viewport.size);
                        window.focus(&this.focus, cx);
                        cx.notify();
                    }
                })));
        }
        let grid = session.map(|s| s.vt.grid());
        let cursor = self.can_input(window);
        let forced = self.forced;
        let measure = self.viewport.clone();
        let focus = self.focus.clone();
        let entity = cx.entity();
        let marked = self.marked.clone();
        let cells = paint::Cells::new(window);
        let metrics = cells.clone();
        let surface = canvas(move |bounds, _, _| {
            measure.set(Some(metrics.fit(bounds)));
        }, move |bounds, _, window, cx| {
            if cursor { window.handle_input(&focus, ElementInputHandler::new(bounds, entity), cx); }
            if let Some(grid) = grid { cells.paint(bounds, grid, cursor, forced, &marked, window, cx); }
        }).size_full();
        div().size_full().overflow_hidden().flex().flex_col().text_color(rgb(0xffffff))
            .when(forced, |el| el.bg(rgb(0x000000)))
            .child(header)
            .when_some(status, |pane, status| pane.child(div().px_2().text_size(px(12.)).truncate().flex_none().child(status)))
            .child(div().id("terminal-grid").relative().flex_1().min_h(px(0.)).w_full().overflow_hidden()
                .when(self.enabled, |el| el.track_focus(&self.focus).key_context("PionTerminal")
                    .on_key_down(cx.listener(Self::key_down))
                    .on_mouse_down(MouseButton::Left, cx.listener(|this, event: &MouseDownEvent, window, cx| {
                        if !this.enabled { return; }
                        window.focus(&this.focus, cx);
                        this.selecting = true;
                        this.select_text(event.position, Some(event.click_count), cx);
                    }))
                    .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, _, cx| {
                        if this.selecting && event.pressed_button == Some(MouseButton::Left) {
                            this.select_text(event.position, None, cx);
                        }
                    }))
                    .on_mouse_up(MouseButton::Left, cx.listener(|this, _, _, _| this.selecting = false))
                    .on_mouse_up_out(MouseButton::Left, cx.listener(|this, _, _, _| this.selecting = false))
                    .on_scroll(cx.listener(|this, event: &ScrollEvent, _, cx| {
                        if !this.enabled { return; }
                        let Some(cwd) = this.cwd().map(str::to_owned) else { return; };
                        let Some(s) = this.model.current_mut(&cwd) else { return; };
                        this.wheel += f32::from(event.delta.pixel_delta(paint::LINE_HEIGHT).y / paint::LINE_HEIGHT);
                        let lines = this.wheel.trunc().clamp(-100., 100.) as i32;
                        this.wheel = this.wheel.fract();
                        if lines != 0 { s.vt.scroll(lines); cx.notify(); }
                        cx.stop_propagation();
                    })))
                .child(surface))
    }
}

impl EntityInputHandler for TerminalPane {
    fn text_for_range(&mut self, range: Range<usize>, adjusted: &mut Option<Range<usize>>, _: &mut Window, _: &mut Context<Self>) -> Option<String> {
        let text = self.marked.encode_utf16().collect::<Vec<_>>();
        let result = String::from_utf16(text.get(range.clone())?).ok()?;
        *adjusted = Some(range);
        Some(result)
    }
    fn selected_text_range(&mut self, _: bool, window: &mut Window, _: &mut Context<Self>) -> Option<UTF16Selection> {
        let end = self.marked.encode_utf16().count();
        self.can_input(window).then_some(UTF16Selection { range: end..end, reversed: false })
    }
    fn marked_text_range(&self, window: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        (self.can_input(window) && !self.marked.is_empty()).then(|| 0..self.marked.encode_utf16().count())
    }
    fn unmark_text(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.marked.clear();
        cx.notify();
    }
    fn replace_text_in_range(&mut self, _: Option<Range<usize>>, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.marked.clear();
        self.input(text, window, cx);
    }
    fn replace_and_mark_text_in_range(&mut self, _: Option<Range<usize>>, text: &str, _: Option<Range<usize>>, window: &mut Window, cx: &mut Context<Self>) {
        if self.can_input(window) { self.marked = text.to_owned(); cx.notify(); }
    }
    fn paste(&mut self, item: ClipboardItem, window: &mut Window, cx: &mut Context<Self>) {
        if self.can_input(window) && let Some(text) = item.text()
            && let Some(bytes) = self.model.current(self.cwd().unwrap()).and_then(|s| s.vt.paste(&text)) {
            self.marked.clear();
            self.input(&bytes, window, cx);
        }
    }
    fn bounds_for_range(&mut self, _: Range<usize>, bounds: Bounds<Pixels>, window: &mut Window, _: &mut Context<Self>) -> Option<Bounds<Pixels>> {
        let grid = self.model.current(self.cwd()?)?.vt.grid();
        Some(paint::Cells::new(window).caret(bounds, grid.cursor))
    }
    fn character_index_for_point(&mut self, _: Point<Pixels>, _: &mut Window, _: &mut Context<Self>) -> Option<usize> { None }
}

#[test]
fn terminal_startup_uses_the_interactive_service_with_or_without_a_private_addon() {
    use pion_native_dev::agent_client::ReadOnlyPaths;
    use std::cell::RefCell;

    gpui_platform::headless().run(|cx| {
        for (owner, addon, enabled) in [
            (ReadOnlyOwner::new_interactive(1), None, true),
            (ReadOnlyOwner::new_interactive(2), Some("/fixture/pty".into()), true),
            (ReadOnlyOwner::new(3), None, false),
        ] {
            let paths = ReadOnlyPaths { node: "/fixture/node".into(), entry: "/fixture/service".into(),
                runtime_entry: "/fixture/runtime".into(), user_data: "/fixture/profile".into(), sdk_agent_dir: "/fixture/sdk".into(),
                catalog_coding_root: None, catalog_ai_root: None, preview_executable: None, external_opener: None,
                node_pty_root: addon, notification_executable: None };
            let startup = crate::backend_workspace::Startup::new(Rc::new(RefCell::new(owner)), paths, None).unwrap();
            let pane = startup.terminal(cx);
            assert_eq!(pane.read(cx).model.availability == Availability::Checking, enabled);
        }
        cx.to_async().spawn(async |cx| { cx.update(|cx| cx.quit()); }).detach();
    });
}
