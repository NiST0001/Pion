//! The same measured grid drives hit tests, keyboard reveal and the marquee.
use super::{browser::Browser, directory::{Entry, Mode, Visit}};
use crate::controls::RowGrid;
use gpui::{AnyElement, Bounds, Context, Div, ExternalDragPayload, ExternalPaths, FileDragPaths, MouseButton,
    MouseMoveEvent, MouseUpEvent, Pixels, Point, ScrollEvent, Stateful, Window, canvas, fill, point, prelude::*, px, rgb};
use gpui_base::Button;
use oneiron_files::transfer::Batch;
use std::{cell::{Cell, OnceCell}, collections::BTreeSet, path::PathBuf, time::Duration};

struct Band { start: usize, len: usize, grid: RowGrid }
struct Marquee { start: Point<Pixels>, end: Point<Pixels>, keep: BTreeSet<usize> }
impl Marquee {
    fn bounds(&self) -> Bounds<Pixels> {
        let (a,b) = (self.start,self.end);
        Bounds::from_corners(point(a.x.min(b.x), a.y.min(b.y)), point(a.x.max(b.x) + px(1.), a.y.max(b.y) + px(1.)))
    }
}

#[derive(Default)]
pub(super) struct Gestures {
    bands: Vec<Band>, drag: Option<Marquee>, pub reveal: Cell<Option<usize>>,
}
impl Gestures {
    pub fn reset(&mut self) { *self = Self::default(); }
    pub fn selecting(&self) -> bool { self.drag.is_some() }
    pub fn begin_frame(&mut self) { self.bands.clear(); }
    fn intersect(&self, rect: Bounds<Pixels>) -> impl Iterator<Item = usize> + '_ {
        self.bands.iter().flat_map(move |band| {
            let grid = band.grid;
            let rows = band.len.div_ceil(grid.columns);
            let first = grid.nearest(rect.origin, band.len).unwrap_or(0) / grid.columns;
            let last = grid.nearest(rect.bottom_right(), band.len).unwrap_or(0) / grid.columns;
            let range = first * grid.columns..((last + 1).min(rows) * grid.columns).min(band.len);
            range.filter(move |&i| grid.bounds(i).intersects(&rect)).map(|i| i + band.start)
        })
    }
}

struct FileDrag { files: OnceCell<Vec<(PathBuf, bool)>> }
pub(super) struct DragLabel(pub String);
impl Render for DragLabel {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        gpui::div().max_w(px(300.)).truncate().text_size(px(17.)).text_color(rgb(0xffffff)).child(self.0.clone())
    }
}
impl Browser {
    pub(super) fn measure_band(&mut self, first: usize, len: usize, grid: RowGrid, window: &mut Window) {
        self.gestures.bands.push(Band { start: first, len, grid });
        if let Some(row) = self.gestures.reveal.get().filter(|row| (first..first+len).contains(row)) {
            self.gestures.reveal.set(None);
            let handle = self.scroll.native();
            let visible = handle.bounds();
            let cell = grid.bounds(row - first);
            let shift = (visible.top() - cell.top()).max(px(0.)) + (visible.bottom() - cell.bottom()).min(px(0.));
            if shift != px(0.) { handle.set_offset(handle.offset() + point(px(0.),shift)); window.request_animation_frame(); }
        }
    }

    pub(super) fn drag_item(&self, button: Button, entry: &Entry, parent: Option<usize>, row: usize, cx: &mut Context<Self>) -> Button {
        let path = entry.path.clone();
        let folder = entry.folder;
        let owner = cx.weak_entity();
        let button = button.on_drag(FileDrag { files: OnceCell::new() }, move |drag, _, _, cx| {
            let files = drag.files.get_or_init(|| {
                if let Some(owner) = owner.upgrade() {
                    let this = owner.read(cx);
                    if parent.is_none() && this.dir.selected(row) {
                        return this.dir.marked_rows().map(|i| {
                            let e = this.dir.entry(i); (e.path.clone(), e.folder)
                        }).collect();
                    }
                }
                vec![(path.clone(), folder)]
            });
            cx.new(|_| DragLabel(if files.len() == 1 { super::panel::name(&files[0].0) } else { format!("{} 项", files.len()) }))
        }).external_drag_payload::<FileDrag>(|drag, _, _| {
            Some(ExternalDragPayload::Files(FileDragPaths::new(drag.files.get()?.iter().cloned())))
        });
        if folder { self.drop_target(button, entry.path.clone(), cx) } else { button }
    }

    pub(super) fn bookmark_drop<E: InteractiveElement>(&self, element: E, cx: &mut Context<Self>) -> E {
        element.on_drop(cx.listener(|this, drag: &FileDrag, window, cx| {
            if let Some([(path, true)]) = drag.files.get().map(Vec::as_slice) { this.edit_favorite(path.clone(), window, cx); }
            else { this.issue = Some("请拖入一个文件夹".into()); cx.notify(); }
        }))
    }

    pub(super) fn drop_target<E: InteractiveElement>(&self, element: E, target: PathBuf, cx: &mut Context<Self>) -> E {
        let external = target.clone();
        element.on_drop(cx.listener(move |this, drag: &FileDrag, window, cx| {
            cx.stop_propagation();
            if let Some(files) = drag.files.get() {
                let sources = files.iter().map(|(path, _)| path.clone()).collect::<Vec<_>>();
                let mods = window.modifiers();
                let copy = mods.control || cfg!(target_os = "macos") && mods.alt;
                this.drop_files(&sources, &target, !copy, window, cx);
            }
        })).on_drop(cx.listener(move |this, files: &ExternalPaths, window, cx| {
            cx.stop_propagation();
            this.drop_files(files.paths(), &external, window.modifiers().shift, window, cx);
        }))
    }

