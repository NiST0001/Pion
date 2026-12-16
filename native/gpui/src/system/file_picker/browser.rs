//! Window-local browser. The window owns directory jobs even after the dialog closes.
use super::{Mode, Picker, PickerOutcome, directory::{self, Directory, Visit}};
use crate::{controls::SmoothScrollHandle, theme::NativePalette};
use gpui::{App, Context, Entity, EntityInputHandler, FocusHandle, Focusable, KeyDownEvent, Window, point, prelude::*, px};
use gpui_base::input::{InputEvent, InputState};
use std::path::PathBuf;

fn display_address(path: &std::path::Path) -> String {
    path.to_string_lossy().replace(['\n', '\r'], " ")
}

pub(super) const HEIGHT: f32 = 40.;
pub(super) const GAP: f32 = 4.;

pub(super) struct Browser {
    picker: Picker,
    id: u64,
    prior: Option<FocusHandle>,
    pub(super) trap: FocusHandle,
    pub(super) list: FocusHandle,
    pub(super) address: Entity<InputState>,
    pub(super) search: Entity<InputState>,
    pub(super) scroll: SmoothScrollHandle,
    pub(super) dir: Directory,
    pub(super) home: PathBuf,
    pub(super) project: Option<PathBuf>,
    pub(super) palette: NativePalette,
    pub(super) issue: Option<String>,
    pub(super) reading: bool,
    pub(super) generation: u64,
}

#[derive(Clone, Copy)]
pub(super) enum Action {
    Home, Project, Root, Back, Forward, Up, Refresh, Hidden, Go, Confirm, Cancel,
}

