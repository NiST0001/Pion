//! A measured row drop either reorders siblings or selects a folder for the move dialog.
use std::{collections::HashMap, rc::Rc, time::Instant};
use pion_ui::animation::ScalarTransition;
use gpui::{Bounds, Context, DispatchPhase, MouseButton, MouseExitEvent, MouseMoveEvent, MouseUpEvent,
    Pixels, Point, Window, canvas, fill, point, prelude::*, px, rgb, size};
use crate::{theme::{SIGNAL_ORANGE, WHITE}, topbar::{HOLD, SLOP_SQUARED}};
use super::{SidebarView, organizer::FolderTarget, session_list::row_band::RowPlan, tree::{Reorder, Row, Siblings}};

#[derive(Clone, Eq, Hash, PartialEq)]
enum Identity { Group(super::tree::NodeKey), Session(super::tree::SessionKey), Child(Rc<crate::child_sessions::Key>) }

#[derive(Default)]
pub(super) struct Sorting {
    pub(super) enabled: bool,
    positions: HashMap<Identity, ScalarTransition>,
    frame: HashMap<Identity, ScalarTransition>,
}

impl Sorting {
    // Disclosure already animates every downstream slot. Never ease a second
    // time from the old top, including on the final frame of a collapse.
    pub(super) fn follow_fold(&mut self) {
        self.positions.clear();
        self.frame.clear();
    }

    pub(super) fn begin_frame(&mut self) {
        std::mem::swap(&mut self.positions, &mut self.frame);
        self.frame.clear();
    }

    fn offset(&mut self, row: &Row, top: f32, now: f64, drag: Option<f32>) -> (f32, bool) {
        let id = match row {
            Row::Group { key, .. } => Identity::Group(key.clone()),
            Row::Session { key, .. } => Identity::Session(key.clone()),
            Row::Child { label, .. } => Identity::Child(label.key.clone()),
        };
        let mut motion = self.positions.remove(&id).unwrap_or_else(|| ScalarTransition::new(top));
        if let Some(delta) = drag { motion = ScalarTransition::new(top + delta); }
        else { motion.retarget(now, top, 0.22); }
        let offset = motion.sample(now) - top;
        let active = motion.active(now);
        self.frame.insert(id, motion);
        (offset, active)
    }
}
pub(super) struct Hold {
    pub(super) start: Instant,
    plan: Rc<RowPlan>,
    pointer: Point<Pixels>,
    group: Option<Siblings>,
    faces: Vec<(Row, Bounds<Pixels>)>,
}

enum Landing { Order(usize), Folder(FolderTarget) }

impl Hold {
    fn landing(&self, pointer: Point<Pixels>) -> Option<(Landing, Bounds<Pixels>)> {
        let (row, face) = self.faces.iter().find(|(_, face)| face.contains(&pointer))?;
        let group = self.group.as_ref()?;
        let h = px(2.).min(face.size.height);
        let offset = pointer.y - face.center().y;
        if offset.abs() < face.size.height * 0.2 && let Some(target) = group.folder_destination(row) {
            // A short underline marks the folder itself. Full lines mark insertion slots.
            let w = face.size.width * 0.6;
            let line = Bounds::new(point(face.center().x - w * 0.5, face.bottom() - h), size(w, h));
            return Some((Landing::Folder(target), line));
        }
        let after = offset >= px(0.);
        let to = group.destination(row, after)?;
        let y = if after { face.bottom() - h } else { face.top() };
        Some((Landing::Order(to), Bounds::new(point(face.left(), y), size(face.size.width, h))))
    }
}

impl SidebarView {
    pub(super) fn set_sorting(&mut self, enabled: bool, cx: &mut Context<Self>) {
        if enabled { self.tree.set_sort(super::tree::SessionSort::Manual); }
        self.sorting = Sorting { enabled, ..Default::default() };
        self.cancel_row_hold(cx);
        cx.notify();
    }

    pub(crate) fn exit_sorting(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.sorting.enabled || self.row_menu_open() { return false; }
        self.set_sorting(false, cx);
        true
    }

    pub(super) fn can_sort(&self, row: &Row) -> bool {
        self.project.query.is_empty() && !self.tree.status_filter_active()
            && (self.tree.draggable(row) || self.tree.is_backend() && matches!(row, Row::Session { .. }))
    }

