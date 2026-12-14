//! Two adjacent pages on one host-clock axis. Only the destination gets an
//! interactive tree; the previous page is reconstructed from paint data.
use super::*;
use gpui::{ContentMask, DispatchPhase, Div, Hitbox, HitboxBehavior, ScrollEvent, ScrollHandle, point};
use crate::controls::SmoothScrollHandle;
use super::command_drawer::{ModelCards, PickerCopy};

#[derive(Default)]
pub(super) struct Motion {
    target: Option<ModelSearchKind>,
    curve: ScalarTransition,
    position: f32,
    moving: bool,
}

impl Motion {
    pub(super) fn advance(&mut self, page: Option<ModelSearchKind>, now: f64, immediate: bool) -> (bool, bool) {
        let old = (self.target, self.position, self.moving);
        let Some(page) = page else {
            *self = Self::default();
            return (old.0.is_some(), false);
        };
        let end = if page == ModelSearchKind::Model { 0. } else { 1. };
        if immediate || self.target.is_none() {
            self.curve = ScalarTransition::new(end);
        } else if self.target != Some(page) {
            // Start at the last displayed pose, not at an unpresented sample.
            self.curve = ScalarTransition::new(self.position);
            self.curve.retarget(now, end, 0.20 * f64::from((end - self.position).abs()).sqrt());
        }
        self.target = Some(page);
        self.position = self.curve.sample(now);
        self.moving = self.curve.active(now);
        (old != (self.target, self.position, self.moving), self.moving)
    }

    pub(super) fn offsets(&self, page: ModelSearchKind) -> Option<(f32, f32)> {
        if !self.moving || self.target != Some(page) { return None; }
        let model = -self.position;
        let thinking = 1. - self.position;
        Some(if page == ModelSearchKind::Model { (model, thinking) } else { (thinking, model) })
    }
}

#[derive(Default)]
pub(super) struct Presentation {
    motion: Motion,
    scroll: Option<SmoothScrollHandle>,
    wheel_epoch: Rc<Cell<u64>>,
    last: Option<(ModelSearchKind, PickerCopy)>,
    ghost: Option<(ModelSearchKind, PickerCopy, Pixels)>,
    page_offsets: [Pixels; 2],
    snapshot_dirty: bool,
    search_labels: Vec<(SharedString, String)>,
    grid: Option<(crate::controls::RowGrid, Pixels)>,
    pub(super) cursor: Option<usize>,
    pub(super) slider_space: f32,
}

impl InteractionPanel {
    pub(crate) fn model_grid_key(&mut self, opening: ModelSearch, key: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.model_search.as_ref().map(|(_, s)| *s) != Some(opening) || !self.window_input_active(window) { return; }
        let Some(controls) = &self.controls else { return; };
        let view = &mut self.picker_presentation;
        let cards = view.capture(ModelSearchKind::Model, controls, &self.model_query, None);
        if cards.is_empty() { return; }
        let focused = self.model_row_focus.iter().find_map(|(&index, handle)| handle.is_focused(window).then_some(index));
        let cursor = focused.or(view.cursor);
        let here = cursor.and_then(|index| cards.iter().position(|(action, _)| action.model_row_index() == Some(index)));
        let last = cards.len() - 1;
        let columns = view.grid.map_or(1, |(grid, _)| grid.columns);
        let next = match (here, key) {
            (None, "up" | "left") => last,
            (None, _) => 0,
            (Some(i), "up") => i.saturating_sub(columns),
            (Some(i), "down") => (i + columns).min(last),
            (Some(i), "left") => i.saturating_sub(1),
            (Some(i), "right") => (i + 1).min(last),
            (Some(i), _) => i,
        };
        let (action, label) = &cards[next];
        let request = WorkspaceRequest { revision: controls.revision, action: *action };
        view.cursor = action.model_row_index();
        view.reveal(next);
        self.picker_press = None;
        cx.notify();
        if key == "enter" {
            let target = PickerTarget { request, label: label.clone() };
            if self.picker_target_current(&target) && !self.question_composing(window, cx) {
                cx.emit(request);
            }
        }
    }
}

impl Presentation {
    pub(super) fn attach_scroll(&mut self, scroll: ScrollHandle) {
        self.retire_scroll();
        self.scroll = Some(SmoothScrollHandle::new(scroll));
    }

    pub(super) fn retire_scroll(&self) {
        self.wheel_epoch.set(self.wheel_epoch.get().wrapping_add(1));
        if let Some(scroll) = &self.scroll { scroll.set_animation_enabled(false); }
    }

