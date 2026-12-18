//! Retained workspace page entrance, driven by the existing window frame clock.
//! Only the admitted destination mounts: departing controls retire with their
//! original route, while the retained destination's real layout moves as a unit.
use gpui::{AnyElement, Div, div, prelude::*, px};
use pion_ui::animation::ScalarTransition;
use crate::{business_workbench::Destination, topbar::TabId};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Page {
    Home,
    Chat,
    Bot,
    Tab(TabId),
    Creation(crate::creation::CreationPage),
    Settings(usize),
    Context(Destination),
}

impl Page {
    pub(super) fn order(self) -> usize {
        match self {
            Self::Home => 0,
            Self::Chat => 2,
            Self::Bot => 1,
            Self::Tab(tab) => match tab {
                TabId::Projects | TabId::Tasks => 3, TabId::Memory => 4, TabId::BotStatus => 5, TabId::Status => 6,
                TabId::Review => 7, TabId::Terminal => 8, TabId::GitTree => 9, TabId::Chat => 2,
                TabId::Creation(page) => Self::Creation(page).order(),
            },
            Self::Creation(page) => 3 + page as usize,
            Self::Settings(section) => 32 + section,
            Self::Context(_) => 64,
        }
    }
}

#[derive(Default)]
pub(super) struct PageMotion {
    page: Option<Page>,
    order: usize,
    curve: ScalarTransition,
    displayed: f32,
    geometry: Option<(u32, u32, u32)>,
}

impl PageMotion {
    /// Target ownership changes immediately. Interrupted entrances rebase on
    /// the actually displayed offset, including a rapid reverse or third target.
    #[cfg(test)]
    fn advance(&mut self, page: Page, now: f64, admitted: bool, geometry: (u32, u32, u32)) -> (f32, bool) {
        self.advance_in_order(page, page.order(), now, admitted, geometry)
    }

    pub(super) fn advance_in_order(&mut self, page: Page, order: usize, now: f64, admitted: bool,
        geometry: (u32, u32, u32),
    ) -> (f32, bool) {
        let previous = self.page.replace(page);
        let previous_order = std::mem::replace(&mut self.order, order);
        let changed = previous.is_some_and(|previous| previous != page);
        let same_geometry = self.geometry.replace(geometry).is_some_and(|old| old == geometry);
        if !admitted || !same_geometry {
            self.curve = ScalarTransition::default();
            self.displayed = 0.;
        } else if changed {
            let offset = if self.displayed.abs() > 0.01 { self.displayed }
                else if previous_order > order { -64. }
                else { 64. };
            self.curve = ScalarTransition::new(offset);
            self.curve.retarget(now, 0., 0.26);
        }
        self.displayed = self.curve.sample(now);
        (self.displayed, self.curve.active(now))
    }
}