    pub(super) fn begin_row_hold(&mut self, window: &Window, cx: &mut Context<Self>) {
        self.row_drag = None;
        let Some((row, pointer)) = &self.row_press else { return; };
        if !self.can_sort(row) { return; }
        self.row_drag = Some(Hold { start: Instant::now(), plan: self.tree.row_plan("", window.scale_factor()),
            pointer: *pointer, group: None, faces: Vec::new() });
        self.session_scroll.cancel();
        cx.notify();
    }

    pub(super) fn sort_offset(&mut self, row: &Row, top: f32) -> (f32, bool) {
        if !self.sorting.enabled || self.reduced || self.forced_colors { return (0., false); }
        let drag = self.row_drag.as_ref().filter(|h| h.group.is_some()).and_then(|h| {
            let (source, origin) = self.row_press.as_ref()?;
            source.same_target(row).then(|| f32::from(h.pointer.y - origin.y))
        });
        let (offset, moving) = self.sorting.offset(row, top, self.now, drag);
        if moving { self.shared.borrow_mut().session_hover_tick = true; }
        (offset, drag.is_some())
    }

    pub(super) fn dragging_row(&self, row: &Row) -> bool {
        self.row_drag.as_ref().is_some_and(|hold| hold.group.is_some())
            && self.row_press.as_ref().is_some_and(|(source, _)| source.same_target(row))
    }

    pub(super) fn measure_drag_row(&mut self, row: &Row, visible: Bounds<Pixels>, _: &Window) -> bool {
        let source = self.row_press.as_ref().is_some_and(|(r, _)| r.same_target(row));
        if let Some(hold) = &mut self.row_drag && !source { hold.faces.push((row.clone(), visible)); }
        // Sorting alone stays still. Only the live source gets a static fallback;
        // its regular card corners supply the animated signal when lights are on.
        self.dragging_row(row) && !self.session_marks_blocked
            && (self.forced_colors || !self.ui_lights)
    }

    pub(super) fn sort_pulse(&self) -> f32 {
        if self.running && !self.reduced { self.shared.borrow_mut().session_hover_tick = true; }
        drag_pulse(self.now, self.reduced)
    }

    fn cancel_row_hold(&mut self, cx: &mut Context<Self>) {
        if self.row_drag.take().is_some() {
            self.row_press = None;
            cx.notify();
        }
    }

    fn row_drag_move(&mut self, event: &MouseMoveEvent, _: &mut Window, cx: &mut Context<Self>) {
        let Some(hold) = &mut self.row_drag else { return; };
        let Some((_, origin)) = &self.row_press else { return; };
        let delta = event.position - *origin;
        let moved = f32::from(delta.x).powi(2) + f32::from(delta.y).powi(2) > SLOP_SQUARED;
        if event.pressed_button != Some(MouseButton::Left) {
            // Some platforms send a stationary unpressed motion immediately before click.
            if moved || hold.group.is_some() { self.cancel_row_hold(cx); }
            else { self.row_drag = None; }
        } else if moved && hold.start.elapsed() < HOLD {
            self.cancel_row_hold(cx);
        } else if hold.pointer != event.position {
            hold.pointer = event.position;
            cx.notify();
        }
    }

    fn row_drag_up(&mut self, event: &MouseUpEvent, window: &mut Window, cx: &mut Context<Self>) {
        if event.button != MouseButton::Left { return; }
        let Some(mut hold) = self.row_drag.take() else { return; };
        cx.notify();
        if hold.start.elapsed() < HOLD { return; }
        let Some((source, _)) = self.row_press.take() else { return; };
        if !self.can_sort(&source) || !self.row_activation_allowed(window, cx) { return; }
        if !self.session_order_manual() { self.set_sorting(true, cx); return; }
        self.sorting.enabled = true;
        if hold.group.is_none() { hold.group = Siblings::capture(&self.tree, &hold.plan, &source); }
        let Some((landing, _)) = hold.landing(event.position) else { return; };
        let Some(group) = hold.group else { return; };
        let current = self.tree.row_plan("", window.scale_factor());
        if !Rc::ptr_eq(&current, &hold.plan) && !group.current(&self.tree, &current) { return; }
        match landing {
            Landing::Folder(target) => self.move_dropped_session(&source, target, cx),
            Landing::Order(to) => match self.tree.reorder(group, to) {
                Some(Reorder::Organizer(patch)) => cx.emit(patch),
                Some(Reorder::Layout) => self.save_sidebar_layout(cx),
                None => return,
            },
        }
        window.refresh();
    }