    pub(super) fn measure_grid(&mut self, grid: crate::controls::RowGrid) {
        self.grid = self.scroll.as_ref().map(|scroll| (grid, scroll.native().offset().y));
    }

    fn reveal(&self, position: usize) {
        let (Some((grid, measured_y)), Some(scroll)) = (self.grid, &self.scroll) else { return; };
        scroll.cancel();
        let handle = scroll.native();
        let viewport = handle.bounds();
        let card = grid.bounds(position);
        let top = viewport.top() - card.top();
        let bottom = viewport.bottom() - card.bottom();
        let y = if top > bottom { top } else { (handle.offset().y - measured_y).clamp(top, bottom) };
        handle.set_offset(point(px(0.), (measured_y + y).clamp(-handle.max_offset().y, px(0.))));
    }

    pub(super) fn reset_results(&mut self) {
        self.cursor = None;
        self.retire_scroll();
        self.invalidate_copy();
        if let Some(scroll) = &self.scroll { scroll.native().set_offset(Default::default()); }
    }

    pub(super) fn invalidate_copy(&mut self) { self.snapshot_dirty = true; }

    pub(super) fn change_page(&mut self, page: Option<ModelSearchKind>) {
        self.cursor = None;
        self.grid = None;
        let Some(page) = page else { self.suspend(); return; };
        self.retire_scroll();
        let index = |page| if page == ModelSearchKind::Thinking { 1 } else { 0 };
        if let Some((kind, outgoing)) = self.last.take() {
            let y = self.scroll.as_ref().map_or(px(0.), |scroll| scroll.native().offset().y);
            self.page_offsets[index(kind)] = y;
            self.ghost = Some((kind, outgoing, y));
        }
        if let Some(scroll) = &self.scroll {
            scroll.native().set_offset(point(px(0.), self.page_offsets[index(page)]));
        }
        self.snapshot_dirty = true;
    }

    pub(super) fn suspend(&mut self) {
        self.retire_scroll();
        self.motion = Motion::default();
        self.last = None;
        self.search_labels.clear();
        self.cursor = None;
        self.grid = None;
        self.ghost = None;
        self.page_offsets = [px(0.); 2];
        self.snapshot_dirty = true;
    }

    pub(super) fn advance(&mut self, page: Option<ModelSearchKind>, scroll_admitted: bool, now: f64, immediate: bool) -> (bool, bool) {
        if page.is_none() {
            let changed = self.motion.target.is_some();
            self.suspend();
            return (changed, false);
        }
        if !scroll_admitted {
            // An interaction pause keeps the outgoing copy, offsets, and
            // host-clock pose. Only real presentation loss resets them.
            self.retire_scroll();
        } else if let Some(scroll) = &self.scroll {
            scroll.set_animation_enabled(page == Some(ModelSearchKind::Model) && !immediate);
        }
        let (changed, moving) = self.motion.advance(page, now, immediate);
        if !moving { self.ghost = None; }
        (changed, moving)
    }

    pub(super) fn capture(&mut self, page: ModelSearchKind, controls: &WorkspaceControls, query: &str, scale: Option<&ThinkingScale>) -> ModelCards {
        if self.snapshot_dirty || self.last.as_ref().is_none_or(|(old, _)| *old != page) {
            self.last = Some((page, PickerCopy::capture(controls, query, scale.cloned(), page == ModelSearchKind::Model, &mut self.search_labels)));
            self.snapshot_dirty = false;
        }
        self.last.as_ref().unwrap().1.cards.clone()
    }

    pub(super) fn render(&self, active: AnyElement, palette: NativePalette, blocked: bool) -> Div {
        let wheel = self.scroll.as_ref();
        let fresh = wheel.filter(|_| !blocked).map(|_| (self.wheel_epoch.clone(), self.wheel_epoch.get()));
        let active = div().relative().min_w_0().w_full().flex().flex_col()
            .children(wheel.map(|scroll| scroll.wheel_listener_in_bounds(blocked, |_| Some(px(16.)))))
            .child(active);
        let mut active = Aperture { child: active.into_any_element(), offset: 0., frozen_y: None, fresh };
        let mut pages = div().relative().min_w_0().w_full();
        if let Some((old_page, ghost, y)) = &self.ghost
            && let Some((page, _)) = &self.last
            && old_page != page
            && let Some((incoming, outgoing)) = self.motion.offsets(*page)
        {
            active.offset = incoming;
            // The native viewport moves both siblings vertically. Pin the
            // passive copy to its old Y; only the target affects the extent.
            pages = pages.child(div().absolute().left_0().top_0().w_full().child(Aperture {
                child: ghost.render(palette, self.slider_space).into_any_element(), offset: outgoing,
                frozen_y: wheel.map(|scroll| (scroll.native(), *y)), fresh: None,
            }));
        }
        pages.child(active)
    }
}

