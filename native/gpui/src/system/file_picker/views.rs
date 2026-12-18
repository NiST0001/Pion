//! Presentation state. The rightmost column always uses the ordinary Directory.
use pion_native_dev::scroll::SmoothViewport;
use super::{browser::{Browser, GAP, HEIGHT}, directory::Rows, panel::name};
use crate::controls::{RowGrid, SmoothScrollHandle};
use gpui::{Context, ScrollHandle, Window, div, prelude::*, px, rgb};
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum View { #[default] List, Grid, Columns, Details }

pub(super) struct Column {
    pub path: PathBuf,
    pub rows: Rows,
    pub watch: Option<oneiron_files::watch::Watch>,
    pub scroll: SmoothScrollHandle,
}

#[derive(Default)]
pub(super) struct Views {
    pub mode: View,
    pub parents: Vec<Column>,
    pub strip: ScrollHandle,
    pub crumbs: ScrollHandle,
    pub scale: i8,
    pub enlarged: bool,
    pub image_revision: u64,
    grid: Option<RowGrid>,
}

impl Views {
    pub fn new(mode: View) -> Self { Self { mode, ..Self::default() } }
    pub fn factor(&self) -> f32 { 1. + self.scale as f32 * 0.125 }
}

impl Browser {
    pub(super) fn zoom_view(&mut self, delta: i8, window: &mut Window, cx: &mut Context<Self>) {
        self.views.scale = if delta == 0 { 0 } else { (self.views.scale + delta).clamp(-2, 6) };
        self.picker.borrow_mut().scale = self.views.scale;
        self.switch_view(self.views.mode, window, cx);
    }

    pub(super) fn switch_view(&mut self, mode: View, window: &mut Window, cx: &mut Context<Self>) {
        self.picker.borrow_mut().view = mode;
        self.views.enlarged = false;
        self.views.mode = mode;
        self.views.grid = None;
        self.gestures.reset();
        self.scroll.cancel();
        if self.preview.is_none() {
            window.focus(&self.list, cx);
            self.reveal(window);
            self.reveal_column();
        }
        cx.notify();
    }

    pub(super) fn measure_grid(&mut self, grid: RowGrid, window: &mut Window) {
        let changed = self.views.grid.is_none_or(|old| old.columns != grid.columns || old.bounds(0).size != grid.bounds(0).size);
        self.views.grid = Some(grid);
        if changed {
            let offset = self.scroll.native().offset();
            self.reveal(window);
            if self.scroll.native().offset() != offset { window.request_animation_frame(); }
        }
    }

    pub(super) fn metrics(&self, window: &Window) -> (usize, f32) {
        if self.preview.is_none() && self.views.mode == View::Grid && let Some(grid) = self.views.grid {
            return (grid.columns, (grid.bounds(grid.columns).top() - grid.bounds(0).top()).as_f32());
        }
        (1, Self::list_pitch(window, if self.preview.is_some() { 1. } else { self.views.factor() }))
    }

    fn list_pitch(window: &Window, zoom: f32) -> f32 {
        let scale = window.scale_factor();
        ((HEIGHT * zoom * scale - 0.5).ceil() + (GAP * scale - 0.5).ceil()) / scale
    }

    // Keep only ancestors from successful visits. A jump to a sibling replaces
    // the branch to its right; it never requires rescanning the path from root.
    pub(super) fn move_columns(&mut self, path: &Path, filtered: bool, window: &Window) {
        let zoom = self.views.factor();
        let parents = &mut self.views.parents;
        if path == self.dir.path { return; }
        if path.parent() == Some(&self.dir.path) {
            self.scroll.cancel();
            let mut rows = std::mem::take(&mut self.dir.rows);
            if filtered { rows.filter(self.dir.hidden, |e| e.path.parent() == Some(&self.dir.path)); }
            if let Some(row) = rows.find(path) {
                Self::reveal_row(&self.scroll, row, Self::list_pitch(window, zoom));
            }
            parents.push(Column { path: self.dir.path.clone(), rows, watch: self.dir.watch.take(),
                scroll: std::mem::take(&mut self.scroll) });
        } else if let Some(i) = parents.iter().position(|p| p.path == path) {
            self.scroll = parents[i].scroll.clone();
            parents.truncate(i);
        } else {
            let keep = parents.iter().position(|p| Some(p.path.as_path()) == path.parent()).map_or(0, |i| i + 1);
            parents.truncate(keep);
        }
    }

    pub(super) fn reveal_column(&self) {
        if self.views.mode == View::Columns {
            // The wheel listener precedes the columns so nested lists get first offer.
            self.views.strip.scroll_to_item(1 + self.views.parents.len() + usize::from(self.image_path().is_some()));
        }
    }

    pub(super) fn column_path(&self, index: usize) -> &Path {
        self.views.parents.get(index).map_or(&self.dir.path, |column| &column.path)
    }

    pub(super) fn columns(&self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let depth = self.views.parents.len();
        let mut strip = div().id("file-columns").flex().flex_1().min_w_0().min_h_0()
            .smooth_x(window, cx, Some(&self.views.strip)).gap(px(6.));
        for index in 0..=depth {
            let active = index == depth;
            let path = self.column_path(index);
            let label = name(path);
            let header = div().w_full().flex_none().truncate().px_2().text_size(px(15.)).line_height(px(28.))
                .text_color(rgb(if active { self.palette.selection_ink() } else { self.palette.colors().text }))
                .child(label);
            strip = strip.child(div().id(("file-column", index)).flex().flex_col().h_full().min_h_0()
                .w(px(224.)).max_w_full().flex_none().gap_1()
                .when(!active, |d| d.pr_1().border_r_1().border_color(rgb(self.palette.colors().border)))
                .child(header).child(self.listing((!active).then_some(index), window, cx)));
        }
        if let Some(path) = self.image_path() {
            strip = strip.child(div().w(px(250.)).max_w_full().h_full().flex_none().child(self.picture(path, false, window, cx)));
        }
        strip
    }
}