    pub(super) fn drag_layer(&mut self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        if self.row_drag.is_some() && !self.row_press.as_ref().is_some_and(|(row, _)| self.can_sort(row)) {
            self.cancel_row_hold(cx);
        }
        if !self.session_order_manual() && self.row_drag.as_ref().is_some_and(|h| h.start.elapsed() >= HOLD) {
            self.set_sorting(true, cx);
        }
        if let (Some(hold), Some((row, _))) = (&mut self.row_drag, &self.row_press) {
            hold.faces.clear();
            if hold.start.elapsed() < HOLD {
                let owner = cx.entity().downgrade();
                window.on_next_frame(move |_, cx| { let _ = owner.update(cx, |_, cx| cx.notify()); });
            } else if hold.group.is_none() {
                self.sorting.enabled = true;
                hold.group = Siblings::capture(&self.tree, &hold.plan, row);
            }
        }
        let owner = cx.entity();
        let motion = cx.listener(Self::row_drag_move);
        let release = cx.listener(Self::row_drag_up);
        let exit = cx.listener(|view, _: &MouseExitEvent, _, cx| view.cancel_row_hold(cx));
        let lamps = owner.clone();
        canvas(move |_, window, cx| {
            let view = lamps.read(cx);
            let hold = view.row_drag.as_ref()?;
            let (_, line) = hold.landing(hold.pointer)?;
            if view.forced_colors || !view.ui_lights { return Some(line); }
            let y = line.center().y;
            crate::controls::content_glass::light(window, point(line.left(), y), Some(point(line.right(), y)),
                2., 2., [1., 0.29, 0.025]);
            None
        }, move |_, fallback, window, cx| {
            // Down and up can both arrive before the next paint.
            let moving = owner.clone();
            let releasing = owner.clone();
            let leaving = owner.clone();
            window.on_mouse_event(move |e: &MouseMoveEvent, phase, win, cx| {
                if phase == DispatchPhase::Capture && moving.read(cx).row_drag.is_some() { motion(e, win, cx); }
            });
            window.on_mouse_event(move |e: &MouseUpEvent, phase, win, cx| {
                if phase == DispatchPhase::Capture && releasing.read(cx).row_drag.is_some() { release(e, win, cx); }
            });
            window.on_mouse_event(move |e: &MouseExitEvent, phase, win, cx| {
                if phase == DispatchPhase::Capture && leaving.read(cx).row_drag.is_some() { exit(e, win, cx); }
            });
            let view = owner.read(cx);
            if let Some(line) = fallback {
                window.paint_quad(fill(line, rgb(if view.forced_colors { WHITE } else { SIGNAL_ORANGE })));
            }
        }).absolute().inset_0().size_full()
    }
}

fn drag_pulse(now: f64, reduced: bool) -> f32 {
    if reduced { 1. } else { 0.6 + 0.4 * (now as f32 * std::f32::consts::TAU / 2.6).cos() }
}

#[test]
fn drag_corners_share_a_slow_pulse_and_reduce_motion_to_a_static_signal() {
    assert_eq!(drag_pulse(0., false), 1.);
    assert!((drag_pulse(1.3, false) - 0.2).abs() < 1e-6);
    assert!((drag_pulse(2.6, false) - 1.).abs() < 1e-6);
    for now in [0., 0.65, 1.3, 2.6] { assert_eq!(drag_pulse(now, true), 1.); }
}

#[test]
fn resort_reverses_at_the_displayed_position() {
    let row = Row::Group { key: super::tree::NodeKey::BackendProject("/work".into()),
        name: "project".into(), depth: 0, expanded: false };
    let mut sort = Sorting::default();
    assert_eq!(sort.offset(&row, 0., 0., None), (0., false));
    sort.begin_frame();
    assert_eq!(sort.offset(&row, 100., 0., None), (-100., true));
    sort.begin_frame();
    assert_eq!(sort.offset(&row, 0., 0.11, None), (50., true));
    sort.begin_frame();
    assert_eq!(sort.offset(&row, 0., 0.34, None), (0., false));
    sort.follow_fold();
    sort.begin_frame();
    assert_eq!(sort.offset(&row, 44., 0.35, None), (0., false));
}