/// Layout stays at the original size. The translated paint, hit boxes and
/// focusable descendants share the same clip and coordinate system.
struct Aperture {
    child: AnyElement,
    offset: f32,
    frozen_y: Option<(ScrollHandle, Pixels)>,
    fresh: Option<(Rc<Cell<u64>>, u64)>,
}
impl IntoElement for Aperture {
    type Element = Self;
    fn into_element(self) -> Self { self }
}
impl Element for Aperture {
    type RequestLayoutState = ();
    type PrepaintState = (ContentMask<Pixels>, Option<Hitbox>);

    fn id(&self) -> Option<ElementId> { None }
    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> { None }
    fn request_layout(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, window: &mut Window, cx: &mut App) -> (LayoutId, ()) {
        (self.child.request_layout(window, cx), ())
    }
    fn prepaint(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, bounds: Bounds<Pixels>, _: &mut (), window: &mut Window, cx: &mut App) -> Self::PrepaintState {
        let mask = window.content_mask().bounds;
        let delta = bounds.size.width * self.offset;
        let shift = point(delta, self.frozen_y.as_ref().map_or(px(0.), |(scroll, y)| *y - scroll.offset().y));
        let mut clip = mask;
        let left = bounds.left().max(bounds.left() + delta);
        let right = bounds.right().min(bounds.right() + delta);
        clip.origin.x = left;
        clip.size.width = (right - left).max(px(0.));
        let clip = ContentMask { bounds: mask.intersect(&clip) };
        let mut wheel_guard = None;
        if !clip.bounds.is_empty() {
            window.with_content_mask(Some(clip.clone()), |window| {
                if self.fresh.is_some() {
                    let visible = clip.bounds.intersect(&Bounds::new(bounds.origin + shift, bounds.size));
                    if !visible.is_empty() {
                        wheel_guard = Some(window.insert_hitbox(visible, HitboxBehavior::Normal));
                    }
                }
                window.with_element_offset(shift, |window| self.child.prepaint(window, cx));
            });
        }
        (clip, wheel_guard)
    }
    fn paint(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, _: Bounds<Pixels>, _: &mut (), (clip, wheel_guard): &mut Self::PrepaintState, window: &mut Window, cx: &mut App) {
        if let (Some((epoch, drawn)), Some(hitbox)) = (self.fresh.take(), wheel_guard.take()) {
            // A page switch or collapse can retire a still-painted listener.
            // Its packets stay inside the drawer without writing to the next page.
            window.on_mouse_event(move |_: &ScrollEvent, phase, window, cx| {
                if phase == DispatchPhase::Capture && epoch.get() != drawn && hitbox.should_handle_scroll(window) {
                    cx.stop_propagation();
                }
            });
        }
        if !clip.bounds.is_empty() {
            // GPUI retained absolute child bounds in prepaint. Reapply only the mask.
            window.with_content_mask(Some(clip.clone()), |window| self.child.paint(window, cx));
        }
    }
}

#[cfg(all(test, target_os = "linux"))]
#[path = "picker_motion/headless_tests.rs"]
pub(super) mod headless_tests;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picker_reversal_uses_displayed_coordinates_and_static_paths_snap() {
        use ModelSearchKind::{Model, Thinking};
        let mut motion = Motion::default();
        assert_eq!(motion.advance(Some(Model), 0., false), (true, false));
        assert_eq!(motion.advance(Some(Thinking), 1., false), (true, true));
        motion.advance(Some(Thinking), 1.08, false);
        let (thinking, model) = motion.offsets(Thinking).unwrap();
        assert!(thinking > 0. && model < 0.);
        assert_eq!(motion.advance(Some(Model), 1.09, false), (true, true));
        assert_eq!(motion.offsets(Model), Some((model, thinking)));
        motion.advance(Some(Model), 1.12, false);
        assert!(motion.offsets(Model).unwrap().0 > model);
        assert_eq!(motion.advance(Some(Thinking), 1.13, true), (true, false));
        assert!(motion.offsets(Thinking).is_none());
        motion.advance(None, 1.14, false);
        assert_eq!(motion.advance(Some(Model), 20., false), (true, false));
    }
}
