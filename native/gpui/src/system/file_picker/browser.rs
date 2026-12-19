//! Window-local browser. The window owns directory jobs even after the dialog closes.
use super::{Mode, Picker, PickerOutcome, completion::{self, Preview}, directory::{self, Directory, Listing, Rows, Visit},
    favorite_editor::{EditAction, Editor}, management::{Cmd, Manager}, views::{View, Views}};
use crate::{controls::SmoothScrollHandle, theme::NativePalette};
use gpui::{App, Context, Entity, EntityInputHandler, FocusHandle, Focusable, KeyDownEvent, Window, point, prelude::*, px};
use gpui_base::input::{InputEvent, InputState};
use std::path::{Path, PathBuf, MAIN_SEPARATOR_STR};

// Root follows the current drive or UNC share, even when the home is elsewhere.
pub(super) fn root_path<'a>(current: &'a Path, home: &'a Path) -> &'a Path {
    let base = if current.is_absolute() { current } else { home };
    base.ancestors().last().unwrap_or(base)
}

fn display_address(path: &Path) -> String {
    path.to_string_lossy().replace(['\n', '\r'], " ")
}

pub(super) const HEIGHT: f32 = 40.;
pub(super) const GAP: f32 = 4.;

pub(super) struct Browser {
    pub(super) picker: Picker,
    pub(super) views: Views,
    id: u64,
    prior: Option<FocusHandle>,
    pub(super) trap: FocusHandle,
    pub(super) list: FocusHandle,
    pub(super) address: Entity<InputState>,
    pub(super) search: Entity<InputState>,
    pub(super) scroll: SmoothScrollHandle,
    pub(super) places_scroll: SmoothScrollHandle,
    pub(super) editor: Option<Editor>,
    pub(super) manager: Manager,
    pub(super) quick: Option<super::quick::Quick>,
    pub(super) gestures: super::gestures::Gestures,
    pub(super) recursive: bool,
    pub(super) show_files: bool,
    pub(super) locations: super::locations::Locations,
    pub(super) stop: std::sync::Arc<std::sync::atomic::AtomicBool>,
    pub(super) preview_scroll: SmoothScrollHandle,
    pub(super) preview: Option<Preview>,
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
    Home, Project, Root, Back, Forward, Up, Refresh, Hidden, Bookmark, Go, Confirm, Cancel,
    ListView, GridView, ColumnView, Details, Filters, Manage, Smaller, Larger, Zoom,
}