    fn drop_files(&mut self, paths: &[PathBuf], target: &std::path::Path, cut: bool, window: &mut Window, cx: &mut Context<Self>) {
        if !self.current() || self.reading || self.composing(window, cx) || target.as_os_str().is_empty() { return; }
        self.start_batch(Batch::transfer(paths, target, cut), window, cx);
    }

    pub(super) fn viewport_gestures(&self, viewport: Stateful<Div>, cx: &mut Context<Self>) -> Stateful<Div> {
        self.drop_target(viewport, self.dir.path.clone(), cx)
            .on_mouse_down(MouseButton::Left, cx.listener(|this, e: &gpui::MouseDownEvent, window, cx| {
                if this.reading || this.composing(window, cx) { return; }
                let point = Bounds::from_corners(e.position, e.position + point(px(1.),px(1.)));
                if this.gestures.intersect(point).next().is_some() { return; }
                window.focus(&this.list, cx);
                this.scroll.cancel();
                let keep = if e.modifiers.control || e.modifiers.platform || e.modifiers.shift {
                    this.dir.marked_rows().collect()
                } else { BTreeSet::new() };
                this.dir.mark(keep.iter().copied());
                this.gestures.drag = Some(Marquee { start: e.position, end: e.position, keep });
                cx.notify();
            }))
    }

    pub(super) fn marquee(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.preview.is_some() || self.views.enlarged { return None; }
        let bounds = self.scroll.native().bounds();
        let rect = self.gestures.drag.as_ref().map(|m| m.bounds().intersect(&bounds));
        let active = rect.is_some();
        let ink = self.palette.selection_ink();
        let view = cx.weak_entity();
        let scroll = self.scroll.native();
        Some(canvas(|_,_,_| (), move |_,_,window,_| {
            if let Some(rect) = rect {
                window.paint_quad(fill(rect, rgb(ink).opacity(0.18)));
                window.paint_quad(gpui::outline(rect, rgb(ink), gpui::BorderStyle::Solid));
            }
            let owner = view.clone();
            window.on_mouse_event(move |e: &ScrollEvent, phase, window, cx| {
                if phase.capture() && e.modifiers.control && scroll.bounds().contains(&e.position) {
                    let dy = e.delta.pixel_delta(px(16.)).y;
                    if dy != px(0.) { let _ = owner.update(cx, |this, cx| this.zoom_view(if dy > px(0.) { 1 } else { -1 }, window, cx)); }
                    cx.stop_propagation();
                }
            });
            if !active { return; }
            let owner = view.clone();
            window.on_mouse_event(move |e: &MouseMoveEvent, phase, _, cx| {
                if !phase.capture() { return; }
                let _ = owner.update(cx, |this, cx| {
                    if e.pressed_button == Some(MouseButton::Left) { this.box_select(e.position); }
                    else { this.gestures.drag = None; }
                    cx.notify();
                });
            });
            window.on_mouse_event(move |e: &MouseUpEvent, phase, _, cx| {
                if phase.capture() && e.button == MouseButton::Left {
                    let _ = view.update(cx, |this, cx| {
                        this.box_select(e.position);
                        this.gestures.drag = None;
                        cx.notify();
                    });
                }
            });
        }).absolute().size_full().into_any_element())
    }

    fn box_select(&mut self, at: Point<Pixels>) {
        let Some(drag) = &mut self.gestures.drag else { return };
        drag.end = at;
        let rect = drag.bounds().intersect(&self.scroll.native().bounds());
        let mut next = drag.keep.clone();
        next.extend(self.gestures.intersect(rect));
        if self.dir.mode == Mode::Files { self.dir.mark(next); }
        else { self.dir.mark(next.last().copied()); }
    }

    pub(super) fn check_changes(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.reading || self.manager.running.is_some() || self.manager.sheet.is_some()
            || self.editor.is_some() || self.quick.is_some() || self.views.enlarged || self.gestures.selecting()
            || self.edited(cx) || self.composing(window, cx) || cx.has_active_drag() { return; }
        if self.views.mode == super::views::View::Columns {
            for i in 0..self.views.parents.len() {
                let parent = &mut self.views.parents[i];
                if !parent.watch.as_ref().is_some_and(|w| w.changed()) { continue; }
                let path = parent.path.clone();
                let watch = parent.watch.take();
                let mode = self.dir.mode;
                self.background(window, cx, move || {
                    let result = super::directory::scan(path.clone(), mode);
                    (path, watch, result)
                }, move |this, (path, watch, result), _, _| {
                    let Some(col) = this.views.parents.get_mut(i).filter(|c| c.path == path && c.watch.is_none()) else { return };
                    col.watch = watch;
                    if let Ok(list) = result {
                        col.rows.entries = list.entries;
                        col.rows.filter(this.dir.hidden, |_| true);
                    }
                });
            }
        }
        if self.dir.watch.as_ref().is_some_and(|w| w.changed()) {
            self.visit(self.dir.path.clone(), Visit::Refresh, window, cx);
        }
    }

    pub(super) fn watch_changes(&self, window: &mut Window, cx: &mut Context<Self>) {
        cx.spawn_in(window, async move |owner, cx| {
            loop {
                cx.background_executor().timer(Duration::from_millis(350)).await;
                let alive = owner.update_in(cx, |this, window, cx| {
                    if !this.current() { return false; }
                    this.check_changes(window, cx);
                    true
                });
                if !alive.unwrap_or(false) { break; }
            }
        }).detach();
    }
}
