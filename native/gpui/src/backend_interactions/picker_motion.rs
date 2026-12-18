//! Status drawer pages share one host-clock translation. A change of direction
//! starts at the displayed coordinates, including a third click mid-slide.
use super::*;
use gpui::{ContentMask, DispatchPhase, Div, Hitbox, HitboxBehavior, ScrollEvent, point};
use crate::controls::SmoothScrollHandle;
use super::command_drawer::{ModelCards, PickerCopy};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum DrawerPage { Model, Thinking, Queue, Activity }

impl From<ModelSearchKind> for DrawerPage {
    fn from(kind: ModelSearchKind) -> Self {
        match kind { ModelSearchKind::Model => Self::Model, ModelSearchKind::Thinking => Self::Thinking }
    }
}

impl DrawerPage {
    const ALL: [Self; 4] = [Self::Model, Self::Thinking, Self::Queue, Self::Activity];

    fn viewport_id(self) -> &'static str {
        match self {
            Self::Model | Self::Thinking => "chat-command-detail",
            Self::Queue => "chat-queue-detail",
            Self::Activity => "chat-activity-detail",
        }
    }
}

#[derive(Default)]
struct Motion {
    target: Option<DrawerPage>,
    // Positions are measured in viewport widths, not control indices.
    starts: [Option<f32>; DrawerPage::ALL.len()],
    curve: ScalarTransition,
    shift: f32,
    moving: bool,
}

impl Motion {
    fn offset(&self, page: DrawerPage) -> Option<f32> {
        self.starts[page as usize].map(|x| x + self.shift)
    }

    fn advance(&mut self, page: DrawerPage, now: f64, immediate: bool) -> (bool, bool) {
        let old = (self.target, self.shift, self.moving);
        if immediate || self.target.is_none() {
            self.starts.fill(None);
            self.starts[page as usize] = Some(0.);
            self.curve = ScalarTransition::new(0.);
        } else if self.target != Some(page) {
            // Keep just the visible strip. A reversal reuses the old position;
            // a new page joins the nearest edge with no intervening tabs.
            self.starts = DrawerPage::ALL.map(|p| self.offset(p).filter(|x| x.abs() < 1.));
            let direction = if Some(page) > self.target { 1. } else { -1. };
            let edge = self.starts.iter().flatten().map(|x| direction * x).fold(f32::NEG_INFINITY, f32::max);
            let start = *self.starts[page as usize].get_or_insert(direction * (edge + 1.));
            self.curve = ScalarTransition::new(0.);
            self.curve.retarget(now, -start, 0.20 * f64::from(start.abs()).sqrt());
        }
        self.target = Some(page);
        self.shift = self.curve.sample(now);
        self.moving = self.curve.active(now);
        (old != (self.target, self.shift, self.moving), self.moving)
    }
}