impl Browser {
    pub(super) fn new(picker: Picker, id: u64, mode: Mode, project: Option<&str>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let home = std::env::home_dir().filter(|p| p.is_absolute())
            .unwrap_or_else(|| std::path::absolute(MAIN_SEPARATOR_STR).unwrap_or_else(|_| std::env::temp_dir()));
        let project = project.map(PathBuf::from).filter(|p| p.is_absolute());
        let initial = picker.borrow().last_directory.clone().or_else(|| project.clone()).unwrap_or_else(|| home.clone());
        let address = cx.new(|cx| InputState::new(window, cx).placeholder("输入路径"));
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("搜索当前目录"));
        cx.subscribe(&search, |this, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) { this.filter(cx); }
        }).detach();
        cx.subscribe_in(&address, window, |this, _, event: &InputEvent, window, cx| {
            match event {
                InputEvent::Change => this.preview_address(window, cx),
                InputEvent::Focus if this.edited(cx) => this.preview_address(window, cx),
                InputEvent::Blur => {
                    if !this.reading && this.edited(cx) { this.reset_address(window, cx); }
                    cx.notify();
                }
                _ => {}
            }
        }).detach();
        // If the view leaves the window without an answer, release the original waiter.
        cx.on_release(|this, _| {
            this.stop.store(true, std::sync::atomic::Ordering::Relaxed);
            if let Some((task, _)) = &this.manager.running { task.cancel(); }
            if this.current() { this.picker.borrow_mut().resolve(this.id, PickerOutcome::Unknown("文件选择未完成".into())); }
        }).detach();
        cx.on_release_in(window, |this, window, _| {
            if let Some(view) = &mut this.quick { view.release(window); }
        }).detach();
        let mut views = Views::new(picker.borrow().view);
        views.scale = picker.borrow().scale;
        let mut this = Self {
            picker, views, id, editor: None, manager: Default::default(), quick: None,
            recursive: false, show_files: false, gestures: Default::default(), locations: Default::default(), stop: Default::default(), prior: window.focused(cx), trap: cx.focus_handle(), list: cx.focus_handle().tab_stop(true),
            address, search, scroll: Default::default(), places_scroll: Default::default(), preview_scroll: Default::default(), preview: None,
            dir: Directory::new(mode), home, project,
            palette: Default::default(), issue: None, reading: false, generation: 0,
        };
        window.focus(&this.list, cx);
        this.visit(initial, Visit::Open, window, cx);
        this.watch_changes(window, cx);
        this
    }

    pub(super) fn filter(&mut self, cx: &mut Context<Self>) {
        self.views.enlarged = false;
        self.gestures.reset();
        self.dir.filter(&self.search.read(cx).value());
        self.reveal_column();
        self.scroll.cancel();
        self.scroll.native().set_offset(Default::default());
        cx.notify();
    }

    fn scan(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>,
        receive: impl FnOnce(&mut Self, std::io::Result<Listing>, &mut Window, &mut Context<Self>) + 'static,
    ) {
        let generation = self.generation;
        self.stop.store(true, std::sync::atomic::Ordering::Relaxed);
        self.stop = Default::default();
        let stop = self.stop.clone();
        self.picker.borrow_mut().scan_stop = Some(stop.clone());
        let listing = self.reading;
        let recursive = listing && self.recursive && path == self.dir.path;
        let mode = if listing && self.dir.mode == Mode::Directory && (self.show_files
            || self.dir.query.folders == Some(false) || !self.dir.query.extensions.is_empty()
            || self.dir.query.min_size.is_some() || self.dir.query.max_size.is_some()
            || self.picker.borrow().files.bin().as_ref() == Some(&path)) { Mode::Files } else { self.dir.mode };
        self.background(window, cx, move || {
            let watch = if listing { oneiron_files::watch::Watch::new().ok() } else { None };
            directory::scan_tree(path, mode, recursive, watch, &stop)
        }, move |this, result, window, cx| {
            if generation == this.generation { receive(this, result, window, cx); }
        });
        cx.notify();
    }

    pub(super) fn visit(&mut self, path: PathBuf, visit: Visit, window: &mut Window, cx: &mut Context<Self>) {
        self.preview = None;
        self.views.enlarged = false;
        self.gestures.reset();
        if visit != Visit::Refresh { self.manager.message = None; }
        self.issue = None;
        self.generation += 1;
        self.reading = true;
        let recursive = self.recursive && path == self.dir.path;
        let bin = self.picker.borrow().files.bin().as_ref() == Some(&path);
        let address = display_address(&path);
        if visit != Visit::Refresh || self.edited(cx) {
            self.address.update(cx, |s, cx| s.set_value(address.clone(), window, cx));
        }
        let previous = self.search.read(cx).value();
        self.scan(path, window, cx, move |this, result, window, cx| {
            this.reading = false;
            let composing = this.composing(window, cx);
            let changed = this.address.read(cx).value().as_ref() != address;
            match result {
                Ok(listing) => {
                    if !composing && visit != Visit::Refresh && !previous.is_empty() && this.search.read(cx).value() == previous {
                        this.search.update(cx, |s, cx| s.set_value("", window, cx));
                    }
                    let refresh = visit == Visit::Refresh && listing.path == this.dir.path;
                    let marks = refresh.then(|| this.dir.marks()).unwrap_or_default();
                    let cursor = this.dir.cursor.map(|i| this.dir.entry(i).path.clone());
                    if listing.skipped > 0 { this.issue = Some(format!("{} 个项目读取或监听失败", listing.skipped)); }
                    this.move_columns(&listing.path, this.recursive || !previous.is_empty() || this.dir.query != Default::default(), window);
                    if refresh { this.views.image_revision += 1; }
                    this.recursive = recursive;
                    this.dir.accept(listing, visit, &this.search.read(cx).value());
                    if !composing && !changed && this.edited(cx) { this.reset_address(window, cx); }
                    this.scroll.cancel();
                    if refresh && this.manager.after.is_empty() {
                        this.dir.restore(&marks, cursor.as_deref());
                    } else {
                        let paths = std::mem::take(&mut this.manager.after);
                        if !paths.is_empty() { this.dir.restore(&paths, paths.first().map(|p| p.as_path())); }
                        this.scroll.native().set_offset(Default::default());
                        this.reveal(window);
                    }
                    if !refresh {
                        let mut picker = this.picker.borrow_mut();
                        picker.files.visit(&this.dir.path);
                        this.views.crumbs.scroll_to_item(this.dir.path.ancestors().count().saturating_sub(1) * 2);
                    }
                    this.reveal_column();
                }
                Err(error) if bin && error.kind() == std::io::ErrorKind::NotFound => {
                    this.reset_address(window, cx);
                    this.manager.message = Some("回收站为空".into());
                }
                Err(error) => {
                    if !changed && !composing { this.reset_address(window, cx); }
                    this.issue = Some(format!("无法打开目录 · {error}"));
                }
            }
            if changed && !composing { this.preview_address(window, cx); }
        });
    }

    pub(super) fn rows(&self) -> &Rows {
        self.preview.as_ref().map_or(&self.dir.rows, |p| &p.rows)
    }

    fn preview_address(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.issue = None;
        self.views.enlarged = false;
        cx.notify();
        let input = self.address.read(cx);
        let address = input.value();
        if self.reading || !input.focus_handle(cx).is_focused(window) || address.is_empty() || !self.edited(cx) {
            self.preview = None;
            return;
        }

        self.preview_scroll.cancel();
        self.preview_scroll.native().set_offset(Default::default());
        let parent = self.dir.resolve(completion::parent(&address), &self.home);
        if self.preview.as_ref().is_none_or(|p| p.parent != parent) {
            // Changing parents retires the previous scan, even on a cache hit.
            self.generation += 1;
            let mut preview = Preview::new(parent.clone());
            if parent == self.dir.path && !self.recursive {
                preview.rows.entries = self.dir.rows.entries.clone();
            } else {
                preview.loading = true;
                self.scan(parent, window, cx, |this, result, window, cx| {
                    let Some(p) = &mut this.preview else { return };
                    p.loading = false;
                    match result {
                        Ok(listing) => {
                            p.rows.entries = listing.entries;
                            p.filter(this.dir.hidden);
                            if p.tab_requested && !this.composing(window, cx) { this.complete(window, cx); }
                        }
                        Err(error) => this.issue = Some(format!("无法打开目录 · {error}")),
                    }
                });
            }
            self.preview = Some(preview);
        }
        let p = self.preview.as_mut().unwrap();
        p.address = address.to_string();
        p.tab_requested = false;
        p.filter(self.dir.hidden);
    }

    // Base resolves Input's Tab binding and Root's focus traversal before raw key capture.
    pub(super) fn address_tab(&mut self, _: &gpui_base::input::IndentInline, window: &mut Window, cx: &mut Context<Self>) {
        if self.current() && (self.composing(window, cx) || self.complete(window, cx)) {
            window.prevent_default();
            cx.stop_propagation();
        }
    }

    fn complete(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(p) = &mut self.preview else { return false };
        let input = self.address.read(cx);
        if !input.focus_handle(cx).is_focused(window) || input.value().as_ref() != p.address
            || !input.selected_range().is_empty() || input.cursor() != p.address.len() { return false; }
        let Some(value) = p.suggestion() else {
            p.tab_requested = p.loading;
            return p.loading;
        };
        if value == p.address { return false; }
        self.fill_address(value, window, cx);
        true
    }

    fn fill_address(&self, value: String, window: &mut Window, cx: &mut Context<Self>) {
        self.address.update(cx, |s, cx| {
            s.focus(window, cx);
            s.select_all(window, cx);
            s.replace(value, window, cx);
        });
    }

    pub(super) fn current(&self) -> bool { self.picker.borrow().pending().is_some_and(|(id, _)| id == self.id) }

    pub(super) fn edit_address(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.views.enlarged = false;
        self.address.update(cx, |s, cx| { s.focus(window, cx); s.select_all(window, cx); });
        cx.notify();
    }

    fn reset_address(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.preview = None;
        self.issue = None;
        let value = display_address(&self.dir.path);
        self.address.update(cx, |s, cx| s.set_value(value, window, cx));
    }

    pub(super) fn edited(&self, cx: &App) -> bool {
        self.address.read(cx).value().as_ref() != display_address(&self.dir.path)
    }

    pub(super) fn composing(&self, window: &mut Window, cx: &mut App) -> bool {
        let marked = |field: &Entity<InputState>| field.update(cx, |s, cx| s.marked_text_range(window, cx).is_some());
        if let Some(sheet) = &self.manager.sheet { sheet.fields.iter().map(|(_, field)| field).any(marked) }
        else if let Some(edit) = &self.editor { edit.fields().into_iter().any(marked) }
        else { [&self.search, &self.address].into_iter().any(marked) }
    }

    fn finish(&self, outcome: PickerOutcome, window: &mut Window, cx: &mut Context<Self>) {
        if !self.current() { return; }
        if let Some(focus) = &self.prior { window.focus(focus, cx); } else { window.blur(cx); }
        let mut picker = self.picker.borrow_mut();
        if let PickerOutcome::Selected(paths) = &outcome {
            picker.last_directory = if self.dir.mode == Mode::Directory { paths.first().cloned() } else { Some(self.dir.path.clone()) };
        }
        let separate = picker.child == Some(window.window_handle());
        picker.resolve(self.id, outcome);
        if separate { window.remove_window(); } else { window.refresh(); }
        cx.notify();
    }

    pub(super) fn open_folder(&self) -> Option<usize> {
        self.dir.cursor.filter(|&i| self.dir.mode != Mode::Directory && !self.dir.has_choice() && self.dir.entry(i).folder)
    }

    pub(super) fn place_path(&self, action: Action) -> Option<&Path> {
        match action {
            Action::Home => Some(&self.home),
            Action::Project => self.project.as_deref(),
            Action::Root => Some(root_path(&self.dir.path, &self.home)),
            _ => None,
        }
    }

    pub(super) fn action(&mut self, action: Action, window: &mut Window, cx: &mut Context<Self>) {
        use Action::*;
        if !self.current() || self.composing(window, cx) { return; }
        let (path, visit) = match action {
            Cancel => return self.finish(PickerOutcome::Cancelled, window, cx),
            ListView => return self.switch_view(View::List, window, cx),
            GridView => return self.switch_view(View::Grid, window, cx),
            ColumnView => return self.switch_view(View::Columns, window, cx),
            Details => return self.switch_view(View::Details, window, cx),
            Filters => return self.command(Cmd::Filters, window, cx),
            Manage => return self.menu(self.dir.marks(), window, cx),
            Smaller | Larger => return self.zoom_view(if matches!(action, Smaller) { -1 } else { 1 }, window, cx),
            Zoom => {
                if self.image_path().is_some() && !self.edited(cx) && !self.reading {
                    self.views.enlarged = !self.views.enlarged;
                    window.focus(&self.list, cx);
                    self.reveal_column();
                    cx.notify();
                }
                return;
            }
            Confirm => {
                if self.reading || self.edited(cx) { return; }
                if let Some(i) = self.open_folder() { self.activate(i, window, cx); }
                else if self.dir.choice().is_some() { self.finish(PickerOutcome::Selected(self.dir.paths()), window, cx); }
                return;
            }
            Hidden => {
                self.dir.hidden = !self.dir.hidden;
                for parent in &mut self.views.parents {
                    parent.rows.filter(self.dir.hidden, |e| e.path.parent() == Some(&parent.path));
                }
                self.filter(cx);
                if self.preview.is_some() { self.preview_address(window, cx); }
                else { window.focus(&self.list, cx); }
                return;
            }
            Bookmark => return self.edit_favorite(self.dir.path.clone(), window, cx),
            Go => {
                let chosen = self.preview.as_ref().and_then(|p| p.cursor.map(|i| p.rows.entry(i).path.clone()));
                (Some(chosen.unwrap_or_else(|| self.dir.resolve(&self.address.read(cx).value(), &self.home))), Visit::Open)
            }
            Back => (self.dir.back.last().cloned(), Visit::Back),
            Forward => (self.dir.forward.last().cloned(), Visit::Forward),
            Up => (self.dir.path.parent().map(PathBuf::from), Visit::Open),
            Home | Project | Root => (self.place_path(action).map(PathBuf::from), Visit::Open),
            Refresh => (Some(self.dir.path.clone()).filter(|p| !p.as_os_str().is_empty()), Visit::Refresh),
        };
        if let Some(path) = path {
            window.focus(&self.list, cx);
            self.visit(path, visit, window, cx);
        }
    }

    fn activate(&mut self, row: usize, window: &mut Window, cx: &mut Context<Self>) {
        let entry = self.dir.entry(row);
        if self.dir.mode == Mode::Directory && !entry.folder {
            self.quick_look(entry.path.clone(), window, cx);
        } else if entry.folder {
            let path = entry.path.clone();
            window.focus(&self.list, cx);
            self.visit(path, Visit::Open, window, cx);
        } else {
            if !self.dir.selected(row) { self.dir.pick(row, false, false); }
            self.action(Action::Confirm, window, cx);
        }
    }

    pub(super) fn click(&mut self, parent: Option<usize>, row: usize, event: &gpui::ClickEvent, window: &mut Window, cx: &mut Context<Self>) {
        if !self.current() || !crate::controls::primary_activation(event) || self.composing(window, cx) { return; }
        if self.reading {
            if self.views.mode != View::Columns { return; }
            // A second click can select a file in the still-visible column.
            // The pending folder read must not replace that selection.
            self.generation += 1;
            self.reading = false;
        }
        cx.stop_propagation();
        if let Some(p) = &self.preview {
            self.fill_address(p.candidate(row), window, cx);
            return;
        }
        window.focus(&self.list, cx);
        if self.edited(cx) { self.reset_address(window, cx); }
        if let Some(index) = parent {
            let path = self.views.parents[index].rows.entry(row).path.clone();
            self.visit(path, Visit::Open, window, cx);
            return;
        }
        let m = event.modifiers();
        if !m.modified() && (event.click_count() == 2 || self.views.mode == View::Columns && self.dir.entry(row).folder) {
            self.activate(row, window, cx);
        } else {
            self.dir.pick(row, m.control || m.platform, m.shift);
            self.reveal_column();
            cx.notify();
        }
    }

    pub(super) fn reveal(&self, window: &Window) {
        let (row, scroll) = match &self.preview {
            Some(p) => (p.highlighted(), &self.preview_scroll),
            None => (self.dir.cursor, &self.scroll),
        };
        let Some(row) = row else { return };
        if self.preview.is_none() && !self.dir.rows.sections.is_empty() {
            self.gestures.reveal.set(Some(row));
            return;
        }
        let (columns, pitch) = self.metrics(window);
        Self::reveal_row(scroll, row / columns, pitch);
    }

    pub(super) fn reveal_row(scroll: &SmoothScrollHandle, row: usize, pitch: f32) {
        let handle = scroll.native();
        let top = row as f32 * pitch;
        let height = handle.bounds().size.height.as_f32();
        let target = (-handle.offset().y.as_f32()).clamp((top + pitch - height).min(top), top);
        scroll.cancel();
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
        if let Some((task, _)) = &self.manager.running {
            if k == "escape" && plain { task.cancel(); }
        } else if let Some(sheet) = &self.manager.sheet {
            if plain && k == "escape" { self.dismiss(window, cx); }
            else if k == "enter" && !sheet.fields.is_empty() && sheet.submit.is_some()
                && (command || plain && sheet.fields.iter().any(|(_,f)| f.focus_handle(cx).is_focused(window))) {
                if !event.is_held { self.command(Cmd::Apply, window, cx); }
            } else { return; }
        } else if self.quick.is_some() {
            if !plain || !self.quick_key(k, event.is_held, window, cx) { return; }
        } else if let Some(editor) = &self.editor {
            let action = match k {
                "escape" if plain => EditAction::Cancel,
                "enter" if command || plain && editor.fields().iter().any(|f| f.focus_handle(cx).is_focused(window)) => EditAction::Save,
                _ => return,
            };
            if !event.is_held { self.finish_favorite(action, window, cx); }
        } else if list && !self.reading && self.management_key(event, window, cx) {
        } else if command && list && k == "d" && !self.dir.path.as_os_str().is_empty() {
            if !event.is_held { self.action(Bookmark, window, cx); }
        } else if command && list && matches!(k, "1" | "2" | "3" | "4") {
            self.action(match k { "1" => ListView, "2" => GridView, "3" => ColumnView, _ => Details }, window, cx);
        } else if plain && k == "f3" {
            if !event.is_held { self.action(Zoom, window, cx); }
        } else if plain && k == "escape" {
            if !event.is_held {
                if self.views.enlarged { self.action(Zoom, window, cx); }
                else if address {
                    self.reset_address(window, cx);
                    window.focus(&self.list, cx);
                } else { self.action(Cancel, window, cx); }
            }
        } else if plain && address && matches!(k, "up" | "down") {
            let Some(p) = self.preview.as_mut().filter(|p| p.rows.len() > 0) else { return };
            p.step(k == "up");
            self.reveal(window);
        } else if command && matches!(k, "l" | "f") {
            if k == "l" { self.edit_address(window, cx); }
            else {
                self.views.enlarged = false;
                self.search.update(cx, |s, cx| { s.focus(window, cx); s.select_all(window, cx); });
            }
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
        } else if self.views.enlarged && k != "enter" {
            return;
        } else if list && plain && self.views.mode == View::Columns && matches!(k, "left" | "right") {
            if k == "left" { self.action(Up, window, cx); }
            else if let Some(row) = self.dir.cursor.filter(|&i| self.dir.entry(i).folder) {
                self.activate(row, window, cx);
            }
        } else if command && k == "a" && list {
            self.dir.select_all();
        } else if plain && k == "enter" {
            if !event.is_held {
                if self.dir.mode == Mode::Files && self.dir.has_choice() { self.action(Confirm, window, cx); }
                else if let Some(row) = self.dir.cursor { self.activate(row, window, cx); }
                else { self.action(Confirm, window, cx); }
            }
        } else if list && command && k == "space" {
            if let Some(i) = self.dir.cursor && !event.is_held { self.dir.pick(i, true, false); }
        } else if !m.alt && (list || matches!(k, "up" | "down")) && self.dir.len() > 0 {
            let last = self.dir.len() - 1;
            let at = self.dir.cursor;
            let (columns, pitch) = self.metrics(window);
            let n = (self.scroll.native().bounds().size.height.as_f32() / pitch).max(1.) as usize * columns;
            let row = match k {
                "home" => 0, "end" => last,
                "left" if self.views.mode == View::Grid => at.map_or(last, |i| i.saturating_sub(1)),
                "right" if self.views.mode == View::Grid => at.map_or(0, |i| (i + 1).min(last)),
                "up" => at.map_or(last, |i| i.saturating_sub(columns)),
                "down" => at.map_or(0, |i| (i + columns).min(last)),
                "pageup" => at.unwrap_or(0).saturating_sub(n),
                "pagedown" => (at.unwrap_or(0) + n).min(last),
                _ => return,
            };
            if self.edited(cx) { self.reset_address(window, cx); }
            if m.control || m.platform { self.dir.cursor = Some(row); }
            else { self.dir.pick(row, false, m.shift); }
            self.reveal(window);
            self.reveal_column();
        } else { return; }
        window.prevent_default();
        cx.stop_propagation();
        cx.notify();
    }
}
