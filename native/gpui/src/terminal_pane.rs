//! Retained dock leaf. Mount/unmount only changes the projection and input lease.
use std::{cell::Cell, ops::Range, rc::Rc, time::Instant};

use gpui::{prelude::*, Bounds, ClipboardEntry, ClipboardItem, ElementInputHandler, EntityInputHandler, FocusHandle,
    KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent, Pixels, Point, ScrollEvent, Task,
    UTF16Selection, Window, canvas, div, px, rgb};
use pion_native_dev::{agent_wire::{AgentMethod, AgentMode}, read_only_owner::{OwnerEvent, OwnerState, ReadOnlyOwner}};

use crate::{backend_terminal::{Availability, TerminalModel}, controls::{StatusHint, content_glass},
    p4_models::panel_style, p6_terminal_state::key, theme::{NativePalette, SIGNAL_ORANGE}};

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
    travel: pion_native_dev::scroll::WheelAxis,
}

fn terminal_text(item: ClipboardItem) -> Option<String> {
    let ClipboardEntry::String(text) = crate::glass_window::clipboard_attachment::desktop_entry(item, false)?
        else { return None; };
    Some(text.text)
}

fn clipboard_chord(key: &gpui::Keystroke) -> bool {
    let m = key.modifiers;
    !m.alt && !m.function && matches!(key.key.as_str(), "c" | "v")
        && ((m.control && m.shift && !m.platform)
            || (cfg!(target_os = "macos") && m.platform && !m.control && !m.shift))
}

impl TerminalPane {
    pub(crate) fn new(epoch: u64, interactive: bool, cx: &mut Context<Self>) -> Self {
        Self { model: TerminalModel::new(epoch, interactive), focus: cx.focus_handle().tab_stop(true),
            scope: None, exposed: false, enabled: false, forced: false,
            viewport: Default::default(), selecting: false, clipboard_read: None, marked: String::new(), wheel: 0., travel: Default::default() }
    }

    pub(crate) fn activate(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.model.enter();
        window.focus(&self.focus, cx);
        cx.notify();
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
        if self.scope.is_some() && self.focus.is_focused(window) { window.blur(cx); }
        self.scope = scope.map(|(revision, cwd)| (revision, cwd.to_owned()));
        cx.notify();
    }
    fn retire_input(&mut self) {
        self.model.retire_input();
        self.selecting = false;
        self.clipboard_read = None;
        self.marked.clear();
        self.wheel = 0.;
        self.travel.cancel();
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
        self.travel.cancel();
        self.model.input(&cwd, text);
        cx.notify();
    }
    fn paste_clipboard(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        if self.clipboard_read.is_some() { return; }
        #[cfg(target_os = "linux")]
        let Some(read) = gpui_linux::request_terminal_paste() else { return; };
        #[cfg(not(target_os = "linux"))]
        let read = cx.read_from_clipboard_async();
        self.clipboard_read = Some(cx.spawn_in(window, async move |this, cx| {
            #[cfg(target_os = "linux")]
            let item = match read.await {
                Some(gpui_linux::ComposerPaste::Text(text)) => Some(ClipboardItem::new_string(text)),
                _ => None,
            };
            #[cfg(not(target_os = "linux"))]
            let item = read.await.ok().flatten();
            let _ = this.update_in(cx, |this, window, cx| {
                this.clipboard_read = None;
                if let Some(item) = item
                    && this.marked.is_empty() && this.cwd().and_then(|cwd| this.model.current(cwd))
                        .is_some_and(|s| s.vt.meta.terminal_id == id) {
                    this.paste(item, window, cx);
                }
            });
        }));
    }
    fn key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if !self.focused(window) || !self.marked.is_empty() || event.prefer_character_input { return; }
        let pressed = &event.keystroke;
        let mods = pressed.modifiers;
        let Some(session) = self.cwd().and_then(|cwd| self.model.current(cwd)) else { return; };
        if clipboard_chord(pressed) {
            if !event.is_held && pressed.key == "c" {
                if let Some(text) = session.vt.term.selection_to_string().filter(|s| !s.is_empty()) {
                    cx.write_to_clipboard(ClipboardItem::new_string(text));
                }
            } else if !event.is_held && self.can_input(window) {
                self.paste_clipboard(session.vt.meta.terminal_id.clone(), window, cx);
            }
        } else if !mods.platform && pressed.key != "f12" && self.can_input(window)
            && let Some(bytes) = key(&pressed.key, mods.control, mods.alt, mods.shift, session.vt.app_cursor()) {
            self.input(&bytes, window, cx);
        } else { return; }
        cx.stop_propagation();
        window.prevent_default();
    }
}