impl Browser {
    pub(super) fn new(picker: Picker, id: u64, mode: Mode, project: Option<&str>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let home = std::env::home_dir().unwrap_or_else(|| PathBuf::from("/"));
        let project = project.map(PathBuf::from).filter(|p| p.is_absolute());
        let initial = picker.borrow().last_directory.clone().or_else(|| project.clone()).unwrap_or_else(|| home.clone());
        let address = cx.new(|cx| InputState::new(window, cx).placeholder("输入路径"));
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("搜索当前目录"));
        cx.subscribe(&search, |this, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) { this.filter(cx); }
        }).detach();
        cx.subscribe(&address, |this, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) { this.issue = None; cx.notify(); }
        }).detach();
        // If the view leaves the window without an answer, release the original waiter.
        cx.on_release(|this, _| {
            if this.current() { this.picker.borrow_mut().resolve(this.id, PickerOutcome::Unknown("文件选择未完成".into())); }
        }).detach();
        let mut this = Self {
            picker, id, prior: window.focused(cx), trap: cx.focus_handle(), list: cx.focus_handle().tab_stop(true),
            address, search, scroll: Default::default(), dir: Directory::new(mode), home, project,
            palette: Default::default(), issue: None, reading: false, generation: 0,
        };
        window.focus(&this.list, cx);
        this.visit(initial, Visit::Open, window, cx);
        this
    }

    fn filter(&mut self, cx: &mut Context<Self>) {
        self.dir.filter(&self.search.read(cx).value());
        self.scroll.cancel();
        self.scroll.native().set_offset(Default::default());
        cx.notify();
    }

    fn visit(&mut self, path: PathBuf, visit: Visit, window: &mut Window, cx: &mut Context<Self>) {
        self.issue = None;
        self.reading = true;
        self.generation += 1;
        let generation = self.generation;
        let mode = self.dir.mode;
        let address = display_address(&path);
        self.address.update(cx, |s, cx| s.set_value(address.clone(), window, cx));
        let previous = self.search.read(cx).value();
        let read = cx.background_executor().spawn(async move { directory::scan(path, mode) });
        let job = cx.spawn_in(window, async move |this, cx| {
            let result = read.await;
            let _ = this.update_in(cx, |this, window, cx| {
                if generation != this.generation || !this.current() { return; }
                this.reading = false;
                match result {
                    Ok(listing) => {
                        let composing = this.composing(window, cx);
                        if !composing && visit != Visit::Refresh && !previous.is_empty() && this.search.read(cx).value() == previous {
                            this.search.update(cx, |s, cx| s.set_value("", window, cx));
                        }
                        this.dir.accept(listing, visit, &this.search.read(cx).value());
                        if !composing && this.address.read(cx).value().as_ref() == address && this.edited(cx) {
                            this.reset_address(window, cx);
                        }
                        this.scroll.cancel();
                        this.scroll.native().set_offset(Default::default());
                        this.reveal(window);
                    }
                    Err(error) => this.issue = Some(format!("无法打开目录 · {error}")),
                }
                cx.notify();
            });
        });
        let mut owner = self.picker.borrow_mut();
        owner.reads.retain(|task| !task.is_ready());
        owner.reads.push(job);
        cx.notify();
    }

    fn current(&self) -> bool { self.picker.borrow().pending().is_some_and(|(id, _)| id == self.id) }

    fn reset_address(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.issue = None;
        let value = display_address(&self.dir.path);
        self.address.update(cx, |s, cx| s.set_value(value, window, cx));
    }

    pub(super) fn edited(&self, cx: &App) -> bool {
        self.address.read(cx).value().as_ref() != display_address(&self.dir.path)
    }

    fn composing(&self, window: &mut Window, cx: &mut App) -> bool {
        [&self.search, &self.address].iter().any(|field| field.update(cx, |s, cx| s.marked_text_range(window, cx).is_some()))
    }

    fn finish(&self, outcome: PickerOutcome, window: &mut Window, cx: &mut Context<Self>) {
        if !self.current() { return; }
        if let Some(focus) = &self.prior { window.focus(focus, cx); } else { window.blur(cx); }
        let mut picker = self.picker.borrow_mut();
        if let PickerOutcome::Selected(paths) = &outcome {
            picker.last_directory = if self.dir.mode == Mode::Directory { paths.first().cloned() } else { Some(self.dir.path.clone()) };
        }
        picker.resolve(self.id, outcome);
        window.refresh();
        cx.notify();
    }

    pub(super) fn open_folder(&self) -> Option<usize> {
        self.dir.cursor.filter(|&i| self.dir.mode != Mode::Directory && self.dir.count() == 0 && self.dir.entry(i).folder)
    }

    pub(super) fn action(&mut self, action: Action, window: &mut Window, cx: &mut Context<Self>) {
        use Action::*;
        if !self.current() || self.composing(window, cx) { return; }
        let (path, visit) = match action {
            Cancel => return self.finish(PickerOutcome::Cancelled, window, cx),
            Confirm => {
                if self.reading || self.edited(cx) { return; }
                if let Some(i) = self.open_folder() { self.activate(i, window, cx); }
                else if self.dir.choice().is_some() { self.finish(PickerOutcome::Selected(self.dir.paths()), window, cx); }
                return;
            }
            Hidden => {
                self.dir.hidden = !self.dir.hidden;
                self.filter(cx);
                window.focus(&self.list, cx);
                return;
            }
            Go => (Some(self.dir.resolve(&self.address.read(cx).value(), &self.home)), Visit::Open),
            Back => (self.dir.back.last().cloned(), Visit::Back),
            Forward => (self.dir.forward.last().cloned(), Visit::Forward),
            Up => (self.dir.path.parent().map(PathBuf::from), Visit::Open),
            Home => (Some(self.home.clone()), Visit::Open),
            Project => (self.project.clone(), Visit::Open),
            Root => (Some(PathBuf::from("/")), Visit::Open),
            Refresh => (Some(self.dir.path.clone()).filter(|p| !p.as_os_str().is_empty()), Visit::Refresh),
        };
        if let Some(path) = path {
            window.focus(&self.list, cx);
            self.visit(path, visit, window, cx);
        }
    }

    fn activate(&mut self, row: usize, window: &mut Window, cx: &mut Context<Self>) {
        let entry = self.dir.entry(row);
        if entry.folder {
            let path = entry.path.clone();
            window.focus(&self.list, cx);
            self.visit(path, Visit::Open, window, cx);
        } else {
            if !self.dir.selected(row) { self.dir.pick(row, false, false); }
            self.action(Action::Confirm, window, cx);
        }
    }

    pub(super) fn click(&mut self, row: usize, event: &gpui::ClickEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.reading || !self.current() || !crate::controls::primary_activation(event) || self.composing(window, cx) { return; }
        cx.stop_propagation();
        window.focus(&self.list, cx);
        if self.edited(cx) { self.reset_address(window, cx); }
        let m = event.modifiers();
        if event.click_count() == 2 && !m.modified() && !m.shift {
            self.activate(row, window, cx);
        } else {
            self.dir.pick(row, m.control || m.platform, m.shift);
            cx.notify();
        }
    }

    fn pitch(window: &Window) -> f32 {
        let scale = window.scale_factor();
        ((HEIGHT * scale - 0.5).ceil() + (GAP * scale - 0.5).ceil()) / scale
    }

    fn reveal(&self, window: &Window) {
        let Some(row) = self.dir.cursor else { return };
        let handle = self.scroll.native();
        let pitch = Self::pitch(window);
        let top = row as f32 * pitch;
        let height = handle.bounds().size.height.as_f32();
        let target = (-handle.offset().y.as_f32()).clamp((top + pitch - height).min(top), top);
        self.scroll.cancel();
        handle.set_offset(point(px(0.), -px(target.max(0.))));
    }

    pub(super) fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        use Action::*;
        let k = event.keystroke.key.as_str();
        let m = event.keystroke.modifiers;
        if !self.current() || m.function || self.composing(window, cx) { return; }
        let command = (m.control || m.platform) && !m.alt && !m.shift;
        let plain = !m.modified() && !m.shift;
        let list = self.list.is_focused(window);
        let search = self.search.focus_handle(cx).is_focused(window);
        let address = self.address.focus_handle(cx).is_focused(window);
        if plain && k == "escape" {
            if !event.is_held { self.action(Cancel, window, cx); }
        } else if command && matches!(k, "l" | "f") {
            let field = if k == "l" { &self.address } else { &self.search };
            field.update(cx, |s, cx| { s.focus(window, cx); s.select_all(window, cx); });
        } else if command && k == "h" {
            if !event.is_held { self.action(Hidden, window, cx); }
        } else if plain && k == "f5" {
            if !event.is_held { self.action(Refresh, window, cx); }
        } else if m.alt && !m.control && !m.platform && !m.shift && matches!(k, "left" | "right" | "up")
            || list && plain && k == "backspace" {
            self.action(match k { "left" => Back, "right" => Forward, _ => Up }, window, cx);
        } else if plain && k == "enter" && address {
            if !event.is_held { self.action(Go, window, cx); }
        } else if command && k == "enter" {
            if !event.is_held { self.action(Confirm, window, cx); }
        } else if !(list || search) || self.reading {
            return;
        } else if command && k == "a" && list {
            self.dir.select_all();
        } else if plain && k == "enter" {
            if !event.is_held {
                if self.dir.mode == Mode::Files && self.dir.count() > 0 { self.action(Confirm, window, cx); }
                else if let Some(row) = self.dir.cursor { self.activate(row, window, cx); }
                else { self.action(Confirm, window, cx); }
            }
        } else if list && plain && k == "space" {
            if let Some(i) = self.dir.cursor && !event.is_held { self.dir.pick(i, true, false); }
        } else if !m.alt && (list || matches!(k, "up" | "down")) && self.dir.len() > 0 {
            let last = self.dir.len() - 1;
            let at = self.dir.cursor;
            let n = (self.scroll.native().bounds().size.height.as_f32() / Self::pitch(window)).max(1.) as usize;
            let row = match k {
                "home" => 0, "end" => last,
                "up" => at.map_or(last, |i| i.saturating_sub(1)),
                "down" => at.map_or(0, |i| (i + 1).min(last)),
                "pageup" => at.unwrap_or(0).saturating_sub(n),
                "pagedown" => (at.unwrap_or(0) + n).min(last),
                _ => return,
            };
            if self.edited(cx) { self.reset_address(window, cx); }
            if m.control || m.platform { self.dir.cursor = Some(row); }
            else { self.dir.pick(row, false, m.shift); }
            self.reveal(window);
        } else { return; }
        window.prevent_default();
        cx.stop_propagation();
        cx.notify();
    }
}