#[derive(Default)]
pub(crate) struct Presentation {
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
    pub(super) fn attach_scroll(&mut self, scroll: SmoothScrollHandle) {
        self.retire_scroll();
        self.scroll = Some(scroll);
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
        let Some(page) = page else { self.reset_picker(); return; };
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

    fn reset_picker(&mut self) {
        self.retire_scroll();
        self.last = None;
        self.search_labels.clear();
        self.cursor = None;
        self.grid = None;
        self.ghost = None;
        self.page_offsets = [px(0.); 2];
        self.snapshot_dirty = true;
    }

    pub(super) fn suspend(&mut self) {
        self.reset_picker();
        self.motion = Motion::default();
    }

    pub(super) fn advance(&mut self, page: Option<DrawerPage>, scroll_admitted: bool, now: f64, immediate: bool) -> (bool, bool) {
        let Some(page) = page else {
            let changed = self.motion.target.is_some();
            if changed { self.suspend(); }
            return (changed, false);
        };
        if self.motion.target != Some(page) || !scroll_admitted {
            self.retire_scroll();
        }
        if let Some(scroll) = &self.scroll {
            scroll.set_animation_enabled(scroll_admitted && matches!(page, DrawerPage::Model | DrawerPage::Thinking) && !immediate);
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

    pub(crate) fn outgoing(&self, page: DrawerPage, other: DrawerPage) -> Option<f32> {
        if !self.motion.moving || self.motion.target != Some(page) || page == other { return None; }
        self.motion.offset(other).filter(|x| x.abs() < 1.)
    }

    pub(super) fn picker_copy(&self, page: DrawerPage) -> Option<(Pixels, &PickerCopy)> {
        if let Some((kind, copy)) = &self.last && DrawerPage::from(*kind) == page {
            let y = self.scroll.as_ref().map_or(px(0.), |scroll| scroll.native().offset().y);
            return Some((y, copy));
        }
        self.ghost.as_ref().filter(|(kind, _, _)| DrawerPage::from(*kind) == page)
            .map(|(_, copy, y)| (*y, copy))
    }

    pub(crate) fn viewport(&self, page: DrawerPage, wheel: &SmoothScrollHandle, active: impl IntoElement,
        interactive: bool, mut copy: impl FnMut(DrawerPage) -> Option<(Pixels, Div)>,
    ) -> Div {
        let offset = if self.motion.target == Some(page) { self.motion.offset(page).unwrap_or_default() } else { 0. };
        let scroll = wheel.native();
        let mut pages = div().relative().flex_1().min_w_0().min_h_0().overflow_hidden();
        for other in DrawerPage::ALL {
            if let Some(x) = self.outgoing(page, other) && let Some((y, body)) = copy(other) {
                // Copies have neither a tracked scroll extent nor a wheel writer.
                pages = pages.child(Aperture::new(div().absolute().top(y).w_full().child(body), x));
            }
        }
        // The wheel covers the exposed viewport even for an empty or short
        // page. Neither it nor the scrollbar contributes to the content height.
        let mut input = Aperture::new(div().absolute().inset_0()
            .child(wheel.wheel_listener_in_bounds(!interactive, |_| Some(px(16.))))
            .when(interactive, |d| d.child(gpui_base::Scrollbar::vertical(&scroll).viewport_from_layout())), offset);
        if interactive { input.fresh = Some((self.wheel_epoch.clone(), self.wheel_epoch.get())); }
        pages.child(div().id(page.viewport_id()).size_full().overflow_hidden().track_scroll(&scroll)
            .child(Aperture::new(active, offset))).child(input)
    }
}

/// Layout stays at the original size. The translated paint, hit boxes and
/// focusable descendants share the same clip and coordinate system.
struct Aperture {
    child: AnyElement,
    offset: f32,
    fresh: Option<(Rc<Cell<u64>>, u64)>,
}
impl Aperture {
    fn new(child: impl IntoElement, offset: f32) -> Self {
        Self { child: child.into_any_element(), offset, fresh: None }
    }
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
        let shift = point(delta, px(0.));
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
    fn drawer_switches_any_pair_and_reverses_from_displayed_coordinates() {
        for from in DrawerPage::ALL {
            for to in DrawerPage::ALL.into_iter().filter(|&page| page != from) {
                let mut motion = Motion::default();
                assert_eq!(motion.advance(from, 0., false), (true, false));
                assert_eq!(motion.advance(to, 1., false), (true, true));
                motion.advance(to, 1.08, false);
                let poses = DrawerPage::ALL.map(|page| motion.offset(page));
                let (a, b) = (motion.offset(from).unwrap(), motion.offset(to).unwrap());
                assert!(a * b < 0. && ((a - b).abs() - 1.).abs() < 1e-6);
                assert_eq!(motion.advance(from, 1.09, false), (true, true));
                assert_eq!(DrawerPage::ALL.map(|page| motion.offset(page)), poses);
                motion.advance(from, 1.12, false);
                assert!(motion.offset(from).unwrap().abs() < a.abs());
                assert_eq!(motion.advance(to, 1.13, true), (true, false));
                assert_eq!(motion.offset(to), Some(0.));
                assert!(motion.offset(from).is_none());
            }
        }
    }

    #[test]
    fn third_page_keeps_the_visible_strip_until_it_slides_out() {
        use DrawerPage::*;
        let mut motion = Motion::default();
        motion.advance(Activity, 0., false);
        motion.advance(Model, 1., false);
        motion.advance(Model, 1.08, false);
        let x = |motion: &Motion| [Activity, Model].map(|p| motion.offset(p).unwrap());
        let before = x(&motion);
        motion.advance(Queue, 1.09, false);
        assert_eq!(x(&motion), before);
        assert!(motion.offset(Queue).unwrap() > 1.);
        assert_eq!(motion.advance(Queue, 1.5, false), (true, false));
        assert_eq!(motion.offset(Queue), Some(0.));
    }
}