impl Render for TerminalPane {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.enabled && let Some((_, cwd)) = &self.scope && let Some(s) = self.model.current_mut(cwd) {
            let (offset, _) = s.vt.scroll_range();
            if let Some(next) = self.travel.advance(offset, true, window) {
                s.vt.scroll((next - offset) as i32);
            }
        }
        let cwd = self.cwd();
        let session = cwd.and_then(|cwd| self.model.current(cwd));
        let failed = self.model.open_error.as_deref().is_some_and(|path| Some(path) == cwd);
        let status = match self.model.availability {
            Availability::Unavailable => Some("当前工作区的终端服务不可用".to_owned()),
            Availability::Checking => None,
            Availability::Failed => Some("终端服务未获确认".to_owned()),
            Availability::Ready if cwd.is_none() => Some("请先选择项目或工作树".to_owned()),
            Availability::Ready if failed =>
                Some("终端打开失败 · 请检查工作目录、Shell 和 node-pty".to_owned()),
            Availability::Ready => session.and_then(|s| {
                if s.vt.closed { Some("终端已关闭".to_owned()) }
                else if let Some(notice) = s.notice { Some(notice.to_owned()) }
                else if let Some(code) = s.vt.meta.exit_code { Some(format!("进程已退出 ({code})")) }
                else { s.vt.lost.then(|| "部分输出已丢失 · 已重放可用内容".to_owned()) }
            }),
        };
        let forced = self.forced;
        let palette = if forced { NativePalette::Contrast } else { NativePalette::default() };
        let colors = palette.colors();
        let code = panel_style::CodeFont::family(cx);
        let directory = session.map(|s| s.vt.meta.cwd.as_str()).or(cwd);
        let mut header = div().flex().items_center().gap_3().h(px(40.)).flex_none()
            .child(div().font_family(code.clone()).text_size(px(20.)).flex_none()
                .text_color(rgb(if forced { colors.text } else { SIGNAL_ORANGE })).child(">_"))
            .when_some(directory, |bar, dir| {
                let name = std::path::Path::new(dir).file_name().and_then(|s| s.to_str()).unwrap_or(dir);
                let path = gpui::SharedString::from(dir.to_owned());
                bar.child(div().id("terminal-directory").flex_1().min_w_0().truncate().text_size(px(19.))
                    .child(name.to_owned()).tooltip(move |_, cx| cx.new(|_| StatusHint(path.clone(), forced)).into()))
            })
            .when_some(session, |bar, s| {
                let shell = s.vt.meta.shell.rsplit(['/', '\\']).next().unwrap_or_default();
                bar.child(div().min_w_0().truncate().font_family(code).text_size(px(14.)).text_color(rgb(colors.muted))
                    .child(format!("{shell}  ·  {} × {}", s.vt.size.columns, s.vt.size.rows)))
            });
        let retry = failed || self.model.availability == Availability::Failed;
        if let Some(expected) = self.scope.clone() && (session.is_some() || retry) {
            let close = !retry && session.is_some_and(|s| !s.finished());
            let (id, label) = if close { ("terminal-close", "结束终端") }
                else if retry { ("terminal-retry", "重试") } else { ("terminal-open", "重新打开") };
            let enabled = self.enabled && matches!(self.model.availability, Availability::Ready | Availability::Failed)
                && (close || !self.model.opening()) && !session.is_some_and(|s| s.vt.close_requested);
            header = header.child(panel_style::action(id, label, enabled, expected.0, palette, window, cx).flex_none()
                .on_click(cx.listener(move |this, _, window, cx| {
                    if !this.enabled || this.scope.as_ref() != Some(&expected) { return; }
                    if close {
                        this.model.request_close(&expected.1);
                        this.clipboard_read = None;
                        this.marked.clear();
                        cx.notify();
                    } else { this.activate(window, cx); }
                })));
        }
        let grid = session.map(|s| s.vt.grid());
        let cursor = self.can_input(window);
        let measure = self.viewport.clone();
        let focus = self.focus.clone();
        let entity = cx.entity();
        let marked = self.marked.clone();
        let cells = paint::Cells::new(window, cx);
        let metrics = cells.clone();
        let surface = canvas(move |bounds, _, _| {
            measure.set(Some(metrics.fit(bounds)));
        }, move |bounds, _, window, cx| {
            if cursor { window.handle_input(&focus, ElementInputHandler::new(bounds, entity), cx); }
            if let Some(grid) = grid { cells.paint(bounds, grid, cursor, forced, &marked, window, cx); }
        }).size_full();
        div().size_full().overflow_hidden().flex().flex_col().p_3().gap_2().text_color(rgb(colors.text))
            .when(forced, |el| el.bg(rgb(colors.background)))
            .child(header)
            .when_some(status, |pane, status| pane.child(div().text_size(px(15.)).text_color(rgb(colors.warm)).flex_none().child(status)))
            .child(div().id("terminal-grid").relative().flex_1().min_h_0().w_full().overflow_hidden()
                .when(!forced, |el| el.rounded(px(16.)).bg(rgb(colors.background).opacity(0.56))
                    .child(content_glass::selection_card(16., 0., false)))
                .when(self.enabled, |el| el.cursor(gpui::CursorStyle::IBeam).track_focus(&self.focus).key_context("PionTerminal")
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
                    .on_scroll(cx.listener(|this, event: &ScrollEvent, window, cx| {
                        if !this.enabled { return; }
                        let Some(cwd) = this.cwd().map(str::to_owned) else { return; };
                        let Some(s) = this.model.current_mut(&cwd) else { return; };
                        this.wheel += f32::from(event.delta.pixel_delta(paint::LINE_HEIGHT).y / paint::LINE_HEIGHT);
                        let lines = this.wheel.trunc().clamp(-100., 100.) as i32;
                        this.wheel = this.wheel.fract();
                        let immediate = this.forced || cx.reduce_motion() || crate::controls::precise_scroll(event);
                        let (offset, max) = s.vt.scroll_range();
                        let next = this.travel.wheel(offset, lines as f32, (0., max), immediate);
                        if next != offset { s.vt.scroll((next - offset) as i32); }
                        if lines != 0 { cx.notify(); }
                        window.prevent_default();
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
        if self.can_input(window) && let Some(text) = terminal_text(item)
            && let Some(bytes) = self.model.current(self.cwd().unwrap()).and_then(|s| s.vt.paste(&text)) {
            self.marked.clear();
            self.input(&bytes, window, cx);
        }
    }
    fn bounds_for_range(&mut self, _: Range<usize>, bounds: Bounds<Pixels>, window: &mut Window, cx: &mut Context<Self>) -> Option<Bounds<Pixels>> {
        let cursor = self.model.current(self.cwd()?)?.vt.cursor();
        Some(paint::Cells::new(window, cx).caret(bounds, cursor))
    }
    fn character_index_for_point(&mut self, _: Point<Pixels>, _: &mut Window, _: &mut Context<Self>) -> Option<usize> { None }
}

#[test]
fn terminal_clipboard_keeps_interrupt_and_only_pastes_text() {
    let chord = |s: &'static str| clipboard_chord(&gpui::Keystroke::parse(s).unwrap());
    assert!(!chord("ctrl-c") && !chord("ctrl-v"));
    assert!(chord("ctrl-shift-c") && chord("ctrl-shift-v"));
    assert_eq!(chord("cmd-c"), cfg!(target_os = "macos"));
    assert_eq!(chord("cmd-v"), cfg!(target_os = "macos"));
    let mut item = ClipboardItem::from(ClipboardEntry::ExternalPaths(gpui::ExternalPaths(
        [std::path::PathBuf::from("fixture")].into_iter().collect(),
    )));
    assert_eq!(terminal_text(item.clone()), None);
    item.entries.extend(["a\r\nb", "a\r\nb"].map(|s| ClipboardEntry::from(s.to_owned())));
    assert_eq!(terminal_text(item).as_deref(), Some(if cfg!(target_os = "linux") { "a\r\nb" } else { "a\nb" }));
}

#[test]
fn terminal_activation_focuses_the_measured_grid_before_the_project_arrives() {
    gpui_platform::headless().run(|cx| {
        gpui_base::init(cx);
        let win = cx.open_window(gpui::WindowOptions::default(), |window, cx| cx.new(|cx| {
            let mut pane = TerminalPane::new(1, true, cx);
            pane.activate(window, cx);
            pane.set_surface(true, true, false, cx);
            pane
        })).unwrap();
        win.update(cx, |pane, window, cx| {
            pane.set_scope(Some((1, "/fixture/project")), window, cx);
            assert!(pane.focus.is_focused(window));
            assert!(window.context_stack().iter().any(|ctx| ctx.contains("PionTerminal")));
            assert!(pane.viewport.get().unwrap().size.rows > 1);
        }).unwrap();
        cx.to_async().spawn(async |cx| cx.update(|cx| cx.quit())).detach();
    });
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