/// Positioning participates in layout and prepaint, so the editor, finite glass,
/// transcript replay and hitboxes all publish the translated current-frame bounds.
/// The viewport stays fixed and its clip also applies during prepaint/hit testing.
pub(super) fn viewport(child: AnyElement, offset: f32) -> Div {
    div().relative().size_full().overflow_hidden().child(
        div().relative().size_full().left(px(offset)).child(child),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    const GEOMETRY: (u32, u32, u32) = (1280, 800, 1000);

    #[test]
    fn pages_enter_from_both_directions_and_settle_on_the_same_retained_target() {
        let mut motion = PageMotion::default();
        assert_eq!(motion.advance(Page::Home, 0., true, GEOMETRY), (0., false));
        assert_eq!(motion.advance(Page::Chat, 1., true, GEOMETRY), (64., true));
        let middle = motion.advance(Page::Chat, 1.13, true, GEOMETRY).0;
        assert!((middle - 32.).abs() < 0.001);
        assert_eq!(motion.advance(Page::Chat, 1.27, true, GEOMETRY), (0., false));
        assert_eq!(motion.advance(Page::Home, 2., true, GEOMETRY), (-64., true));
        assert_eq!(motion.advance(Page::Home, 2.27, true, GEOMETRY), (0., false));
    }

    #[test]
    fn reverse_and_last_target_keep_the_last_painted_offset_without_a_deferred_commit() {
        let mut motion = PageMotion::default();
        motion.advance(Page::Chat, 0., true, GEOMETRY);
        motion.advance(Page::Bot, 1., true, GEOMETRY);
        let painted = motion.advance(Page::Bot, 1.1, true, GEOMETRY).0;
        assert_eq!(motion.advance(Page::Chat, 1.11, true, GEOMETRY).0, painted);
        assert_eq!(motion.page, Some(Page::Chat));
        assert_eq!(motion.advance(Page::Settings(0), 1.12, true, GEOMETRY).0, painted);
        assert_eq!(motion.page, Some(Page::Settings(0)));
        assert_eq!(motion.advance(Page::Settings(0), 1.4, true, GEOMETRY), (0., false));
    }

    #[test]
    fn direction_follows_visual_tab_order_after_reordering() {
        let mut motion = PageMotion::default();
        motion.advance_in_order(Page::Tab(TabId::Status), 2, 0., true, GEOMETRY);
        assert_eq!(motion.advance_in_order(Page::Tab(TabId::Memory), 5, 1., true, GEOMETRY), (64., true));
        motion.advance_in_order(Page::Tab(TabId::Memory), 5, 1.3, true, GEOMETRY);
        assert_eq!(motion.advance_in_order(Page::Bot, 1, 2., true, GEOMETRY), (-64., true));
    }

    #[test]
    fn viewport_moves_real_prepaint_bounds_clips_input_and_preserves_the_editor_entity() {
        use std::{cell::Cell, rc::Rc};
        use gpui::{AnyWindowHandle, Bounds, Context, Entity, MouseButton, MouseDownEvent,
            MouseUpEvent, Pixels, PlatformInput, Render, Window, WindowOptions, canvas, point};
        use gpui_base::{Button, input::{Textarea, TextareaState}};

        struct Fixture {
            editor: Entity<TextareaState>,
            offset: f32,
            target: u64,
            geometry: Rc<Cell<Option<(Bounds<Pixels>, Bounds<Pixels>)>>>,
            clicks: Rc<Cell<u32>>,
        }
        impl Render for Fixture {
            fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
                let geometry = self.geometry.clone();
                let clicks = self.clicks.clone();
                let body = div().relative().size_full()
                    .child(canvas(move |bounds, window, _| {
                        geometry.set(Some((bounds, window.content_mask().bounds.intersect(&bounds))));
                    }, |_, _, _, _| {}).absolute().inset_0().size_full())
                    .child(Button::new(("target-page-button", self.target)).w(px(80.)).h(px(32.))
                        .child("page").on_click(move |_, _, _| clicks.set(clicks.get() + 1)))
                    .child(Textarea::new(&self.editor));
                div().w(px(200.)).h(px(160.)).child(viewport(body.into_any_element(), self.offset))
            }
        }
        gpui_platform::headless().run(|cx| {
            gpui_base::init(cx);
            let geometry = Rc::new(Cell::new(None));
            let clicks = Rc::new(Cell::new(0));
            let mut page = None;
            let win = cx.open_window(WindowOptions::default(), |window, cx| {
                let view = cx.new(|cx| Fixture {
                    editor: cx.new(|cx| TextareaState::new(window, cx)),
                    offset: 0., target: 1, geometry: geometry.clone(), clicks: clicks.clone(),
                });
                page = Some(view.clone());
                cx.new(|cx| gpui_base::Root::new(view, window, cx))
            }).unwrap();
            let page = page.unwrap();
            AnyWindowHandle::from(win).update(cx, |_, window, cx| {
                let editor = page.read(cx).editor.clone();
                editor.update(cx, |input, cx| input.set_value("kept draft", window, cx));
                window.draw(cx).clear(cx);
                let (initial, _) = geometry.get().unwrap();
                let position = point(initial.left() + px(10.), initial.top() + px(10.));
                window.dispatch_event(PlatformInput::MouseDown(MouseDownEvent {
                    position, button: MouseButton::Left, click_count: 1, ..Default::default()
                }), cx);
                page.update(cx, |page, cx| { page.offset = 48.; page.target = 2; cx.notify(); });
                window.refresh();
                window.draw(cx).clear(cx);
                let (shifted, clip) = geometry.get().unwrap();
                assert_eq!(shifted.left(), initial.left() + px(48.));
                assert_eq!(shifted.size, initial.size);
                assert_eq!(clip.right(), initial.right());
                // Releasing a press from the retired page has no target in the
                // new page; its current button is hit only at translated bounds.
                window.dispatch_event(PlatformInput::MouseUp(MouseUpEvent {
                    position, button: MouseButton::Left, click_count: 1, ..Default::default()
                }), cx);
                assert_eq!(clicks.get(), 0);
                let position = position + point(px(48.), px(0.));
                window.dispatch_event(PlatformInput::MouseDown(MouseDownEvent {
                    position, button: MouseButton::Left, click_count: 1, ..Default::default()
                }), cx);
                window.dispatch_event(PlatformInput::MouseUp(MouseUpEvent {
                    position, button: MouseButton::Left, click_count: 1, ..Default::default()
                }), cx);
                assert_eq!(clicks.get(), 1);
                page.update(cx, |page, cx| { page.offset = 0.; cx.notify(); });
                window.refresh();
                window.draw(cx).clear(cx);
                assert_eq!(geometry.get().unwrap().0, initial);
                assert_eq!(page.read(cx).editor, editor);
                assert_eq!(editor.read(cx).value().as_ref(), "kept draft");
            }).unwrap();
            cx.to_async().spawn(async |cx| cx.update(|cx| cx.quit())).detach();
        });
    }

    #[test]
    fn reduced_hidden_drag_and_geometry_retirement_have_no_animation_tail() {
        let mut motion = PageMotion::default();
        motion.advance(Page::Chat, 0., true, GEOMETRY);
        motion.advance(Page::Settings(0), 1., true, GEOMETRY);
        assert_eq!(motion.advance(Page::Settings(0), 1.1, false, GEOMETRY), (0., false));
        assert_eq!(motion.advance(Page::Bot, 2., false, GEOMETRY), (0., false));
        assert_eq!(motion.advance(Page::Bot, 3., true, GEOMETRY), (0., false));
        motion.advance(Page::Chat, 4., true, GEOMETRY);
        assert_eq!(motion.advance(Page::Chat, 4.1, true, (800, 600, 1000)), (0., false));
    }
}
